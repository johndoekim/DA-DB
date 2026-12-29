//! 서버에서 실행 중인 쿼리. HTTP 연결은 요청 사이에 서버에 남지 않으므로 쉬는 세션은 없고 도는 문장만 있다.

use std::time::Duration;

use dadb_core::{
    Activity, HiddenSessions, LockView, QueryError, ServerSession, SessionKey, SessionState,
    StopOutcome,
};

use crate::ask::{Row, ask, literal};
use crate::cancel::{self, NOTHING_TO_KILL};
use crate::client::Failure;
use crate::connection::ClickHouseConnection;

/// 멈추라는 요청의 답을 기다리는 시간. 결과를 보내다 막힌 쿼리(다른 앱이 다 받지 않고 둔 것)는 서버가 멈추기로 하고도 막힌 것이
/// 풀릴 때까지 답하지 않는다. 없는 쿼리와 권한이 없는 것은 바로 답한다.
const STOP_WAIT: Duration = Duration::from_secs(3);

/// 쿼리에는 번호가 없고 이름(`query_id`)만 있다. 목록에서 알아보게 짧은 수를 붙이고, 가리킬 때는 이름을 쓴다. 긴 `INSERT`가 여럿
/// 있어도 답이 커지지 않게 SQL은 앞부분만 읽는다.
const QUERIES_SQL: &str = "SELECT query_id, toInt64(cityHash64(query_id) % 1000000), \
            toInt64(greatest(elapsed, 0) * 1000), user, current_database, \
            replaceOne(toString(address), '::ffff:', ''), \
            if(client_name != '', client_name, http_user_agent), \
            substringUTF8(query, 1, 100000), query_id = queryID() \
     FROM system.processes";

/// 다른 사용자의 쿼리도 모두 보인다. 볼 권한이 없으면 서버가 조회를 거절한다.
pub(crate) async fn activity(conn: &mut ClickHouseConnection) -> Result<Activity, QueryError> {
    let rows = ask(conn, QUERIES_SQL).await?;
    let mut activity = Activity {
        sessions: rows.iter().map(query).collect(),
        waits: Vec::new(),
        hidden: HiddenSessions::None,
        locks: LockView::Seen,
    };
    activity.sort();
    Ok(activity)
}

fn query(row: &Row) -> ServerSession {
    ServerSession {
        key: SessionKey {
            id: row.number(1).unwrap_or_default(),
            since: row.text(0),
        },
        state: SessionState::Running,
        elapsed: row
            .number(2)
            .and_then(|millis| u64::try_from(millis).ok())
            .map(Duration::from_millis),
        transaction: None,
        user: row.filled(3),
        database: row.filled(4),
        client: row.filled(5),
        program: row.filled(6),
        waiting: None,
        sql: row.filled(7),
        is_self: row.is(8),
    }
}

/// 쿼리를 멈춘다. 이미 끝났으면 새 서버는 오류로, 옛 서버는 빈 답으로 알린다.
pub(crate) async fn stop(
    conn: &mut ClickHouseConnection,
    key: &SessionKey,
) -> Result<StopOutcome, QueryError> {
    let sql = format!("KILL QUERY WHERE query_id = {} ASYNC", literal(&key.since));
    let kill = cancel::ask(&mut conn.client, &sql, &[]);
    let Ok(answer) = tokio::time::timeout(STOP_WAIT, kill).await else {
        return Ok(StopOutcome::Sent);
    };
    match answer.map_err(Failure::into_cause) {
        Ok(true) => Ok(StopOutcome::Sent),
        Ok(false) => Ok(StopOutcome::Gone),
        Err(Err(err)) if err.native_code == Some(NOTHING_TO_KILL) => Ok(StopOutcome::Gone),
        Err(Err(err)) => Err(conn.failure(err)),
        Err(Ok(cause)) => Err(QueryError::ConnectionLost(cause)),
    }
}
