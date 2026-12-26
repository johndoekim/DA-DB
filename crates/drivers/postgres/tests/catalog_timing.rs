//! 기록용 측정(#24, 함수 조회는 #68, 넓은 테이블의 정보·DDL은 #69). 실행할 때만 돈다:
//! `cargo test --release -p dadb-driver-postgres --test catalog_timing -- --ignored --nocapture`

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "여기서는 시간만 잰다")]
mod find;

use common::NetConfig as _;

use std::time::{Duration, Instant};

use common::{connect, observer, start_postgres};
use dadb_core::{Connection, Ddl, DdlTarget, Driver, ObjectGroup, ObjectScope, RelationKind};
use dadb_driver_postgres::PostgresDriver;

const ROUNDS: usize = 20;
const TABLES: usize = 10_000;
const FUNCTIONS: usize = 1_000;
/// 넓은 테이블 `big.wide`의 열, 인덱스, 검사 제약, 트리거 수(#69, 객체 패널의 정보 탭과 DDL 탭).
const WIDE_COLUMNS: usize = 200;
const WIDE_INDEXES: usize = 20;
const WIDE_CHECKS: usize = 5;
const WIDE_TRIGGERS: usize = 3;

/// `big.wide`를 만드는 SQL. 열마다 기본값, 열 10개마다 주석이 있다.
fn wide_table_sql() -> String {
    let columns: Vec<String> = (1..=WIDE_COLUMNS)
        .map(|i| format!("c{i:03} text NOT NULL DEFAULT 'value {i}'"))
        .collect();
    let checks: Vec<String> = (1..=WIDE_CHECKS)
        .map(|i| format!("CONSTRAINT wide_check_{i} CHECK (length(c{i:03}) < 100)"))
        .collect();
    let indexes = (1..=WIDE_INDEXES).map(|i| {
        format!(
            "CREATE INDEX wide_index_{i} ON big.wide (c{i:03}, c{:03})",
            i + 100
        )
    });
    let triggers = (1..=WIDE_TRIGGERS).map(|i| {
        format!(
            "CREATE TRIGGER wide_trigger_{i} BEFORE UPDATE OF c{i:03} ON big.wide \
             FOR EACH ROW EXECUTE FUNCTION big.wide_touch()"
        )
    });
    let comments = (10..=WIDE_COLUMNS)
        .step_by(10)
        .map(|i| format!("COMMENT ON COLUMN big.wide.c{i:03} IS '열 {i}의 주석'"));
    [
        format!(
            "CREATE TABLE big.wide (id int PRIMARY KEY, {}, {})",
            columns.join(", "),
            checks.join(", ")
        ),
        "CREATE FUNCTION big.wide_touch() RETURNS trigger LANGUAGE plpgsql \
         AS $$ BEGIN RETURN NEW; END $$"
            .to_owned(),
    ]
    .into_iter()
    .chain(indexes)
    .chain(triggers)
    .chain(comments)
    .collect::<Vec<_>>()
    .join(";\n")
}

/// 넓은 테이블 `big.wide`의 정보 탭 요청 시간 중앙값, DDL 시간 중앙값, DDL 바이트 수.
async fn wide_timing(conn: &mut dyn Connection) -> (Duration, Duration, usize) {
    // 객체 패널의 정보 탭 요청(app `LoadTarget::Details`)과 같은 차례: 관계 정보, 그다음 묶음마다 객체.
    let scope = ObjectScope::Relation {
        schema: "big",
        relation: "wide",
    };
    let mut details = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let found = conn
            .relation_details("big", "wide")
            .await
            .expect("관계 정보를 읽어야 한다")
            .expect("넓은 테이블이 있어야 한다");
        let mut objects = 0;
        for group in [
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ] {
            objects += conn
                .objects(scope, group)
                .await
                .expect("객체를 읽어야 한다")
                .len();
        }
        details.push(start.elapsed());
        assert_eq!(found.columns.len(), WIDE_COLUMNS + 1);
        // 제약은 기본 키와 검사, 인덱스는 기본 키의 것과 만든 것이다.
        assert_eq!(objects, 1 + WIDE_CHECKS + 1 + WIDE_INDEXES + WIDE_TRIGGERS);
    }
    let mut ddl = Vec::with_capacity(ROUNDS);
    let mut ddl_bytes = 0;
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let text = conn
            .ddl(DdlTarget::Relation {
                schema: "big",
                name: "wide",
                kind: RelationKind::Table,
            })
            .await
            .expect("DDL을 읽어야 한다");
        ddl.push(start.elapsed());
        let Ddl::Text(text) = text else {
            panic!("넓은 테이블의 DDL 글이어야 한다");
        };
        ddl_bytes = text.len();
    }
    (median(details), median(ddl), ddl_bytes)
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// 연결 하나와 둘(차례로 맺기, 앱의 `session::open`과 같다. 에디터는 첫 연결 뒤 쓸 수 있고 트리는 둘째 연결
/// 뒤에 뜬다)의 연결 시간, 관계 1만 개 스키마의 관계 목록 조회 시간, 같은 스키마의 함수 1천 개 조회 시간(함수
/// 폴더를 펼칠 때), 같은 스키마의 넓은 테이블 하나의 정보 탭 요청과 DDL 시간(객체 패널). 로컬 컨테이너 기준이다.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "기록용 측정: 연결 시간, 관계 1만 개와 함수 1천 개 조회, 넓은 테이블의 \
    정보·DDL(release로 돌린다)"]
async fn connect_and_catalog_timing() {
    let (_pg, mut config) = start_postgres().await;
    // Windows에서 `localhost`는 `::1`부터 시도해 약 2초를 기다린다(아키텍처 문서 "PostgreSQL 드라이버의 연결과
    // 실행"). 연결 시간을 그 기다림 없이 재려고 IPv4 주소로 붙는다.
    if config.net_ref().host == "localhost" {
        config.net().host = "127.0.0.1".into();
    }
    // 한 트랜잭션에서 테이블 수천 개를 만들면 잠금 테이블이 넘쳐, 프로시저에서 500개마다 커밋한다. 여러
    // 문장을 한 번에 보내면 트랜잭션 블록이 되어 COMMIT이 거절되므로 CALL은 따로 보낸다.
    let setup = observer(&config).await;
    setup
        .batch_execute(
            "CREATE SCHEMA big;
             CREATE PROCEDURE make_big(n int) LANGUAGE plpgsql AS $$
             BEGIN
               FOR i IN 1..n LOOP
                 EXECUTE format('CREATE TABLE big.%I (id int, c02 int)', 't' || lpad(i::text, 5, '0'));
                 IF i % 500 = 0 THEN COMMIT; END IF;
               END LOOP;
             END $$;
             CREATE PROCEDURE make_functions(n int) LANGUAGE plpgsql AS $$
             BEGIN
               FOR i IN 1..n LOOP
                 EXECUTE format('CREATE FUNCTION big.%I(a int) RETURNS int LANGUAGE sql IMMUTABLE AS %L',
                                'f' || lpad(i::text, 5, '0'), 'SELECT a + ' || i);
               END LOOP;
             END $$;",
        )
        .await
        .expect("프로시저를 만들 수 있어야 한다");
    setup
        .batch_execute(&format!("CALL make_big({TABLES})"))
        .await
        .expect("큰 스키마를 만들 수 있어야 한다");
    setup
        .batch_execute(&format!("CALL make_functions({FUNCTIONS})"))
        .await
        .expect("함수를 만들 수 있어야 한다");
    setup
        .batch_execute(&wide_table_sql())
        .await
        .expect("넓은 테이블을 만들 수 있어야 한다");

    let driver = PostgresDriver;
    let mut single = Vec::with_capacity(ROUNDS);
    let mut double = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let one = driver.connect(&config).await.expect("연결되어야 한다");
        single.push(start.elapsed());
        drop(one);

        let start = Instant::now();
        let editor = driver.connect(&config).await.expect("에디터 연결");
        let catalog = driver.connect(&config).await.expect("트리 연결");
        double.push(start.elapsed());
        drop((editor, catalog));
    }

    let mut conn = connect(&config).await;
    let mut relations = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let listed = conn.relations("big").await.expect("관계를 읽어야 한다");
        relations.push(start.elapsed());
        // 넓은 테이블과 그 트리거 함수가 하나씩 더 있다.
        assert_eq!(listed.len(), TABLES + 1);
    }
    let mut functions = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let listed = conn
            .objects(ObjectScope::Schema("big"), ObjectGroup::Functions)
            .await
            .expect("함수를 읽어야 한다");
        functions.push(start.elapsed());
        assert_eq!(listed.len(), FUNCTIONS + 1);
    }
    println!("{}", find::name_times(conn.as_mut(), "t05000").await);
    let (details, ddl, ddl_bytes) = wide_timing(conn.as_mut()).await;

    println!(
        "연결 시간 중앙값: 하나 {:?}, 둘(차례로) {:?}. relations(big, {TABLES}+1개) 중앙값 {:?}. \
         objects(big, 함수 {FUNCTIONS}+1개) 중앙값 {:?}. 정보 탭(big.wide, 열 {WIDE_COLUMNS}개) 중앙값 \
         {details:?}. ddl(big.wide, {ddl_bytes}바이트) 중앙값 {ddl:?}",
        median(single),
        median(double),
        median(relations),
        median(functions)
    );
}
