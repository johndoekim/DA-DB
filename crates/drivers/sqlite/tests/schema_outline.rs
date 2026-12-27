//! 구조 비교에 쓸 스키마의 구조(#174).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/schema_outline.rs"]
mod schema_outline;

use common::{Db, command, connect};
use schema_outline::{Case, differences, many_tables, nothing_is_empty, read, time_reading};

const USERS: &str = "CREATE TABLE {s}.users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    email TEXT NOT NULL COLLATE NOCASE,
    \"Name\" varchar(50) DEFAULT 'x' CHECK (length(\"Name\") < 50),
    loud TEXT GENERATED ALWAYS AS (upper(email)) STORED)";

/// `{s}`는 스키마다.
const SETUP: &[&str] = &[
    USERS,
    "CREATE TABLE {s}.orders (
        no INT, id INT,
        user_id INT REFERENCES users ON DELETE CASCADE,
        total NUMERIC CONSTRAINT positive CHECK (total >= 0),
        code TEXT UNIQUE,
        PRIMARY KEY (id, no),
        UNIQUE (total, code))",
    "CREATE INDEX {s}.by_total ON orders (total DESC, lower(code), code COLLATE NOCASE) WHERE total > 0",
    "CREATE VIEW {s}.big AS SELECT o.id, u.email FROM orders o JOIN users u ON u.id = o.user_id",
    "CREATE VIEW {s}.broken AS SELECT * FROM nowhere",
    "CREATE VIRTUAL TABLE {s}.words USING fts5(body)",
];

/// `b`를 고친 뒤 달라지는 줄.
const CASES: &[Case] = &[
    (
        &[
            "DROP TABLE b.users",
            "CREATE TABLE b.users (
                id integer primary key,
                email text COLLATE RTRIM,
                \"Name\" varchar(50) DEFAULT 'y' CHECK (length(\"Name\") < 40),
                loud TEXT AS (upper(email)))",
        ],
        &[
            "- users.1 id INTEGER NOT NULL AutoIncrement",
            "- users.2 email TEXT NOT NULL COLLATE NOCASE",
            "- users.3 Name VARCHAR(50) DEFAULT 'x'",
            "- users.4 loud TEXT = upper(email) STORED",
            r#"- users Check -: CHECK (length("Name") < 50)"#,
            "+ users.1 id INTEGER NOT NULL",
            "+ users.2 email TEXT COLLATE RTRIM",
            "+ users.3 Name VARCHAR(50) DEFAULT 'y'",
            "+ users.4 loud TEXT = upper(email)",
            r#"+ users Check -: CHECK (length("Name") < 40)"#,
        ],
    ),
    (
        &[
            "DROP TABLE b.orders",
            "CREATE TABLE b.orders (
                no INT, id INT,
                user_id INT REFERENCES users (id) ON UPDATE SET NULL DEFERRABLE INITIALLY DEFERRED,
                total REAL,
                code TEXT,
                PRIMARY KEY (no, id) ON CONFLICT REPLACE) STRICT, WITHOUT ROWID",
        ],
        &[
            "- orders Table",
            "- orders.1 no INT",
            "- orders.2 id INT",
            "- orders.4 total NUMERIC",
            "- orders PrimaryKey -: PRIMARY KEY (id, no)",
            "- orders Unique -: UNIQUE (code)",
            "- orders Unique -: UNIQUE (total, code)",
            "- orders ForeignKey -: FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE",
            "- orders Check -: CHECK (total >= 0)",
            "- orders Index by_total: INDEX (total DESC, lower(code), code COLLATE NOCASE) WHERE total > 0",
            "+ orders Table DEFERRABLE INITIALLY DEFERRED, ON CONFLICT REPLACE, STRICT, WITHOUT ROWID",
            "+ orders.1 no INT NOT NULL",
            "+ orders.2 id INT NOT NULL",
            "+ orders.4 total REAL",
            "+ orders PrimaryKey -: PRIMARY KEY (no, id)",
            "+ orders ForeignKey -: FOREIGN KEY (user_id) REFERENCES users(id) ON UPDATE SET NULL",
        ],
    ),
    // 대소문자, 이름 없는 제약의 자리, 띄어 쓴 정도만 다르면 같다.
    (
        &[
            "DROP TABLE b.orders",
            "CREATE TABLE b.orders (
                no int, id int,
                user_id int, total numeric, code text,
                PRIMARY KEY (id, no),
                CHECK (total >= 0),
                FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
                UNIQUE (code),
                UNIQUE (total, code))",
            "CREATE INDEX b.by_total ON orders(total desc,lower(code),code collate nocase) where total > 0",
        ],
        &[],
    ),
    (
        &[
            "DROP INDEX b.by_total",
            "CREATE UNIQUE INDEX b.by_total ON orders (total, code)",
        ],
        &[
            "- orders Index by_total: INDEX (total DESC, lower(code), code COLLATE NOCASE) WHERE total > 0",
            "+ orders Index by_total: UNIQUE INDEX (total, code)",
        ],
    ),
    (
        &[
            "DROP VIEW b.big",
            "CREATE VIEW b.big (a, b) AS SELECT id, no FROM orders",
        ],
        &[
            "- big View AS AS SELECT o.id, u.email FROM orders o JOIN users u ON u.id = o.user_id",
            "- big.1 id INT",
            "- big.2 email TEXT",
            "+ big View AS (a, b) AS SELECT id, no FROM orders",
            "+ big.1 a INT",
            "+ big.2 b INT",
        ],
    ),
    (
        &[
            "DROP TABLE b.words",
            "CREATE VIRTUAL TABLE b.words USING fts5(body, tokenize = 'ascii')",
        ],
        &[
            "- words Table USING fts5(body)",
            "+ words Table USING fts5(body, tokenize = 'ascii')",
        ],
    ),
    (&["ALTER TABLE b.users ADD extra"], &["+ users.5 extra "]),
    (
        &["CREATE TABLE b.\"New One\" (id)"],
        &["+ New One Table", "+ New One.1 id "],
    ),
    (
        &["CREATE TRIGGER b.t AFTER INSERT ON orders BEGIN SELECT 1; END"],
        &[],
    ),
];

#[tokio::test]
async fn each_change_is_told() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    command(conn.as_mut(), "ATTACH ':memory:' AS b").await;
    for schema in ["main", "b"] {
        for sql in SETUP {
            command(conn.as_mut(), &sql.replace("{s}", schema)).await;
        }
    }
    let base = read(conn.as_mut(), "main").await;
    let same = read(conn.as_mut(), "b").await;
    assert_eq!(differences(&base, &same), [] as [&str; 0]);
    nothing_is_empty(conn.as_mut(), "main").await;

    let mut wrong = Vec::new();
    for (changes, expected) in CASES {
        command(conn.as_mut(), "BEGIN").await;
        for sql in *changes {
            command(conn.as_mut(), sql).await;
        }
        let found = differences(&base, &read(conn.as_mut(), "b").await);
        command(conn.as_mut(), "ROLLBACK").await;
        if found != *expected {
            wrong.push(format!("{changes:#?}\n{found:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
#[ignore = "측정용(#174): 테이블 1,000개의 구조를 읽는 시간(release로 돌린다)"]
async fn many_tables_timing() {
    let db = Db::new("");
    let mut conn = connect(&db.config()).await;
    command(conn.as_mut(), "BEGIN").await;
    for sql in many_tables() {
        let sql = sql.replace("{home}", "").replace("{index}", "main.");
        command(conn.as_mut(), &sql.replace("{s}", "main")).await;
    }
    command(conn.as_mut(), "COMMIT").await;
    time_reading(conn.as_mut(), "main").await;
}
