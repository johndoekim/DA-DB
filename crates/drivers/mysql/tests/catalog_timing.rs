//! 측정용: 테이블 1만 개 DB의 관계 목록 조회 시간, 테이블 1,000개 DB에서 참조하는 외래 키를 찾는 시간(#158).

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;
#[path = "../../../core/tests/common/find.rs"]
#[allow(dead_code, reason = "여기서는 시간만 잰다")]
mod find;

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
        println!("{}", find::name_times(conn, "t05000").await);
    }
}

/// 테이블 1,000개가 `parent`를 참조할 때와 아무도 참조하지 않는 테이블을 물을 때. 처음 한 번은 테이블 정의가 서버의 캐시에
/// 없을 때(`FLUSH TABLES` 뒤)다.
#[tokio::test]
#[ignore = "측정용(#158): cargo test --release -p dadb-driver-mysql --test catalog_timing -- --ignored referencing --nocapture"]
async fn referencing_keys_time() {
    const CHILDREN: usize = 1_000;
    for server in [Server::MySql(MYSQL_LATEST), Server::MariaDb(MARIADB_LATEST)] {
        let running = start(server).await;
        let mut conn = connect(&running.root_config().await).await;
        let conn: &mut dyn Connection = conn.as_mut();
        for sql in [
            "SET GLOBAL innodb_flush_log_at_trx_commit = 0",
            "SET GLOBAL sync_binlog = 0",
            "CREATE TABLE parent (id INT PRIMARY KEY)",
        ] {
            let _ = conn.execute(sql).await;
        }
        for index in 0..CHILDREN {
            let sql = format!(
                "CREATE TABLE c{index:04} (id INT PRIMARY KEY, parent_id INT, \
                 FOREIGN KEY (parent_id) REFERENCES parent (id))"
            );
            let _ = conn.execute(&sql).await.expect("만들어야 한다");
        }
        for (relation, found) in [("parent", CHILDREN), ("c0500", 0)] {
            let _ = conn.execute("FLUSH TABLES").await;
            let mut times = Vec::new();
            for _ in 0..6 {
                let started = Instant::now();
                let keys = conn.referencing_keys("test", relation).await;
                times.push(started.elapsed());
                assert_eq!(keys.expect("읽어야 한다").len(), found);
            }
            println!(
                "{server:?} {relation}({found}개): 처음 {:?}, 그 뒤 {:?}",
                times[0],
                &times[1..]
            );
        }
    }
}
