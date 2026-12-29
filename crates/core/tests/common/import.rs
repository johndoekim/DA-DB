//! CSV 가져오기(#169)의 문장을 실제 DB에서 실행해 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

pub mod read;

use std::time::Instant;

use dadb_core::{
    CommitMode, Connection, CsvSeparator, EditTransaction, EmptyFields, Execution, FixedOffset,
    IdentityValues, ImportBatch, ImportColumn, ImportPlan, ImportWriter, QueryError, ResultRows,
    SqlDialect, StatementGuard, TextInBinary, TextTable, TransactionStatus, Value, ValueLimit,
    csv_sample, match_fields, write_field, write_name,
};
use read::read;

/// 시간대가 없는 글을 읽을 시간대. 서버의 시간대(UTC)와 달라야 어긋난 것이 드러난다.
pub const ZONE: FixedOffset = FixedOffset::from_seconds(9 * 3600);

/// 여러 꼴로 쓴 값. 칸의 순서는 테이블과 다르다.
const FILE: &str = "\
name,id,price,made,at,seen,ok,bin,moment
가나 🙂,1,1.50,2026/1/5,2026-01-05T09:30:00,9:30,1,0x00ff,2026-01-05 09:30
\"it's \\ \"\"q\"\"\n2\",2,-3,2026. 2. 3.,2026-02-03 23:59:59.123456,23:59:59.5,0,\\xAB,2026-01-05T00:30:00Z
,3,,,,,,,
\"\",4,0.10,20260401,2026-04-01,00:00:00,TRUE,,2026-04-01T00:00:00+09:00
";

/// 파일을 넣고 다시 읽은 행. 열마다 `|`로 잇는다. `schema`에 테이블 둘이 비어 있어야 한다.
///
/// - `bring`: `id`(기본 키)와 파일의 머리글에 있는 열
/// - `bring_auto`: 서버가 매기는 `id`와 글자 열 `name`
pub async fn file_is_brought_in(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    schema: &str,
) -> Vec<String> {
    let (plan, shown) = values_go_in(conn, dialect, schema).await;
    wrong_row_is_found(conn, &plan).await;
    full_batch_goes_in(conn, &plan).await;
    own_numbers_go_in(conn, dialect, schema).await;
    shown
}

/// 파일을 넣어 읽고, 읽은 것을 내보낸 파일을 다시 넣는다. 넣은 계획과 읽은 행을 돌려준다. 트랜잭션이 없는 DB도 쓴다.
pub async fn values_go_in(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    schema: &str,
) -> (ImportPlan, Vec<String>) {
    let plan = plan(conn, dialect, (schema, "bring"), FILE).await;
    let batches = batches(&plan, FILE);
    assert_eq!(batches.len(), 1);
    assert_eq!(insert(conn, batches[0].sql()).await, Ok(Some(4)));
    let rows = read(conn, &format!("SELECT * FROM {schema}.bring ORDER BY id")).await;
    let shown = shown(&rows);
    command(conn, &format!("DELETE FROM {schema}.bring WHERE 1 = 1")).await;

    exported_file_goes_back(conn, dialect, schema, &rows).await;
    (plan, shown)
}

/// 앱이 내보낸 CSV를 다시 넣으면 값이 같다. 내보낼 때 NULL과 빈 문자열이 같은 빈 칸이 되므로 빈 문자열은 NULL로 돌아온다.
async fn exported_file_goes_back(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    schema: &str,
    rows: &ResultRows,
) {
    let table = TextTable::CSV;
    let mut file = String::new();
    for (ix, column) in rows.columns().iter().enumerate() {
        if ix > 0 {
            file.push(table.separator());
        }
        write_name(&mut file, &column.name, table);
    }
    file.push_str(table.line_end());
    for row in (0..rows.row_count()).filter_map(|row| rows.row(row)) {
        for (ix, value) in row.iter().enumerate() {
            if ix > 0 {
                file.push(table.separator());
            }
            write_field(&mut file, value, table, &ZONE);
        }
        file.push_str(table.line_end());
    }
    let plan = plan(conn, dialect, (schema, "bring"), &file).await;
    for batch in batches(&plan, &file) {
        assert_eq!(insert(conn, batch.sql()).await, Ok(Some(4)), "{file}");
    }
    let again = read(conn, &format!("SELECT * FROM {schema}.bring ORDER BY id")).await;
    let expected: Vec<String> = shown(rows)
        .into_iter()
        .map(|row| row.replace("||", "|-|"))
        .collect();
    assert_eq!(shown(&again), expected, "{file}");
    command(conn, &format!("DELETE FROM {schema}.bring WHERE 1 = 1")).await;
}

/// 묶음이 실패해도 트랜잭션을 이어 갈 수 있고, 실패한 문장은 아무 행도 남기지 않는다. 틀린 행만 다시 실패한다.
async fn wrong_row_is_found(conn: &mut dyn Connection, plan: &ImportPlan) {
    let file = "id,name\n1,a\n2,b\n1,c\n4,d\n";
    let plan = self::plan(conn, plan.dialect, (&plan.schema, &plan.relation), file).await;
    let [batch] = &batches(&plan, file)[..] else {
        panic!("묶음은 하나다");
    };
    let guard = StatementGuard::new(plan.dialect);
    let watch = conn.transaction_watch();
    let wrap = EditTransaction::new(plan.dialect, CommitMode::Auto).expect("트랜잭션이 있는 DB다");
    let count = format!("SELECT count(*) FROM {}.{}", plan.schema, plan.relation);

    command(conn, wrap.begin).await;
    for (sql, goes_in, left) in [
        (batch.sql().to_owned(), false, "0"),
        (batch.part(0..2), true, "2"),
        (batch.part(2..4), false, "2"),
        (batch.part(2..3), false, "2"),
        (batch.part(3..4), true, "3"),
    ] {
        if let Some(guard) = guard {
            command(conn, guard.open).await;
        }
        let done = insert(conn, &sql).await;
        assert_eq!(done.is_ok(), goes_in, "{done:?}: {sql}");
        if let Some(guard) = guard {
            if !goes_in {
                command(conn, guard.rollback).await;
            }
            command(conn, guard.release).await;
        }
        assert_eq!(watch.get(), TransactionStatus::InTransaction, "{sql}");
        assert_eq!(shown(&read(conn, &count).await), [left], "{sql}");
    }
    command(conn, "ROLLBACK").await;
    assert_eq!(shown(&read(conn, &count).await), ["0"]);
}

/// 가장 큰 묶음도 서버가 받는다. SQL Server는 열이 많으면 행을 덜 담으므로 열 하나로 본다.
async fn full_batch_goes_in(conn: &mut dyn Connection, plan: &ImportPlan) {
    let file: String = std::iter::once("id\n".to_owned())
        .chain((1..=1_001).map(|id| format!("{id}\n")))
        .collect();
    let plan = self::plan(conn, plan.dialect, (&plan.schema, &plan.relation), &file).await;
    let batches = batches(&plan, &file);
    let counts: Vec<_> = batches.iter().map(ImportBatch::row_count).collect();
    assert_eq!(counts, [1_000, 1]);
    for batch in &batches {
        let rows = batch.row_count() as u64;
        assert_eq!(insert(conn, batch.sql()).await, Ok(Some(rows)));
    }
}

/// 서버가 번호를 매기는 열에도 파일의 번호를 넣을 수 있다. 끝난 뒤에는 다시 서버가 매긴다.
async fn own_numbers_go_in(conn: &mut dyn Connection, dialect: SqlDialect, schema: &str) {
    let file = "id,name\n70,a\n80,b\n";
    let mut plan = plan(conn, dialect, (schema, "bring_auto"), file).await;
    plan.identity = IdentityValues::FromFile;
    if let Some(before) = plan.before() {
        command(conn, &before).await;
    }
    for batch in batches(&plan, file) {
        assert_eq!(insert(conn, batch.sql()).await, Ok(Some(2)));
    }
    if let Some(after) = plan.after() {
        command(conn, &after).await;
    }
    let table = format!("{schema}.bring_auto");
    command(conn, &format!("INSERT INTO {table} (name) VALUES ('c')")).await;
    let ids = shown(&read(conn, &format!("SELECT id, name FROM {table} ORDER BY id")).await);
    assert_eq!(ids.len(), 3, "{ids:?}");
    for row in ["70|a", "80|b"] {
        assert!(ids.contains(&row.to_owned()), "{ids:?}");
    }
}

/// `rows`행을 묶음으로 넣는 데 걸린 시간. 글로 돌려준다.
///
/// Linux에서 잰다. Windows의 Docker Desktop은 testcontainers가 연 포트를 `wslrelay.exe`로 중계하는데, 이것이 16 KB가 넘는 글을
/// 45 ms쯤 붙잡는다. 묶음마다 그만큼 더 걸려 서버와 앱의 시간을 볼 수 없다.
pub async fn import_time(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    schema: &str,
    rows: usize,
) -> String {
    let head = "id,name,price,made,at\n";
    let plan = plan(conn, dialect, (schema, "bring"), head).await;
    let begin = EditTransaction::new(dialect, CommitMode::Auto)
        .expect("트랜잭션이 있는 DB다")
        .begin;
    let guard = StatementGuard::new(dialect);
    let started = Instant::now();
    command(conn, begin).await;
    for first in (1..=rows).step_by(1_000) {
        let file: String = std::iter::once(head.to_owned())
            .chain((first..first + 1_000).map(|id| {
                format!(
                    "{id},name number {id},{}.{:02},2026-01-05,2026-01-05 09:30:00\n",
                    id % 1_000,
                    id % 100
                )
            }))
            .collect();
        for batch in batches(&plan, &file) {
            if let Some(guard) = guard {
                command(conn, guard.open).await;
            }
            insert(conn, batch.sql()).await.expect("넣어야 한다");
            if let Some(guard) = guard {
                command(conn, guard.release).await;
            }
        }
    }
    command(conn, "COMMIT").await;
    format!("{rows}행 넣기: {:?}", started.elapsed())
}

/// `file`의 머리글로 이은 계획. 빈 칸은 기본 규칙이다.
pub async fn plan(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    (schema, relation): (&str, &str),
    file: &str,
) -> ImportPlan {
    let empty = read(
        conn,
        &format!("SELECT * FROM {schema}.{relation} WHERE 1 = 0"),
    )
    .await;
    let columns = empty.columns();
    let header = csv_sample(file, CsvSeparator::Comma, 1, true).remove(0);
    let names: Vec<&str> = columns.iter().map(|column| &*column.name).collect();
    ImportPlan {
        schema: schema.into(),
        relation: relation.into(),
        columns: match_fields(Some(&header), header.width(), &names)
            .into_iter()
            .zip(columns.iter())
            .filter_map(|(field, column)| {
                Some(ImportColumn {
                    name: column.name.clone(),
                    kind: column.kind,
                    field: field?,
                    limit: ValueLimit::of(&column.db_type, dialect),
                    text: TextInBinary::default(),
                })
            })
            .collect(),
        width: header.width(),
        empty: EmptyFields::default(),
        null_text: None,
        identity: IdentityValues::default(),
        dialect,
    }
}

/// 머리글을 뺀 모든 줄의 묶음.
pub fn batches(plan: &ImportPlan, file: &str) -> Vec<ImportBatch> {
    let mut writer = ImportWriter::new(plan.clone());
    let mut batches: Vec<ImportBatch> = csv_sample(file, CsvSeparator::Comma, usize::MAX, true)
        .iter()
        .skip(1)
        .filter_map(|record| writer.push(record, &ZONE).expect("읽을 수 있는 값이다"))
        .collect();
    batches.extend(writer.finish());
    batches
}

/// 넣은 행 수. 서버가 거절하면 그 글.
pub async fn insert(conn: &mut dyn Connection, sql: &str) -> Result<Option<u64>, String> {
    match conn.execute(sql).await {
        Ok(Execution::Command { rows_affected, .. }) => Ok(rows_affected),
        Ok(Execution::Rows(_)) => panic!("열 없는 결과여야 한다: {sql}"),
        Err(QueryError::Server(error)) => Err(error.message.to_string()),
        Err(error) => panic!("서버의 답이어야 한다: {error:?}"),
    }
}

/// 결과를 내지 않는 문장을 실행한다.
async fn command(conn: &mut dyn Connection, sql: &str) {
    insert(conn, sql)
        .await
        .unwrap_or_else(|error| panic!("실행되어야 한다: {error}\n{sql}"));
}

/// 행마다 값을 `|`로 이은 글. 시각은 [`ZONE`]으로 쓴다.
pub fn shown(rows: &ResultRows) -> Vec<String> {
    (0..rows.row_count())
        .filter_map(|row| rows.row(row))
        .map(|row| {
            let mut out = String::new();
            for (ix, value) in row.iter().enumerate() {
                if ix > 0 {
                    out.push('|');
                }
                if matches!(value, Value::Null) {
                    out.push('-');
                } else {
                    value.write_plain(&mut out, &ZONE);
                }
            }
            out
        })
        .collect()
}
