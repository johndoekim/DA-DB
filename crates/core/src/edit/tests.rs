use super::{AutoKey, EditRelation, EditTarget, NotEditable, edit_relation, edit_target, row_keys};
use crate::catalog::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, ConstraintKind, ForeignTarget,
    IdentityKind, IndexKey, Nullability, ObjectDetail, ObjectInfo,
};
use crate::result::OriginName;
use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer, Sqlite};

#[expect(
    clippy::unnecessary_wraps,
    reason = "출처 목록의 한 칸을 만든다. 출처 없는 칸(None)과 나란히 쓴다"
)]
fn from(schema: &str, relation: &str, column: &str) -> Option<OriginName> {
    Some(OriginName::new(schema, relation, column))
}

/// `app.t`의 열들.
fn app_t(columns: &[&str]) -> Vec<Option<OriginName>> {
    columns
        .iter()
        .map(|column| from("app", "t", column))
        .collect()
}

fn relation(schema: &str, relation: &str) -> EditRelation {
    EditRelation {
        database: None,
        schema: schema.into(),
        relation: relation.into(),
    }
}

fn names(names: &[&str]) -> Box<[Box<str>]> {
    names.iter().map(|&name| name.into()).collect()
}

fn column(name: &str, nullability: Nullability, key: ColumnKey) -> ColumnMeta {
    ColumnMeta {
        name: name.into(),
        type_name: "int".into(),
        nullability,
        key,
        fill: ColumnFill::Client,
    }
}

fn constraint(kind: ConstraintKind, columns: &[&str]) -> ObjectInfo {
    ObjectInfo {
        name: Some("c".into()),
        detail: ObjectDetail::Constraint {
            kind,
            columns: names(columns),
        },
    }
}

#[test]
fn single_relation_select_is_editable() {
    let origins = app_t(&["id", "name"]);
    let cases: [(&str, SqlDialect); 9] = [
        (
            "SELECT id, name FROM app.t WHERE id > 1 ORDER BY 2",
            Postgres,
        ),
        ("SELECT x.id, x.name FROM t x", Postgres),
        ("select id, name from T as x limit 5", Postgres),
        ("SELECT id, name FROM \"t\"", Postgres),
        ("TABLE app.t", Postgres),
        ("SELECT id, name FROM `APP`.`T`", MySql),
        ("SELECT id, name FROM T", Sqlite),
        // 키가 결과에 있으면 결과 행 하나가 테이블 행 하나다.
        (
            "SELECT DISTINCT id, name FROM t GROUP BY id, name",
            Postgres,
        ),
        // 결과 열 자리 밖의 서브쿼리는 행을 거르기만 한다.
        (
            "SELECT id, name FROM t WHERE id IN (SELECT id FROM t WHERE name > 'a')",
            Sqlite,
        ),
    ];
    for (sql, dialect) in cases {
        assert_eq!(
            edit_relation(sql, dialect, &origins),
            Ok(relation("app", "t")),
            "{sql}"
        );
    }
}

/// 따옴표 없는 이름은 PostgreSQL 방언에서 소문자로 읽히고, 따옴표 이름은 글자가 같아야 한다. MySQL·SQLite 방언은 대소문자를
/// 가리지 않는다.
#[test]
fn relation_names_follow_the_dialect() {
    let mixed = vec![from("app", "My T", "id")];
    assert_eq!(
        edit_relation("SELECT id FROM \"My T\"", Postgres, &mixed),
        Ok(relation("app", "My T"))
    );
    assert_eq!(
        edit_relation("SELECT id FROM \"T\"", Postgres, &app_t(&["id"])),
        Err(NotEditable::OtherRelation)
    );
    assert_eq!(
        edit_relation(
            "SELECT id FROM My_T",
            Postgres,
            &[from("app", "My_T", "id")]
        ),
        Err(NotEditable::OtherRelation)
    );
    assert_eq!(
        edit_relation("SELECT id FROM my_t", MySql, &[from("db", "My_T", "id")]),
        Ok(relation("db", "My_T"))
    );
    // 적은 스키마도 같아야 한다.
    assert_eq!(
        edit_relation("SELECT id FROM other.t", Postgres, &app_t(&["id"])),
        Err(NotEditable::OtherRelation)
    );
    assert_eq!(
        edit_relation("SELECT id FROM main.t", Sqlite, &[from("main", "t", "id")]),
        Ok(relation("main", "t"))
    );
}

/// T-SQL에서는 DB까지 적은 이름도 같은 테이블이다(관리 도구가 만드는 조회가 그렇다). 출처의 DB는 대상에 남는다.
#[test]
fn tsql_names_may_include_the_database() {
    let origins: Vec<_> = app_t(&["id"])
        .into_iter()
        .map(|origin| origin.map(|origin| origin.in_database("shop")))
        .collect();
    let mut expected = relation("app", "t");
    expected.database = Some("shop".into());
    for sql in [
        "SELECT TOP (1000) [id] FROM [shop].[app].[t]",
        "SELECT id FROM shop . app . t AS x WITH (NOLOCK) WHERE id > 1",
        "SELECT id FROM t",
        "SELECT id FROM t FOR JSON AUTO",
    ] {
        assert_eq!(
            edit_relation(sql, SqlServer, &origins),
            Ok(expected.clone()),
            "{sql}"
        );
    }
    for sql in [
        // 지난 행이다. 고치면 지금의 행이 바뀐다.
        "SELECT id FROM app.t FOR SYSTEM_TIME AS OF '2026-01-01' x",
        "SELECT id FROM app.t for system_time all",
        "SELECT id FROM shop..t",
        "SELECT id FROM far.shop.app.t",
    ] {
        assert_eq!(
            edit_relation(sql, SqlServer, &origins),
            Err(NotEditable::NotOneRelation),
            "{sql}"
        );
    }
    assert_eq!(
        edit_relation("SELECT id FROM shop.app.t", Postgres, &app_t(&["id"])),
        Err(NotEditable::NotOneRelation)
    );
    // DB만 다른 두 열.
    let mut two = origins;
    two.extend(app_t(&["name"]));
    assert_eq!(
        edit_relation("SELECT id, name FROM t", SqlServer, &two),
        Err(NotEditable::OtherRelation)
    );
}

#[test]
fn joins_subqueries_and_set_operations_are_not_editable() {
    let origins = app_t(&["id", "name"]);
    let cases = [
        "SELECT a.id, b.name FROM t a JOIN t b ON a.parent = b.id",
        "SELECT a.id, b.name FROM t a, t b",
        // 결과 열 자리의 서브쿼리는 다른 행을 읽는다. SQLite 엔진은 이 열에도 `t.name`을 출처로 준다.
        "SELECT id, (SELECT name FROM t x WHERE x.id = t.id + 1) FROM t",
        "SELECT id, coalesce((select name from t x limit 1), '') AS n FROM t",
        "SELECT id, name FROM (SELECT id, name FROM t) s",
        "WITH s AS (SELECT id, name FROM t) SELECT id, name FROM s",
        "SELECT id, name FROM t UNION SELECT id, name FROM t",
        "SELECT id, name FROM t; SELECT 1",
        "SELECT id, name FROM db.app.t",
        "SELECT id, name FROM f()",
        "SELECT 1, 2",
        "UPDATE t SET name = 'a' RETURNING id, name",
    ];
    for sql in cases {
        assert_eq!(
            edit_relation(sql, Postgres, &origins),
            Err(NotEditable::NotOneRelation),
            "{sql}"
        );
    }
}

#[test]
fn origins_must_all_be_the_named_relation() {
    // 식만 있는 결과.
    assert_eq!(
        edit_relation("SELECT count(*), 1 FROM t", Postgres, &[None, None]),
        Err(NotEditable::NoTableColumns)
    );
    // 식 열은 건너뛴다.
    assert_eq!(
        edit_relation(
            "SELECT id, id + 1 FROM t",
            Postgres,
            &[from("app", "t", "id"), None]
        ),
        Ok(relation("app", "t"))
    );
    // SQLite 엔진은 뷰를 지나 아래 테이블을 준다. 조인한 뷰도, 테이블 하나를 읽는 뷰도 문장의 이름과 다르다.
    assert_eq!(
        edit_relation(
            "SELECT * FROM v",
            Sqlite,
            &[from("main", "t", "id"), from("main", "u", "id")]
        ),
        Err(NotEditable::OtherRelation)
    );
    assert_eq!(
        edit_relation("SELECT * FROM v", Sqlite, &[from("main", "t", "id")]),
        Err(NotEditable::OtherRelation)
    );
    // 스키마가 다른 같은 이름의 테이블.
    assert_eq!(
        edit_relation(
            "SELECT * FROM t",
            Postgres,
            &[from("app", "t", "id"), from("public", "t", "id")]
        ),
        Err(NotEditable::OtherRelation)
    );
}

#[test]
fn keys_are_primary_then_not_null_unique_constraints() {
    use ColumnKey::{Plain, Primary};
    use Nullability::{NotNull, Nullable};
    let columns = [
        column("b", NotNull, Primary),
        column("a", NotNull, Primary),
        column("code", NotNull, Plain),
        column("email", Nullable, Plain),
        column("x", NotNull, Plain),
        column("y", NotNull, Plain),
    ];
    let constraints = [
        constraint(ConstraintKind::Check, &[]),
        constraint(ConstraintKind::Unique, &["email"]),
        constraint(ConstraintKind::Unique, &["code"]),
        // 기본 키와 같은 열 집합.
        constraint(ConstraintKind::Unique, &["a", "b"]),
        // MySQL 함수 키 부분은 식 글자로 온다.
        constraint(ConstraintKind::Unique, &["x", "lower(`y`)"]),
        constraint(ConstraintKind::Unique, &["y", "x"]),
        constraint(ConstraintKind::Unique, &["x", "y"]),
        constraint(
            ConstraintKind::ForeignKey(ForeignTarget {
                schema: "app".into(),
                relation: "u".into(),
                columns: names(&["id"]),
            }),
            &["x"],
        ),
        ObjectInfo {
            name: Some("i".into()),
            detail: ObjectDetail::Index {
                key: IndexKey::Unique,
                columns: names(&["x"]),
            },
        },
    ];

    assert_eq!(
        row_keys(&columns, &constraints),
        [names(&["b", "a"]), names(&["code"]), names(&["y", "x"])]
    );
    assert_eq!(
        row_keys(&[column("id", NotNull, Plain)], &[]),
        Vec::<Box<[Box<str>]>>::new()
    );
}

#[test]
fn target_uses_the_first_key_found_in_the_result() {
    let keys = [names(&["id"]), names(&["code"])];
    let origins = vec![
        from("app", "t", "name"),
        None,
        from("app", "t", "id"),
        from("app", "t", "name"),
    ];

    assert_eq!(
        edit_target(relation("app", "t"), &origins, &keys, Postgres),
        Ok(EditTarget {
            table: relation("app", "t"),
            columns: [
                Some("name".into()),
                None,
                Some("id".into()),
                Some("name".into())
            ]
            .into(),
            fills: [ColumnFill::Client; 4].into(),
            key: [2].into(),
            auto_key: AutoKey::Unknown,
        })
    );

    // 기본 키가 결과에 없으면 다음 키.
    let target = edit_target(
        relation("app", "t"),
        &[from("app", "t", "code"), from("app", "t", "name")],
        &keys,
        Postgres,
    );
    assert_eq!(target.map(|target| target.key), Ok([0].into()));
}

#[test]
fn composite_keys_need_every_column() {
    let keys = [names(&["a", "b"])];
    assert_eq!(
        edit_target(
            relation("main", "t"),
            &[
                from("main", "t", "B"),
                from("main", "t", "x"),
                from("main", "t", "A")
            ],
            &keys,
            Sqlite,
        )
        .map(|target| target.key),
        Ok([2, 0].into())
    );
    assert_eq!(
        edit_target(
            relation("main", "t"),
            &[from("main", "t", "a"), from("main", "t", "x")],
            &keys,
            Sqlite,
        ),
        Err(NotEditable::KeyNotInResult {
            key: names(&["a", "b"])
        })
    );
    assert_eq!(
        edit_target(
            relation("main", "t"),
            &[from("main", "t", "a")],
            &[],
            Sqlite
        ),
        Err(NotEditable::NoKey)
    );
    // 빈 키로는 `WHERE` 없는 문장이 되므로 키로 치지 않는다.
    assert_eq!(
        edit_target(
            relation("main", "t"),
            &[from("main", "t", "a")],
            &[names(&[])],
            Sqlite
        ),
        Err(NotEditable::NoKey)
    );
    // PostgreSQL 방언은 열 이름도 글자가 같아야 한다.
    assert_eq!(
        edit_target(
            relation("app", "t"),
            &[from("app", "t", "ID")],
            &[names(&["id"])],
            Postgres,
        ),
        Err(NotEditable::KeyNotInResult {
            key: names(&["id"])
        })
    );
}

#[test]
fn reasons_read_as_sentences() {
    assert_eq!(
        NotEditable::KeyNotInResult {
            key: names(&["a", "b"])
        }
        .to_string(),
        "행을 특정할 키 열이 결과에 모두 있어야 합니다: a, b"
    );
}

/// 열 정보(`relation_details`의 열). `source`만 다르다.
fn detail(name: &str, source: Option<ColumnSource>) -> ColumnDetail {
    ColumnDetail {
        meta: column(name, Nullability::NotNull, ColumnKey::Primary),
        source,
        comment: None,
    }
}

#[test]
fn column_sources_mark_only_single_auto_key() {
    let auto = Some(ColumnSource::Identity(IdentityKind::AutoIncrement));
    let target = |columns: &[&str], key: &[&str]| {
        let origins = app_t(columns);
        let key: Box<[Box<str>]> = key.iter().map(|&name| name.into()).collect();
        edit_target(relation("app", "t"), &origins, &[key], MySql).expect("고칠 수 있다")
    };
    // 키 열이 자동 번호다. MySQL 방언은 이름의 대소문자를 가리지 않는다.
    let single = target(&["name", "id"], &["id"]);
    assert_eq!(single.auto_key, AutoKey::Unknown);
    let marked = single
        .clone()
        .with_column_sources(&[detail("ID", auto.clone()), detail("name", None)], MySql);
    assert_eq!(marked.auto_key, AutoKey::Single);
    // 자동 번호 열이 키가 아니다.
    let other = single.clone().with_column_sources(
        &[
            detail("id", Some(ColumnSource::Default("uuid()".into()))),
            detail("name", auto.clone()),
        ],
        MySql,
    );
    assert_eq!(other.auto_key, AutoKey::Unknown);
    // 다시 적으면 앞의 표시를 지운다.
    assert_eq!(
        marked
            .with_column_sources(&[detail("id", None)], MySql)
            .auto_key,
        AutoKey::Unknown
    );
    // 복합 키는 한 열이 자동 번호여도 표시하지 않는다.
    let composite = target(&["name", "id"], &["id", "name"])
        .with_column_sources(&[detail("id", auto), detail("name", None)], MySql);
    assert_eq!(composite.auto_key, AutoKey::Unknown);
}

/// 행을 복제할 때 옮기는 열(#157). 서버가 값을 정하는 열과 한 열로 된 키, 테이블 열이 아닌 식은 옮기지 않는다.
#[test]
fn duplicates_skip_server_columns_and_single_key() {
    let mut origins = app_t(&["id", "name", "stamp"]);
    origins.push(None);
    let columns = |stamp| {
        let mut columns = ["id", "name", "STAMP"]
            .map(|name| column(name, Nullability::Nullable, ColumnKey::Plain));
        columns[2].fill = stamp;
        columns
    };
    let copied = |key: &[&str], stamp| {
        let target = edit_target(relation("app", "t"), &origins, &[names(key)], MySql)
            .expect("고칠 수 있다")
            .with_fills(&columns(stamp), MySql);
        (0..5)
            .filter(|&col| target.duplicates(col))
            .collect::<Vec<_>>()
    };

    assert_eq!(copied(&["id"], ColumnFill::Client), [1, 2]);
    // MySQL 방언은 열 이름의 대소문자를 가리지 않는다.
    assert_eq!(copied(&["id"], ColumnFill::Server), [1]);
    // 여러 열로 된 키는 옮긴다. 대개 그 가운데 하나만 바꾼다.
    assert_eq!(copied(&["id", "name"], ColumnFill::Client), [0, 1, 2]);
}

/// `ClickHouse`의 결과는 고치지 않는다(#185). 서버가 출처를 알려 주지 않는다는 말보다 앞서 알린다.
#[test]
fn clickhouse_results_are_never_edited() {
    let origins = app_t(&["id"]);
    for sql in ["SELECT id FROM app.t", "SELECT 1"] {
        assert_eq!(
            edit_relation(sql, SqlDialect::ClickHouse, &origins),
            Err(NotEditable::Unsupported)
        );
    }
}

/// `DuckDB`에는 저장점이 없어, 열린 트랜잭션 안에서 실패한 저장은 앞서 실행한 문장까지 못 쓰게 만든다(#186).
#[test]
fn only_dialects_with_savepoints_save_inside_an_open_transaction() {
    use crate::transaction::{CommitMode, EditTransaction};
    for dialect in [
        SqlDialect::Postgres,
        SqlDialect::MySql,
        SqlDialect::Sqlite,
        SqlDialect::SqlServer,
        SqlDialect::ClickHouse,
        SqlDialect::DuckDb,
    ] {
        let wrap = EditTransaction::new(dialect, CommitMode::Auto);
        assert_eq!(wrap.is_some(), dialect.has_transactions(), "{dialect:?}");
        assert_eq!(
            wrap.is_some_and(|wrap| wrap.savepoint.is_some()),
            dialect.has_savepoints(),
            "{dialect:?}"
        );
    }
}
