//! 결과를 끝까지 받는 도우미.

use std::sync::Arc;

use dadb_core::{ChunkLimit, Connection, Execution, ResultRows};

/// `sql`의 모든 행.
pub async fn read(conn: &mut dyn Connection, sql: &str) -> ResultRows {
    let Execution::Rows(mut stream) = conn
        .execute(sql)
        .await
        .unwrap_or_else(|err| panic!("실행되어야 한다: {err:?}\n{sql}"))
    else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    let mut rows = ResultRows::new(Arc::clone(stream.columns()));
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: usize::MAX,
    };
    while let Some(chunk) = stream
        .next_chunk(limit)
        .await
        .unwrap_or_else(|err| panic!("행을 받아야 한다: {err:?}\n{sql}"))
    {
        rows.push_chunk(chunk).expect("열 수가 같다");
    }
    rows
}
