//! 행 넣기: 내보낸 `INSERT`(#83)와 CSV 가져오기(#169).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "트랜잭션과 자동 번호가 없는 DB다")]
#[path = "../../../core/tests/common/import.rs"]
mod import;

use common::{CHUNK, LATEST, PREVIOUS, all_rows, command, connect, start};
use dadb_core::{
    Connection, CsvSeparator, Execution, FixedOffset, ImportBatch, ImportWriter, RowProblem,
    SqlDialect, Value, csv_sample, insert_prefix, write_sql_literal,
};

const DIALECT: SqlDialect = SqlDialect::ClickHouse;
const DATABASE: &str = "default";

#[tokio::test(flavor = "multi_thread")]
async fn rows_go_in_latest() {
    checks(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_go_in_previous() {
    checks(PREVIOUS).await;
}

async fn checks(tag: &str) {
    let server = start(tag).await;
    let mut conn = connect(&server.config().await).await;
    let conn = &mut *conn;
    insert_export_round_trips(conn).await;
    file_is_brought_in(conn).await;
    values_that_change_silently_are_stopped(conn).await;
}

/// `select`의 결과를 SQL INSERT 내보내기(#83)와 같은 글로 바꾼다.
async fn insert_statements(conn: &mut dyn Connection, select: &str, table: &str) -> Vec<String> {
    let Execution::Rows(mut stream) = conn.execute(select).await.expect("실행되어야 한다")
    else {
        panic!("열이 있는 결과여야 한다: {select}");
    };
    let names = stream.columns().iter().map(|column| &*column.name);
    let prefix = insert_prefix(table, names, DIALECT);
    let zone = FixedOffset::from_seconds(9 * 3600);
    let mut statements = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await.expect("받아야 한다") {
        for row in (0..chunk.row_count()).filter_map(|row| chunk.row(row)) {
            let mut sql = prefix.clone();
            for (index, value) in row.iter().enumerate() {
                if index > 0 {
                    sql.push_str(", ");
                }
                write_sql_literal(&mut sql, value, DIALECT, &zone);
            }
            sql.push(')');
            statements.push(sql);
        }
    }
    statements
}

/// SQL INSERT로 내보낸 글을 다시 실행하면 같은 값이 들어간다.
async fn insert_export_round_trips(conn: &mut dyn Connection) {
    let table = "(id UInt8, t Nullable(String), b String, f Nullable(Float64), fl Float32, \
        n Nullable(Decimal(30, 10)), huge UInt256, flag Bool, d Date, d3 Date32, at DateTime, \
        at6 DateTime64(6, 'Asia/Seoul'), at9 Nullable(DateTime64(9)), e Enum8('it''s' = 1, 'b' = 2), \
        u UUID, ip4 IPv4, ip6 IPv6, tags Array(Nullable(String)), nested Array(Array(UInt8)), \
        m Map(String, Array(Float64)), pair Tuple(a UInt8, b String), low LowCardinality(String), \
        `select` FixedString(3), big UInt64) ENGINE = MergeTree ORDER BY id";
    for name in ["export_src", "export_dst"] {
        command(conn, &format!("CREATE TABLE {name} {table}")).await;
    }
    command(
        conn,
        r"INSERT INTO export_src VALUES
          (1, 'it''s \\ back\nslash 한글 \0 nul', unhex('00FF27'), 1.5, 0.1,
           12345678901234567890.0123456789,
           115792089237316195423570985008687907853269984665640564039457584007913129639935, true,
           '2026-12-03', '1900-01-01', '2026-12-03 10:20:30', '2026-12-03 10:20:30.123456',
           '2026-12-03 10:20:30.123456789', 'it''s', '61f0c404-5cb3-11e7-907b-a6006ad3dba0',
           '1.2.3.4', '2001:db8::1', ['a\'b', NULL, '\\'], [[1, 2], []], {'k\'': [1.5, nan]},
           (1, 'x''y'), 'low', 'abc', 18446744073709551615),
          (2, '', '', inf, -0.5, -0.5, 0, false, '1970-01-01', '2299-12-31', '1970-01-01 00:00:00',
           '1900-01-02 00:00:00', '2262-04-11 00:00:00.000000001', 'b',
           '00000000-0000-0000-0000-000000000000', '0.0.0.0', '::', [], [], {}, (0, ''), '', '',
           0),
          (3, NULL, 'x', NULL, 1, NULL, 1, true, '2149-06-06', '2026-01-01', '2106-02-07 06:28:15',
           '2299-12-31 23:59:59.999999', NULL, 'b', '00000000-0000-0000-0000-000000000001',
           '255.255.255.255', '::ffff:1.2.3.4', [''], [[]], {'': []}, (255, '\n'), 'ㄱ', '김', 1)",
    )
    .await;
    let statements = insert_statements(conn, "SELECT * FROM export_src", "export_dst").await;
    assert_eq!(statements.len(), 3);
    for sql in &statements {
        assert_eq!(command(conn, sql).await, Some(1), "{sql}");
    }
    let shown = async |conn: &mut dyn Connection, table: &str| {
        // `nan`은 자기와도 같지 않아 글로 견준다.
        let sql = format!("SELECT * FROM {table} ORDER BY id");
        import::shown(&import::read::read(conn, &sql).await)
    };
    assert_eq!(
        shown(conn, "export_dst").await,
        shown(conn, "export_src").await
    );
    command(conn, "DROP TABLE export_src").await;
    command(conn, "DROP TABLE export_dst").await;
}

/// CSV 가져오기(#169).
async fn file_is_brought_in(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE bring (id Int32, name Nullable(String), price Nullable(Decimal(10, 2)), \
         made Nullable(Date), at Nullable(DateTime64(6)), seen Nullable(String), \
         ok Nullable(Bool), bin Nullable(String), moment Nullable(DateTime)) \
         ENGINE = MergeTree ORDER BY id",
    )
    .await;
    let (_, rows) = import::values_go_in(conn, DIALECT, DATABASE).await;
    // 시각은 모두 시점이라, 시간대가 없는 글은 화면의 시간대로 읽는다.
    assert_eq!(
        rows,
        [
            "1|가나 🙂|1.5|2026-01-05|2026-01-05 09:30:00+09|9:30|true|0x00ff|2026-01-05 09:30:00+09",
            "2|it's \\ \"q\"\n2|-3|2026-02-03|2026-02-03 23:59:59.123456+09|23:59:59.5|false|\\xAB|2026-01-05 09:30:00+09",
            "3|-|-|-|-|-|-|-|-",
            "4||0.1|2026-04-01|2026-04-01 00:00:00+09|00:00:00|true|-|2026-04-01 00:00:00+09",
        ]
    );

    // 가장 큰 묶음.
    let file: String = std::iter::once("id\n".to_owned())
        .chain((1..=10_001).map(|id| format!("{id}\n")))
        .collect();
    let plan = import::plan(conn, DIALECT, (DATABASE, "bring"), &file).await;
    let batches = import::batches(&plan, &file);
    let counts: Vec<_> = batches.iter().map(ImportBatch::row_count).collect();
    assert_eq!(counts, [10_000, 1]);
    for batch in &batches {
        let rows = batch.row_count() as u64;
        assert_eq!(import::insert(conn, batch.sql()).await, Ok(Some(rows)));
    }
    command(conn, "DROP TABLE bring").await;
    a_refused_batch_leaves_nothing(conn).await;
}

/// 묶음 하나는 모두 들어가거나 하나도 들어가지 않는다. 트랜잭션이 없으므로 앱은 묶음을 나누지 않고 멈춘다.
async fn a_refused_batch_leaves_nothing(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE codes (id UInt8, code FixedString(3)) ENGINE = MergeTree ORDER BY id",
    )
    .await;
    let file = "id,code\n1,abc\n2,abcdef\n3,abc\n";
    let plan = import::plan(conn, DIALECT, (DATABASE, "codes"), file).await;
    let [batch] = &import::batches(&plan, file)[..] else {
        panic!("묶음은 하나다");
    };
    let refused = import::insert(conn, batch.sql()).await;
    assert!(refused.is_err(), "{refused:?}");
    let count = all_rows(conn, "SELECT count() FROM codes").await;
    assert_eq!(count, [[Value::Int(0)]]);
    command(conn, "DROP TABLE codes").await;
}

/// 서버는 범위를 넘는 수와 날짜를 거절하지 않고 바꿔 넣는다. 앱이 막는 범위의 끝은 서버가 그대로 담는다.
async fn values_that_change_silently_are_stopped(conn: &mut dyn Connection) {
    let edges = [
        ("UInt8", "255", "256"),
        ("Int16", "-32768", "-32769"),
        ("UInt64", "18446744073709551615", "-1"),
        ("Int256", INT256_MIN, INT256_BELOW),
        ("Date", "2149-06-06", "2149-06-07"),
        ("Date32", "2299-12-31", "2300-01-01"),
        ("DateTime", "2106-02-07 06:28:15Z", "2106-02-07 06:28:16Z"),
        (
            "DateTime64(3)",
            "1900-01-01 00:00:00Z",
            "1899-12-31 23:59:59Z",
        ),
        (
            "DateTime64(9)",
            "2262-04-11 23:47:15Z",
            "2262-04-12 00:00:00Z",
        ),
    ];
    for (kind, held, beyond) in edges {
        command(
            conn,
            &format!("CREATE TABLE edge (v {kind}) ENGINE = Memory"),
        )
        .await;
        let file = |value: &str| format!("v\n{value}\n");
        let plan = import::plan(conn, DIALECT, (DATABASE, "edge"), "v\n").await;
        let batches = import::batches(&plan, &file(held));
        assert_eq!(import::insert(conn, batches[0].sql()).await, Ok(Some(1)));
        let rows = import::read::read(conn, "SELECT * FROM edge").await;
        let mut stored = String::new();
        rows.cell(0, 0)
            .expect("한 행이다")
            .write_plain(&mut stored, &FixedOffset::UTC);
        assert_eq!(stored.replace("+00", "Z"), held, "{kind}");

        let mut writer = ImportWriter::new(plan);
        let record = &csv_sample(&file(beyond), CsvSeparator::Comma, 2, true)[1];
        let refused = writer.push(record, &FixedOffset::UTC);
        assert!(
            matches!(&refused, Err(error) if matches!(error.problem, RowProblem::Range { .. })),
            "{kind}: {refused:?}"
        );
        command(conn, "DROP TABLE edge").await;
    }
}

const INT256_MIN: &str =
    "-57896044618658097711785492504343953926634992332820282019728792003956564819968";
const INT256_BELOW: &str =
    "-57896044618658097711785492504343953926634992332820282019728792003956564819969";
