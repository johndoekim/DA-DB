//! 구조 비교에 쓸 스키마의 구조(#174)와 정리한 SQL(#162), 실행 계획(#163).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/format_samples.rs"]
mod format_samples;
#[allow(dead_code, reason = "드라이버마다 쓰는 도우미가 다르다")]
#[path = "../../../core/tests/common/plans.rs"]
mod plans;
#[path = "../../../core/tests/common/schema_outline.rs"]
mod schema_outline;

use dadb_core::{PlanMode, QueryError, SqlDialect, TransactionStatus, Value};

use common::{Db, all_rows, command, connect, run, run_all, single};
use plans::{JOINED, SETUP, check_shape, explain, plan, step};
use schema_outline::{Case, differences, many_tables, nothing_is_empty, read, time_reading};

const DIALECT: SqlDialect = SqlDialect::DuckDb;

/// `{s}`는 스키마다.
const TABLES: &[&str] = &[
    "CREATE TABLE {s}.users(id INTEGER PRIMARY KEY, email VARCHAR NOT NULL COLLATE nocase, \
     \"Name\" VARCHAR DEFAULT 'x' CHECK (length(\"Name\") < 50), loud VARCHAR AS (upper(email)))",
    "CREATE TABLE {s}.orders(no INTEGER, id INTEGER, user_id INTEGER REFERENCES {s}.users(id), \
     total DECIMAL(12, 2), code VARCHAR UNIQUE, PRIMARY KEY (id, no), UNIQUE (total, code))",
    "CREATE INDEX by_total ON {s}.orders(total, lower(code))",
    "CREATE VIEW {s}.big AS SELECT o.id, u.email FROM {s}.orders o JOIN {s}.users u ON u.id = o.user_id",
    "COMMENT ON TABLE {s}.users IS '사람'",
];

/// `b`를 고친 뒤 달라지는 줄의 앞부분.
const CASES: &[Case] = &[
    (
        &[
            "COMMENT ON TABLE b.users IS '사용자'",
            "ALTER TABLE b.orders ADD COLUMN extra INTEGER DEFAULT 3",
        ],
        &[
            "- users Table # 사람",
            "+ orders.6 extra INTEGER DEFAULT 3",
            "+ users Table # 사용자",
        ],
    ),
    (
        &[
            "DROP INDEX b.by_total",
            "CREATE UNIQUE INDEX by_total ON b.orders(total, code)",
        ],
        &[
            "- orders Index by_total: INDEX (total, (lower(code)))",
            "+ orders Index by_total: UNIQUE INDEX (total, code)",
        ],
    ),
    (
        &["CREATE OR REPLACE VIEW b.big AS SELECT id AS a FROM b.orders"],
        &[
            "- big View AS AS SELECT o.id, u.email FROM (orders AS o INNER JOIN users AS u ON ((u.id = o.user_id)))",
            "- big.1 id INTEGER",
            "- big.2 email VARCHAR",
            "+ big View AS AS SELECT id AS a FROM orders",
            "+ big.1 a INTEGER",
        ],
    ),
    (
        &["CREATE TABLE b.\"New One\"(id UUID)"],
        &["+ New One Table", "+ New One.1 id UUID"],
    ),
    (&["CREATE SEQUENCE b.ids"], &[]),
];

#[tokio::test]
async fn each_change_is_told() {
    let db = Db::new("CREATE SCHEMA a; CREATE SCHEMA b").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    for schema in ["a", "b"] {
        for sql in TABLES {
            run(conn, &sql.replace("{s}", schema)).await.unwrap();
        }
    }
    let base = read(conn, "a").await;
    let same = read(conn, "b").await;
    assert_eq!(differences(&base, &same), [""; 0]);
    nothing_is_empty(conn, "a").await;
    let lines = schema_outline::lines(&base);
    println!("{lines:#?}");
    for expected in [
        "users.2 email VARCHAR NOT NULL COLLATE nocase",
        "users.3 Name VARCHAR DEFAULT 'x'",
        "orders PrimaryKey -: PRIMARY KEY (id, no)",
        "orders ForeignKey -: FOREIGN KEY (user_id) REFERENCES users(id)",
    ] {
        assert!(
            lines.iter().any(|line| line == expected),
            "{expected}: {lines:#?}"
        );
    }

    let mut wrong = Vec::new();
    for (changes, expected) in CASES {
        run(conn, "BEGIN").await.unwrap();
        for sql in *changes {
            run(conn, sql)
                .await
                .unwrap_or_else(|err| panic!("{err}: {sql}"));
        }
        let found = differences(&base, &read(conn, "b").await);
        run(conn, "ROLLBACK").await.unwrap();
        if found != *expected {
            wrong.push(format!("{changes:#?}\n{found:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
#[ignore = "측정용(#174): 테이블 1,000개의 구조를 읽는 시간(release로 돌린다)"]
async fn many_tables_timing() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    run(conn, "BEGIN").await.unwrap();
    for sql in many_tables() {
        let sql = sql.replace("{home}", "").replace("{index}", "");
        run(conn, &sql.replace("{s}", "main")).await.unwrap();
    }
    run(conn, "COMMIT").await.unwrap();
    time_reading(conn, "main").await;
}

/// 정리한 SQL은 처음 글과 같은 결과를 낸다.
#[tokio::test]
async fn formatted_sql_gives_the_same_rows() {
    let db = Db::new("").await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    for sql in format_samples::SETUP {
        run(conn, sql)
            .await
            .unwrap_or_else(|err| panic!("{err}: {sql}"));
    }
    let extra = [
        "from fmt_t select id,amount//2 as half,id**2 where id>0 order by all",
        "select*exclude(amount)from fmt_t order by id",
        "select name,count(*)filter(where id>1)as n from fmt_t group by all having n>=0 order by all",
        "select id,[id,id+1][1]as a,{'x':id}.x as b,map{'k':id}['k']as c,id::varchar||'!'as d from fmt_t order by id",
        "select list_transform([1,2,3],lambda x:x+1)as l,[x*2 for x in[1,2,3]if x>1]as m",
        "select id,row_number()over(partition by name order by id)as r from fmt_t qualify r=1 order by id",
        "with t as materialized(select 1 as a union all by name select 2 as a)select*from t order by a",
        "select*from fmt_t t asof join fmt_u u on t.id>=u.t_id order by all",
        "select $$a 'b' ; -- c$$as q,e'x\\ny'as w,1_000 as n",
    ];
    for (before, after) in format_samples::pairs(DIALECT, &extra) {
        assert_eq!(
            all_rows(conn, &after).await,
            all_rows(conn, &before).await,
            "{after}"
        );
    }
}

fn plan_db() -> String {
    SETUP.join(";")
}

#[tokio::test]
async fn steps_of_a_joined_statement() {
    let db = Db::new(&plan_db()).await;
    let mut conn = connect(&db.config()).await;
    for mode in [PlanMode::Estimate, PlanMode::Measure] {
        let plan = plan(conn.as_mut(), JOINED, mode, DIALECT).await;
        check_shape(&plan);
        step(&plan, "HASH_JOIN");
        step(&plan, "ORDER_BY");
        assert!(step(&plan, "plan_order").rows.is_some());
        let analyzed = mode == PlanMode::Measure;
        assert_eq!(plan.nodes[0].actual_rows.is_some(), analyzed);
        assert_eq!(plan.share_of.is_some(), analyzed);
        if analyzed {
            assert_eq!(plan.nodes[0].actual_rows, Some(2.0));
        }
    }
}

#[tokio::test]
async fn an_estimate_is_not_run_and_an_analysis_is() {
    let db = Db::new(&plan_db()).await;
    let mut conn = connect(&db.config()).await;
    let conn = conn.as_mut();
    let count = "SELECT count(*) FROM plan_order";
    let before = single(conn, count).await;
    explain(conn, "DELETE FROM plan_order", PlanMode::Estimate)
        .await
        .unwrap();
    assert_eq!(single(conn, count).await, before);

    // 위치는 사용자의 SQL에서 센 것이다.
    let err = explain(conn, "SELECT nope FROM plan_order", PlanMode::Estimate)
        .await
        .unwrap_err();
    let QueryError::Server(err) = err else {
        panic!("{err:?}");
    };
    assert_eq!(err.position, Some(8), "{err:?}");

    command(conn, "BEGIN").await;
    explain(conn, "DELETE FROM plan_order", PlanMode::Measure)
        .await
        .unwrap();
    assert_eq!(single(conn, count).await, Value::Int(0));
    assert_eq!(
        conn.transaction_watch().get(),
        TransactionStatus::InTransaction
    );
    command(conn, "ROLLBACK").await;
    assert_eq!(single(conn, count).await, before);
    run_all(conn, "SELECT 1").await;
}
