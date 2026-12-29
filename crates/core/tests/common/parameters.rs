//! 매개변수(#165)에 넣은 값이 서버에서 그대로 읽히는지 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use dadb_core::{
    Connection, FixedOffset, ParameterKind, ParameterValue, SqlDialect, Value, find_parameters,
    split_statements,
};

use super::make_sql::read::read;

/// 따옴표를 벗어나거나 SQL로 읽힐 수 있는 글자들.
const TEXTS: [&str; 9] = [
    "O'Brien",
    "''; DROP TABLE t; --",
    r"C:\temp\new",
    r"끝이 역슬래시\",
    "첫 줄\n둘째 줄\r\n\t셋째",
    "한글 😀 é",
    ":text ? $1 @a /* */",
    "100%_\"`[]$$",
    " 앞뒤 공백 ",
];

/// 방식마다 넣은 값을 서버가 그 값으로 읽는지 본다. 테이블을 쓰지 않는다.
pub async fn bound_values_come_back(conn: &mut dyn Connection, dialect: SqlDialect) {
    let sql = "SELECT :text AS t, 5-:number AS n, \
               CASE WHEN 3 IN (:list) THEN 'in' ELSE 'out' END AS l, :none AS e";
    for text in TEXTS {
        let bound = bind(
            sql,
            &[
                (ParameterKind::Auto, text),
                (ParameterKind::Auto, "-5"),
                (ParameterKind::Sql, "1, 2, 3"),
                (ParameterKind::Null, "쓰지 않는다"),
            ],
            dialect,
        );
        let rows = read(conn, &bound).await;
        let row = rows.row(0).expect("한 행이다");
        assert!(
            matches!(&row[0], Value::Text(read) if &**read == text),
            "{text:?} → {:?}\n{bound}",
            row[0]
        );
        assert_eq!((plain(&row[1]), plain(&row[2])), ("10".into(), "in".into()));
        assert!(matches!(row[3], Value::Null), "{bound}");
    }

    // 수로 쓴 글을 글자로.
    let bound = bind("SELECT :a AS a", &[(ParameterKind::Text, "007")], dialect);
    let rows = read(conn, &bound).await;
    let value = &rows.row(0).expect("한 행이다")[0];
    assert!(matches!(value, Value::Text(text) if &**text == "007"));

    // 두 DB의 `?`는 연산자다.
    if !matches!(dialect, SqlDialect::Postgres | SqlDialect::ClickHouse) {
        let values = [(ParameterKind::Auto, "7"), (ParameterKind::Auto, "it's")];
        let bound = bind("SELECT ? AS a, ? AS b", &values, dialect);
        let rows = read(conn, &bound).await;
        let row = rows.row(0).expect("한 행이다");
        assert_eq!([plain(&row[0]), plain(&row[1])], ["7", "it's"]);
    }
}

fn bind(sql: &str, values: &[(ParameterKind, &str)], dialect: SqlDialect) -> String {
    let statements = split_statements(sql, dialect);
    let found = find_parameters(sql, &statements, dialect);
    assert_eq!(found.list().len(), values.len(), "{sql}");
    let values: Vec<String> = values
        .iter()
        .map(|&(kind, text)| {
            let value = ParameterValue {
                kind,
                text: text.to_owned(),
            };
            value.to_sql(dialect).expect("넣을 수 있는 값이다")
        })
        .collect();
    let bound = found.bind(sql, &statements, &values, dialect);
    bound.expect("자리만 바뀐다").text().to_owned()
}

fn plain(value: &Value) -> String {
    let mut out = String::new();
    value.write_plain(&mut out, &FixedOffset::UTC);
    out
}
