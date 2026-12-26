//! 화면에서 만들고 고친 테이블(#172).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/table_design.rs"]
mod table_design;

use common::{DATABASE, MARIADB_LATEST, MYSQL_LATEST, Server, command, connect, start};
use dadb_core::{Connection, SqlDialect};
use table_design::{Place, Types};

const TYPES: Types = Types {
    number: "int",
    text: "varchar(20)",
    longer_text: "varchar(40)",
    amount: "decimal(10, 2)",
    wider_amount: "decimal(14, 4)",
};

fn place(conn: &mut dyn Connection) -> Place<'_> {
    Place {
        conn,
        dialect: SqlDialect::MySql,
        schema: DATABASE,
    }
}

/// 열마다 다시 적지 않으면 사라지는 속성이 있는 테이블.
const SHARED: &str = "`id` bigint unsigned NOT NULL AUTO_INCREMENT PRIMARY KEY,
     `code``1` varchar(20) CHARACTER SET latin1 COLLATE latin1_bin NOT NULL DEFAULT 'it''s, ok'
         COMMENT '줄1\\n줄2 ''x'' \\\\',
     `pick` enum('NOT','NULL') DEFAULT 'NOT',
     `at` timestamp(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3),
     `plus` int GENERATED ALWAYS AS (char_length(`code``1`) + 1) VIRTUAL COMMENT '계산',
     `flags` set('a','b') DEFAULT 'a,b',
     `bits` bit(3) DEFAULT b'101',
     `half` double DEFAULT 0.5";

const MYSQL_ONLY: &str = "`made` char(36) DEFAULT (uuid()) INVISIBLE,
     `spot` point NOT NULL SRID 4326,
     `doc` json DEFAULT (json_object('a', 1)),
     KEY k ((lower(`pick`)))";

const MARIADB_ONLY: &str = "`made` char(36) DEFAULT uuid() INVISIBLE,
     `spot` point REF_SYSTEM_ID=4326 NOT NULL,
     `doc` json DEFAULT json_object('a', 1),
     `packed` text COMPRESSED DEFAULT NULL,
     `small` int DEFAULT 1 CHECK (`small` > 0)";

async fn checks(server: Server) -> [Vec<String>; 3] {
    let running = start(server).await;
    let mut conn = connect(&running.root_config().await).await;
    let own = if server.is_mariadb() {
        MARIADB_ONLY
    } else {
        MYSQL_ONLY
    };
    for sql in [
        &format!("CREATE TABLE many ({SHARED}, {own}) COMMENT = 'x'"),
        "CREATE TABLE other (id int PRIMARY KEY)",
        "CREATE TABLE gone (id int, a varchar(20), b int, PRIMARY KEY (id),
             CONSTRAINT once UNIQUE (a), CONSTRAINT plus CHECK (b > 0),
             CONSTRAINT to_other FOREIGN KEY (b) REFERENCES other (id))",
        "CREATE INDEX `By a` ON gone (a, b)",
        "CREATE VIEW seen AS SELECT 1 AS x",
        "CREATE FUNCTION f(a int) RETURNS int DETERMINISTIC RETURN a",
        "CREATE PROCEDURE act() SELECT 1",
    ] {
        command(conn.as_mut(), sql).await;
    }
    let mut place = place(conn.as_mut());
    table_design::changes_keep_other_attributes(&mut place, "many").await;
    let dropped = table_design::objects_are_renamed_and_dropped(&mut place, "gone", "seen").await;
    let [made, changed] = table_design::tables_are_made_and_changed(&mut place, &TYPES).await;
    [made, changed, dropped]
}

#[tokio::test]
async fn mysql_tables_are_made_and_changed() {
    let [made, changed, dropped] = checks(Server::MySql(MYSQL_LATEST)).await;
    assert_eq!(
        made,
        [
            "# 주문 '목록'\\\n둘째 줄",
            "id int not null key auto",
            "group int not null",
            "이름 \"a\" int = '3' # 그대로",
            "state varchar(20) = 'new' # 상태",
            "Amount decimal(10,2) not null = '0.00'",
            "note varchar(20) = 'it''s; -- x' # 지울 열",
            "check state check",
            "index by amount (Amount, state)",
            "primary (id)",
            "to Parent(Id) to_parent (group)",
            "unique (group, 이름 \"a\")"
        ]
    );
    assert_eq!(
        changed,
        [
            "# 고친 주석",
            "id int not null key auto",
            "Group 2 int not null",
            "이름 \"a\" int = '3' # 그대로",
            "state varchar(40) not null key = 'old' # 바꾼 ' 상태",
            "Amount decimal(14,4) = '0.0000'",
            "added int not null = '5' # 더한 열",
            "primary (id, state)",
            "to Parent(Id) to_parent (Group 2)",
            "unique (Group 2, 이름 \"a\")",
            "unique amount once (Amount, id)",
            "unique idx_renamed_id_added (id, added)"
        ]
    );
    assert_eq!(
        dropped,
        [
            "Constraints PRIMARY",
            "Constraints once",
            "Constraints plus",
            "Constraints to_other",
            "Indexes By a",
            "Indexes to_other",
            "Functions f",
            "Procedures act"
        ]
    );
}

#[tokio::test]
async fn mariadb_tables_are_made_and_changed() {
    let [made, changed, dropped] = checks(Server::MariaDb(MARIADB_LATEST)).await;
    assert_eq!(
        made,
        [
            "# 주문 '목록'\\\n둘째 줄",
            "id int(11) not null key auto",
            "group int(11) not null",
            "이름 \"a\" int(11) = 3 # 그대로",
            "state varchar(20) = 'new' # 상태",
            "Amount decimal(10,2) not null = 0.00",
            "note varchar(20) = 'it''s; -- x' # 지울 열",
            "check state check",
            "index by amount (Amount, state)",
            "primary (id)",
            "to Parent(Id) to_parent (group)",
            "unique (group, 이름 \"a\")"
        ]
    );
    assert_eq!(
        changed,
        [
            "# 고친 주석",
            "id int(11) not null key auto",
            "Group 2 int(11) not null",
            "이름 \"a\" int(11) = 3 # 그대로",
            "state varchar(40) not null key = 'old' # 바꾼 ' 상태",
            "Amount decimal(14,4) = 0.0000",
            "added int(11) not null = 5 # 더한 열",
            "primary (id, state)",
            "to Parent(Id) to_parent (Group 2)",
            "unique (Group 2, 이름 \"a\")",
            "unique amount once (Amount, id)",
            "unique idx_renamed_id_added (id, added)"
        ]
    );
    assert_eq!(
        dropped,
        [
            "Constraints PRIMARY",
            "Constraints once",
            "Constraints plus",
            "Constraints to_other",
            "Indexes By a",
            "Indexes to_other",
            "Functions f",
            "Procedures act"
        ]
    );
}
