use std::sync::Arc;

use dadb_core::{
    ColumnInfo, ColumnKind, ColumnOrigin, EditTarget, FixedOffset, OriginName, ResultChunk,
    ResultRows, SqlDialect, Value, edit_relation, edit_target,
};

use super::{EditBuffer, EditColumns, SAVE_LIMIT, SavedEdits};

const ZONE: FixedOffset = FixedOffset::UTC;
const PG: SqlDialect = SqlDialect::Postgres;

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
        buffer.statements(&target, &rows, PG, &ZONE).unwrap(),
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
        buffer.statements(&target, &rows, PG, &ZONE).unwrap(),
        [
            "UPDATE public.t SET v = 'a''b' WHERE id = 1",
            "UPDATE public.t SET id = 9, v = 7 WHERE id = 2",
            "DELETE FROM public.t WHERE id = 3",
        ]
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
