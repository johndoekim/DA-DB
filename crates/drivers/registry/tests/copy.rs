//! DB 간 복사(#170): 여섯 DB의 모든 짝을 실제 서버로 옮겨 본다. Docker가 필요하다.
//!
//! DB마다 같은 행을 그 DB의 글로 직접 넣은 `src`가 있다. 어느 DB에서 옮겨 와도 `dst`는 자기 `src`와 같아야 한다.

#![cfg(all(
    feature = "postgres",
    feature = "mysql",
    feature = "sqlite",
    feature = "sqlserver",
    feature = "clickhouse",
    feature = "duckdb"
))]

#[path = "../../clickhouse/tests/common/mod.rs"]
#[allow(dead_code, reason = "드라이버 시험의 도우미를 일부만 쓴다")]
mod clickhouse;
#[path = "../../duckdb/tests/common/mod.rs"]
#[allow(dead_code, reason = "드라이버 시험의 도우미를 일부만 쓴다")]
mod duckdb;
#[path = "../../../core/tests/common/import.rs"]
#[allow(dead_code, reason = "가져오기 시험의 도우미를 일부만 쓴다")]
mod import;
#[path = "../../mysql/tests/common/mod.rs"]
#[allow(dead_code, reason = "드라이버 시험의 도우미를 일부만 쓴다")]
mod mysql;
#[path = "../../sqlite/tests/common/mod.rs"]
#[allow(dead_code, reason = "드라이버 시험의 도우미를 일부만 쓴다")]
mod sqlite;
#[path = "../../sqlserver/tests/common/mod.rs"]
#[allow(dead_code, reason = "드라이버 시험의 도우미를 일부만 쓴다")]
mod sqlserver;

use std::time::{Duration, Instant};

use dadb_core::{
    AccessMode, ChunkLimit, ColumnKind, CommitMode, Connection, ConnectionConfig,
    ConnectionPurpose, CopyBlock, CopyColumns, CopyField, CopyFit, Driver, EditTransaction,
    EmptyFields, Execution, IdentityValues, ImportBatch, ImportPlan, ImportWriter, LoginMethod,
    NetworkTarget, Password, ResultRows, Route, RowError, RowProblem, SqlDialect, Target,
    TargetColumn, TargetNull, TargetValue, TlsMode, ValueLimit, copy_select,
};
use dadb_driver_postgres::PostgresDriver;
use import::read::read;
use import::{ZONE, insert, shown};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

/// 옮길 DB 하나.
struct Place {
    name: &'static str,
    dialect: SqlDialect,
    schema: &'static str,
    conn: Box<dyn Connection>,
}

async fn postgres() -> (ContainerAsync<Postgres>, Place) {
    let container = Postgres::default()
        .with_tag("18-alpine")
        .start()
        .await
        .expect("Docker가 켜져 있어야 한다: Docker Desktop을 켜고 다시 실행한다");
    let host = container.get_host().await.expect("호스트를 알아야 한다");
    let port = container
        .get_host_port_ipv4(5432)
        .await
        .expect("5432 포트가 열려 있어야 한다");
    let config = ConnectionConfig {
        target: Target::Network(NetworkTarget {
            host: host.to_string(),
            port,
            user: "postgres".into(),
            login: LoginMethod::Password,
            password: Password::new("postgres"),
            database: "postgres".into(),
            tls: TlsMode::Prefer,
            route: Route::Direct,
            client_cert: None,
        }),
        access: AccessMode::ReadWrite,
        purpose: ConnectionPurpose::Editor,
        commit: CommitMode::Auto,
    };
    let conn = PostgresDriver
        .connect(&config)
        .await
        .expect("컨테이너에 연결되어야 한다");
    let place = Place {
        name: "PostgreSQL",
        dialect: SqlDialect::Postgres,
        schema: "public",
        conn,
    };
    (container, place)
}

/// [`content`]가 준 행에서 `at`과 `moment`의 자리.
const AT: usize = 6;
const MOMENT: usize = 10;

/// `src`와 `dst`의 열. 이름은 어디서나 같다.
fn columns(place: &Place) -> &'static str {
    match place.dialect {
        SqlDialect::Postgres => {
            "id int PRIMARY KEY, name text, big bigint, price numeric(10, 2), ratio float8,
             made date, at timestamp, seen time, ok boolean, bin bytea, moment timestamptz,
             code uuid, doc jsonb"
        }
        SqlDialect::SqlServer => {
            "id int PRIMARY KEY, name nvarchar(max), big bigint, price decimal(10, 2), ratio float,
             made date, at datetime2(6), seen time(6), ok bit, bin varbinary(20),
             moment datetimeoffset(0), code uniqueidentifier, doc nvarchar(max)"
        }
        SqlDialect::Sqlite => {
            "id INTEGER PRIMARY KEY, name TEXT, big BIGINT, price DECIMAL(10, 2), ratio REAL,
             made DATE, at DATETIME, seen TIME, ok BOOLEAN, bin BLOB, moment TIMESTAMP,
             code TEXT, doc TEXT"
        }
        SqlDialect::MySql => {
            "id INT PRIMARY KEY, name TEXT, big BIGINT, price DECIMAL(10, 2), ratio DOUBLE,
             made DATE, at DATETIME(6), seen TIME(6), ok BOOL, bin VARBINARY(20),
             moment TIMESTAMP NULL, code CHAR(36), doc JSON"
        }
        SqlDialect::ClickHouse => {
            "id Int32 PRIMARY KEY, name Nullable(String), big Nullable(Int64),
             price Nullable(Decimal(10, 2)), ratio Nullable(Float64), made Nullable(Date),
             at Nullable(DateTime64(6, 'Asia/Seoul')), seen Nullable(Time64(6)),
             ok Nullable(Bool), bin Nullable(String), moment Nullable(DateTime('Asia/Seoul')),
             code Nullable(UUID), doc Nullable(String)"
        }
        SqlDialect::DuckDb => {
            "id INTEGER PRIMARY KEY, name VARCHAR, big BIGINT, price DECIMAL(10, 2), ratio DOUBLE,
             made DATE, \"at\" TIMESTAMP, seen TIME, ok BOOLEAN, bin BLOB, moment TIMESTAMPTZ,
             code UUID, doc JSON"
        }
    }
}

/// `src`의 행. 시각은 모두 [`ZONE`]의 것이다.
fn rows(place: &Place) -> String {
    let (n, [bin, empty], on, off) = match place.dialect {
        SqlDialect::Postgres => ("", ["'\\x00ff'", "'\\x'"], "true", "false"),
        SqlDialect::SqlServer => ("N", ["0x00ff", "0x"], "1", "0"),
        SqlDialect::MySql | SqlDialect::Sqlite => ("", ["X'00ff'", "X''"], "1", "0"),
        SqlDialect::DuckDb => ("", ["X'00ff'", "X''"], "true", "false"),
        SqlDialect::ClickHouse => ("", ["x'00ff'", "x''"], "true", "false"),
    };
    // `MySQL`과 `ClickHouse`의 글은 역슬래시를 두 번 쓴다. 시점은 `MySQL`은 세션의, `ClickHouse`는 열의 시간대로 쓴다.
    let (slash, [moment, midnight]) = match (place.dialect, place.name) {
        (SqlDialect::MySql, "MySQL") | (SqlDialect::ClickHouse, _) => {
            ("\\\\", ["2026-01-05 09:30:00", "2026-01-01 00:00:00"])
        }
        (SqlDialect::MySql, _) => ("\\\\", ["2026-01-05 00:30:00", "2025-12-31 15:00:00"]),
        (SqlDialect::Postgres | SqlDialect::Sqlite | SqlDialect::DuckDb, _) => {
            ("\\", ["2026-01-05 09:30:00+09", "2026-01-01 00:00:00+09"])
        }
        (SqlDialect::SqlServer, _) => (
            "\\",
            ["2026-01-05 09:30:00 +09:00", "2026-01-01 00:00:00 +09:00"],
        ),
    };
    format!(
        "(1, {n}'가나 🙂', 9223372036854775807, 1.50, 0.1, '2026-01-05', '2026-01-05 09:30:00',
          '09:30:00', {on}, {bin}, '{moment}',
          '0f8fad5b-d9cb-469f-a165-70867728950e', '{{\"a\": 1}}'),
         (2, {n}'it''s {slash} \"q\"\n2', -9223372036854775808, -3, -1.5e300, '1999-12-31',
          '2026-02-03 23:59:59.123456', '23:59:59.5', {off}, {empty},
          '{midnight}', '00000000-0000-0000-0000-000000000000', '[]'),
         (3, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
         (4, '', 0, 0, 0, '2026-04-01', '2026-04-01 00:00:00', '00:00:00', {on}, NULL, NULL, NULL,
          {n}'\"글\"')"
    )
}

async fn command(place: &mut Place, sql: &str) {
    if let Err(error) = insert(place.conn.as_mut(), sql).await {
        panic!("{}에서 실행되어야 한다: {error}\n{sql}", place.name);
    }
}

async fn prepare(place: &mut Place) {
    for table in ["src", "dst"] {
        let create = format!("CREATE TABLE {}.{table} ({})", place.schema, columns(place));
        command(place, &create).await;
    }
    let fill = format!("INSERT INTO {}.src VALUES {}", place.schema, rows(place));
    command(place, &fill).await;
}

/// 테이블의 빈 결과. 열만 본다.
async fn empty(place: &mut Place, relation: &str) -> ResultRows {
    let sql = format!("SELECT * FROM {}.{relation} WHERE 1 = 0", place.schema);
    read(place.conn.as_mut(), &sql).await
}

/// 테이블의 모든 행. SQL Server의 오프셋은 값마다 달라 [`ZONE`]의 것으로 맞춘다.
async fn content(place: &mut Place, relation: &str) -> Vec<String> {
    let moment = match place.dialect {
        SqlDialect::SqlServer => "SWITCHOFFSET(moment, '+09:00')",
        _ => "moment",
    };
    // `DuckDB`에서는 예약어다.
    let at = match place.dialect {
        SqlDialect::DuckDb => "\"at\"",
        _ => "at",
    };
    let sql = format!(
        "SELECT id, name, big, price, ratio, made, {at}, seen, ok, bin, {moment}, code, doc \
         FROM {}.{relation} ORDER BY id",
        place.schema
    );
    shown(&read(place.conn.as_mut(), &sql).await)
}

/// 받는 테이블의 열.
fn target_columns(target: &ResultRows, dialect: SqlDialect) -> Vec<TargetColumn> {
    target
        .columns()
        .iter()
        .map(|column| TargetColumn {
            name: column.name.clone(),
            type_name: column.db_type.clone(),
            kind: column.kind,
            otherwise: TargetValue::Default,
            null: TargetNull::Kept,
            limit: ValueLimit::of(&column.db_type, dialect),
        })
        .collect()
}

/// 이름이 같은 열을 이은 계획과, 원본을 읽을 문장. 옮길 수 없는 짝이 있으면 멈춘다.
fn plan(
    fields: &[CopyField],
    (from, source): (SqlDialect, (&str, &str)),
    (dialect, (schema, relation)): (SqlDialect, (&str, &str)),
    target: &ResultRows,
) -> (String, ImportPlan) {
    let target = target_columns(target, dialect);
    let links: Vec<(&CopyField, &TargetColumn)> = target
        .iter()
        .filter_map(|column| {
            let field = fields.iter().find(|field| field.name == column.name)?;
            let fit = field.fit(column, dialect);
            assert!(
                !matches!(fit, CopyFit::Blocked(_)),
                "{field:?} → {:?}: {fit:?}",
                column.kind
            );
            Some((field, column))
        })
        .collect();
    let columns = CopyColumns::of_table(&links, dialect);
    let plan = ImportPlan {
        schema: schema.into(),
        relation: relation.into(),
        columns: columns.writes,
        width: columns.reads.len(),
        empty: EmptyFields::default(),
        null_text: None,
        identity: IdentityValues::default(),
        dialect,
    };
    (copy_select(source, &columns.reads, from), plan)
}

fn batches(plan: &ImportPlan, rows: &ResultRows) -> Result<Vec<ImportBatch>, RowError> {
    let mut writer = ImportWriter::new(plan.clone());
    let mut batches = Vec::new();
    for (number, row) in (1..).zip((0..rows.row_count()).filter_map(|row| rows.row(row))) {
        batches.extend(writer.push_values(row, number, &ZONE)?);
    }
    batches.extend(writer.finish());
    Ok(batches)
}

async fn insert_all(place: &mut Place, plan: &ImportPlan, batches: &[ImportBatch]) {
    if let Some(before) = plan.before() {
        command(place, &before).await;
    }
    for batch in batches {
        command(place, batch.sql()).await;
    }
    if let Some(after) = plan.after() {
        command(place, &after).await;
    }
}

/// `from`의 `src`를 읽어 `into`의 `dst`에 넣는다.
async fn copy(from: &mut Place, into: &mut Place) {
    let source = empty(from, "src").await;
    let target = empty(into, "dst").await;
    let fields = CopyField::of_table(source.columns(), from.dialect);
    let (select, plan) = plan(
        &fields,
        (from.dialect, (from.schema, "src")),
        (into.dialect, (into.schema, "dst")),
        &target,
    );
    let rows = read(from.conn.as_mut(), &select).await;
    let batches = batches(&plan, &rows)
        .unwrap_or_else(|error| panic!("{} → {}: {error}", from.name, into.name));
    insert_all(into, &plan, &batches).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_pair_keeps_the_values() {
    let db = sqlite::Db::new("");
    let duck = duckdb::Db::new("").await;
    let ((_pg, pg), my, maria, ms, ch) = tokio::join!(
        postgres(),
        mysql::start(mysql::Server::MySql(mysql::MYSQL_LATEST)),
        mysql::start(mysql::Server::MariaDb(mysql::MARIADB_LATEST)),
        sqlserver::start(sqlserver::MAIN),
        clickhouse::start(clickhouse::LATEST),
    );
    let mut places = [
        pg,
        Place {
            name: "MySQL",
            dialect: SqlDialect::MySql,
            schema: mysql::DATABASE,
            conn: mysql::connect(&my.config().await).await,
        },
        Place {
            name: "MariaDB",
            dialect: SqlDialect::MySql,
            schema: mysql::DATABASE,
            conn: mysql::connect(&maria.config().await).await,
        },
        Place {
            name: "SQLite",
            dialect: SqlDialect::Sqlite,
            schema: "main",
            conn: sqlite::connect(&db.config()).await,
        },
        Place {
            name: "SQL Server",
            dialect: SqlDialect::SqlServer,
            schema: "dbo",
            conn: sqlserver::connect(&ms.config().await).await,
        },
        Place {
            name: "ClickHouse",
            dialect: SqlDialect::ClickHouse,
            schema: "default",
            conn: clickhouse::connect(&ch.config().await).await,
        },
        Place {
            name: "DuckDB",
            dialect: SqlDialect::DuckDb,
            schema: "main",
            conn: duckdb::connect(&duck.config()).await,
        },
    ];
    // 두 서버의 세션 시간대가 달라도 `TIMESTAMP`는 같은 시점으로 옮겨져야 한다.
    for (place, zone) in [(1, "+09:00"), (2, "+00:00")] {
        command(&mut places[place], &format!("SET time_zone = '{zone}'")).await;
    }
    for place in &mut places {
        prepare(place).await;
    }
    let mut wrong = Vec::new();
    for from in 0..places.len() {
        for into in 0..places.len() {
            let Ok([from, into]) = places.get_disjoint_mut([from, into]) else {
                continue;
            };
            copy(from, into).await;
            let (copied, mut expected) = (content(into, "dst").await, content(into, "src").await);
            // SQLite의 열은 시점을 담지 않아 원본에서 보이던 시각이 그대로 간다. `MySQL`의 `TIMESTAMP`에는 오프셋이 없고,
            // `ClickHouse`에는 시간대가 없는 시각이 없다.
            let as_shown = match (from.dialect, into.dialect) {
                (SqlDialect::MySql, SqlDialect::Sqlite) => Some(MOMENT),
                (SqlDialect::ClickHouse, SqlDialect::Sqlite) => Some(AT),
                _ => None,
            };
            if let Some(column) = as_shown {
                for (expected, source) in expected.iter_mut().zip(content(from, "src").await) {
                    *expected = with_value_of(expected, &source, column);
                }
            }
            assert_eq!(copied.len(), expected.len());
            for (copied, expected) in copied.iter().zip(&expected) {
                if copied != expected {
                    wrong.push(format!(
                        "{} → {}\n  옮긴 것 {copied}\n  넣은 것 {expected}",
                        from.name, into.name
                    ));
                }
            }
            let clear = format!("DELETE FROM {}.dst WHERE 1 = 1", into.schema);
            command(into, &clear).await;
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    let [pg, my, ..] = &mut places;
    own_types_survive(pg).await;
    unfit_values_are_found(my).await;
}

/// `row`의 `column`번째 자리에 `source`의 것을 둔다.
fn with_value_of(row: &str, source: &str, column: usize) -> String {
    let value = source.split('|').nth(column).expect("열이 13개다");
    let mut values: Vec<&str> = row.split('|').collect();
    values[column] = value;
    values.join("|")
}

/// 앱이 해석하지 않는 `PostgreSQL` 타입도 테이블끼리는 글자로 읽어 그대로 옮긴다.
async fn own_types_survive(pg: &mut Place) {
    for sql in [
        "CREATE TYPE mood AS ENUM ('sad', 'ok')",
        "CREATE TYPE pair AS (a int, b text)",
        "CREATE TABLE own (id int, mac macaddr, tags text[], span int4range, spans int4multirange,
             feel mood, both_ pair, net inet, wait interval, doc xml, num numeric, at timestamp,
             words tsvector, price money)",
        "CREATE TABLE own_copy (LIKE own)",
        "INSERT INTO own VALUES (1, '08:00:2b:01:02:03', '{a,\"b,c\",NULL,\"it''s \\\\ x\"}', '[1,5)',
             '{[1,3),[5,9)}', 'ok', '(1,\"x, y\")', '10.0.0.0/8', '1 mon 2 days 03:04:05.6',
             '<a>1</a>', 'NaN', 'infinity', 'a:1 b:2', '12.34'),
             (2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
    ] {
        command(pg, sql).await;
    }
    let columns = empty(pg, "own").await;
    let dialect = SqlDialect::Postgres;
    let fields = CopyField::of_table(columns.columns(), dialect);
    let (select, plan) = plan(
        &fields,
        (dialect, ("public", "own")),
        (dialect, ("public", "own_copy")),
        &columns,
    );
    let rows = read(pg.conn.as_mut(), &select).await;
    let batches = batches(&plan, &rows).expect("옮길 수 있는 값이다");
    insert_all(pg, &plan, &batches).await;
    let same = "SELECT count(*) FROM (SELECT own::text FROM own INTERSECT SELECT own_copy::text \
                FROM own_copy) t";
    assert_eq!(shown(&read(pg.conn.as_mut(), same).await), ["2"]);

    // 쿼리는 쓴 그대로 실행하므로 읽지 못하는 열이 있다.
    let mut text = target_columns(&columns, dialect).remove(0);
    text.kind = ColumnKind::Text;
    let blocked: Vec<Box<str>> = CopyField::of_query(columns.columns(), dialect)
        .into_iter()
        .filter(|field| field.fit(&text, dialect) == CopyFit::Blocked(CopyBlock::NeedsText))
        .map(|field| field.name)
        .collect();
    assert!(blocked.contains(&"mac".into()), "{blocked:?}");
}

/// 담을 수 없는 값은 몇 번째 행의 어느 열인지 알린다.
async fn unfit_values_are_found(my: &mut Place) {
    command(my, "CREATE TABLE tight (id INT PRIMARY KEY, name INT)").await;
    let source = read(my.conn.as_mut(), "SELECT id, name FROM src ORDER BY id").await;
    let target = empty(my, "tight").await;
    let fields = CopyField::of_table(source.columns(), my.dialect);
    let (_, plan) = plan(
        &fields,
        (my.dialect, (my.schema, "src")),
        (my.dialect, (my.schema, "tight")),
        &target,
    );
    let error = batches(&plan, &source).expect_err("글자를 정수로 읽을 수 없다");
    assert_eq!(error.line, 1);
    let RowProblem::Copy { column, text, .. } = error.problem else {
        panic!("값의 까닭이어야 한다: {error:?}");
    };
    assert_eq!((&*column, &*text), ("name", "가나 🙂"));
}

/// 100만 행을 읽으며 넣는 시간. 앱처럼 묶음 몇 개만 든다. Linux에서 잰다([`import::import_time`]의 설명).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "시간을 잰다. --release로 돌린다"]
async fn copy_time() {
    const ROWS: u64 = 1_000_000;
    let ((_pg, mut pg), server) = tokio::join!(
        postgres(),
        mysql::start(mysql::Server::MySql(mysql::MYSQL_LATEST))
    );
    let mut my = Place {
        name: "MySQL",
        dialect: SqlDialect::MySql,
        schema: mysql::DATABASE,
        conn: mysql::connect(&server.config().await).await,
    };
    let create = "CREATE TABLE big (id INT PRIMARY KEY, name TEXT, price DECIMAL(10, 2), \
                  made DATE, at TIMESTAMP)";
    command(&mut pg, create).await;
    command(&mut my, create).await;
    let fill = format!(
        "INSERT INTO big SELECT i, 'name number ' || i, i % 1000 + 0.25, '2026-01-05', \
         '2026-01-05 09:30:00' FROM generate_series(1, {ROWS}) i"
    );
    command(&mut pg, &fill).await;
    let target = empty(&mut my, "big").await;
    let source = empty(&mut pg, "big").await;
    let fields = CopyField::of_table(source.columns(), pg.dialect);
    let (select, plan) = plan(
        &fields,
        (pg.dialect, ("public", "big")),
        (my.dialect, (my.schema, "big")),
        &target,
    );
    let started = Instant::now();
    let (sender, mut receiver) = tokio::sync::mpsc::channel::<ImportBatch>(2);
    let reading = async {
        let Ok(Execution::Rows(mut stream)) = pg.conn.execute(&select).await else {
            panic!("행을 받아야 한다");
        };
        let limit = ChunkLimit {
            rows: 1_000,
            bytes: 4 * 1024 * 1024,
        };
        let mut writer = ImportWriter::new(plan.clone());
        let (mut count, mut waited) = (0, Duration::ZERO);
        while let Some(chunk) = stream.next_chunk(limit).await.expect("행을 받아야 한다") {
            for row in (0..chunk.row_count()).filter_map(|row| chunk.row(row)) {
                count += 1;
                let ready = writer
                    .push_values(row, count, &ZONE)
                    .expect("옮길 수 있는 값이다");
                if let Some(batch) = ready {
                    let at = Instant::now();
                    sender.send(batch).await.expect("받는 쪽이 살아 있다");
                    waited += at.elapsed();
                }
            }
        }
        drop(sender);
        (count, waited)
    };
    let writing = async {
        let begin = EditTransaction::new(SqlDialect::MySql, CommitMode::Auto)
            .expect("트랜잭션이 있는 DB다")
            .begin;
        command(&mut my, begin).await;
        while let Some(batch) = receiver.recv().await {
            command(&mut my, batch.sql()).await;
        }
        command(&mut my, "COMMIT").await;
    };
    let ((rows, waited), ()) = tokio::join!(reading, writing);
    assert_eq!(rows, ROWS);
    println!(
        "{rows}행 PostgreSQL → MySQL: {:?}, 그중 읽는 쪽이 기다린 시간 {waited:?}",
        started.elapsed()
    );
}
