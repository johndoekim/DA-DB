//! 측정용: 테이블 1만 개 DB의 관계 목록 조회 시간.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use std::time::Instant;

use dadb_core::{Connection, Execution};

use common::{MARIADB_LATEST, MYSQL_LATEST, Server, connect, start};

const TABLES: usize = 10_000;

#[tokio::test]
#[ignore = "측정용: 테이블 1만 개 관계 목록 시간(release로 돌린다, 몇 분 걸린다)"]
async fn ten_thousand_relations_time() {
    for server in [Server::MySql(MYSQL_LATEST), Server::MariaDb(MARIADB_LATEST)] {
        let running = start(server).await;
        let mut conn = connect(&running.root_config().await).await;
        let conn: &mut dyn Connection = conn.as_mut();
        // 만드는 시간은 재지 않는다. DDL마다 디스크에 쓰지 않게 해 준비를 줄인다(조회 시간과 상관없다).
        for sql in [
            "SET GLOBAL innodb_flush_log_at_trx_commit = 0",
            "SET GLOBAL sync_binlog = 0",
        ] {
            let _ = conn.execute(sql).await;
        }
        let created = Instant::now();
        for index in 0..TABLES {
            let sql = format!("CREATE TABLE t{index:05} (id INT PRIMARY KEY, v VARCHAR(20))");
            let Execution::Command { .. } = conn.execute(&sql).await.expect("만들어야 한다")
            else {
                panic!("열 없는 결과여야 한다");
            };
        }
        let created = created.elapsed();
        let mut times = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            let relations = conn.relations("test").await.expect("읽어야 한다");
            times.push(started.elapsed());
            assert_eq!(relations.len(), TABLES);
        }
        times.sort();
        println!(
            "{server:?}: 테이블 {TABLES}개 관계 목록 중앙값 {:?} (5회 {times:?}), 만드는 데 \
             {created:?}",
            times[2]
        );
    }
}
