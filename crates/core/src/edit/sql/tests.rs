use super::{EditSqlError, InsertSql, Reread, RowChange};
use crate::catalog::ColumnFill;
use crate::edit::{AutoKey, EditRelation, EditTarget};
use crate::export::write_sql_literal;
use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer, Sqlite};
use crate::value::{FixedOffset, TimestampTz, Value};
use crate::{Language, with_language};

const SEOUL: FixedOffset = FixedOffset::from_seconds(9 * 3600);

fn table(schema: &str, relation: &str) -> EditRelation {
    EditRelation {
        database: None,
        schema: schema.into(),
        relation: relation.into(),
    }
}

/// 결과 열 `[id, name, id + 1, "Mixed Case"]`, 키 `id`.
fn target(schema: &str) -> EditTarget {
    EditTarget {
        table: table(schema, "t"),
        columns: [
            Some("id".into()),
            Some("name".into()),
            None,
            Some("Mixed Case".into()),
        ]
        .into(),
        fills: [ColumnFill::Client; 4].into(),
        key: [0].into(),
        auto_key: AutoKey::Unknown,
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
        Sqlite | SqlDialect::DuckDb => "main",
        SqlDialect::SqlServer => "dbo",
        SqlDialect::ClickHouse => "default",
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

/// 지금 값을 읽는 문장은 바꿀 행과 같은 키로 찾고, 뒤이어 바꿀 때까지 다른 세션이 그 행을 바꾸지 못하게 한다.
#[test]
fn current_values_are_read_with_the_lock_of_the_change() {
    use RowChange::{Delete, Update};
    for (dialect, change, expected) in [
        (
            Postgres,
            Update,
            "SELECT name, \"Mixed Case\" FROM app.t WHERE id = 1 FOR NO KEY UPDATE",
        ),
        (
            Postgres,
            Delete,
            "SELECT name, \"Mixed Case\" FROM app.t WHERE id = 1",
        ),
        (
            MySql,
            Update,
            "SELECT name, `Mixed Case` FROM db.t WHERE id = 1 FOR UPDATE",
        ),
        (
            MySql,
            Delete,
            "SELECT name, `Mixed Case` FROM db.t WHERE id = 1 FOR UPDATE",
        ),
        (
            Sqlite,
            Update,
            "SELECT name, \"Mixed Case\" FROM main.t WHERE id = 1",
        ),
        (
            SqlServer,
            Update,
            "SELECT name, [Mixed Case] FROM dbo.t WITH (REPEATABLEREAD) WHERE id = 1",
        ),
    ] {
        assert_eq!(
            target(schema_of(dialect))
                .current_sql(&row(), &[1, 3], change, dialect, &SEOUL)
                .as_deref(),
            Ok(expected)
        );
    }
}

/// `DuckDB`는 이름의 규칙이 `PostgreSQL`과 비슷하고, 지금 값을 읽을 때 행을 잠그는 말이 없다(#186).
#[test]
fn duckdb_changes() {
    const DUCK: SqlDialect = SqlDialect::DuckDb;
    let name = text("O'Brien");
    assert_eq!(
        update(DUCK, &[(1, &name)]).as_deref(),
        Ok("UPDATE main.t SET name = 'O''Brien' WHERE id = 1")
    );
    assert_eq!(
        target("main")
            .current_sql(&row(), &[1, 3], RowChange::Update, DUCK, &SEOUL)
            .as_deref(),
        Ok("SELECT name, \"Mixed Case\" FROM main.t WHERE id = 1")
    );
    assert_eq!(
        super::default_row_sql("main.t", DUCK),
        "INSERT INTO main.t DEFAULT VALUES"
    );
}

#[test]
fn current_values_of_other_columns_cannot_be_read() {
    let read = |row: &[Value], columns: &[usize]| {
        target("app").current_sql(row, columns, RowChange::Update, Postgres, &SEOUL)
    };
    assert_eq!(
        read(&row(), &[1, 2]),
        Err(EditSqlError::ReadOnlyColumn { col: 2 })
    );
    let mut without_key = row();
    without_key[0] = Value::Null;
    assert_eq!(
        read(&without_key, &[1]),
        Err(EditSqlError::NullKey {
            column: "id".into()
        })
    );
}

/// T-SQL의 키 값은 열의 타입으로 바뀌는 글자로 쓴다. 바꿀 값은 다른 곳과 같다.
#[test]
fn tsql_key_follows_the_column_type() {
    let mark = text("a");
    for (key, expected) in [
        (Value::Float(-3.4e38), "'-3.4e+38'"),
        (Value::Float(0.5), "'0.5'"),
        (text("O'Brien"), "'O''Brien'"),
        (text("한글"), "N'한글'"),
        (text("a\\\nb"), "CAST(0x61005c000a006200 AS nvarchar(max))"),
        (Value::Int(3), "3"),
    ] {
        let row = [key, text("b"), Value::Null, Value::Null];
        assert_eq!(
            target("dbo").update_sql(&row, &[(1, &mark)], SqlServer, &SEOUL),
            Ok(format!(
                "UPDATE dbo.t SET name = N'a' WHERE id = {expected}"
            ))
        );
    }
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
        table: table("app", "order line"),
        columns: [Some("no".into()), Some("order".into()), Some("qty".into())].into(),
        fills: [ColumnFill::Client; 3].into(),
        key: [1, 0].into(),
        auto_key: AutoKey::Unknown,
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
        table: table("app", "t"),
        columns: [Some("code".into()), Some("at".into()), Some("v".into())].into(),
        fills: [ColumnFill::Client; 3].into(),
        key: [0, 1].into(),
        auto_key: AutoKey::Unknown,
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
        table: table("main", "t"),
        columns: [Some("code".into()), Some("n".into()), Some("v".into())].into(),
        fills: [ColumnFill::Client; 3].into(),
        key: [0, 1].into(),
        auto_key: AutoKey::Unknown,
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
        "결과의 3번째 열은 테이블 열이 아니어서 편집할 수 없습니다"
    );
}

/// 결과 열 `[id, name, id * 2, name]`(같은 열 두 번), 키 `id`.
fn twin_target(schema: &str, auto_key: AutoKey) -> EditTarget {
    EditTarget {
        table: table(schema, "t"),
        columns: [
            Some("id".into()),
            Some("name".into()),
            None,
            Some("name".into()),
        ]
        .into(),
        fills: [ColumnFill::Client; 4].into(),
        key: [0].into(),
        auto_key,
    }
}

fn insert_row(target: &EditTarget, values: &[(usize, &Value)], dialect: SqlDialect) -> InsertSql {
    target
        .insert_row_sql(values, dialect, &SEOUL)
        .expect("넣는 문장을 만든다")
}

#[test]
fn reread_columns_skip_expressions_and_twins() {
    let target = twin_target("app", AutoKey::Unknown);
    assert_eq!(target.reread_columns(Postgres), [0, 1]);
    // MySQL 방언은 이름의 대소문자를 가리지 않는다.
    let mixed = EditTarget {
        columns: [Some("Name".into()), Some("name".into()), Some("id".into())].into(),
        key: [2].into(),
        ..twin_target("db", AutoKey::Unknown)
    };
    assert_eq!(mixed.reread_columns(MySql), [0, 2]);
    assert_eq!(mixed.reread_columns(Postgres), [0, 1, 2]);
}

#[test]
fn insert_returning_reads_table_columns() {
    let name = text("a");
    for (dialect, schema) in [(Postgres, "app"), (Sqlite, "main")] {
        let target = twin_target(schema, AutoKey::Unknown);
        assert_eq!(
            insert_row(&target, &[(1, &name)], dialect),
            InsertSql {
                insert: format!("INSERT INTO {schema}.t (name) VALUES ('a') RETURNING id, name"),
                reread: Reread::Returning,
            }
        );
        assert_eq!(
            insert_row(&target, &[], dialect),
            InsertSql {
                insert: format!("INSERT INTO {schema}.t DEFAULT VALUES RETURNING id, name"),
                reread: Reread::Returning,
            }
        );
    }
}

#[test]
fn mysql_rereads_by_given_key() {
    let (id, name) = (Value::Int(5), text("a"));
    // 키가 자동 번호여도 직접 준 키로 읽는다(앞 INSERT의 LAST_INSERT_ID()를 쓰지 않는다).
    for auto_key in [AutoKey::Unknown, AutoKey::Single] {
        assert_eq!(
            insert_row(&twin_target("db", auto_key), &[(0, &id), (1, &name)], MySql),
            InsertSql {
                insert: "INSERT INTO db.t (id, name) VALUES (5, 'a')".into(),
                reread: Reread::Select("SELECT id, name FROM db.t WHERE id = 5".into()),
            }
        );
    }
    // 복합 키는 키 열을 모두 AND로 잇는다. 같은 테이블 열의 뒤 결과 열로 준 값도 그 열의 값이다.
    let composite = EditTarget {
        key: [1, 0].into(),
        ..twin_target("db", AutoKey::Unknown)
    };
    assert_eq!(
        insert_row(&composite, &[(0, &id), (3, &name)], MySql).reread,
        Reread::Select("SELECT id, name FROM db.t WHERE name = 'a' AND id = 5".into())
    );
}

#[test]
fn mysql_rereads_auto_key_by_last_insert_id() {
    let target = twin_target("db", AutoKey::Single);
    let by_last = Reread::Select("SELECT id, name FROM db.t WHERE id = LAST_INSERT_ID()".into());
    let name = text("a");
    assert_eq!(
        insert_row(&target, &[(1, &name)], MySql),
        InsertSql {
            insert: "INSERT INTO db.t (name) VALUES ('a')".into(),
            reread: by_last.clone(),
        }
    );
    // 키에 NULL을 주면 서버가 번호를 매긴다.
    assert_eq!(
        insert_row(&target, &[(0, &Value::Null)], MySql).reread,
        by_last
    );
    assert_eq!(
        insert_row(&target, &[], MySql),
        InsertSql {
            insert: "INSERT INTO db.t () VALUES ()".into(),
            reread: by_last,
        }
    );
}

#[test]
fn mysql_cannot_reread_server_key() {
    let name = text("a");
    // 키가 자동 번호가 아니다(기본값 식 등).
    assert_eq!(
        insert_row(&twin_target("db", AutoKey::Unknown), &[(1, &name)], MySql).reread,
        Reread::Unavailable
    );
    // 복합 키의 한 열만 줬다.
    let composite = EditTarget {
        key: [0, 1].into(),
        ..twin_target("db", AutoKey::Unknown)
    };
    assert_eq!(
        insert_row(&composite, &[(1, &name)], MySql).reread,
        Reread::Unavailable
    );
}

/// 출처에 DB가 있으면 모든 문장이 DB까지 적는다. 결과를 받은 뒤 연결의 DB가 바뀌었을 수 있다(`USE`).
#[test]
fn statements_name_the_database_of_the_origin() {
    let mut target = twin_target("dbo", AutoKey::Single);
    target.table.database = Some("my db".into());
    let (id, name) = (Value::Int(5), text("a"));
    let row = [id.clone(), name.clone(), Value::Null, name.clone()];
    assert_eq!(
        target
            .update_sql(&row, &[(1, &name)], SqlServer, &SEOUL)
            .as_deref(),
        Ok("UPDATE [my db].dbo.t SET name = N'a' WHERE id = 5")
    );
    assert_eq!(
        target.delete_sql(&row, SqlServer, &SEOUL).as_deref(),
        Ok("DELETE FROM [my db].dbo.t WHERE id = 5")
    );
    for values in [&[(1, &name)][..], &[(0, &id), (1, &name)]] {
        let InsertSql { insert, reread } = insert_row(&target, values, SqlServer);
        let Reread::Select(select) = reread else {
            panic!("다시 읽는 문장이 있어야 한다: {reread:?}");
        };
        assert!(
            insert.starts_with("INSERT INTO [my db].dbo.t ("),
            "{insert}"
        );
        assert!(select.contains(" FROM [my db].dbo.t WHERE "), "{select}");
    }
}

/// SQL Server에는 `RETURNING`이 없고, `OUTPUT INSERTED`는 트리거가 있는 테이블에서 실패한다. `MySQL`처럼 뒤에 읽는다.
#[test]
fn sqlserver_rereads_by_key_or_scope_identity() {
    let (id, name) = (Value::Int(5), text("a"));
    assert_eq!(
        insert_row(
            &twin_target("dbo", AutoKey::Single),
            &[(0, &id), (1, &name)],
            SqlServer
        ),
        InsertSql {
            insert: "INSERT INTO dbo.t (id, name) VALUES (5, N'a')".into(),
            reread: Reread::Select("SELECT id, name FROM dbo.t WHERE id = 5".into()),
        }
    );
    assert_eq!(
        insert_row(&twin_target("dbo", AutoKey::Single), &[], SqlServer),
        InsertSql {
            insert: "INSERT INTO dbo.t DEFAULT VALUES".into(),
            reread: Reread::Select("SELECT id, name FROM dbo.t WHERE id = SCOPE_IDENTITY()".into()),
        }
    );
    // `newid()` 같은 기본값이 키면 서버가 정한 값을 알 길이 없다.
    assert_eq!(
        insert_row(
            &twin_target("dbo", AutoKey::Unknown),
            &[(1, &name)],
            SqlServer
        )
        .reread,
        Reread::Unavailable
    );
}

/// 계산해서 끼우는 값도 영어로 나온다.
#[test]
fn errors_follow_language() {
    let text = || EditSqlError::ReadOnlyColumn { col: 0 }.to_string();
    assert_eq!(
        with_language(Language::English, text),
        "Result column 1 is not a table column, so it cannot be edited"
    );
    assert_eq!(
        text(),
        "결과의 1번째 열은 테이블 열이 아니어서 편집할 수 없습니다"
    );
}

/// 결과 열 `[id, line, name, name]`, 키 `(id, line)`.
fn composite() -> EditTarget {
    EditTarget {
        table: table("app", "t"),
        columns: [
            Some("id".into()),
            Some("line".into()),
            Some("name".into()),
            Some("name".into()),
        ]
        .into(),
        fills: [ColumnFill::Client; 4].into(),
        key: [0, 1].into(),
        auto_key: AutoKey::Unknown,
    }
}

#[test]
fn rows_are_read_back_by_their_keys() {
    let second = vec![Value::Int(2), text("b"), Value::Int(3), Value::Int(4)];
    let select = |rows: &[Vec<Value>], dialect| {
        target(schema_of(dialect)).select_rows_sql(rows.iter().map(Vec::as_slice), dialect, &SEOUL)
    };

    assert_eq!(
        select(&[row()], Postgres).as_deref(),
        Ok("SELECT * FROM app.t\nWHERE id = 1")
    );
    for dialect in [Postgres, MySql, Sqlite, SqlServer] {
        assert_eq!(
            select(&[row(), second.clone()], dialect),
            Ok(format!(
                "SELECT * FROM {}.t\nWHERE id IN (1, 2)",
                schema_of(dialect)
            ))
        );
    }
    assert_eq!(select(&[], Postgres), Err(EditSqlError::NoRows));
    assert_eq!(
        select(
            &[
                row(),
                vec![Value::Null, text("b"), Value::Null, Value::Null]
            ],
            Sqlite
        ),
        Err(EditSqlError::NullKey {
            column: "id".into()
        })
    );
}

/// 글자 키는 `SQLite`에서 바이트로 견준다. 열의 정렬로 견주면 `'a'`와 `'A'`가 함께 나온다.
#[test]
fn text_keys_are_compared_by_bytes_in_sqlite() {
    let rows = ["a", "b"].map(|key| vec![text(key), text("n"), Value::Null, Value::Null]);

    assert_eq!(
        target("main")
            .select_rows_sql(rows.iter().map(Vec::as_slice), Sqlite, &SEOUL)
            .as_deref(),
        Ok("SELECT * FROM main.t\nWHERE id COLLATE BINARY IN ('a', 'b')")
    );
}

#[test]
fn composite_keys_are_joined_row_by_row() {
    let rows = [1, 2].map(|id| vec![Value::Int(id), Value::Int(9), text("n"), text("n")]);

    assert_eq!(
        composite()
            .select_rows_sql(rows.iter().map(Vec::as_slice), Postgres, &SEOUL)
            .as_deref(),
        Ok("SELECT * FROM app.t\nWHERE (id = 1 AND line = 9)\n   OR (id = 2 AND line = 9)")
    );
}

/// 키, 서버가 정하는 열, 식, 같은 열의 두 번째는 `SET`에 넣지 않는다.
#[test]
fn settable_columns_are_plain_table_columns() {
    let mut target = target("app");
    target.fills[3] = ColumnFill::Server;
    assert_eq!(
        (0..5).map(|col| target.settable(col)).collect::<Vec<_>>(),
        [false, true, false, false, false]
    );
    assert_eq!(
        (0..4)
            .map(|col| composite().settable(col))
            .collect::<Vec<_>>(),
        [false, false, true, false]
    );
}
