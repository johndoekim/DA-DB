//! 기록용 측정(#24, 함수 조회는 #68). 실행할 때만 돈다:
//! `cargo test --release -p dadb-driver-postgres --test catalog_timing -- --ignored --nocapture`

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use common::NetConfig as _;

use std::time::{Duration, Instant};

use common::{connect, observer, start_postgres};
use dadb_core::{Driver, ObjectGroup, ObjectScope};
use dadb_driver_postgres::PostgresDriver;

const ROUNDS: usize = 20;
const TABLES: usize = 10_000;
const FUNCTIONS: usize = 1_000;

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// 연결 하나와 둘(차례로 맺기, 앱의 `session::open`과 같다. 에디터는 첫 연결 뒤 쓸 수 있고 트리는 둘째 연결
/// 뒤에 뜬다)의 연결 시간, 관계 1만 개 스키마의 관계 목록 조회 시간, 같은 스키마의 함수 1천 개 조회 시간(함수
/// 폴더를 펼칠 때). 로컬 컨테이너 기준이다.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "기록용 측정: 연결 시간, 관계 1만 개와 함수 1천 개 조회(release로 돌린다)"]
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
                 EXECUTE format('CREATE TABLE big.%I (c01 int, c02 int)', 't' || lpad(i::text, 5, '0'));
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
        assert_eq!(listed.len(), TABLES);
    }
    let mut functions = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let listed = conn
            .objects(ObjectScope::Schema("big"), ObjectGroup::Functions)
            .await
            .expect("함수를 읽어야 한다");
        functions.push(start.elapsed());
        assert_eq!(listed.len(), FUNCTIONS);
    }

    println!(
        "연결 시간 중앙값: 하나 {:?}, 둘(차례로) {:?}. relations(big, {TABLES}개) 중앙값 {:?}. \
         objects(big, 함수 {FUNCTIONS}개) 중앙값 {:?}",
        median(single),
        median(double),
        median(relations),
        median(functions)
    );
}
