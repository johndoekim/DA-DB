use super::EditSqlError;
use crate::edit::EditTarget;
use crate::export::write_sql_literal;
use crate::sql_check::SqlDialect::{self, MySql, Postgres, Sqlite};
use crate::value::{FixedOffset, TimestampTz, Value};

const SEOUL: FixedOffset = FixedOffset::from_seconds(9 * 3600);

/// 결과 열 `[id, name, id + 1, "Mixed Case"]`, 키 `id`.
fn target(schema: &str) -> EditTarget {
    EditTarget {
        schema: schema.into(),
        relation: "t".into(),
        columns: [
            Some("id".into()),
            Some("name".into()),
            None,
            Some("Mixed Case".into()),
        ]
        .into(),
        key: [0].into(),
    }
}

fn row() -> Vec<Value> {
    vec![
        Value::Int(1),
        Value::Text("a".into()),
        Value::Int(2),
        Value::Int(3),
    ]
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

fn update(dialect: SqlDialect, changes: &[(usize, &Value)]) -> Result<String, EditSqlError> {
    target(schema_of(dialect)).update_sql(&row(), changes, dialect, &SEOUL)
}

fn schema_of(dialect: SqlDialect) -> &'static str {
    match dialect {
        Postgres => "app",
        MySql => "db",
        Sqlite => "main",
    }
}

#[test]
fn update_sets_values_and_finds_the_row_by_key() {
    let name = text("O'Brien");
    let mixed = Value::Int(7);
    let changes = [(1, &name), (3, &mixed)];
    assert_eq!(
        update(Postgres, &changes).as_deref(),
        Ok("UPDATE app.t SET name = 'O''Brien', \"Mixed Case\" = 7 WHERE id = 1")
    );
    assert_eq!(
        update(MySql, &changes).as_deref(),
        Ok("UPDATE db.t SET name = 'O''Brien', `Mixed Case` = 7 WHERE id = 1")
    );
    assert_eq!(
        update(Sqlite, &changes).as_deref(),
        Ok("UPDATE main.t SET name = 'O''Brien', \"Mixed Case\" = 7 WHERE id = 1")
    );
}

/// 키를 바꿔도 `WHERE`는 원래 값이다.
#[test]
fn changing_the_key_keeps_the_old_key_in_where() {
    let new_id = Value::Int(5);
    assert_eq!(
        update(Postgres, &[(0, &new_id)]).as_deref(),
        Ok("UPDATE app.t SET id = 5 WHERE id = 1")
    );
}

#[test]
fn composite_keys_join_with_and() {
    let target = EditTarget {
        schema: "app".into(),
        relation: "order line".into(),
        columns: [Some("no".into()), Some("order".into()), Some("qty".into())].into(),
        key: [1, 0].into(),
    };
    let row = [Value::Int(2), text("A-1"), Value::Int(3)];
    let qty = Value::Int(4);
    assert_eq!(
        target
            .update_sql(&row, &[(2, &qty)], Postgres, &SEOUL)
            .as_deref(),
        Ok("UPDATE app.\"order line\" SET qty = 4 WHERE \"order\" = 'A-1' AND no = 2")
    );
    assert_eq!(
        target.delete_sql(&row, MySql, &SEOUL).as_deref(),
        Ok("DELETE FROM app.`order line` WHERE `order` = 'A-1' AND no = 2")
    );
}

/// 백슬래시·NUL은 서버 설정과 상관없는 표기다. 내보내기의 표기는 그대로다.
#[test]
fn backslashes_and_nul_do_not_depend_on_server_settings() {
    let slash = text("a\\b'c");
    assert_eq!(
        update(Postgres, &[(1, &slash)]).as_deref(),
        Ok("UPDATE app.t SET name = E'a\\\\b''c' WHERE id = 1")
    );
    assert_eq!(
        update(MySql, &[(1, &slash)]).as_deref(),
        Ok("UPDATE db.t SET name = _utf8mb4 X'615c622763' WHERE id = 1")
    );
    assert_eq!(
        update(Sqlite, &[(1, &slash)]).as_deref(),
        Ok("UPDATE main.t SET name = 'a\\b''c' WHERE id = 1")
    );

    let nul = text("a\0b");
    assert_eq!(
        update(MySql, &[(1, &nul)]).as_deref(),
        Ok("UPDATE db.t SET name = _utf8mb4 X'610062' WHERE id = 1")
    );
    assert_eq!(
        update(Sqlite, &[(1, &nul)]).as_deref(),
        Ok("UPDATE main.t SET name = 'a' || char(0) || 'b' WHERE id = 1")
    );

    let bytes = Value::Bytes([0x00, 0x5c, 0xff].into());
    assert_eq!(
        update(Postgres, &[(1, &bytes)]).as_deref(),
        Ok("UPDATE app.t SET name = E'\\\\x005cff' WHERE id = 1")
    );
    assert_eq!(
        update(MySql, &[(1, &bytes)]).as_deref(),
        Ok("UPDATE db.t SET name = X'005cff' WHERE id = 1")
    );

    // 내보내기(#83)는 서버 기본 설정의 표기 그대로다.
    let mut exported = String::new();
    write_sql_literal(&mut exported, &slash, MySql, &SEOUL);
    write_sql_literal(&mut exported, &bytes, Postgres, &SEOUL);
    assert_eq!(exported, "'a\\\\b''c''\\x005cff'");
}

/// 키 값도 같은 표기로 쓴다. 시각은 시간대 오프셋을 붙여 같은 순간을 가리킨다.
#[test]
fn key_values_use_the_same_literals() {
    let target = EditTarget {
        schema: "app".into(),
        relation: "t".into(),
        columns: [Some("code".into()), Some("at".into()), Some("v".into())].into(),
        key: [0, 1].into(),
    };
    let at = TimestampTz::from_micros(1_765_587_600_000_000);
    let row = [text("x\\y"), Value::TimestampTz(at), Value::Int(1)];
    let v = Value::Int(2);
    assert_eq!(
        target
            .update_sql(&row, &[(2, &v)], Postgres, &SEOUL)
            .as_deref(),
        Ok("UPDATE app.t SET v = 2 WHERE code = E'x\\\\y' AND at = '2025-12-13 10:00:00+09'")
    );

    // SQLite 방언의 글자 키는 바이트로 견준다(고유 제약의 정렬이 열과 다를 수 있다). 수 키에는 붙이지 않는다.
    let target = EditTarget {
        schema: "main".into(),
        relation: "t".into(),
        columns: [Some("code".into()), Some("n".into()), Some("v".into())].into(),
        key: [0, 1].into(),
    };
    let row = [text("abc"), Value::Int(7), Value::Int(1)];
    assert_eq!(
        target.delete_sql(&row, Sqlite, &SEOUL).as_deref(),
        Ok("DELETE FROM main.t WHERE code = 'abc' COLLATE BINARY AND n = 7")
    );
}

#[test]
fn delete_and_insert() {
    assert_eq!(
        target("app")
            .delete_sql(&row(), Postgres, &SEOUL)
            .as_deref(),
        Ok("DELETE FROM app.t WHERE id = 1")
    );

    let name = text("b");
    let id = Value::Int(9);
    assert_eq!(
        target("app")
            .insert_sql(&[(1, &name), (0, &id)], Postgres, &SEOUL)
            .as_deref(),
        Ok("INSERT INTO app.t (name, id) VALUES ('b', 9)")
    );
    assert_eq!(
        target("app").insert_sql(&[], Postgres, &SEOUL).as_deref(),
        Ok("INSERT INTO app.t DEFAULT VALUES")
    );
    assert_eq!(
        target("main").insert_sql(&[], Sqlite, &SEOUL).as_deref(),
        Ok("INSERT INTO main.t DEFAULT VALUES")
    );
    assert_eq!(
        target("db").insert_sql(&[], MySql, &SEOUL).as_deref(),
        Ok("INSERT INTO db.t () VALUES ()")
    );
}

#[test]
fn bad_requests_are_errors() {
    let value = text("x");
    assert_eq!(update(Postgres, &[]), Err(EditSqlError::NothingToChange));
    // 식 열과 결과에 없는 열.
    assert_eq!(
        update(Postgres, &[(2, &value)]),
        Err(EditSqlError::ReadOnlyColumn { col: 2 })
    );
    assert_eq!(
        target("app").insert_sql(&[(4, &value)], Postgres, &SEOUL),
        Err(EditSqlError::ReadOnlyColumn { col: 4 })
    );
    assert_eq!(
        update(Postgres, &[(1, &value), (1, &value)]),
        Err(EditSqlError::SameColumnTwice {
            column: "name".into()
        })
    );
    assert_eq!(
        target("app").delete_sql(&row()[..3], Postgres, &SEOUL),
        Err(EditSqlError::RowWidth {
            expected: 4,
            actual: 3
        })
    );
    // SQLite 엔진은 기본 키 열에 NULL을 받는다. 그 행은 가리킬 수 없다.
    let mut null_key = row();
    null_key[0] = Value::Null;
    assert_eq!(
        target("main").update_sql(&null_key, &[(1, &value)], Sqlite, &SEOUL),
        Err(EditSqlError::NullKey {
            column: "id".into()
        })
    );
    assert_eq!(
        EditSqlError::ReadOnlyColumn { col: 2 }.to_string(),
        "결과의 3번째 열은 테이블 열에서 오지 않아 고칠 수 없다"
    );
}
