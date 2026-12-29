//! 셀 편집(#77): 결과 열의 출처, 바꾸는 SQL, 저장을 감싸는 문장, 넣은 행 다시 읽기. 화면이 밟는 차례 그대로 본다: 문장은 에디터
//! 연결이 실행하고, 출처와 키는 트리 연결이 읽는다.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/make_sql.rs"]
mod make_sql;
#[path = "../../../core/tests/common/parameters.rs"]
mod parameters;

use dadb_core::{
    ColumnInfo, CommandOutcome, CommitMode, Connection, ConnectionPurpose, EditTarget,
    EditTransaction, Execution, FixedOffset, NotEditable, ObjectGroup, ObjectScope, OriginName,
    Password, QueryError, Reread, RowChange, Sameness, SqlDialect, TransactionStatus, Value,
    edit_relation, edit_target, row_keys, sameness,
};

use common::{
    CHUNK, MAIN, NetConfig as _, Running, all_results, command, connect, rows, scalar, start,
};

const MS: SqlDialect = SqlDialect::SqlServer;
const ZONE: FixedOffset = FixedOffset::UTC;

/// 에디터와 트리.
struct Connections {
    editor: Box<dyn Connection>,
    tree: Box<dyn Connection>,
}

async fn connections(running: &Running, (user, password): (&str, &str)) -> Connections {
    let mut config = running.config().await;
    config.net().database = "edit".into();
    config.net().user = user.into();
    config.net().password = Password::new(password);
    let editor = connect(&config).await;
    config.purpose = ConnectionPurpose::Catalog;
    Connections {
        editor,
        tree: connect(&config).await,
    }
}

impl Connections {
    async fn setup(&mut self, batches: &[&str]) {
        for sql in batches {
            command(self.editor.as_mut(), sql).await;
        }
    }

    /// 문장을 실행해 결과 열과 모든 행을 받는다.
    async fn run(&mut self, sql: &str) -> (Vec<ColumnInfo>, Vec<Vec<Value>>) {
        let Execution::Rows(mut stream) = self.editor.execute(sql).await.expect("실행해야 한다")
        else {
            panic!("열이 있는 결과여야 한다: {sql}");
        };
        let columns = stream.columns().to_vec();
        let rows = common::remaining_rows(stream.as_mut())
            .await
            .expect("행을 받는다");
        (columns, rows)
    }

    async fn origins(&mut self, sql: &str) -> Vec<Option<OriginName>> {
        let (columns, _) = self.run(sql).await;
        self.tree
            .column_origins(&columns)
            .await
            .expect("출처를 찾는다")
    }

    /// 문장의 결과를 고칠 대상과 행들.
    async fn target(&mut self, sql: &str) -> (Result<EditTarget, NotEditable>, Vec<Vec<Value>>) {
        let (columns, rows) = self.run(sql).await;
        (self.target_of(sql, &columns).await, rows)
    }

    /// 이미 받은 결과를 고칠 대상.
    async fn target_of(
        &mut self,
        sql: &str,
        columns: &[ColumnInfo],
    ) -> Result<EditTarget, NotEditable> {
        let origins = self
            .tree
            .column_origins(columns)
            .await
            .expect("출처를 찾는다");
        let relation = edit_relation(sql, MS, &origins)?;
        let scope = ObjectScope::Relation {
            schema: &relation.schema,
            relation: &relation.relation,
        };
        let constraints = self
            .tree
            .objects(scope, ObjectGroup::Constraints)
            .await
            .expect("제약을 읽는다");
        let table = self
            .tree
            .columns(&relation.schema, &relation.relation)
            .await
            .expect("열을 읽는다");
        let details = self
            .tree
            .relation_details(&relation.schema, &relation.relation)
            .await
            .expect("관계 정보를 읽는다")
            .expect("테이블이 있다");
        edit_target(relation, &origins, &row_keys(&table, &constraints), MS)
            .map(|target| target.with_column_sources(&details.columns, MS))
    }

    async fn editable(&mut self, sql: &str) -> (EditTarget, Vec<Vec<Value>>) {
        let (target, rows) = self.target(sql).await;
        (
            target.unwrap_or_else(|reason| panic!("{sql}: {reason}")),
            rows,
        )
    }

    /// 새 행을 넣고 다시 읽는다.
    async fn insert(&mut self, target: &EditTarget, values: &[(usize, &Value)]) -> Inserted {
        let sql = target
            .insert_row_sql(values, MS, &ZONE)
            .expect("넣는 문장을 만든다");
        let affected = command(self.editor.as_mut(), &sql.insert).await;
        let Reread::Select(select) = sql.reread else {
            return Inserted {
                affected,
                rows: None,
            };
        };
        Inserted {
            affected,
            rows: Some(rows(self.editor.as_mut(), &select).await),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Inserted {
    affected: Option<u64>,
    /// 다시 읽은 행. 다시 읽을 수 없는 키면 `None`이다.
    rows: Option<Vec<Vec<Value>>>,
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "기대값 배열에서 출처 없음(`None`)과 나란히 쓴다"
)]
fn origin(relation: &str, column: &str) -> Option<OriginName> {
    Some(OriginName::new("app", relation, column).in_database("edit"))
}

#[tokio::test]
async fn results_are_edited() {
    checks(MAIN).await;
}

#[tokio::test]
#[ignore = "다른 버전(릴리스 전에 돌린다)"]
async fn results_are_edited_on_other_versions() {
    for tag in ["2017-latest", "2019-latest", "2025-latest"] {
        checks(tag).await;
    }
}

async fn checks(tag: &str) {
    let running = start(tag).await;
    let mut master = connect(&running.config().await).await;
    // 서버와 정렬 규칙이 다른 DB에서 본다. 서버의 시스템 함수가 주는 이름과 DB의 이름을 바로 견주면 에러가 난다.
    for sql in [
        "CREATE DATABASE edit COLLATE Latin1_General_100_CI_AS",
        "CREATE DATABASE other",
    ] {
        command(master.as_mut(), sql).await;
    }
    let mut both = connections(&running, ("sa", common::PASSWORD)).await;
    both.setup(SEED).await;
    columns_know_their_table(&mut both).await;
    other_databases_are_not_edited(&mut both).await;
    // 연결된 서버에 쓰는 공급자가 버전마다 다르다. 판정은 버전을 타지 않는다.
    if tag == MAIN {
        linked_servers_are_not_edited(&mut both).await;
    }
    cannot_be_edited(&mut both).await;
    every_type_is_found_by_key(&mut both).await;
    every_float_is_found(&mut both).await;
    inserted_rows_are_read_back(&mut both).await;
    both.setup(MADE).await;
    make_sql::made_sql_hits_its_rows(both.editor.as_mut(), MS, "app").await;
    parameters::bound_values_come_back(both.editor.as_mut(), MS).await;
    saves_are_wrapped(&mut both).await;
    failed_save_under_xact_abort(&mut both).await;
    uncommitted_changes_do_not_block(&mut both).await;
    let mut other = connections(&running, ("sa", common::PASSWORD)).await;
    current_values_are_compared(&mut both, &mut other).await;
    limited_login_can_edit(tag, &running, &mut both).await;
}

const SEED: &[&str] = &[
    "CREATE SCHEMA app",
    "CREATE TABLE app.t (id int PRIMARY KEY, name nvarchar(20), [Mixed ]] Case] int, twice AS (id * 2))",
    "CREATE TABLE app.u (id int, t_id int)",
    "CREATE TABLE app.bare (id int)",
    "CREATE TABLE dbo.plain (id int PRIMARY KEY)",
    "INSERT INTO app.t VALUES (1, N'a', 2), (2, N'b', 3)",
    "INSERT INTO app.u VALUES (10, 1)",
    "INSERT INTO dbo.plain VALUES (1)",
    "CREATE VIEW app.v AS SELECT id, name FROM app.t",
    "CREATE SYNONYM app.s FOR app.t",
    "CREATE PROCEDURE app.p AS SELECT * FROM app.t",
    "CREATE TABLE app.versions (id int PRIMARY KEY, v int,
        f datetime2 GENERATED ALWAYS AS ROW START, t datetime2 GENERATED ALWAYS AS ROW END,
        PERIOD FOR SYSTEM_TIME (f, t)) WITH (SYSTEM_VERSIONING = ON)",
];

/// 만든 SQL(#164)이 듣는 테이블.
const MADE: &[&str] = &[
    "CREATE TABLE app.made (id int IDENTITY PRIMARY KEY, [이름] nvarchar(20),
        [unit price] decimal(10, 1), twice AS ([unit price] * 2))",
    "CREATE TABLE app.made_line (order_id int, line int, note nvarchar(20),
        PRIMARY KEY (order_id, line))",
    "CREATE TABLE app.made_code (code nvarchar(20) PRIMARY KEY)",
];

async fn columns_know_their_table(both: &mut Connections) {
    assert_eq!(
        both.origins(
            "SELECT x.id, x.name AS n, x.[Mixed ]] Case], x.id + 1, COUNT(*) OVER (), 'k', \
             (SELECT MAX(id) FROM app.u), x.twice FROM app.t x"
        )
        .await,
        [
            origin("t", "id"),
            origin("t", "name"),
            origin("t", "Mixed ] Case"),
            None,
            None,
            None,
            None,
            origin("t", "twice"),
        ]
    );
    // 서버는 키를 숨긴 열로 더해 설명한다. 순서가 밀리면 안 된다.
    assert_eq!(
        both.origins("SELECT name, [Mixed ]] Case] FROM app.t ORDER BY id")
            .await,
        [origin("t", "name"), origin("t", "Mixed ] Case")]
    );
    // 스키마 없이 적은 이름, 줄과 주석, 여러 줄.
    assert_eq!(
        both.origins("-- 설명 'x'\r\nSELECT *\r\nFROM plain /* 끝 */")
            .await,
        [Some(
            OriginName::new("dbo", "plain", "id").in_database("edit")
        )]
    );
    // 임시 테이블은 트리 연결에 없다.
    command(
        both.editor.as_mut(),
        "CREATE TABLE #x (id int PRIMARY KEY, a int)",
    )
    .await;
    assert_eq!(both.origins("SELECT * FROM #x").await, [None, None]);
    // 뒤의 결과에는 출처가 없다. 서버는 첫 결과만 설명한다.
    let mut stream = match both
        .editor
        .execute("SELECT id FROM app.t; SELECT id FROM app.u")
        .await
        .expect("실행해야 한다")
    {
        Execution::Rows(stream) => stream,
        Execution::Command { .. } => panic!("결과가 있어야 한다"),
    };
    assert!(stream.columns()[0].origin.is_some());
    while stream.next_chunk(CHUNK).await.expect("받는다").is_some() {}
    assert!(stream.next_result().await.expect("다음 결과"));
    assert!(stream.columns()[0].origin.is_none());
}

/// `USE`로 옮긴 DB에 이름이 같은 테이블이 있어도 그쪽을 고친다고 하지 않는다.
/// 연결된 서버의 테이블은 DB, 스키마, 이름이 모두 같아도 이 서버의 것이 아니다.
async fn linked_servers_are_not_edited(both: &mut Connections) {
    both.setup(&[
        "EXEC sp_addlinkedserver 'far', '', 'MSOLEDBSQL', 'localhost'",
        &format!(
            "EXEC sp_addlinkedsrvlogin 'far', 'false', NULL, 'sa', '{}'",
            common::PASSWORD
        ),
        "CREATE SYNONYM app.remote FOR far.edit.app.t",
    ])
    .await;
    for from in ["far.edit.app.t", "app.remote"] {
        let origins = both.origins(&format!("SELECT id FROM {from}")).await;
        assert_eq!(origins, [None], "{from}");
    }
}

async fn other_databases_are_not_edited(both: &mut Connections) {
    both.setup(&[
        "USE other",
        "CREATE SCHEMA app",
        "CREATE TABLE app.t (id int PRIMARY KEY, name nvarchar(20))",
        "INSERT INTO app.t VALUES (1, N'다른 DB')",
    ])
    .await;
    let select = "SELECT id, name FROM app.t";
    assert_eq!(both.origins(select).await, [None, None]);
    assert_eq!(
        both.origins("SELECT id FROM edit.app.t").await,
        [None],
        "다른 DB에서 실행한 문장은 묻지 않는다"
    );
    both.setup(&["USE [EDIT]"]).await;
    assert_eq!(
        both.origins(select).await,
        [origin("t", "id"), origin("t", "name")]
    );
    assert_eq!(both.origins("SELECT id FROM other.app.t").await, [None]);

    // 결과를 받은 뒤 DB를 옮겨도 결과를 받은 테이블을 고친다.
    let (columns, rows) = both.run(select).await;
    both.setup(&["USE other"]).await;
    let target = both
        .target_of(select, &columns)
        .await
        .expect("고칠 수 있다");
    let name = Value::Text("옮긴 뒤".into());
    let update = target
        .update_sql(&rows[0], &[(1, &name)], MS, &ZONE)
        .expect("UPDATE를 만든다");
    assert_eq!(save(both, &update).await, Some(1), "{update}");
    let inserted = both
        .insert(&target, &[(0, &Value::Int(99)), (1, &name)])
        .await;
    assert_eq!(inserted.affected, Some(1));
    assert_eq!(inserted.rows.map(|rows| rows.len()), Some(1));
    let names = "SELECT name FROM {db}.app.t WHERE id IN (1, 99)";
    assert_eq!(
        rows_of(both, &names.replace("{db}", "edit")).await,
        vec![vec![name]; 2]
    );
    assert_eq!(
        rows_of(both, &names.replace("{db}", "other")).await,
        [[Value::Text("다른 DB".into())]]
    );
    both.setup(&[
        "USE edit",
        "UPDATE app.t SET name = N'a' WHERE id = 1",
        "DELETE FROM app.t WHERE id = 99",
    ])
    .await;
}

async fn cannot_be_edited(both: &mut Connections) {
    for (sql, reason) in [
        (
            "SELECT a.id, b.name FROM app.t a JOIN app.t b ON b.id = a.id",
            NotEditable::NotOneRelation,
        ),
        ("SELECT COUNT(*) FROM app.t", NotEditable::NoTableColumns),
        (
            "SELECT id, (SELECT name FROM app.t x WHERE x.id = t.id + 1) FROM app.t t",
            NotEditable::NotOneRelation,
        ),
        // 서버는 뷰와 동의어의 열을 아래 테이블의 것으로 설명한다.
        ("SELECT * FROM app.v", NotEditable::OtherRelation),
        ("SELECT * FROM app.s", NotEditable::OtherRelation),
        // 지난 행. 고치면 지금의 행이 바뀐다.
        (
            "SELECT id, v FROM app.versions FOR SYSTEM_TIME ALL WHERE v = 1",
            NotEditable::NotOneRelation,
        ),
        ("SELECT * FROM app.bare", NotEditable::NoKey),
        (
            "SELECT id FROM app.t FOR JSON AUTO",
            NotEditable::NoTableColumns,
        ),
        (
            "SELECT name FROM app.t",
            NotEditable::KeyNotInResult {
                key: ["id".into()].into(),
            },
        ),
    ] {
        assert_eq!(both.target(sql).await.0, Err(reason), "{sql}");
    }
    // 잠금 힌트와 실행 힌트는 대상을 바꾸지 않는다.
    for sql in [
        "SELECT * FROM app.t WITH (NOLOCK)",
        "SELECT TOP (10) * FROM app.t AS x WITH (NOLOCK, INDEX(1)) WHERE id > 0 ORDER BY id OPTION (RECOMPILE)",
        "SELECT * FROM app.t OPTION (MAXDOP 1)",
        "SELECT TOP (1000) [id], [name] FROM [edit].[app].[t]",
    ] {
        assert_eq!(both.editable(sql).await.0.key(), [0], "{sql}");
    }
}

/// 세션 설정. 사용자의 로그인 언어나 에디터의 `SET`이 무엇이든 같은 값이 들어가야 한다.
const SESSIONS: [&str; 4] = [
    "SET LANGUAGE us_english",
    "SET LANGUAGE British; SET NOCOUNT ON",
    "SET LANGUAGE 한국어; SET XACT_ABORT ON; SET ARITHABORT OFF",
    "SET LANGUAGE us_english; SET DATEFORMAT ydm; SET NOCOUNT OFF; SET XACT_ABORT OFF",
];

/// 키로 쓸 수 있는 타입과 값들.
const KEYS: &[(&str, &[&str])] = &[
    ("bit", &["0", "1"]),
    ("tinyint", &["0", "255"]),
    ("smallint", &["-32768", "1"]),
    ("int", &["-2147483648", "7"]),
    ("bigint", &["-9223372036854775808", "9223372036854775807"]),
    (
        "decimal(38,10)",
        &["-9999999999999999999999999999.9999999999", "0.0000000001"],
    ),
    ("numeric(5,2)", &["0", "-123.45"]),
    ("money", &["-922337203685477.5808", "0.0001"]),
    ("smallmoney", &["214748.3647", "-1"]),
    ("real", &["0.1", "-3.4E+38", "1.17E-38", "16777216"]),
    (
        "float",
        &["0.1", "-1.7E+308", "0.30000000000000004E0", "1E22"],
    ),
    ("date", &["'0001-01-01'", "'9999-12-31'", "'20260203'"]),
    ("time(7)", &["'00:00:00'", "'23:59:59.9999999'"]),
    (
        "datetime2(7)",
        &["'0001-01-01T00:00:00'", "'2026-02-03T04:05:06.1234567'"],
    ),
    (
        "datetime2(0)",
        &["'2026-02-03T04:05:06'", "'9999-12-31T23:59:59'"],
    ),
    (
        "datetime",
        &[
            "'1753-01-01T00:00:00'",
            "'2026-02-03T04:05:06.007'",
            "'2026-02-03T04:05:06.003'",
        ],
    ),
    (
        "smalldatetime",
        &["'1900-01-01T00:00:00'", "'2026-02-03T04:05:00'"],
    ),
    (
        "datetimeoffset(7)",
        &[
            "'2026-02-03T04:05:06.1234567+09:00'",
            "'0001-01-02T00:00:00-13:59'",
        ],
    ),
    ("char(5)", &["'ab'", "'a''b'", "''"]),
    ("varchar(30)", &["'O''Brien; --'", "'a\\b'", "'trail '"]),
    (
        "nvarchar(40)",
        &["N'한글 😀'", "N'%_[x]'", "NCHAR(10) + N'줄'", "N''"],
    ),
    (
        "nvarchar(40) COLLATE Korean_Wansung_CS_AS",
        &["N'Aa'", "N'aA'", "N'가'"],
    ),
    ("binary(4)", &["0x00000000", "0xFF5C2700"]),
    ("varbinary(10)", &["0x", "0xFF5C27"]),
    (
        "uniqueidentifier",
        &[
            "'6F9619FF-8B86-D011-B42D-00C04FC964FF'",
            "'00000000-0000-0000-0000-000000000000'",
        ],
    ),
    (
        "sql_variant",
        &["CAST(5 AS sql_variant)", "CAST(N'글' AS sql_variant)"],
    ),
    ("hierarchyid", &["'/1/'", "'/1/2.1/'"]),
];

/// 키로 쓸 수 없지만 값으로 고치는 타입.
const VALUES: &[(&str, &[&str])] = &[
    (
        "nvarchar(max)",
        &[
            "REPLICATE(CAST(N'긴 글 ''' AS nvarchar(max)), 3000)",
            "NULL",
        ],
    ),
    ("varchar(max)", &["'plain'"]),
    ("varbinary(max)", &["0x00FF27", "0x"]),
    ("xml", &["'<a b=\"1\">글 &amp; ''</a>'"]),
    ("text", &["'old text'"]),
    ("ntext", &["N'옛 글'"]),
    ("image", &["0x0102"]),
    ("geography", &["geography::Point(37.5, 127, 4326)"]),
    ("geometry", &["geometry::Point(1, 2, 0)"]),
];

/// 타입마다, 읽은 값으로 쓴 키가 그 행 하나만 가리키고, 읽은 값을 넣으면 같은 값이 된다.
async fn every_type_is_found_by_key(both: &mut Connections) {
    for (session, set) in SESSIONS.iter().enumerate() {
        both.setup(&[set]).await;
        for (index, (ty, values)) in KEYS.iter().enumerate() {
            let table = format!("app.k{session}_{index}");
            key_round_trip(both, &table, ty, values).await;
        }
        for (index, (ty, values)) in VALUES.iter().enumerate() {
            let table = format!("app.w{session}_{index}");
            value_round_trip(both, &table, ty, values).await;
        }
    }
    both.setup(&[SESSIONS[0], "SET NOCOUNT OFF"]).await;
}

/// 저장이 하는 대로 트랜잭션 안에서 문장을 보내고 바뀐 행 수를 받는다. 세션이 `NOCOUNT`를 켰어도 수를 안다.
async fn save(both: &mut Connections, sql: &str) -> Option<u64> {
    let wrap = EditTransaction::new(MS, CommitMode::Auto).expect("트랜잭션이 있는 DB다");
    command(both.editor.as_mut(), wrap.begin).await;
    let affected = match both.editor.execute(sql).await {
        Ok(Execution::Command { rows_affected, .. }) => rows_affected,
        Ok(Execution::Rows(_)) => panic!("열 없는 결과여야 한다: {sql}"),
        Err(err) => panic!("{sql}\n{err:?}"),
    };
    command(both.editor.as_mut(), "COMMIT").await;
    affected
}

async fn key_round_trip(both: &mut Connections, table: &str, ty: &str, values: &[&str]) {
    let list: Vec<String> = values.iter().map(|value| format!("({value}, 0)")).collect();
    both.setup(&[
        &format!("CREATE TABLE {table} (k {ty} NOT NULL PRIMARY KEY, v int)"),
        &format!("INSERT INTO {table} VALUES {}", list.join(", ")),
        &format!("SELECT k, v INTO {table}_before FROM {table}"),
    ])
    .await;
    let (target, rows) = both.editable(&format!("SELECT k, v FROM {table}")).await;
    assert_eq!(rows.len(), values.len(), "{ty}");
    for (index, row) in rows.iter().enumerate() {
        let mark = Value::Int(i64::try_from(index).expect("작은 수다") + 1);
        let update = target
            .update_sql(row, &[(1, &mark)], MS, &ZONE)
            .expect("UPDATE를 만든다");
        assert_eq!(save(both, &update).await, Some(1), "{ty} {update}");
    }
    // 행마다 표시가 다르면 서로 다른 행을 고친 것이다.
    assert_eq!(
        scalar(
            both.editor.as_mut(),
            &format!("SELECT COUNT(DISTINCT v) FROM {table} WHERE v > 0")
        )
        .await,
        Value::Int(i64::try_from(values.len()).expect("작은 수다")),
        "{ty}"
    );
    for row in &rows {
        let delete = target.delete_sql(row, MS, &ZONE).expect("DELETE를 만든다");
        assert_eq!(save(both, &delete).await, Some(1), "{ty} {delete}");
        let insert = target
            .insert_sql(&[(0, &row[0]), (1, &row[1])], MS, &ZONE)
            .expect("INSERT를 만든다");
        assert_eq!(save(both, &insert).await, Some(1), "{ty} {insert}");
    }
    // 서버가 보기에도 처음 값과 같다. 글자는 바이트로 견준다.
    let same = format!(
        "SELECT COUNT(*) FROM {table} a JOIN {table}_before b ON a.k = b.k \
         AND CAST(a.k AS varbinary(200)) = CAST(b.k AS varbinary(200))"
    );
    assert_eq!(
        scalar(both.editor.as_mut(), &same).await,
        Value::Int(i64::try_from(values.len()).expect("작은 수다")),
        "{ty}"
    );
}

async fn value_round_trip(both: &mut Connections, table: &str, ty: &str, values: &[&str]) {
    let list: Vec<String> = values
        .iter()
        .enumerate()
        .map(|(id, value)| format!("({id}, {value})"))
        .collect();
    both.setup(&[
        &format!("CREATE TABLE {table} (id int PRIMARY KEY, v {ty} NULL)"),
        &format!("INSERT INTO {table} VALUES {}", list.join(", ")),
        &format!("SELECT id, v INTO {table}_before FROM {table}"),
    ])
    .await;
    let (target, rows) = both.editable(&format!("SELECT id, v FROM {table}")).await;
    for row in &rows {
        assert_eq!(
            compare_again(both, &target, row, &[1]).await,
            [Sameness::Same],
            "{ty} {row:?}"
        );
    }
    both.setup(&[&format!("UPDATE {table} SET v = NULL")]).await;
    for row in &rows {
        let update = target
            .update_sql(row, &[(1, &row[1])], MS, &ZONE)
            .expect("UPDATE를 만든다");
        assert_eq!(save(both, &update).await, Some(1), "{ty}");
    }
    let shown = match ty {
        "text" | "ntext" => "CAST(v AS nvarchar(max))",
        _ => "CAST(v AS varbinary(max))",
    };
    let mut read = async |name: String| {
        let sql = format!("SELECT {shown} FROM {name} ORDER BY id");
        rows_of(both, &sql).await
    };
    let before = read(format!("{table}_before")).await;
    assert_eq!(read(table.to_owned()).await, before, "{ty}");
}

async fn rows_of(both: &mut Connections, sql: &str) -> Vec<Vec<Value>> {
    rows(both.editor.as_mut(), sql).await
}

/// 부동소수점 키. 화면에 보이는 가장 짧은 글을 서버가 같은 값으로 읽는지 여러 값으로 본다. 아주 크거나 작은 `float`는 서버가 글을
/// 마지막 비트까지 맞게 읽지 못할 때가 있어(1000에 하나쯤) 넣지 않는다.
async fn every_float_is_found(both: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.floats (k float NOT NULL PRIMARY KEY, v int)",
        "CREATE TABLE app.reals (k real NOT NULL PRIMARY KEY, v int)",
        "INSERT INTO app.floats SELECT DISTINCT RAND(n * 7919) * POWER(CAST(10 AS float), n % 12 - 3), 0 \
         FROM (SELECT TOP 500 ROW_NUMBER() OVER (ORDER BY (SELECT 1)) AS n FROM sys.all_columns) x",
        "INSERT INTO app.reals SELECT DISTINCT CAST(k * POWER(CAST(10 AS float), CAST(k AS bigint) % 60 - 30) AS real), 0 \
         FROM app.floats",
    ])
    .await;
    for table in ["app.floats", "app.reals"] {
        let (target, rows) = both.editable(&format!("SELECT k, v FROM {table}")).await;
        let mark = Value::Int(1);
        let updates: Vec<String> = rows
            .iter()
            .map(|row| {
                target
                    .update_sql(row, &[(1, &mark)], MS, &ZONE)
                    .expect("UPDATE를 만든다")
            })
            .collect();
        for batch in updates.chunks(200) {
            command(both.editor.as_mut(), &batch.join(";\n")).await;
        }
        assert_eq!(
            scalar(
                both.editor.as_mut(),
                &format!("SELECT COUNT(*) FROM {table} WHERE v = 0")
            )
            .await,
            Value::Int(0),
            "{table} {}개 가운데 찾지 못한 행",
            rows.len()
        );
    }
}

async fn inserted_rows_are_read_back(both: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.log (id int IDENTITY(500,1) PRIMARY KEY, what nvarchar(20))",
        "CREATE TABLE app.auto (id int IDENTITY(10,5) PRIMARY KEY, name nvarchar(20) NULL, \
         made nvarchar(10) NOT NULL DEFAULT N'기본', twice AS (id * 2))",
        // 다른 테이블에 번호를 매기는 트리거. `@@IDENTITY`는 이 번호가 된다.
        "CREATE TRIGGER app.tr_auto ON app.auto AFTER INSERT AS INSERT app.log (what) SELECT name FROM inserted",
        "CREATE TABLE app.coded (code varchar(10) NOT NULL DEFAULT 'k' PRIMARY KEY, n int IDENTITY NOT NULL)",
    ])
    .await;
    let (target, _) = both
        .editable("SELECT id, name, made, twice FROM app.auto")
        .await;
    let text = |value: &str| Value::Text(value.into());
    let one = |row: Vec<Value>| Inserted {
        affected: Some(1),
        rows: Some(vec![row]),
    };
    let (name, made) = (text("O'새 행"), text("기본"));
    assert_eq!(
        both.insert(&target, &[(1, &name)]).await,
        one(vec![Value::Int(10), name, made.clone(), Value::Int(20)])
    );
    assert_eq!(
        both.insert(&target, &[]).await,
        one(vec![Value::Int(15), Value::Null, made, Value::Int(30)])
    );
    // 키가 자동 번호가 아니면 다시 읽지 않는다. 주면 그 키로 읽는다.
    let (coded, _) = both.editable("SELECT code, n FROM app.coded").await;
    assert_eq!(
        both.insert(&coded, &[]).await,
        Inserted {
            affected: Some(1),
            rows: None
        }
    );
    let code = text("a'b");
    assert_eq!(
        both.insert(&coded, &[(0, &code)]).await,
        one(vec![code, Value::Int(2)])
    );

    // `INSTEAD OF` 트리거가 대신 넣으면 번호를 알 수 없다. 앞 `INSERT`의 번호로 다른 행을 읽으면 안 된다.
    both.setup(&[
        "CREATE TABLE app.instead (id int IDENTITY(10,5) PRIMARY KEY, a int NULL)",
        "CREATE TRIGGER app.tr_instead ON app.instead INSTEAD OF INSERT AS \
         IF EXISTS (SELECT * FROM inserted WHERE a > 0) INSERT app.instead (a) SELECT a FROM inserted",
    ])
    .await;
    let (instead, _) = both.editable("SELECT id, a FROM app.instead").await;
    for a in [1, 2, -1] {
        both.insert(&target, &[]).await;
        let inserted = both.insert(&instead, &[(1, &Value::Int(a))]).await;
        assert_eq!(inserted.rows, Some(Vec::new()), "{a}");
    }
}

/// 자동 커밋, 열린 트랜잭션, 수동 커밋에서 저장이 보내는 문장들.
async fn saves_are_wrapped(both: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.w (id int PRIMARY KEY, v int)",
        "INSERT INTO app.w VALUES (1, 0), (2, 0)",
        "SET NOCOUNT ON",
    ])
    .await;
    let watch = both.editor.transaction_watch();
    let values = "SELECT v FROM app.w ORDER BY id";
    let expect = |a: i64, b: i64| vec![vec![Value::Int(a)], vec![Value::Int(b)]];
    let update = async |both: &mut Connections, sql: &str| command(both.editor.as_mut(), sql).await;

    let auto = EditTransaction::new(MS, CommitMode::Auto).expect("트랜잭션이 있는 DB다");
    both.setup(&[auto.begin]).await;
    // 같은 값으로 고쳐도 맞은 행 하나로 센다. 저장은 1이 아니면 되돌린다.
    assert_eq!(
        update(both, "UPDATE app.w SET v = 0 WHERE id = 1").await,
        Some(1)
    );
    assert_eq!(
        update(both, "UPDATE app.w SET v = 1 WHERE id = 1").await,
        Some(1)
    );
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    both.setup(&["COMMIT"]).await;
    assert_eq!(watch.get(), TransactionStatus::Idle);

    // 사용자가 연 트랜잭션 안에서는 저장점이다. 실패하면 거기까지만 되돌린다.
    let savepoint = auto.savepoint.expect("저장점이 있는 DB다");
    both.setup(&[
        "BEGIN TRAN",
        "SET NOCOUNT ON",
        "UPDATE app.w SET v = 5 WHERE id = 2",
        savepoint.open,
    ])
    .await;
    assert_eq!(
        update(both, "UPDATE app.w SET v = 2 WHERE id = 1").await,
        Some(1)
    );
    assert_eq!(savepoint.release, None);
    both.setup(&[savepoint.open, "UPDATE app.w SET v = 3 WHERE id = 1"])
        .await;
    assert!(
        all_results(both.editor.as_mut(), "UPDATE app.w SET id = 2 WHERE id = 1")
            .await
            .is_err()
    );
    both.setup(&[savepoint.rollback]).await;
    assert_eq!(watch.get(), TransactionStatus::InTransaction);
    assert_eq!(rows(both.editor.as_mut(), values).await, expect(2, 5));
    both.setup(&["COMMIT"]).await;
    assert_eq!(watch.get(), TransactionStatus::Idle);

    // 수동 커밋: 저장이 트랜잭션을 열어 둔다. `COMMIT` 한 번으로 끝나야 한다.
    both.editor
        .set_commit_mode(CommitMode::Manual)
        .await
        .expect("수동 커밋으로 바꾼다");
    let manual = EditTransaction::new(MS, CommitMode::Manual).expect("트랜잭션이 있는 DB다");
    for (end, kept) in [("COMMIT", expect(7, 5)), ("ROLLBACK", expect(7, 5))] {
        both.setup(&[manual.begin]).await;
        assert_eq!(watch.get(), TransactionStatus::InTransaction);
        let v = if end == "COMMIT" { 7 } else { 8 };
        update(both, &format!("UPDATE app.w SET v = {v} WHERE id = 1")).await;
        both.setup(&[end]).await;
        assert_eq!(watch.get(), TransactionStatus::Idle, "{end}");
        // 다른 연결이 본다. 커밋되지 않았으면 여기서 다르다.
        assert_eq!(rows(both.tree.as_mut(), values).await, kept, "{end}");
        // 조회도 트랜잭션을 연다(수동 커밋이 켜져 있다).
        rows(both.editor.as_mut(), values).await;
        assert_eq!(watch.get(), TransactionStatus::InTransaction, "{end}");
        both.setup(&["ROLLBACK"]).await;
    }
    both.editor
        .set_commit_mode(CommitMode::Auto)
        .await
        .expect("자동 커밋으로 바꾼다");

    // 사용자가 자동 커밋에서 직접 켜면 `BEGIN TRAN`이 둘을 연다. `COMMIT`의 답이 남은 것을 알려야 한다.
    both.setup(&["SET IMPLICIT_TRANSACTIONS ON", auto.begin])
        .await;
    for (outcome, status) in [
        (
            CommandOutcome::CommitLeftOpen,
            TransactionStatus::InTransaction,
        ),
        (CommandOutcome::Done, TransactionStatus::Idle),
    ] {
        match both.editor.execute("COMMIT").await {
            Ok(Execution::Command { outcome: got, .. }) => assert_eq!(got, outcome),
            _ => panic!("열 없는 결과여야 한다"),
        }
        assert_eq!(watch.get(), status);
    }
    both.setup(&["SET IMPLICIT_TRANSACTIONS OFF"]).await;
}

/// `XACT_ABORT`가 켜져 있으면 실패한 저장이 사용자의 트랜잭션까지 되돌린다. 화면이 그 사실을 알 수 있어야 한다.
async fn failed_save_under_xact_abort(both: &mut Connections) {
    let auto = EditTransaction::new(MS, CommitMode::Auto).expect("트랜잭션이 있는 DB다");
    let savepoint = auto.savepoint.expect("저장점이 있는 DB다");
    both.setup(&["SET XACT_ABORT ON", "BEGIN TRAN", savepoint.open])
        .await;
    let failed = all_results(both.editor.as_mut(), "UPDATE app.w SET id = 2 WHERE id = 1").await;
    assert!(matches!(failed, Err(QueryError::Server(_))), "{failed:?}");
    assert_eq!(
        both.editor.transaction_watch().get(),
        TransactionStatus::Idle
    );
    both.setup(&["SET XACT_ABORT OFF"]).await;
}

/// 데이터를 읽고 쓰는 권한만 있는 로그인. 정의를 볼 권한(`VIEW DEFINITION`)이 없어도 고칠 수 있어야 한다.
async fn limited_login_can_edit(tag: &str, running: &Running, both: &mut Connections) {
    both.setup(&[
        "CREATE LOGIN writer WITH PASSWORD = 'dadb-Test-pw2'",
        "CREATE USER writer FOR LOGIN writer",
        "GRANT SELECT, INSERT, UPDATE, DELETE ON SCHEMA::app TO writer",
    ])
    .await;
    let mut writer = connections(running, ("writer", "dadb-Test-pw2")).await;
    let (target, rows) = writer.editable("SELECT id, name FROM app.auto").await;
    let name = Value::Text("고침".into());
    let update = target
        .update_sql(&rows[0], &[(1, &name)], MS, &ZONE)
        .expect("UPDATE를 만든다");
    assert_eq!(save(&mut writer, &update).await, Some(1));
    let inserted = writer.insert(&target, &[(1, &name)]).await;
    assert_eq!(inserted.affected, Some(1));
    assert_eq!(inserted.rows.map(|rows| rows.len()), Some(1));

    hidden_types_do_not_hide_the_key(both, &mut writer).await;
    masked_keys_are_not_used(tag, both, &mut writer).await;
    names_resolve_like_the_server(running, both).await;
}

/// 사용자가 만든 타입에 권한이 없어도 그 타입의 열은 키다. 빠지면 나머지 열만으로 여러 행을 가리킨다.
async fn hidden_types_do_not_hide_the_key(both: &mut Connections, writer: &mut Connections) {
    both.setup(&[
        "CREATE TYPE dbo.Code FROM varchar(10) NOT NULL",
        "CREATE TABLE app.typed (tenant dbo.Code, id int, v int, PRIMARY KEY (tenant, id))",
        "INSERT INTO app.typed VALUES ('a', 1, 0), ('b', 1, 0)",
    ])
    .await;
    let (target, _) = writer.editable("SELECT * FROM app.typed").await;
    assert_eq!(target.key(), [0, 1]);
}

/// 가린 값으로는 행을 찾지 못한다. 가린 값이 다른 행의 진짜 값일 수 있다.
async fn masked_keys_are_not_used(tag: &str, both: &mut Connections, writer: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.masked (id int MASKED WITH (FUNCTION = 'default()') PRIMARY KEY,
            v int, [the.secret] int MASKED WITH (FUNCTION = 'default()'))",
        "INSERT INTO app.masked VALUES (0, 0, 0), (7, 1, 1)",
    ])
    .await;
    let select = "SELECT id, v, [the.secret] FROM app.masked";
    assert_eq!(
        writer.origins(select).await,
        [None, origin("masked", "v"), None]
    );
    assert_eq!(
        writer.target(select).await.0,
        Err(NotEditable::KeyNotInResult {
            key: ["id".into()].into()
        })
    );
    both.editable(select).await;
    // 열 하나만 푸는 권한은 2022부터 있다.
    if matches!(tag, "2022-latest" | "2025-latest") {
        both.setup(&["GRANT UNMASK ON app.masked([the.secret]) TO writer"])
            .await;
        assert_eq!(
            writer.origins(select).await,
            [None, origin("masked", "v"), origin("masked", "the.secret")]
        );
    }
    both.setup(&["GRANT UNMASK TO writer"]).await;
    writer.editable(select).await;
}

/// 기본 스키마에 테이블과 이름이 같은 뷰가 있으면 스키마 없이 쓴 이름은 그 뷰다. 뷰의 열이 테이블 둘에서 오면 다른 행을 고친다.
async fn names_resolve_like_the_server(running: &Running, both: &mut Connections) {
    both.setup(&[
        "CREATE SCHEMA tenant",
        "CREATE TABLE dbo.pairs (id int PRIMARY KEY, up int, name nvarchar(20))",
        "CREATE VIEW tenant.pairs AS SELECT a.id, b.name FROM dbo.pairs a JOIN dbo.pairs b ON b.id = a.up",
        "CREATE LOGIN tenant WITH PASSWORD = 'dadb-Test-pw2'",
        "CREATE USER tenant FOR LOGIN tenant WITH DEFAULT_SCHEMA = tenant",
        "GRANT SELECT, UPDATE ON SCHEMA::tenant TO tenant",
        "GRANT SELECT, UPDATE ON SCHEMA::dbo TO tenant",
    ])
    .await;
    let mut tenant = connections(running, ("tenant", "dadb-Test-pw2")).await;
    assert_eq!(
        tenant.target("SELECT id, name FROM pairs").await.0,
        Err(NotEditable::NoTableColumns)
    );
    for named in ["dbo.pairs", "[edit].[dbo].[pairs]"] {
        tenant
            .editable(&format!("SELECT id, name FROM {named}"))
            .await;
    }
}

/// 저장하고 커밋하지 않은 테이블도, 만들고 커밋하지 않은 테이블도 판별이 멈추지 않는다.
async fn uncommitted_changes_do_not_block(both: &mut Connections) {
    both.setup(&[
        "BEGIN TRAN",
        "UPDATE app.w SET v = 70 WHERE id = 1",
        "INSERT INTO app.w VALUES (3, 3)",
    ])
    .await;
    let wait = std::time::Duration::from_secs(5);
    let (target, _) = tokio::time::timeout(wait, both.target("SELECT id, v FROM app.w"))
        .await
        .expect("잠금을 기다리지 않는다");
    assert_eq!(target.expect("고칠 수 있다").key(), [0]);
    // 커밋하지 않은 구조 변경은 서버가 기다리게 한다. 트리 연결의 잠금 한도에서 까닭을 말하고 끝난다.
    both.setup(&["ALTER TABLE app.w ADD extra int"]).await;
    let (columns, _) = both.run("SELECT * FROM app.w").await;
    match both.tree.column_origins(&columns).await {
        Err(QueryError::Server(err)) => assert_eq!(err.native_code, Some(1222), "{err:?}"),
        other => panic!("잠금 시간 초과여야 한다: {other:?}"),
    }
    both.setup(&["ROLLBACK"]).await;
}

/// 받은 행의 `columns`를 다시 읽어 견준다(#121). 행이 하나여야 한다.
async fn compare_again(
    both: &mut Connections,
    target: &EditTarget,
    row: &[Value],
    columns: &[usize],
) -> Vec<Sameness> {
    let sql = target
        .current_sql(row, columns, RowChange::Update, MS, &ZONE)
        .expect("읽는 문장을 만든다");
    let rows = rows_of(both, &sql).await;
    assert_eq!(rows.len(), 1, "{sql}");
    columns
        .iter()
        .zip(&rows[0])
        .map(|(&col, current)| sameness(&row[col], current))
        .collect()
}

/// 지금 값 견주기(#121): 다른 세션이 바꾼 칸만 다르고, 읽은 행은 트랜잭션이 끝날 때까지 다른 세션이 바꾸지 못한다. 타입마다 같은지는
/// [`value_round_trip`]이 본다.
async fn current_values_are_compared(both: &mut Connections, other: &mut Connections) {
    both.setup(&[
        "CREATE TABLE app.now (id int PRIMARY KEY, name nvarchar(20), empty nvarchar(20))",
        "INSERT INTO app.now VALUES (1, N'a', NULL)",
    ])
    .await;
    let (target, rows) = both.editable("SELECT id, name, empty FROM app.now").await;
    // DB의 정렬로는 같은 글자다.
    other
        .setup(&["UPDATE app.now SET name = N'A', empty = N''"])
        .await;
    both.setup(&["BEGIN TRAN"]).await;
    assert_eq!(
        compare_again(both, &target, &rows[0], &[0, 1, 2]).await,
        [Sameness::Same, Sameness::Different, Sameness::Different]
    );

    other.setup(&["SET LOCK_TIMEOUT 300"]).await;
    let refused = common::failure(other.editor.as_mut(), "UPDATE app.now SET name = N'b'").await;
    assert_eq!(refused.native_code, Some(1222), "{refused:?}");
    both.setup(&["ROLLBACK"]).await;
}
