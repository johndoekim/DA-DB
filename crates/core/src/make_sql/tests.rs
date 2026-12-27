use super::{StatementKind, in_list, statement_template};
use crate::catalog::{ColumnFill, ColumnKey, ColumnMeta, Nullability};
use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer, Sqlite};
use crate::value::{Date, FixedOffset, Value};

const DIALECTS: [SqlDialect; 4] = [Postgres, MySql, Sqlite, SqlServer];

fn column(name: &str, key: ColumnKey, fill: ColumnFill) -> ColumnMeta {
    ColumnMeta {
        name: name.into(),
        type_name: "text".into(),
        nullability: Nullability::Nullable,
        key,
        fill,
    }
}

fn plain(name: &str) -> ColumnMeta {
    column(name, ColumnKey::Plain, ColumnFill::Client)
}

fn key(name: &str) -> ColumnMeta {
    column(name, ColumnKey::Primary, ColumnFill::Client)
}

fn template(kind: StatementKind, columns: &[ColumnMeta]) -> String {
    statement_template(kind, ("app", "users"), columns, Postgres)
}

/// 서버가 번호를 매기는 `id`, 보통 열 둘, 계산하는 열.
fn users() -> [ColumnMeta; 4] {
    [
        column("id", ColumnKey::Primary, ColumnFill::Server),
        plain("name"),
        plain("email"),
        column("full_name", ColumnKey::Plain, ColumnFill::Server),
    ]
}

#[test]
fn templates_leave_out_server_columns_and_filter_by_key() {
    assert_eq!(
        template(StatementKind::Insert, &users()),
        "INSERT INTO app.users (name, email)\nVALUES (:name, :email);"
    );
    assert_eq!(
        template(StatementKind::Update, &users()),
        "UPDATE app.users\nSET name = :name, email = :email\nWHERE id = :id;"
    );
    assert_eq!(
        template(StatementKind::Delete, &users()),
        "DELETE FROM app.users\nWHERE id = :id;"
    );
}

#[test]
fn composite_keys_use_every_key_column() {
    let columns = [key("order_id"), key("line"), plain("amount")];

    assert_eq!(
        template(StatementKind::Update, &columns),
        "UPDATE app.users\nSET amount = :amount\nWHERE order_id = :order_id\n  AND line = :line;"
    );
}

/// 기본 키가 없으면 조건을 비워 둔다. 그대로는 문법 오류라 모든 행을 바꾸지 못한다.
#[test]
fn tables_without_a_key_leave_the_condition_open() {
    let columns = [plain("a"), plain("b")];

    assert_eq!(
        template(StatementKind::Update, &columns),
        "UPDATE app.users\nSET a = :a, b = :b\nWHERE ;"
    );
    assert_eq!(
        template(StatementKind::Delete, &columns),
        "DELETE FROM app.users\nWHERE ;"
    );
}

/// 모든 열이 키면 새 값과 찾을 값의 자리 이름이 다르다. 열 이름과도 겹치지 않는다.
#[test]
fn all_key_tables_name_the_new_values_apart() {
    let columns = [key("a"), key("new_a")];

    assert_eq!(
        template(StatementKind::Update, &columns),
        "UPDATE app.users\nSET a = :new_a_2, new_a = :new_new_a\nWHERE a = :a\n  AND new_a = :new_a;"
    );
}

#[test]
fn insert_without_client_columns_uses_defaults() {
    let columns = [column("id", ColumnKey::Primary, ColumnFill::Server)];
    let insert = |dialect| statement_template(StatementKind::Insert, ("s", "t"), &columns, dialect);

    assert_eq!(insert(Postgres), "INSERT INTO s.t DEFAULT VALUES;");
    assert_eq!(insert(MySql), "INSERT INTO s.t ()\nVALUES ();");
    assert_eq!(insert(Sqlite), "INSERT INTO s.t DEFAULT VALUES;");
    assert_eq!(insert(SqlServer), "INSERT INTO s.t DEFAULT VALUES;");
}

/// 이름은 방언의 따옴표로 감싸고, 값 자리는 글자·숫자·`_`만 쓴다.
#[test]
fn names_are_quoted_and_slots_are_plain_words() {
    let columns = [key("주문 번호"), plain("2nd-name"), plain("2nd name")];
    let insert =
        |dialect| statement_template(StatementKind::Insert, ("app", "Order"), &columns, dialect);

    let values = "VALUES (:주문_번호, :_2nd_name, :_2nd_name_2);";
    assert_eq!(
        insert(Postgres),
        format!("INSERT INTO app.\"Order\" (\"주문 번호\", \"2nd-name\", \"2nd name\")\n{values}")
    );
    assert_eq!(
        insert(MySql),
        format!("INSERT INTO app.`Order` (`주문 번호`, `2nd-name`, `2nd name`)\n{values}")
    );
    assert_eq!(
        insert(SqlServer),
        format!("INSERT INTO app.[Order] ([주문 번호], [2nd-name], [2nd name])\n{values}")
    );
}

/// 열이 많으면 열마다 한 줄이다.
#[test]
fn wide_tables_get_one_column_per_line() {
    let columns: Vec<ColumnMeta> = (0..30).map(|n| plain(&format!("column_{n}"))).collect();

    for dialect in DIALECTS {
        for kind in [
            StatementKind::Insert,
            StatementKind::Update,
            StatementKind::Delete,
        ] {
            let sql = statement_template(kind, ("app", "wide"), &columns, dialect);
            assert!(
                sql.lines().all(|line| line.chars().count() <= 80),
                "{dialect:?} {kind:?}:\n{sql}"
            );
        }
    }
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

#[test]
fn in_list_keeps_order_and_drops_repeats_and_nulls() {
    let values = [
        Value::Int(3),
        Value::Null,
        Value::Int(1),
        Value::Int(3),
        Value::Null,
    ];

    let list = in_list(&values, Postgres, &FixedOffset::UTC);

    assert_eq!(
        (&*list.text, list.values, list.nulls),
        ("(3, 1)", 2, 2),
        "NULL은 NOT IN을 빈 결과로 만든다"
    );
}

#[test]
fn in_list_writes_values_as_the_dialect_compares_them() {
    let values = [
        text("O'Brien"),
        text("김"),
        Value::Date(Date::from_ymd(2026, 12, 26).expect("날짜")),
    ];

    assert_eq!(
        in_list(&values, Postgres, &FixedOffset::UTC).text,
        "('O''Brien', '김', '2026-12-26')"
    );
    assert_eq!(
        in_list(&values, SqlServer, &FixedOffset::UTC).text,
        "('O''Brien', N'김', N'2026-12-26')"
    );
}

#[test]
fn long_in_lists_wrap_inside_the_line() {
    let values: Vec<Value> = (100_000..100_100).map(Value::Int).collect();

    let list = in_list(&values, Postgres, &FixedOffset::UTC);

    assert!(list.text.lines().count() > 1);
    assert!(list.text.lines().all(|line| line.chars().count() <= 80));
    assert_eq!(
        list.text.matches(", ").count() + list.text.matches(",\n").count(),
        99
    );
    assert!(list.text.starts_with("(100000, 100001, "));
    assert!(list.text.ends_with(", 100099)"));
}

/// `UPDATE … SET`은 새 서버의 일부 테이블만 받아 `ALTER TABLE … UPDATE`로 쓴다. 조건이 비면 문법 오류다.
#[test]
fn clickhouse_updates_alter_the_table() {
    let made = |kind, columns: &[ColumnMeta]| {
        statement_template(kind, ("app", "users"), columns, SqlDialect::ClickHouse)
    };
    let columns = [key("id"), plain("name"), plain("email")];
    assert_eq!(
        made(StatementKind::Update, &columns),
        "ALTER TABLE app.users\nUPDATE name = :name, email = :email\nWHERE id = :id;"
    );
    assert_eq!(
        made(StatementKind::Update, &columns[1..]),
        "ALTER TABLE app.users\nUPDATE name = :name, email = :email\nWHERE ;"
    );
    assert_eq!(
        made(StatementKind::Delete, &columns),
        "DELETE FROM app.users\nWHERE id = :id;"
    );
    assert_eq!(
        made(StatementKind::Insert, &columns),
        "INSERT INTO app.users (id, name, email)\nVALUES (:id, :name, :email);"
    );
}
