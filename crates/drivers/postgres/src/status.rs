//! 서버 상태의 표본(#176). `pg_stat_database`의 합계와 `pg_stat_activity`의 세션 수를 읽는다.
//!
//! 서버는 세션이 쉴 때 통계를 모은다. 긴 문장이 읽고 쓴 것은 그 문장이 끝날 때 한꺼번에 는다.
//! 14까지는 쉬는 세션의 마지막 통계가 그 세션의 다음 문장이 끝날 때 는다.

use std::time::Instant;

use dadb_core::{
    ProductVersion, QueryError, StatusGraph, StatusLine, StatusSample, StatusUnit, Text,
};
use tokio_postgres::{Client, Row};

use crate::cancel::PgCancelHandle;
use crate::catalog::{query, unexpected};

/// 값의 순서는 [`graphs`]의 선과 같다. 마지막 열은 블록의 크기다.
///
/// 다른 사용자의 세션이 하는 일은 `pg_read_all_stats`가 있어야 보인다(`state`가 NULL이다). 하나라도 볼 수 없으면 실행 중인 수를 모르는
/// 것으로 한다. 세션을 가르는 조건은 [`crate::activity`]와 같다.
const COUNTS_SQL: &str = "SELECT s.total, \
            CASE WHEN s.total = s.known THEN s.running END, \
            CASE WHEN s.total = s.known THEN s.open END, \
            d.committed, d.rolled_back, d.returned, d.fetched, \
            d.inserted, d.updated, d.deleted, d.read, WAL, d.hit, \
            pg_catalog.current_setting('block_size')::int8 \
     FROM (SELECT count(*) AS total, count(a.state) AS known, \
                  count(*) FILTER (WHERE a.state IN ('active', 'fastpath function call')) AS running, \
                  count(*) FILTER (WHERE a.state LIKE 'idle in transaction%') AS open \
           FROM pg_catalog.pg_stat_activity a \
           WHERE a.usesysid IS NOT NULL AND a.datid IS NOT NULL \
             AND coalesce(pg_catalog.to_jsonb(a) ->> 'backend_type', 'client backend') \
                 = 'client backend') s \
     CROSS JOIN (SELECT sum(xact_commit)::int8 AS committed, sum(xact_rollback)::int8 AS rolled_back, \
                        sum(tup_returned)::int8 AS returned, sum(tup_fetched)::int8 AS fetched, \
                        sum(tup_inserted)::int8 AS inserted, sum(tup_updated)::int8 AS updated, \
                        sum(tup_deleted)::int8 AS deleted, \
                        sum(blks_read)::int8 AS read, sum(blks_hit)::int8 AS hit \
                 FROM pg_catalog.pg_stat_database) d";

/// 이제까지 쓴 WAL의 바이트. 복제본은 쓰지 않는다.
const WAL: &str = "CASE WHEN NOT pg_catalog.pg_is_in_recovery() \
     THEN pg_catalog.pg_wal_lsn_diff(pg_catalog.pg_current_wal_lsn(), '0/0')::int8 END";

/// 값의 수. 마지막의 블록 크기는 뺀다.
const VALUES: usize = 13;

/// 블록으로 센 값의 자리.
const BLOCKS: [usize; 2] = [10, 12];

pub(crate) fn graphs() -> Vec<StatusGraph> {
    vec![
        StatusGraph {
            title: Text::new("세션", "Sessions"),
            unit: StatusUnit::Count,
            lines: vec![
                StatusLine::now(Text::new("전체", "All")),
                StatusLine::now(Text::new("실행 중", "Running")),
                StatusLine::now(Text::new("트랜잭션 열림", "In transaction")),
            ],
        },
        StatusGraph {
            title: Text::new("트랜잭션", "Transactions"),
            unit: StatusUnit::PerSecond,
            lines: vec![
                StatusLine::total(Text::new("커밋", "Commits")),
                StatusLine::total(Text::new("롤백", "Rollbacks")),
            ],
        },
        StatusGraph {
            title: Text::new("읽은 행", "Rows read"),
            unit: StatusUnit::PerSecond,
            lines: vec![
                StatusLine::total(Text::new("스캔", "Scanned")),
                StatusLine::total(Text::new("인덱스로 가져옴", "Fetched by index")),
            ],
        },
        StatusGraph {
            title: Text::new("쓴 행", "Rows written"),
            unit: StatusUnit::PerSecond,
            lines: vec![
                StatusLine::total(Text::new("추가", "Inserted")),
                StatusLine::total(Text::new("수정", "Updated")),
                StatusLine::total(Text::new("삭제", "Deleted")),
            ],
        },
        StatusGraph {
            title: Text::new("디스크", "Disk"),
            unit: StatusUnit::BytesPerSecond,
            lines: vec![
                StatusLine::total(Text::new("데이터 읽기", "Data read")),
                StatusLine::total(Text::new("WAL 쓰기", "WAL written")),
            ],
        },
        StatusGraph {
            title: Text::new("캐시에서 읽음", "Read from cache"),
            unit: StatusUnit::BytesPerSecond,
            lines: vec![StatusLine::total(Text::new("공유 버퍼", "Shared buffers"))],
        },
    ]
}

pub(crate) async fn sample(
    client: &Client,
    cancel: &PgCancelHandle,
    server: Option<ProductVersion>,
) -> Result<StatusSample, QueryError> {
    // 10보다 앞의 서버는 WAL 함수의 이름이 다르다.
    let wal = match server {
        Some(server) if server.major < 10 => "NULL::int8",
        _ => WAL,
    };
    let rows = query(client, cancel, &COUNTS_SQL.replace("WAL", wal), &[]).await?;
    let taken = Instant::now();
    let Some(row) = rows.first() else {
        let values = vec![None; VALUES];
        return Ok(StatusSample { taken, values });
    };
    let block = value(row, VALUES)?;
    let values = (0..VALUES)
        .map(|at| {
            let value = value(row, at)?;
            Ok(if BLOCKS.contains(&at) {
                value
                    .zip(block)
                    .and_then(|(blocks, size)| blocks.checked_mul(size))
            } else {
                value
            })
        })
        .collect::<Result<Vec<_>, QueryError>>()?;
    Ok(StatusSample { taken, values })
}

fn value(row: &Row, at: usize) -> Result<Option<u64>, QueryError> {
    let value: Option<i64> = row.try_get(at).map_err(unexpected)?;
    Ok(value.and_then(|value| value.try_into().ok()))
}
