//! 구조 비교에 쓸 스키마의 구조(#174).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/schema_outline.rs"]
mod schema_outline;

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, start};
use dadb_core::Connection;
use schema_outline::{Case, differences, many_tables, nothing_is_empty, read, time_reading};

/// 두 서버에 같은 문장. `{s}`는 데이터베이스다.
const SETUP: &[&str] = &[
    "CREATE TABLE {s}.users (
        id bigint unsigned AUTO_INCREMENT PRIMARY KEY,
        email varchar(100) NOT NULL COMMENT '주소',
        `Name` varchar(50) CHARACTER SET latin1 DEFAULT 'uuid()',
        kind enum('a', 'b''c') DEFAULT 'a',
        made timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3),
        token varchar(40) DEFAULT (uuid()),
        loud varchar(100) GENERATED ALWAYS AS (upper(email)) STORED,
        small varchar(100) GENERATED ALWAYS AS (lower(email)) VIRTUAL) COMMENT '사용자'",
    "CREATE TABLE {s}.orders (
        id int PRIMARY KEY,
        user_id bigint unsigned,
        total decimal(10, 2),
        note text,
        CONSTRAINT one_note UNIQUE (note(20), total),
        KEY by_total (total DESC, user_id),
        FULLTEXT KEY words (note),
        CONSTRAINT positive CHECK (total >= 0),
        CONSTRAINT to_user FOREIGN KEY (user_id) REFERENCES {s}.users (id) ON DELETE CASCADE)",
    "CREATE TABLE {s}.logs (id int, at date, KEY by_at (at)) ENGINE = MyISAM",
    "CREATE VIEW {s}.big AS SELECT o.id, u.email FROM {s}.orders o JOIN {s}.users u ON u.id = o.user_id",
];

/// 두 서버의 결과가 같은 것.
const CASES: &[Case] = &[
    (
        &["ALTER TABLE b.users MODIFY email varchar(80) NOT NULL COMMENT '주소'"],
        &[
            "- big.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "- users.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ big.2 email varchar(80) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ users.2 email varchar(80) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY email varchar(100) COMMENT '주소'"],
        &[
            "- big.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "- users.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ big.2 email varchar(100) COLLATE utf8mb4_unicode_ci # 주소",
            "+ users.2 email varchar(100) COLLATE utf8mb4_unicode_ci # 주소",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY email varchar(100) NOT NULL"],
        &[
            "- big.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "- users.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ big.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci",
            "+ users.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci",
        ],
    ),
    (
        &["ALTER TABLE b.users COMMENT = ''"],
        &[
            "- users Table ENGINE = InnoDB # 사용자",
            "+ users Table ENGINE = InnoDB",
        ],
    ),
    (
        &["ALTER TABLE b.users ADD spot point NOT NULL, ADD SPATIAL KEY by_spot (spot)"],
        &[
            "+ users.9 spot point NOT NULL",
            "+ users Index by_spot: SPATIAL KEY (spot)",
        ],
    ),
    (
        &["ALTER TABLE b.orders DROP PRIMARY KEY, ADD PRIMARY KEY (id, total)"],
        &[
            "- orders.3 total decimal(10,2)",
            "- orders PrimaryKey -: PRIMARY KEY (id)",
            "+ orders.3 total decimal(10,2) NOT NULL",
            "+ orders PrimaryKey -: PRIMARY KEY (id, total)",
        ],
    ),
    (
        &["ALTER TABLE b.orders DROP KEY one_note, ADD UNIQUE KEY one_note (note(30), total)"],
        &[
            "- orders Unique one_note: UNIQUE KEY (note(20), total)",
            "+ orders Unique one_note: UNIQUE KEY (note(30), total)",
        ],
    ),
    (
        &[
            "ALTER TABLE b.orders DROP KEY by_total, ADD KEY by_total (total, user_id) COMMENT 'it''s'",
        ],
        &[
            "- orders Index by_total: KEY (total DESC, user_id)",
            "+ orders Index by_total: KEY (total, user_id) COMMENT 'it''s'",
        ],
    ),
    (
        &["ALTER TABLE b.orders DROP KEY words, ADD KEY words (note(5))"],
        &[
            "- orders Index words: FULLTEXT KEY (note)",
            "+ orders Index words: KEY (note(5))",
        ],
    ),
    (
        &["ALTER TABLE b.orders RENAME KEY by_total TO by_sum"],
        &[
            "- orders Index by_total: KEY (total DESC, user_id)",
            "+ orders Index by_sum: KEY (total DESC, user_id)",
        ],
    ),
    (
        &[
            "ALTER TABLE b.orders DROP FOREIGN KEY to_user",
            "ALTER TABLE b.orders ADD CONSTRAINT to_user FOREIGN KEY (user_id) REFERENCES a.users (id) ON UPDATE SET NULL",
        ],
        &[
            "- orders ForeignKey to_user: FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE",
            "+ orders ForeignKey to_user: FOREIGN KEY (user_id) REFERENCES a.users(id) ON UPDATE SET NULL",
        ],
    ),
    (
        &[
            "ALTER TABLE b.orders DROP CONSTRAINT positive, ADD CONSTRAINT positive CHECK (total > 1)",
        ],
        &[
            "- orders Check positive: CHECK (`total` >= 0)",
            "+ orders Check positive: CHECK (`total` > 1)",
        ],
    ),
    (
        &["ALTER TABLE b.logs ENGINE = InnoDB"],
        &[
            "- logs Table ENGINE = MyISAM",
            "+ logs Table ENGINE = InnoDB",
        ],
    ),
    (
        &["ALTER TABLE b.logs ROW_FORMAT = FIXED"],
        &[
            "- logs Table ENGINE = MyISAM",
            "+ logs Table ENGINE = MyISAM, row_format=FIXED",
        ],
    ),
    (
        &["ALTER TABLE b.logs ENGINE = InnoDB PARTITION BY HASH (id) PARTITIONS 2"],
        &[
            "- logs Table ENGINE = MyISAM",
            "+ logs Table ENGINE = InnoDB, partitioned",
        ],
    ),
    // 적지 않은 규칙과 `RESTRICT`, `NO ACTION`은 같은 동작이다.
    (
        &[
            "ALTER TABLE b.orders DROP FOREIGN KEY to_user",
            "ALTER TABLE b.orders ADD CONSTRAINT to_user FOREIGN KEY (user_id) REFERENCES b.users (id) ON DELETE CASCADE ON UPDATE RESTRICT",
        ],
        &[],
    ),
    (
        &["CREATE TRIGGER b.t BEFORE INSERT ON b.orders FOR EACH ROW SET NEW.id = 1"],
        &[],
    ),
];

const MYSQL_CASES: &[Case] = &[
    (
        &["ALTER TABLE b.users MODIFY `Name` varchar(50) CHARACTER SET latin1 DEFAULT (uuid())"],
        &[
            "- users.3 Name varchar(50) DEFAULT uuid() COLLATE latin1_swedish_ci",
            "+ users.3 Name varchar(50) DEFAULT (uuid()) COLLATE latin1_swedish_ci",
        ],
    ),
    (
        &[
            "ALTER TABLE b.users MODIFY `Name` varchar(50) CHARACTER SET latin1 COLLATE latin1_bin DEFAULT 'uuid()'",
        ],
        &[
            "- users.3 Name varchar(50) DEFAULT uuid() COLLATE latin1_swedish_ci",
            "+ users.3 Name varchar(50) DEFAULT uuid() COLLATE latin1_bin",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY kind enum('a', 'B''c') DEFAULT 'a'"],
        &[
            "- users.4 kind enum('a','b''c') DEFAULT a COLLATE utf8mb4_unicode_ci",
            "+ users.4 kind enum('a','B''c') DEFAULT a COLLATE utf8mb4_unicode_ci",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY made timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3)"],
        &[
            "- users.5 made timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3)",
            "+ users.5 made timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3)",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY id bigint unsigned NOT NULL"],
        &[
            "- users.1 id bigint unsigned NOT NULL AutoIncrement",
            "+ users.1 id bigint unsigned NOT NULL",
        ],
    ),
    (
        &[
            "ALTER TABLE b.users DROP loud, ADD loud varchar(100) GENERATED ALWAYS AS (upper(email)) VIRTUAL AFTER token",
        ],
        &[
            "- users.7 loud varchar(100) = upper(`email`) STORED COLLATE utf8mb4_unicode_ci",
            "+ users.7 loud varchar(100) = upper(`email`) COLLATE utf8mb4_unicode_ci",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY token varchar(40) DEFAULT (uuid()) AFTER id"],
        &[
            "- users.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "- users.3 Name varchar(50) DEFAULT uuid() COLLATE latin1_swedish_ci",
            "- users.4 kind enum('a','b''c') DEFAULT a COLLATE utf8mb4_unicode_ci",
            "- users.5 made timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3)",
            "- users.6 token varchar(40) DEFAULT (uuid()) COLLATE utf8mb4_unicode_ci",
            "+ users.2 token varchar(40) DEFAULT (uuid()) COLLATE utf8mb4_unicode_ci",
            "+ users.3 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ users.4 Name varchar(50) DEFAULT uuid() COLLATE latin1_swedish_ci",
            "+ users.5 kind enum('a','b''c') DEFAULT a COLLATE utf8mb4_unicode_ci",
            "+ users.6 made timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3)",
        ],
    ),
    (
        &[
            "ALTER SQL SECURITY INVOKER VIEW b.big AS SELECT id FROM b.orders WHERE id > 1 WITH LOCAL CHECK OPTION",
        ],
        &[
            "- big View AS select `o`.`id` AS `id`,`u`.`email` AS `email` from (`orders` `o` join `users` `u` on((`u`.`id` = `o`.`user_id`)))",
            "- big.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ big View SQL SECURITY INVOKER, WITH LOCAL CHECK OPTION AS select `orders`.`id` AS `id` from `orders` where (`orders`.`id` > 1)",
        ],
    ),
    (
        &["CREATE TABLE b.`New One` (id int)"],
        &["+ New One Table ENGINE = InnoDB", "+ New One.1 id int"],
    ),
    (
        &["ALTER TABLE b.orders ALTER INDEX by_total INVISIBLE"],
        &[
            "- orders Index by_total: KEY (total DESC, user_id)",
            "+ orders Index by_total: KEY (total DESC, user_id) INVISIBLE",
        ],
    ),
    (
        &["ALTER TABLE b.orders ALTER CHECK positive NOT ENFORCED"],
        &[
            "- orders Check positive: CHECK (`total` >= 0)",
            "+ orders Check positive: CHECK (`total` >= 0) NOT ENFORCED",
        ],
    ),
    (
        &["ALTER TABLE b.orders ADD KEY by_length ((char_length(note)) DESC)"],
        &["+ orders Index by_length: KEY ((char_length(`note`)) DESC)"],
    ),
    (
        &["ALTER TABLE b.users ALTER COLUMN kind SET INVISIBLE"],
        &[
            "- users.4 kind enum('a','b''c') DEFAULT a COLLATE utf8mb4_unicode_ci",
            "+ users.4 kind enum('a','b''c') DEFAULT a COLLATE utf8mb4_unicode_ci INVISIBLE",
        ],
    ),
    (
        &["ALTER TABLE b.users ADD spot point SRID 4326"],
        &["+ users.9 spot point SRID 4326"],
    ),
];

const MARIADB_CASES: &[Case] = &[
    (
        &["ALTER TABLE b.users MODIFY `Name` varchar(50) CHARACTER SET latin1 DEFAULT (uuid())"],
        &[
            "- users.3 Name varchar(50) DEFAULT 'uuid()' COLLATE latin1_swedish_ci",
            "+ users.3 Name varchar(50) DEFAULT uuid() COLLATE latin1_swedish_ci",
        ],
    ),
    (
        &[
            "ALTER TABLE b.users MODIFY `Name` varchar(50) CHARACTER SET latin1 COLLATE latin1_bin DEFAULT 'uuid()'",
        ],
        &[
            "- users.3 Name varchar(50) DEFAULT 'uuid()' COLLATE latin1_swedish_ci",
            "+ users.3 Name varchar(50) DEFAULT 'uuid()' COLLATE latin1_bin",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY kind enum('a', 'B''c') DEFAULT 'a'"],
        &[
            "- users.4 kind enum('a','b''c') DEFAULT 'a' COLLATE utf8mb4_unicode_ci",
            "+ users.4 kind enum('a','B''c') DEFAULT 'a' COLLATE utf8mb4_unicode_ci",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY made timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3)"],
        &[
            "- users.5 made timestamp(3) NOT NULL DEFAULT current_timestamp(3) ON UPDATE CURRENT_TIMESTAMP(3)",
            "+ users.5 made timestamp(3) NOT NULL DEFAULT current_timestamp(3)",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY id bigint unsigned NOT NULL"],
        &[
            "- users.1 id bigint(20) unsigned NOT NULL AutoIncrement",
            "+ users.1 id bigint(20) unsigned NOT NULL",
        ],
    ),
    (
        &[
            "ALTER TABLE b.users DROP loud, ADD loud varchar(100) GENERATED ALWAYS AS (upper(email)) VIRTUAL AFTER token",
        ],
        &[
            "- users.7 loud varchar(100) = ucase(`email`) STORED COLLATE utf8mb4_unicode_ci",
            "+ users.7 loud varchar(100) = ucase(`email`) COLLATE utf8mb4_unicode_ci",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY token varchar(40) DEFAULT (uuid()) AFTER id"],
        &[
            "- users.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "- users.3 Name varchar(50) DEFAULT 'uuid()' COLLATE latin1_swedish_ci",
            "- users.4 kind enum('a','b''c') DEFAULT 'a' COLLATE utf8mb4_unicode_ci",
            "- users.5 made timestamp(3) NOT NULL DEFAULT current_timestamp(3) ON UPDATE CURRENT_TIMESTAMP(3)",
            "- users.6 token varchar(40) DEFAULT uuid() COLLATE utf8mb4_unicode_ci",
            "+ users.2 token varchar(40) DEFAULT uuid() COLLATE utf8mb4_unicode_ci",
            "+ users.3 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ users.4 Name varchar(50) DEFAULT 'uuid()' COLLATE latin1_swedish_ci",
            "+ users.5 kind enum('a','b''c') DEFAULT 'a' COLLATE utf8mb4_unicode_ci",
            "+ users.6 made timestamp(3) NOT NULL DEFAULT current_timestamp(3) ON UPDATE CURRENT_TIMESTAMP(3)",
        ],
    ),
    (
        &[
            "ALTER SQL SECURITY INVOKER VIEW b.big AS SELECT id FROM b.orders WHERE id > 1 WITH LOCAL CHECK OPTION",
        ],
        &[
            "- big View AS select `o`.`id` AS `id`,`u`.`email` AS `email` from (`orders` `o` join `users` `u` on(`u`.`id` = `o`.`user_id`))",
            "- big.2 email varchar(100) NOT NULL COLLATE utf8mb4_unicode_ci # 주소",
            "+ big View SQL SECURITY INVOKER, WITH LOCAL CHECK OPTION AS select `orders`.`id` AS `id` from `orders` where `orders`.`id` > 1",
        ],
    ),
    (
        &["CREATE TABLE b.`New One` (id int)"],
        &["+ New One Table ENGINE = InnoDB", "+ New One.1 id int(11)"],
    ),
    (
        &["ALTER TABLE b.orders ALTER INDEX by_total IGNORED"],
        &[
            "- orders Index by_total: KEY (total DESC, user_id)",
            "+ orders Index by_total: KEY (total DESC, user_id) IGNORED",
        ],
    ),
    (
        &["ALTER TABLE b.users MODIFY kind enum('a', 'b''c') INVISIBLE DEFAULT 'a'"],
        &[
            "- users.4 kind enum('a','b''c') DEFAULT 'a' COLLATE utf8mb4_unicode_ci",
            "+ users.4 kind enum('a','b''c') DEFAULT 'a' COLLATE utf8mb4_unicode_ci INVISIBLE",
        ],
    ),
    (
        &["ALTER TABLE b.logs ADD SYSTEM VERSIONING"],
        &[
            "- logs Table ENGINE = MyISAM",
            "+ logs Table ENGINE = MyISAM, WITH SYSTEM VERSIONING",
        ],
    ),
    (&["CREATE SEQUENCE b.numbers"], &[]),
];

async fn create(conn: &mut dyn Connection, schema: &str) {
    command(conn, &format!("DROP DATABASE IF EXISTS {schema}")).await;
    // 기본 정렬 규칙은 서버마다 다르다.
    let collation = "CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci";
    command(conn, &format!("CREATE DATABASE {schema} {collation}")).await;
    for sql in SETUP {
        command(conn, &sql.replace("{s}", schema)).await;
    }
}

async fn each_change_is_told(server: Server, own: &[Case]) {
    let running = start(server).await;
    let mut conn = connect(&running.root_config().await).await;
    // 외래 키가 가리키는 열도 고쳐 본다.
    command(conn.as_mut(), "SET foreign_key_checks = 0").await;
    for schema in ["a", "b", "`It's A`"] {
        create(conn.as_mut(), schema).await;
    }
    let base = read(conn.as_mut(), "a").await;
    let same = read(conn.as_mut(), "b").await;
    assert_eq!(differences(&base, &same), [] as [&str; 0]);
    let quoted = read(conn.as_mut(), "It's A").await;
    assert_eq!(differences(&base, &quoted), [] as [&str; 0]);
    nothing_is_empty(conn.as_mut(), "a").await;

    let mut wrong = Vec::new();
    for (changes, expected) in CASES.iter().chain(own) {
        create(conn.as_mut(), "b").await;
        for sql in *changes {
            command(conn.as_mut(), sql).await;
        }
        let found = differences(&base, &read(conn.as_mut(), "b").await);
        if found != *expected {
            wrong.push(format!("{changes:#?}\n{found:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql() {
    each_change_is_told(Server::MySql(MYSQL_LATEST), MYSQL_CASES).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb() {
    each_change_is_told(Server::MariaDb(MARIADB_LATEST), MARIADB_CASES).await;
}

async fn time(server: Server) {
    let running = start(server).await;
    let mut conn = connect(&running.root_config().await).await;
    command(conn.as_mut(), "CREATE DATABASE a").await;
    for sql in many_tables() {
        let sql = sql.replace("{home}", "a.").replace("{index}", "");
        command(conn.as_mut(), &sql.replace("{s}", "a")).await;
    }
    time_reading(conn.as_mut(), "a").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용(#174): 테이블 1,000개의 구조를 읽는 시간(release로 돌린다)"]
async fn mysql_timing() {
    time(Server::MySql(MYSQL_LATEST)).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "측정용(#174): 테이블 1,000개의 구조를 읽는 시간(release로 돌린다)"]
async fn mariadb_timing() {
    time(Server::MariaDb(MARIADB_LATEST)).await;
}
