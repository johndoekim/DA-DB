//! 서버의 세션과 락(#175). `sys.dm_exec_*` 뷰와 `sys.dm_tran_locks`를 읽는다.
//!
//! 다른 로그인의 세션은 서버 권한 `VIEW SERVER STATE`가 있어야 보인다. 없으면 자기 세션만 나온다.

use std::time::Duration;

use dadb_core::{
    Activity, HiddenSessions, LockView, LockWait, QueryError, ServerSession, SessionKey,
    SessionState, SessionStop, StopOutcome,
};

use crate::catalog::{TextRow, cell, flag, text_literal, text_rows};
use crate::connection::SqlServerConnection;

/// 사용자 세션. 실행하고 있으면 묶음 가운데 지금 실행하는 문장을, 아니면 마지막 묶음을 읽는다. 문장의 자리는 바이트이고 글자가 2바이트라
/// 반으로 나눈다. 시간은 음수가 되거나 넘치지 않게 밀리초를 `bigint`로 센다.
///
/// 서버가 간단한 문장의 상수를 매개변수로 바꿔 실행하면 바뀐 글(`SET [n] = @1`)이 나온다.
///
/// 클라이언트는 프로그램이 알린 컴퓨터 이름이고, 알리지 않았으면 주소다.
///
/// 병렬로 실행하는 문장은 요청이 하나이고, 한 연결에 요청이 여럿(MARS)이면 먼저 것을 읽는다.
const SESSIONS_SQL: &str = "SELECT s.session_id, CONVERT(varchar(30), s.login_time, 126), \
            CASE WHEN r.session_id IS NOT NULL THEN 'running' \
                 WHEN s.open_transaction_count > 0 THEN 'open' ELSE 'idle' END, \
            CASE WHEN r.session_id IS NOT NULL THEN CAST(r.total_elapsed_time AS bigint) \
                 ELSE DATEDIFF_BIG(ms, s.last_request_end_time, GETDATE()) END, \
            (SELECT MAX(DATEDIFF_BIG(ms, t.transaction_begin_time, GETDATE())) \
             FROM sys.dm_tran_session_transactions x \
             JOIN sys.dm_tran_active_transactions t ON t.transaction_id = x.transaction_id \
             WHERE x.session_id = s.session_id AND x.is_user_transaction = 1), \
            s.login_name, DB_NAME(s.database_id), \
            COALESCE(NULLIF(s.host_name, ''), c.client_net_address), s.program_name, r.wait_type, \
            CASE WHEN r.session_id IS NULL THEN LEFT(c.text, 100000) \
                 ELSE SUBSTRING(q.text, r.statement_start_offset / 2 + 1, \
                     CASE WHEN r.statement_end_offset < 0 THEN 100000 \
                          ELSE (r.statement_end_offset - r.statement_start_offset) / 2 + 1 END) END, \
            CASE WHEN s.session_id = @@SPID THEN 1 ELSE 0 END \
     FROM sys.dm_exec_sessions s \
     OUTER APPLY (SELECT TOP (1) * FROM sys.dm_exec_requests w \
                  WHERE w.session_id = s.session_id ORDER BY w.request_id) r \
     OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) q \
     OUTER APPLY (SELECT TOP (1) n.client_net_address, t.text FROM sys.dm_exec_connections n \
                  OUTER APPLY sys.dm_exec_sql_text(n.most_recent_sql_handle) t \
                  WHERE n.session_id = s.session_id) c \
     WHERE s.is_user_process = 1";

/// 권한이 없을 때 읽는 자기 로그인의 세션. 연결, 트랜잭션, SQL은 읽는 것이 에러라 비운다. 열은 [`SESSIONS_SQL`]과 같다.
const OWN_SESSIONS_SQL: &str = "SELECT s.session_id, CONVERT(varchar(30), s.login_time, 126), \
            CASE WHEN s.status = 'running' THEN 'running' \
                 WHEN s.open_transaction_count > 0 THEN 'open' ELSE 'idle' END, \
            DATEDIFF_BIG(ms, CASE WHEN s.status = 'running' THEN s.last_request_start_time \
                                  ELSE s.last_request_end_time END, GETDATE()), \
            NULL, s.login_name, DB_NAME(s.database_id), NULLIF(s.host_name, ''), s.program_name, \
            NULL, NULL, CASE WHEN s.session_id = @@SPID THEN 1 ELSE 0 END \
     FROM sys.dm_exec_sessions s WHERE s.is_user_process = 1";

/// 막고 막힌 관계. 음수인 번호는 주인이 없는 분산 트랜잭션이나 서버 자신이라 세션이 아니다. 대상은 지금 DB의 것만 이름을 안다.
/// 서버의 시스템 작업이 기다리는 것은 뺀다. 세션 목록에 없는 번호이고, 서버가 막 떴을 때 여럿이 서로를 기다린다.
const WAITS_SQL: &str = "SELECT r.session_id, r.blocking_session_id, \
            COALESCE(o.name, LOWER(l.resource_type)), l.request_mode \
     FROM sys.dm_exec_requests r \
     JOIN sys.dm_exec_sessions u ON u.session_id = r.session_id AND u.is_user_process = 1 \
     OUTER APPLY (SELECT TOP (1) * FROM sys.dm_tran_locks k \
                  WHERE k.request_session_id = r.session_id AND k.request_status <> 'GRANT') l \
     LEFT JOIN sys.partitions p \
       ON l.resource_type IN ('KEY', 'PAGE', 'RID', 'HOBT') \
      AND l.resource_database_id = DB_ID() AND p.hobt_id = l.resource_associated_entity_id \
     OUTER APPLY (SELECT s.name + '.' + t.name AS name FROM sys.objects t \
                  JOIN sys.schemas s ON s.schema_id = t.schema_id \
                  WHERE l.resource_database_id = DB_ID() \
                    AND t.object_id = CASE WHEN l.resource_type = 'OBJECT' \
                        THEN CAST(l.resource_associated_entity_id AS int) ELSE p.object_id END) o \
     WHERE r.blocking_session_id <> 0 AND r.blocking_session_id <> r.session_id";

/// Azure SQL Database에는 서버 권한이 없고 DB 권한이 그 일을 한다.
const SEES_ALL_SQL: &str = "SELECT CASE WHEN HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER STATE') = 1 \
            OR (SERVERPROPERTY('EngineEdition') = 5 \
                AND HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'VIEW DATABASE STATE') = 1) \
     THEN 1 ELSE 0 END";

pub(crate) async fn activity(conn: &mut SqlServerConnection) -> Result<Activity, QueryError> {
    let sees_all = text_rows(conn, SEES_ALL_SQL)
        .await?
        .first()
        .is_some_and(|row| flag(row, 0));
    let sessions = if sees_all {
        SESSIONS_SQL
    } else {
        OWN_SESSIONS_SQL
    };
    let sessions = text_rows(conn, sessions)
        .await?
        .iter()
        .filter_map(session)
        .collect();
    // 권한이 없으면 `sys.dm_tran_locks`를 읽는 것이 에러다.
    let waits = if sees_all {
        text_rows(conn, WAITS_SQL)
            .await?
            .iter()
            .filter_map(wait)
            .collect()
    } else {
        Vec::new()
    };
    let (hidden, locks) = if sees_all {
        (HiddenSessions::None, LockView::Seen)
    } else {
        (HiddenSessions::Unknown, LockView::Denied)
    };
    let mut activity = Activity {
        sessions,
        waits,
        hidden,
        locks,
    };
    activity.sort();
    Ok(activity)
}

fn session(row: &TextRow) -> Option<ServerSession> {
    let text = |index| {
        cell(row, index)
            .filter(|text| !text.is_empty())
            .map(Into::into)
    };
    Some(ServerSession {
        key: SessionKey {
            id: whole(row, 0)?,
            since: cell(row, 1).unwrap_or_default().into(),
        },
        state: match cell(row, 2) {
            Some("running") => SessionState::Running,
            Some("open") => SessionState::InTransaction,
            _ => SessionState::Idle,
        },
        elapsed: millis(row, 3),
        transaction: millis(row, 4),
        user: text(5),
        database: text(6),
        client: text(7),
        program: text(8),
        waiting: text(9),
        sql: text(10),
        is_self: flag(row, 11),
    })
}

fn wait(row: &TextRow) -> Option<LockWait> {
    Some(LockWait {
        waiter: whole(row, 0)?,
        blocker: whole(row, 1).filter(|id| *id > 0),
        object: cell(row, 2).map(Into::into),
        mode: cell(row, 3).map(Into::into),
    })
}

fn whole(row: &TextRow, index: usize) -> Option<i64> {
    cell(row, index)?.parse().ok()
}

/// 서버의 시계가 바뀌면 음수가 올 수 있다. 0으로 본다.
fn millis(row: &TextRow, index: usize) -> Option<Duration> {
    let millis = whole(row, index)?;
    Some(Duration::from_millis(u64::try_from(millis).unwrap_or(0)))
}

/// 번호와 연결한 때가 모두 같은 세션만 끊는다. `KILL`은 번호를 숫자로만 받는다. 쿼리만 멈추는 명령은 없다.
pub(crate) async fn stop(
    conn: &mut SqlServerConnection,
    key: &SessionKey,
    stop: SessionStop,
) -> Result<StopOutcome, QueryError> {
    debug_assert_eq!(stop, SessionStop::End, "쿼리만 취소할 수는 없다");
    let sql = format!(
        "IF EXISTS (SELECT 1 FROM sys.dm_exec_sessions WHERE session_id = {id} \
             AND CONVERT(varchar(30), login_time, 126) = {since}) \
         BEGIN KILL {id}; SELECT 1 END ELSE SELECT 0",
        id = key.id,
        since = text_literal(&key.since),
    );
    match text_rows(conn, &sql).await {
        Ok(rows) if rows.first().is_some_and(|row| flag(row, 0)) => Ok(StopOutcome::Sent),
        Ok(_) => Ok(StopOutcome::Gone),
        // 확인한 뒤 끊기 전에 끝났다: `Process ID … is not an active process ID`.
        Err(QueryError::Server(error)) if error.native_code == Some(6106) => Ok(StopOutcome::Gone),
        Err(error) => Err(error),
    }
}
