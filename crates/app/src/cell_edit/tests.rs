use std::sync::Arc;

use dadb_core::{
    ColumnInfo, ColumnKind, ColumnOrigin, EditTarget, FixedOffset, OriginName, ResultChunk,
    ResultRows, SqlDialect, Value, edit_relation, edit_target,
};

use super::{
    EditBuffer, EditColumns, FoundRow, Mine, NewCell, NewRowRead, ReadBack, RowConflict,
    SAVE_LIMIT, SaveCheck, SaveStatements, SavedEdits, read_back,
};

const ZONE: FixedOffset = FixedOffset::UTC;
const PG: SqlDialect = SqlDialect::Postgres;

/// 저장 문장의 SQL 글들.
fn sqls(statements: &SaveStatements) -> Vec<&str> {
    statements
        .statements
        .iter()
        .map(|statement| statement.sql.as_str())
        .collect()
}

/// `t`의 열 `id`(키), `v`, `v`(같은 테이블 열 둘째), 식(`v + 1`) 4개짜리 결과와 그 고칠 대상.
fn result(rows: i64) -> (EditTarget, EditColumns, ResultRows) {
    let column = |name: &str, origin: Option<&str>| {
        ColumnInfo::new(name, "int4", ColumnKind::Int).with_origin(
            origin.map(|column| ColumnOrigin::Named(OriginName::new("public", "t", column))),
        )
    };
    let columns: Arc<[ColumnInfo]> = Arc::from([
        column("id", Some("id")),
        column("v", Some("v")),
        column("v2", Some("v")),
        column("?column?", None),
    ]);
    let origins: Vec<_> = columns
        .iter()
        .map(|info| info.origin.as_ref().and_then(ColumnOrigin::name).cloned())
        .collect();
    let sql = "SELECT id, v, v AS v2, v + 1 FROM t";
    let relation = edit_relation(sql, PG, &origins).unwrap();
    let target = edit_target(relation, &origins, &[["id".into()].into()], PG).unwrap();
    let mut result = ResultRows::new(columns);
    let values = (1..=rows)
        .flat_map(|id| {
            [
                Value::Int(id),
                Value::Int(id * 10),
                Value::Int(id * 10),
                Value::Int(id * 10 + 1),
            ]
        })
        .collect();
    result
        .push_chunk(ResultChunk::new(4, values).unwrap())
        .unwrap();
    let columns = EditColumns::new(&target, PG);
    (target, columns, result)
}

#[test]
fn twin_columns_share_one_edit() {
    let (_, columns, _) = result(1);
    assert_eq!(
        (0..5).map(|col| columns.canonical(col)).collect::<Vec<_>>(),
        [Some(0), Some(1), Some(1), None, None]
    );

    let mut buffer = EditBuffer::default();
    assert!(buffer.set((0, 2), Value::Int(7), &Value::Int(10), &columns));
    assert_eq!(buffer.cell(0, 1, &columns), Some(&Value::Int(7)));
    assert_eq!(buffer.cell(0, 2, &columns), Some(&Value::Int(7)));
    // 식 열은 고칠 수 없다.
    assert!(!buffer.set((0, 3), Value::Int(7), &Value::Int(11), &columns));
    assert_eq!(buffer.count(), 1);
}

#[test]
fn same_value_drops_the_edit_and_revert_undoes() {
    let (_, columns, _) = result(2);
    let mut buffer = EditBuffer::default();

    buffer.set((0, 1), Value::Int(5), &Value::Int(10), &columns);
    buffer.set((0, 1), Value::Int(10), &Value::Int(10), &columns);
    assert!(buffer.is_empty());

    buffer.set((0, 1), Value::Null, &Value::Int(10), &columns);
    buffer.set((1, 1), Value::Int(3), &Value::Int(20), &columns);
    buffer.set((1, 0), Value::Int(9), &Value::Int(2), &columns);
    assert_eq!(buffer.count(), 2);
    assert_eq!(buffer.cell(0, 1, &columns), Some(&Value::Null));

    buffer.revert_cell(1, 1, &columns);
    assert_eq!(buffer.cell(1, 1, &columns), None);
    assert_eq!(buffer.cell(1, 0, &columns), Some(&Value::Int(9)));
    assert_eq!(buffer.count(), 2);
    buffer.revert_cell(1, 0, &columns);
    assert_eq!(buffer.count(), 1);

    buffer.clear();
    assert!(buffer.is_empty());
    assert_eq!(buffer.count(), 0);
}

/// 바꿀 때마다 바꾼 횟수가 늘고, 비워도 줄지 않는다(값 패널이 같은 횟수를 다른 내용으로 보지 않는다).
/// `NaN`은 자기 자신과 `==`가 아니다. 그대로 다시 넣으면 바뀐 것이 아니다.
#[test]
fn same_nan_is_not_an_edit() {
    let (_, columns, _) = result(1);
    let mut buffer = EditBuffer::default();
    buffer.set(
        (0, 1),
        Value::Float(f64::NAN),
        &Value::Float(f64::NAN),
        &columns,
    );
    assert!(buffer.is_empty());
    buffer.set((0, 1), Value::Float(f64::NAN), &Value::Float(1.0), &columns);
    assert!(!buffer.is_empty());
}

#[test]
fn revision_grows_with_every_change() {
    let (_, columns, _) = result(2);
    let mut buffer = EditBuffer::default();
    let mut seen = vec![buffer.revision()];
    let mut changed = |buffer: &EditBuffer| {
        assert!(!seen.contains(&buffer.revision()), "{seen:?}");
        seen.push(buffer.revision());
    };

    buffer.set((0, 1), Value::Int(5), &Value::Int(10), &columns);
    changed(&buffer);
    // 원래 값으로 돌려 변경이 빠져도 바뀐 것이다.
    buffer.set((0, 1), Value::Int(10), &Value::Int(10), &columns);
    changed(&buffer);
    buffer.mark_deleted([1]);
    changed(&buffer);
    buffer.unmark_deleted([1]);
    changed(&buffer);
    buffer.set((1, 1), Value::Int(3), &Value::Int(20), &columns);
    buffer.revert_cell(1, 1, &columns);
    changed(&buffer);
    buffer.clear();
    changed(&buffer);
    // 식 열은 고치지 못해 바뀌지 않는다.
    let before = buffer.revision();
    buffer.set((0, 3), Value::Int(7), &Value::Int(11), &columns);
    assert_eq!(buffer.revision(), before);
}

/// 지울 행은 `DELETE`만 낸다. 표시를 풀면 그 행의 바꾼 칸이 되살아난다.
#[test]
fn deleted_rows_keep_their_edits_until_unmarked() {
    let (target, columns, rows) = result(3);
    let mut buffer = EditBuffer::default();
    buffer.set((1, 1), Value::Int(5), &Value::Int(20), &columns);

    buffer.mark_deleted([1, 2]);
    assert!(buffer.is_deleted(1));
    assert_eq!(buffer.count(), 2);
    assert_eq!(
        sqls(&buffer.statements(&target, &rows, PG, &ZONE).unwrap()),
        [
            "DELETE FROM public.t WHERE id = 2",
            "DELETE FROM public.t WHERE id = 3",
        ]
    );

    buffer.unmark_deleted([1]);
    assert!(!buffer.is_deleted(1));
    assert_eq!(buffer.cell(1, 1, &columns), Some(&Value::Int(5)));
    assert_eq!(buffer.count(), 2);
}

/// 받은 행 차례로 행마다 문장 하나다. 한 행의 바꾼 칸은 한 `UPDATE`에 들고, 같은 테이블 열은 한 번만 쓴다.
#[test]
fn statements_follow_received_rows() {
    let (target, columns, rows) = result(3);
    let mut buffer = EditBuffer::default();
    buffer.mark_deleted([2]);
    buffer.set((1, 2), Value::Int(7), &Value::Int(20), &columns);
    buffer.set((0, 1), Value::Text("a'b".into()), &Value::Int(10), &columns);
    buffer.set((1, 0), Value::Int(9), &Value::Int(2), &columns);

    assert_eq!(
        sqls(&buffer.statements(&target, &rows, PG, &ZONE).unwrap()),
        [
            "UPDATE public.t SET v = 'a''b' WHERE id = 1",
            "UPDATE public.t SET id = 9, v = 7 WHERE id = 2",
            "DELETE FROM public.t WHERE id = 3",
        ]
    );
}

/// 바꿀 행은 고친 칸만, 지울 행은 받은 테이블 열을 모두 읽어 견준다(#121). 새 행은 견줄 것이 없다.
#[test]
fn checks_read_edited_cells_and_whole_deleted_rows() {
    let (target, columns, rows) = result(3);
    let mut buffer = EditBuffer::default();
    buffer.mark_deleted([2]);
    buffer.set((0, 2), Value::Int(7), &Value::Int(10), &columns);
    let new = buffer.add_row().unwrap();
    buffer.set_new((new, 1), Value::Int(5), &columns);

    let statements = buffer.statements(&target, &rows, PG, &ZONE).unwrap();
    assert_eq!(
        statements
            .checks
            .iter()
            .map(|check| (check.row, check.columns.as_slice(), check.sql.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                0,
                &[1][..],
                "SELECT v FROM public.t WHERE id = 1 FOR NO KEY UPDATE"
            ),
            (2, &[0, 1][..], "SELECT id, v FROM public.t WHERE id = 3"),
        ]
    );
}

/// 읽은 행을 받은 행과 견주면 다른 칸과 그 지금 값만 남는다. 행이 없으면 없다고 한다.
#[test]
fn check_tells_changed_cells_and_missing_rows() {
    let (target, _, rows) = result(3);
    let mut buffer = EditBuffer::default();
    buffer.mark_deleted([2]);
    let statements = buffer.statements(&target, &rows, PG, &ZONE).unwrap();
    let check = &statements.checks[0];
    let received = rows.row(2).unwrap();

    let same = Box::from([Value::Int(3), Value::Int(30)]);
    assert_eq!(check.conflict(received, Some(same)), None);
    let nulled = Box::from([Value::Int(3), Value::Null]);
    assert_eq!(
        check.conflict(received, Some(nulled)),
        Some(RowConflict {
            row: 2,
            found: FoundRow::Changed(vec![(1, Value::Null)]),
        })
    );
    assert_eq!(
        check.conflict(received, None),
        Some(RowConflict {
            row: 2,
            found: FoundRow::Missing,
        })
    );
}

/// 다른 곳에서 바뀐 행에 맞춘다(#121). 버리면 바뀐 칸의 변경과 지울 표시만 빠지고, 남기면 그대로다. 어느 쪽이든 지금 값은
/// 같은 테이블 열의 칸에 모두 들어가고, 찾지 못한 행의 변경은 빠진다.
#[test]
fn settle_keeps_or_drops_only_changed_cells() {
    let (_, columns, _) = result(4);
    let edited = || {
        let mut buffer = EditBuffer::default();
        buffer.set((0, 1), Value::Int(5), &Value::Int(10), &columns);
        buffer.set((0, 0), Value::Int(9), &Value::Int(1), &columns);
        buffer.mark_deleted([1]);
        buffer.set((2, 1), Value::Int(7), &Value::Int(30), &columns);
        buffer.set((3, 1), Value::Int(8), &Value::Int(40), &columns);
        buffer
    };
    let changed = |row, value| RowConflict {
        row,
        found: FoundRow::Changed(vec![(1, Value::Int(value))]),
    };
    let conflicts = [
        changed(0, 11),
        changed(1, 21),
        RowConflict {
            row: 2,
            found: FoundRow::Missing,
        },
        // 남이 내가 고치려던 값으로 바꿔 두었다.
        changed(3, 8),
    ];
    let current: Vec<(usize, usize, Value)> = [(0, 11), (1, 21), (3, 8)]
        .into_iter()
        .flat_map(|(row, value)| [1, 2].map(|col| (row, col, Value::Int(value))))
        .collect();

    let mut dropped = edited();
    assert_eq!(dropped.settle(&conflicts, Mine::Drop, &columns), current);
    assert_eq!(dropped.cell(0, 1, &columns), None);
    assert_eq!(dropped.cell(0, 0, &columns), Some(&Value::Int(9)));
    assert!(!dropped.is_deleted(1));
    assert_eq!(dropped.count(), 1);

    let mut kept = edited();
    assert_eq!(kept.settle(&conflicts, Mine::Keep, &columns), current);
    assert_eq!(kept.cell(0, 1, &columns), Some(&Value::Int(5)));
    assert!(kept.is_deleted(1));
    assert_eq!(kept.cell(2, 1, &columns), None);
    assert_eq!(kept.cell(3, 1, &columns), None);
    assert_eq!(kept.count(), 2);
}

/// 새 행(#104)의 `INSERT`는 받은 행의 문장 뒤에 만든 차례로 온다. `PostgreSQL`은 `RETURNING`으로 다시 읽는다.
#[test]
fn statements_put_inserts_last() {
    let (target, columns, rows) = result(3);
    let mut buffer = EditBuffer::default();
    let first = buffer.add_row().unwrap();
    buffer.set_new((first, 2), Value::Int(5), &columns);
    buffer.add_row().unwrap();
    buffer.mark_deleted([2]);
    buffer.set((0, 1), Value::Int(7), &Value::Int(10), &columns);

    let statements = buffer.statements(&target, &rows, PG, &ZONE).unwrap();
    assert_eq!(
        sqls(&statements),
        [
            "UPDATE public.t SET v = 7 WHERE id = 1",
            "DELETE FROM public.t WHERE id = 3",
            "INSERT INTO public.t (v) VALUES (5) RETURNING id, v",
            "INSERT INTO public.t DEFAULT VALUES RETURNING id, v",
        ]
    );
    assert_eq!(
        statements
            .statements
            .iter()
            .map(|statement| statement.check)
            .collect::<Vec<_>>(),
        [
            SaveCheck::OneRow,
            SaveCheck::OneRow,
            SaveCheck::ReturnsRow,
            SaveCheck::ReturnsRow,
        ]
    );
    assert_eq!(statements.new_rows, [NewRowRead::Reread; 2]);
}

/// `MySQL`은 준 키로 `INSERT` 바로 뒤에 `SELECT`한다. 키를 주지 않았고 자동 번호인지 모르면 다시 읽지 않는다.
#[test]
fn mysql_rereads_with_select_after_insert() {
    let (target, columns, rows) = result(1);
    let mut buffer = EditBuffer::default();
    buffer.add_row().unwrap();
    let keyed = buffer.add_row().unwrap();
    buffer.set_new((keyed, 0), Value::Int(4), &columns);

    let statements = buffer
        .statements(&target, &rows, SqlDialect::MySql, &ZONE)
        .unwrap();
    assert_eq!(
        sqls(&statements),
        [
            "INSERT INTO public.t () VALUES ()",
            "INSERT INTO public.t (id) VALUES (4)",
            "SELECT id, v FROM public.t WHERE id = 4",
        ]
    );
    assert_eq!(
        statements
            .statements
            .iter()
            .map(|statement| statement.check)
            .collect::<Vec<_>>(),
        [SaveCheck::OneRow, SaveCheck::OneRow, SaveCheck::Reread]
    );
    assert_eq!(
        statements.new_rows,
        [NewRowRead::Unavailable, NewRowRead::Reread]
    );
}

/// 다시 읽은 행은 결과 열 차례로 편다. 같은 테이블 열의 칸은 같은 값, 식 열은 NULL이다. 다시 읽을 길이 없거나
/// `SELECT`가 행을 내지 않은 새 행은 센다.
#[test]
fn read_back_spreads_twins_and_blanks_expressions() {
    let (target, columns, _) = result(1);
    let reread = target.reread_columns(PG);
    assert_eq!(reread, [0, 1]);
    let rows = [Some(Box::from([Value::Int(4), Value::Int(40)])), None];

    let back = read_back(
        &[
            NewRowRead::Reread,
            NewRowRead::Unavailable,
            NewRowRead::Reread,
        ],
        &rows,
        &reread,
        &columns,
        4,
    );

    assert_eq!(
        back,
        ReadBack {
            values: vec![Value::Int(4), Value::Int(40), Value::Int(40), Value::Null],
            rows: 1,
            unread: 2,
        }
    );
}

/// 저장한 뒤 반영할 칸은 같은 테이블 열의 칸을 모두 든다. 지운 행의 칸은 없다.
#[test]
fn saved_edits_cover_twin_cells() {
    let (_, columns, _) = result(3);
    let mut buffer = EditBuffer::default();
    buffer.set((0, 1), Value::Int(5), &Value::Int(10), &columns);
    buffer.set((2, 1), Value::Int(6), &Value::Int(30), &columns);
    buffer.mark_deleted([2, 1]);

    assert_eq!(
        buffer.saved(&columns),
        SavedEdits {
            cells: vec![(0, 1, Value::Int(5)), (0, 2, Value::Int(5))],
            removed: vec![1, 2],
        }
    );
}

/// 건수는 [`SAVE_LIMIT`]까지다. 이미 변경이 있는 행은 다시 세지 않는다.
#[test]
fn fits_counts_only_new_rows() {
    let (_, columns, _) = result(2);
    let mut buffer = EditBuffer::default();
    buffer.mark_deleted(0..SAVE_LIMIT - 1);
    buffer.set((SAVE_LIMIT, 1), Value::Int(5), &Value::Int(10), &columns);
    assert_eq!(buffer.count(), SAVE_LIMIT);

    assert!(buffer.fits([0, 1, SAVE_LIMIT]));
    assert!(!buffer.fits([SAVE_LIMIT + 1]));
    buffer.unmark_deleted([0]);
    assert!(buffer.fits([SAVE_LIMIT + 1, SAVE_LIMIT + 1]));
    assert!(!buffer.fits([SAVE_LIMIT + 1, SAVE_LIMIT + 2]));
}

/// 키를 바꾼 행의 새 키가 함께 저장할 다른 행의 원래 키와 같으면 찾는다(#71 최종 검토). 그 행이 그사이 지워졌으면 그
/// 행의 문장이 키를 바꾼 행을 가리킨다.
#[test]
fn key_moved_onto_other_touched_row_is_found() {
    let (target, columns, rows) = result(4);
    let clash = |buffer: &EditBuffer| buffer.moves_key_onto_touched_row(&target, &columns, &rows);

    let mut buffer = EditBuffer::default();
    buffer.set((1, 1), Value::Int(5), &Value::Int(20), &columns);
    assert!(!clash(&buffer), "키를 바꾸지 않았다");
    // 함께 저장하지 않는 행(키 3)의 키로 바꾸면 서버의 고유 검사에 맡긴다.
    buffer.set((0, 0), Value::Int(3), &Value::Int(1), &columns);
    assert!(!clash(&buffer));
    // 함께 저장할 행(키 2)의 키로 바꾼다.
    buffer.set((0, 0), Value::Int(2), &Value::Int(1), &columns);
    assert!(clash(&buffer));

    // 지울 행의 키도 같다.
    let mut buffer = EditBuffer::default();
    buffer.set((0, 0), Value::Int(4), &Value::Int(1), &columns);
    assert!(!clash(&buffer));
    buffer.mark_deleted([3]);
    assert!(clash(&buffer));
    // 키를 바꾼 행 자신을 지우면 `DELETE`만 나가 키를 바꾸지 않는다.
    buffer.unmark_deleted([3]);
    buffer.mark_deleted([0]);
    assert!(!clash(&buffer));
}

/// 새 행(#104) 하나가 변경 한 건이고, 건수 한도에 든다.
#[test]
fn new_rows_count_and_fit() {
    let (_, columns, _) = result(2);
    let mut buffer = EditBuffer::default();
    assert_eq!(buffer.add_row(), Some(0));
    assert_eq!(buffer.add_row(), Some(1));
    assert!(!buffer.is_empty());
    assert_eq!((buffer.count(), buffer.new_rows()), (2, 2));
    // 새 행 칸에 값을 줘도 건수는 그대로다.
    assert!(buffer.set_new((0, 1), Value::Int(5), &columns));
    buffer.set((0, 1), Value::Int(9), &Value::Int(10), &columns);
    assert_eq!(buffer.count(), 3);
    // 3건 + 997행 = 1,000건까지 된다.
    assert!(buffer.fits(2..SAVE_LIMIT - 1));
    assert!(!buffer.fits(2..SAVE_LIMIT));

    let mut full = EditBuffer::default();
    for _ in 0..SAVE_LIMIT {
        assert!(full.add_row().is_some());
    }
    assert_eq!(full.add_row(), None);
    assert!(!full.fits([0]));
}

/// 주지 않은 칸은 기본값이고 NULL과 다르다. 되돌리면 다시 기본값이다. 같은 테이블 열의 칸은 한 값을 나눠 본다.
#[test]
fn new_row_values_and_default() {
    let (_, columns, _) = result(0);
    let mut buffer = EditBuffer::default();
    let ix = buffer.add_row().unwrap();
    assert_eq!(buffer.new_cell(ix, 1, &columns), Some(NewCell::Default));

    let revision = buffer.revision();
    assert!(buffer.set_new((ix, 2), Value::Null, &columns));
    assert!(buffer.revision() > revision);
    assert_eq!(
        buffer.new_cell(ix, 1, &columns),
        Some(NewCell::Given(&Value::Null))
    );
    assert_eq!(
        buffer.new_cell(ix, 2, &columns),
        Some(NewCell::Given(&Value::Null))
    );
    assert!(buffer.set_new((ix, 0), Value::Int(3), &columns));
    assert_eq!(
        buffer.new_cell(ix, 0, &columns),
        Some(NewCell::Given(&Value::Int(3)))
    );

    buffer.revert_new(ix, 1, &columns);
    assert_eq!(buffer.new_cell(ix, 2, &columns), Some(NewCell::Default));
    assert_eq!(
        buffer.new_cell(ix, 0, &columns),
        Some(NewCell::Given(&Value::Int(3)))
    );

    // 식 열과 없는 새 행.
    assert_eq!(buffer.new_cell(ix, 3, &columns), None);
    assert!(!buffer.set_new((ix, 3), Value::Int(1), &columns));
    assert_eq!(buffer.new_cell(ix + 1, 0, &columns), None);
    assert!(!buffer.set_new((ix + 1, 0), Value::Int(1), &columns));
}

/// 새 행을 빼면 뒤 새 행이 당겨진다. 비우기는 새 행도 비운다.
#[test]
fn remove_and_clear_new_rows() {
    let (_, columns, _) = result(0);
    let mut buffer = EditBuffer::default();
    for id in 0..4 {
        let ix = buffer.add_row().unwrap();
        buffer.set_new((ix, 0), Value::Int(id), &columns);
    }
    buffer.remove_new([1, 3, 9]);
    assert_eq!(buffer.new_rows(), 2);
    assert_eq!(
        buffer.new_cell(0, 0, &columns),
        Some(NewCell::Given(&Value::Int(0)))
    );
    assert_eq!(
        buffer.new_cell(1, 0, &columns),
        Some(NewCell::Given(&Value::Int(2)))
    );

    buffer.clear();
    assert!(buffer.is_empty());
    assert_eq!(buffer.new_rows(), 0);
}
