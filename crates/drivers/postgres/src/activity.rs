//! 서버의 세션과 락(#175). `pg_stat_activity`와 `pg_locks`를 읽는다.
//!
//! 다른 사용자의 세션은 `pg_read_all_stats` 역할이 있어야 하는 일과 SQL이 보인다. 없으면 번호, 사용자, DB만 보이고 나머지는 NULL이다.

use std::time::Duration;

use dadb_core::{
    Activity, HiddenSessions, LockView, LockWait, QueryError, ServerSession, SessionKey,
    SessionState, SessionStop, StopOutcome,
};
use tokio_postgres::types::Type;
use tokio_postgres::{Client, Row};

use crate::cancel::PgCancelHandle;
use crate::catalog::{query, unexpected};

/// 연결한 때. 시간대 설정과 상관없이 같은 글이 되게 UTC로 바꾼다. 볼 수 없으면 NULL이다.
const SINCE: &str = "to_char(a.backend_start AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.US')";

/// 클라이언트의 세션. 서버가 스스로 띄운 것은 뺀다. `backend_type`은 10부터 있어 행을 JSON으로 바꿔 읽는다.
///
/// 권한이 없으면 다른 사용자의 `backend_type`이 NULL이라 이것만으로는 가를 수 없다. 논리 복제를 띄우는 작업은 사용자가 있지만 DB가
/// 없다. 클라이언트의 세션에는 늘 DB가 있다.
///
/// 하는 일이 있는 세션의 시간은 그 문장을 시작한 뒤이고, 나머지는 그 상태가 된 뒤다.
fn sessions_sql() -> String {
    format!(
        "SELECT a.pid, {SINCE}, a.state, \
                extract(epoch FROM pg_catalog.clock_timestamp() - \
                    CASE WHEN a.state = 'active' THEN a.query_start ELSE a.state_change END)::float8, \
                extract(epoch FROM pg_catalog.clock_timestamp() - a.xact_start)::float8, \
                a.usename::text, a.datname::text, pg_catalog.host(a.client_addr), \
                nullif(a.application_name, ''), \
                CASE WHEN a.state = 'active' AND a.wait_event_type <> 'Client' \
                     THEN a.wait_event_type || ': ' || a.wait_event END, \
                nullif(a.query, ''), a.pid = pg_catalog.pg_backend_pid() \
         FROM pg_catalog.pg_stat_activity a \
         WHERE a.usesysid IS NOT NULL AND a.datid IS NOT NULL \
           AND coalesce(pg_catalog.to_jsonb(a) ->> 'backend_type', 'client backend') = 'client backend'"
    )
}

/// 막고 막힌 관계. 기다리는 세션에만 `pg_blocking_pids`를 부른다(서버의 락 표를 잠깐 잠근다).
///
/// 행 때문에 기다리는 세션은 앞 트랜잭션이 끝나기를 기다린다고만 나온다. 그 세션이 얻어 둔 튜플 락에서 어느 테이블인지 안다. 다른 DB의
/// 테이블은 이름을 알 수 없다. 번호 0은 준비된 트랜잭션(`PREPARE TRANSACTION`)이다.
const WAITS_SQL: &str = "SELECT l.pid, b.pid, coalesce( \
            (SELECT n.nspname || '.' || c.relname FROM pg_catalog.pg_class c \
             JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE c.oid = coalesce(l.relation, t.relation) \
               AND coalesce(l.database, t.database) IN \
                   (0, (SELECT d.oid FROM pg_catalog.pg_database d \
                        WHERE d.datname = pg_catalog.current_database()))), \
            l.locktype), l.mode \
     FROM pg_catalog.pg_locks l \
     CROSS JOIN LATERAL (SELECT DISTINCT u.pid \
                         FROM unnest(pg_catalog.pg_blocking_pids(l.pid)) u (pid)) b \
     LEFT JOIN LATERAL (SELECT k.relation, k.database FROM pg_catalog.pg_locks k \
                        WHERE k.pid = l.pid AND k.locktype = 'tuple' AND k.granted \
                          AND l.relation IS NULL LIMIT 1) t ON true \
     WHERE NOT l.granted ORDER BY l.pid, b.pid";

pub(crate) async fn activity(
    client: &Client,
    cancel: &PgCancelHandle,
) -> Result<Activity, QueryError> {
    let sessions = query(client, cancel, &sessions_sql(), &[])
        .await?
        .iter()
        .map(session)
        .collect::<Result<Vec<_>, _>>()?;
    let waits = query(client, cancel, WAITS_SQL, &[])
        .await?
        .iter()
        .map(wait)
        .collect::<Result<Vec<_>, _>>()?;
    let hidden = sessions
        .iter()
        .filter(|session| session.state == SessionState::Hidden)
        .count();
    let mut activity = Activity {
        sessions,
        waits,
        hidden: match hidden {
            0 => HiddenSessions::None,
            count => HiddenSessions::Some(count),
        },
        locks: LockView::Seen,
    };
    activity.sort();
    Ok(activity)
}

fn session(row: &Row) -> Result<ServerSession, QueryError> {
    let state = match text(row, 2)?.as_deref() {
        None => SessionState::Hidden,
        Some("active" | "fastpath function call") => SessionState::Running,
        Some("idle in transaction" | "idle in transaction (aborted)") => {
            SessionState::InTransaction
        }
        Some(_) => SessionState::Idle,
    };
    Ok(ServerSession {
        key: SessionKey {
            id: row.try_get::<_, i32>(0).map_err(unexpected)?.into(),
            since: text(row, 1)?.unwrap_or_default(),
        },
        state,
        elapsed: seconds(row, 3)?,
        transaction: seconds(row, 4)?,
        user: text(row, 5)?,
        database: text(row, 6)?,
        client: text(row, 7)?,
        program: text(row, 8)?,
        waiting: text(row, 9)?,
        // 볼 수 없는 세션은 서버가 안내 글(`<insufficient privilege>`)을 넣는다.
        sql: text(row, 10)?.filter(|_| state != SessionState::Hidden),
        is_self: row.try_get(11).map_err(unexpected)?,
    })
}

fn wait(row: &Row) -> Result<LockWait, QueryError> {
    let blocker: i32 = row.try_get(1).map_err(unexpected)?;
    Ok(LockWait {
        waiter: row.try_get::<_, i32>(0).map_err(unexpected)?.into(),
        blocker: (blocker != 0).then(|| blocker.into()),
        object: text(row, 2)?,
        mode: text(row, 3)?,
    })
}

fn text(row: &Row, index: usize) -> Result<Option<Box<str>>, QueryError> {
    Ok(row
        .try_get::<_, Option<String>>(index)
        .map_err(unexpected)?
        .map(Into::into))
}

/// 서버의 시계가 뒤로 가면 음수가 올 수 있다. 0으로 본다.
fn seconds(row: &Row, index: usize) -> Result<Option<Duration>, QueryError> {
    Ok(row
        .try_get::<_, Option<f64>>(index)
        .map_err(unexpected)?
        .and_then(|seconds| Duration::try_from_secs_f64(seconds.max(0.0)).ok()))
}

/// 번호와 연결한 때가 모두 같은 세션만 멈춘다. 그런 세션이 없으면 이미 끝난 것이다.
pub(crate) async fn stop(
    client: &Client,
    cancel: &PgCancelHandle,
    key: &SessionKey,
    stop: SessionStop,
) -> Result<StopOutcome, QueryError> {
    let function = match stop {
        SessionStop::Cancel => "pg_cancel_backend",
        SessionStop::End => "pg_terminate_backend",
    };
    let sql = format!(
        "SELECT pg_catalog.{function}(a.pid) FROM pg_catalog.pg_stat_activity a \
         WHERE a.pid = $1 AND {SINCE} = $2"
    );
    let Ok(id) = i32::try_from(key.id) else {
        return Ok(StopOutcome::Gone);
    };
    let since: &str = &key.since;
    let rows = query(
        client,
        cancel,
        &sql,
        &[(&id, Type::INT4), (&since, Type::TEXT)],
    )
    .await?;
    // 신호를 보내는 사이에 끝났으면 `false`다.
    match rows.first() {
        Some(row) if row.try_get(0).map_err(unexpected)? => Ok(StopOutcome::Sent),
        _ => Ok(StopOutcome::Gone),
    }
}
