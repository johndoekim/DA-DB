//! 앱이 만든 조회를 두 판의 서버에서 실행해 본다: 서버 정렬과 필터, 값 찾기, 정리한 SQL.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[allow(dead_code, reason = "이름 찾기와 시간 재기는 쓰지 않는다")]
#[path = "../../../core/tests/common/find.rs"]
mod find;
#[path = "../../../core/tests/common/format_samples.rs"]
mod format_samples;
#[path = "../../../core/tests/common/server_filter.rs"]
mod server_filter;

use common::{LATEST, PREVIOUS, all_rows, command, connect, start};
use dadb_core::{Connection, FixedOffset, ServerView, SortDirection, SqlDialect, Value};

const DIALECT: SqlDialect = SqlDialect::ClickHouse;
const DATABASE: &str = "default";

#[tokio::test(flavor = "multi_thread")]
async fn generated_queries_run_latest() {
    checks(LATEST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn generated_queries_run_previous() {
    checks(PREVIOUS).await;
}

async fn checks(tag: &str) {
    let server = start(tag).await;
    let mut conn = connect(&server.config().await).await;
    let conn = &mut *conn;
    server_sort_sql_runs(conn).await;
    server_filter_matches_app_filter(conn).await;
    formatted_sql_gives_the_same_rows(conn).await;
}

/// `base`를 앱이 보내는 글로 감싸 `col`번째 열로 정렬한 행.
async fn server_sorted(
    conn: &mut dyn Connection,
    base: &str,
    col: usize,
    direction: SortDirection,
) -> Vec<Vec<Value>> {
    let columns = server_filter::read(conn, base).await.columns().to_vec();
    let view = ServerView {
        sort: Some((col, direction)),
        ..ServerView::default()
    };
    let zone = &FixedOffset::UTC;
    let rows = server_filter::on_server(conn, DIALECT, base, &columns, &view, zone).await;
    (0..)
        .map_while(|row| rows.row(row).map(<[Value]>::to_vec))
        .collect()
}

async fn server_sort_sql_runs(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE sort_t (id Int32, name Nullable(String)) ENGINE = Memory",
    )
    .await;
    command(
        conn,
        "INSERT INTO sort_t VALUES (1, 'b'), (3, 'a'), (2, NULL)",
    )
    .await;
    let text = |value: &str| Value::Text(value.into());
    // 가운데 줄 주석이 감싼 `)`를 삼키지 않는다.
    let base = "SELECT id, name -- 가운데 주석\nFROM sort_t";
    let rows = server_sorted(conn, base, 0, SortDirection::Descending).await;
    assert_eq!(rows[0], [Value::Int(3), text("a")]);
    // NULL은 어느 쪽으로 정렬해도 끝이다.
    for direction in [SortDirection::Ascending, SortDirection::Descending] {
        let rows = server_sorted(conn, "SELECT * FROM sort_t", 1, direction).await;
        assert_eq!(rows[2], [Value::Int(2), Value::Null]);
    }
    for base in [
        "WITH x AS (SELECT id FROM sort_t) SELECT id FROM x",
        "SELECT id FROM sort_t SETTINGS max_threads = 1",
        "SELECT id FROM sort_t # 끝 주석",
        "FROM sort_t SELECT id",
        "SELECT id, count() FROM sort_t GROUP BY id WITH TOTALS",
    ] {
        let rows = server_sorted(conn, base, 0, SortDirection::Ascending).await;
        assert_eq!(rows[0][0], Value::Int(1), "{base}");
    }
    command(conn, "DROP TABLE sort_t").await;
}

/// 서버에 건 필터(#159)가 앱 안의 필터와 같은 행을 고른다. 값 찾기(#168)도 같은 조건을 쓴다.
async fn server_filter_matches_app_filter(conn: &mut dyn Connection) {
    command(
        conn,
        "CREATE TABLE f (id UInt8, `이름` Nullable(String), `order` LowCardinality(String), \
         r Float32, d Nullable(Float64), n Nullable(Decimal(10, 2)), big UInt64, \
         huge Int256, flag Nullable(Bool), day Date32, at Nullable(DateTime64(6, 'Asia/Seoul')), \
         ts DateTime, u UUID, ip IPv4, ip6 IPv6, kind Enum8('a' = 1, 'b' = 2), \
         tags Array(String), pair Tuple(UInt8, String), raw FixedString(2)) \
         ENGINE = MergeTree ORDER BY id",
    )
    .await;
    command(
        conn,
        r#"INSERT INTO f VALUES
          (1, 'apple', 'ab', 0.1, 0.1, 1.50, 18446744073709551615, -5, true, '2026-12-25',
           '2026-12-25 23:59:59', '2026-12-25 23:59:59', '61f0c404-5cb3-11e7-907b-a6006ad3dba0',
           '1.2.3.4', '2001:db8::1', 'a', ['x', 'it\'s'], (1, 'a'), 'ab'),
          (2, 'it''s 50%_ \\ "x"', 'b', 2.5, 1e20, 2, 5, 170141183460469231731687303715884105728,
           false, '2026-12-26', '2026-12-26 00:00:00', '2026-12-26 00:00:00',
           '00000000-0000-0000-0000-000000000001', '10.0.0.1', '::ffff:1.2.3.4', 'b', [],
           (2, 'b'), 'z'),
          (3, '김철수', '', 16777216, -2.5, -3.25, 0, 0, NULL, '1900-01-01',
           '2027-01-01 12:34:56.789', '1970-01-01 00:00:00',
           'ffffffff-ffff-ffff-ffff-ffffffffffff', '0.0.0.0', '::', 'a', [''], (0, ''), ''),
          (4, NULL, 'Ab', 0, NULL, NULL, 1, 1, NULL, '2299-12-31', NULL, '2106-02-07 06:28:15',
           '00000000-0000-0000-0000-000000000000', '255.255.255.255', 'fe80::1', 'b', ['a','b'],
           (255, '김'), 'é')"#,
    )
    .await;
    let (differing, refused) =
        server_filter::differences(conn, DIALECT, "SELECT * FROM f", &FixedOffset::UTC).await;
    // 서버는 실수를 `1e20`으로 써서 화면의 글자(`1e+20`)로는 찾지 못한다. 결과 안내가 DB 규칙이라고 알린다.
    assert_eq!(
        server_filter::conditions(&differing),
        ["d Contains 1e+20", "d NotContains 1e+20"],
        "{differing:#?}"
    );
    assert_eq!(
        refused,
        ["at", "ts"],
        "화면의 시간대로 쓴 글자는 옮기지 않는다"
    );

    let table = (DATABASE, "f");
    assert_eq!(find::values(conn, table, "APPLE", DIALECT).await, "1: 이름");
    assert_eq!(find::values(conn, table, "2.5", DIALECT).await, "1: r");
    find::odd_texts_are_accepted(conn, table, DIALECT).await;
    command(conn, "DROP TABLE f").await;
}

/// 정리한 SQL(#162)은 처음 글과 같은 결과를 낸다.
async fn formatted_sql_gives_the_same_rows(conn: &mut dyn Connection) {
    command(conn, "SET data_type_default_nullable = 1").await;
    for sql in format_samples::SETUP {
        let engine = if sql.starts_with("CREATE") {
            " ENGINE = MergeTree ORDER BY tuple()"
        } else {
            ""
        };
        command(conn, &format!("{sql}{engine}")).await;
    }
    command(conn, "SET data_type_default_nullable = 0").await;
    let extra = [
        "select name,count()as n,`amount`,id>1?'big':'small' as size from fmt_t prewhere id>-10 \
         where 1 group by name,amount,id with totals order by name,id limit 1 by name limit 10",
        "with 2 as two select id*two,[1,2,3][2],arrayMap(x->x+1,[1,2]),map('a',1)['a'],(1,'b').2,\
         id::String,-id from fmt_t order by id settings max_threads=1,max_block_size=100",
        "select t.id,u.kind from fmt_t t any left join fmt_u u on u.t_id=t.id order by t.id # end",
        "select id,arr from(select id,[id,id+1]as arr from fmt_t)array join arr order by id,arr",
        "from fmt_t select id,quantile(0.5)(amount)over(order by id)order by id",
    ];
    for (before, after) in format_samples::pairs(DIALECT, &extra) {
        let [mut formatted, mut original] =
            [all_rows(conn, &after).await, all_rows(conn, &before).await];
        // 이 서버의 `ORDER BY`는 `UNION ALL`의 마지막 `SELECT`에만 걸린다. 조각 사이의 순서는 돌릴 때마다 다를 수 있다.
        if after.contains("UNION ALL") {
            for rows in [&mut formatted, &mut original] {
                rows.sort_by_key(|row| format!("{row:?}"));
            }
        }
        assert_eq!(formatted, original, "{after}");
    }
    command(conn, "DROP TABLE fmt_t").await;
    command(conn, "DROP TABLE fmt_u").await;
}
