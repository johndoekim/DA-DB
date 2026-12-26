//! 서버에 건 필터(#159)가 앱 안의 필터와 같은 행을 고르는지 견준다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

mod read;

use dadb_core::{
    ColumnInfo, Connection, FilterOp, ResultRows, RowFilter, ServerMatching, ServerView,
    ServerViewGap, SortDirection, SqlDialect, UtcOffsetSource, Value, filter_order,
    server_count_sql, server_view_sql,
};

pub use read::read;

/// `col`번째 열의 값들.
pub fn column(rows: &ResultRows, col: usize) -> impl Iterator<Item = &Value> {
    (0..rows.row_count()).filter_map(move |row| rows.cell(row, col))
}

/// `base`를 `view`대로 감싸 실행한 행.
pub async fn on_server(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    base: &str,
    columns: &[ColumnInfo],
    view: &ServerView,
    zone: &dyn UtcOffsetSource,
) -> ResultRows {
    let server = server_view_sql(base, dialect, columns, view, zone)
        .unwrap_or_else(|gap| panic!("옮길 수 있어야 한다: {gap:?}\n{base}"));
    read(conn, &server.sql).await
}

/// 첫 열이 행 번호(1부터 차례로)인 `base`의 열마다, 받은 값의 보이는 글자로 모든 종류의 조건을 만들어 서버와 앱 안의
/// 필터가 고른 행을 견준다. 다른 것은 `열 조건 값: 서버 …, 앱 …`으로, 옮길 수 없다고 한 열은 이름만 돌려준다.
pub async fn differences(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    base: &str,
    zone: &dyn UtcOffsetSource,
) -> (Vec<String>, Vec<String>) {
    let rows = read(conn, base).await;
    let columns = rows.columns();
    // 전체 행 수를 세는 글(#160)도 여기서 함께 본다. 첫 열이 2 이상이면 한 행이 준다.
    let from_second = RowFilter::new(0, FilterOp::GreaterOrEqual, "2", columns[0].kind)
        .expect("첫 열은 행 번호다");
    for (filters, expected) in [
        (vec![], rows.row_count()),
        (vec![from_second], rows.row_count() - 1),
    ] {
        let sql = server_count_sql(base, dialect, columns, &filters, zone)
            .unwrap_or_else(|gap| panic!("셀 수 있어야 한다: {gap:?}\n{base}"));
        let count = read(conn, &sql).await;
        let expected = Value::Int(i64::try_from(expected).expect("행 수가 i64에 들어간다"));
        assert_eq!(
            (count.row_count(), count.cell(0, 0)),
            (1, Some(&expected)),
            "{sql}"
        );
    }
    let (mut differing, mut refused) = (Vec::new(), Vec::<String>::new());
    for (col, info) in columns.iter().enumerate() {
        let mut operands: Vec<String> = column(&rows, col)
            .filter(|value| !matches!(value, Value::Null))
            .map(|value| {
                let mut text = String::new();
                value.write_plain(&mut text, zone);
                text
            })
            .collect();
        operands.dedup();
        for operand in &operands {
            for op in FilterOp::ALL {
                // 앱이 받지 않는 조건(수 열을 `1e+20`과 크기로 견주기)은 건너뛴다.
                let Ok(filter) = RowFilter::new(col, op, operand, info.kind) else {
                    continue;
                };
                let app: Vec<Value> =
                    filter_order(&rows, std::slice::from_ref(&filter), None, zone)
                        .into_iter()
                        .map(|row| Value::Int(i64::from(row) + 1))
                        .collect();
                let view = ServerView {
                    filters: vec![filter],
                    sort: Some((0, SortDirection::Ascending)),
                };
                let sent = match server_view_sql(base, dialect, columns, &view, zone) {
                    Ok(sent) => sent,
                    Err(ServerViewGap::ZonedText { column }) => {
                        if refused.last().map(String::as_str) != Some(&*column) {
                            refused.push(column.into());
                        }
                        continue;
                    }
                    Err(gap) => panic!("{} {op:?} {operand}: {gap:?}", info.name),
                };
                let server = read(conn, &sent.sql).await;
                let server: Vec<Value> = column(&server, 0).cloned().collect();
                if server != app {
                    assert_eq!(
                        sent.matching,
                        ServerMatching::DatabaseRules,
                        "같게 걸린다고 한 조건이 다르게 걸렸다: {} {op:?} {operand}: 서버 {server:?}, 앱 {app:?}",
                        info.name
                    );
                    differing.push(format!(
                        "{} {op:?} {operand}: 서버 {server:?}, 앱 {app:?}",
                        info.name
                    ));
                }
            }
        }
    }
    (differing, refused)
}

/// [`differences`]가 돌려준 글에서 조건(`열 조건 값`)만.
pub fn conditions(differing: &[String]) -> Vec<&str> {
    differing
        .iter()
        .filter_map(|text| Some(text.split_once(": ")?.0))
        .collect()
}
