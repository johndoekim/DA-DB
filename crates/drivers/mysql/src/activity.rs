//! 서버의 세션과 락(#175). `information_schema.PROCESSLIST`와 `InnoDB`의 락 대기를 읽는다.
//!
//! 다른 사용자의 세션, 트랜잭션, 락은 `PROCESS` 권한이 있어야 보인다. 없으면 자기 사용자의 세션만 나오고, 몇 개가 가려졌는지 알 길이
//! 없다.

use std::collections::HashMap;
use std::time::Duration;

use dadb_core::{
    Activity, HiddenSessions, LockView, LockWait, QueryError, ServerSession, SessionKey,
    SessionState, SessionStop, StopOutcome,
};

use crate::catalog::{TextRow, cell, text_rows};
use crate::connection::MySqlConnection;
use crate::handshake::Flavor;

/// 서버가 스스로 띄운 스레드(이벤트 스케줄러, 복제)는 뺀다. 긴 `INSERT`가 여럿 있어도 답이 커지지 않게 SQL은 앞부분만 읽는다.
const SESSIONS_SQL: &str = "SELECT ID, COMMAND, TIME, USER, DB, HOST, STATE, LEFT(INFO, 100000), \
            ID = CONNECTION_ID() \
     FROM information_schema.PROCESSLIST \
     WHERE USER NOT IN ('event_scheduler', 'system user') AND COMMAND <> 'Daemon'";

/// 열린 트랜잭션과 지난 초, 상태. 행을 기다리면 상태가 `LOCK WAIT`이고, 세션 목록에는 그런 말이 없다.
const TRANSACTIONS_SQL: &str = "SELECT trx_mysql_thread_id, \
            GREATEST(TIMESTAMPDIFF(SECOND, trx_started, NOW()), 0), trx_state \
     FROM information_schema.INNODB_TRX WHERE trx_mysql_thread_id > 0";

/// 행 락(MySQL 8.0부터).
const ROW_WAITS_SQL: &str = "SELECT r.trx_mysql_thread_id, b.trx_mysql_thread_id, \
            CONCAT(l.OBJECT_SCHEMA, '.', l.OBJECT_NAME), l.LOCK_MODE \
     FROM performance_schema.data_lock_waits w \
     JOIN information_schema.INNODB_TRX r ON r.trx_id = w.REQUESTING_ENGINE_TRANSACTION_ID \
     JOIN information_schema.INNODB_TRX b ON b.trx_id = w.BLOCKING_ENGINE_TRANSACTION_ID \
     JOIN performance_schema.data_locks l ON l.ENGINE_LOCK_ID = w.REQUESTING_ENGINE_LOCK_ID \
                                         AND l.ENGINE = w.ENGINE";

/// 행 락(MariaDB, MySQL 5.7). `lock_table`은 따옴표가 붙은 이름이다.
const OLD_ROW_WAITS_SQL: &str = "SELECT r.trx_mysql_thread_id, b.trx_mysql_thread_id, \
            REPLACE(l.lock_table, '`', ''), l.lock_mode \
     FROM information_schema.INNODB_LOCK_WAITS w \
     JOIN information_schema.INNODB_TRX r ON r.trx_id = w.requesting_trx_id \
     JOIN information_schema.INNODB_TRX b ON b.trx_id = w.blocking_trx_id \
     JOIN information_schema.INNODB_LOCKS l ON l.lock_id = w.requested_lock_id";

/// 테이블 정의의 락(`ALTER TABLE`이 열린 트랜잭션을 기다리는 일). 서버는 누가 막는지를 적지 않아 종류로 맞춘다: 독점 락은 얻은 락 모두가
/// 막고, 나머지는 독점 락(기다리는 것도)과 쓰기를 막는 락이 막는다.
const METADATA_WAITS_SQL: &str = "SELECT wt.PROCESSLIST_ID, bt.PROCESSLIST_ID, \
            CONCAT(w.OBJECT_SCHEMA, '.', w.OBJECT_NAME), w.LOCK_TYPE \
     FROM performance_schema.metadata_locks w \
     JOIN performance_schema.metadata_locks b \
       ON b.OBJECT_TYPE = w.OBJECT_TYPE AND b.OBJECT_SCHEMA = w.OBJECT_SCHEMA \
      AND b.OBJECT_NAME = w.OBJECT_NAME AND b.OWNER_THREAD_ID <> w.OWNER_THREAD_ID \
     JOIN performance_schema.threads wt ON wt.THREAD_ID = w.OWNER_THREAD_ID \
     JOIN performance_schema.threads bt ON bt.THREAD_ID = b.OWNER_THREAD_ID \
     WHERE w.OBJECT_TYPE = 'TABLE' AND w.LOCK_STATUS = 'PENDING' \
       AND wt.PROCESSLIST_ID IS NOT NULL AND bt.PROCESSLIST_ID IS NOT NULL \
       AND (CASE WHEN w.LOCK_TYPE = 'EXCLUSIVE' THEN b.LOCK_STATUS = 'GRANTED' \
                 ELSE b.LOCK_TYPE IN ('EXCLUSIVE', 'SHARED_NO_READ_WRITE', 'SHARED_NO_WRITE') END)";

/// 권한이 없다는 서버 에러: `PROCESS` 같은 전역 권한(1227), 테이블의 `SELECT`(1142), DB(1044).
const DENIED: [i32; 3] = [1227, 1142, 1044];

/// 락 대기를 적어 두는 곳. 서버 종류와 버전마다 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockTables {
    /// `performance_schema`(MySQL 8.0부터)
    Performance,
    /// `information_schema.INNODB_LOCK_WAITS`(MariaDB, MySQL 5.7). 테이블 정의의 락은 알 수 없다.
    Information,
}

impl LockTables {
    pub(crate) fn of(flavor: Flavor, version: (u16, u16, u16)) -> Self {
        if flavor == Flavor::MySql && version >= (8, 0, 0) {
            Self::Performance
        } else {
            Self::Information
        }
    }

    fn queries(self) -> &'static [&'static str] {
        match self {
            Self::Performance => &[ROW_WAITS_SQL, METADATA_WAITS_SQL],
            Self::Information => &[OLD_ROW_WAITS_SQL],
        }
    }
}

pub(crate) async fn activity(
    conn: &mut MySqlConnection,
    tables: LockTables,
) -> Result<Activity, QueryError> {
    let mut sessions: Vec<ServerSession> = text_rows(conn, SESSIONS_SQL)
        .await?
        .iter()
        .filter_map(session)
        .collect();
    let transactions = allowed(text_rows(conn, TRANSACTIONS_SQL).await)?;
    // `INNODB_TRX`는 `PROCESS`가 있어야 읽는다. 그 권한이 없으면 세션도 자기 것만 보인 것이다.
    let hidden = match transactions {
        Some(_) => HiddenSessions::None,
        None => HiddenSessions::Unknown,
    };
    let open: HashMap<i64, &TextRow> = transactions
        .iter()
        .flatten()
        .filter_map(|row| Some((whole(row, 0)?, row)))
        .collect();
    for session in &mut sessions {
        let Some(transaction) = open.get(&session.key.id) else {
            continue;
        };
        session.transaction = seconds(transaction, 1);
        if session.state == SessionState::Idle {
            session.state = SessionState::InTransaction;
        }
        if session.waiting.is_none() {
            let state = cell(transaction, 2).filter(|state| *state == "LOCK WAIT");
            session.waiting = state.map(Into::into);
        }
    }
    let mut waits = Vec::new();
    let mut locks = LockView::Seen;
    for sql in tables.queries() {
        match allowed(text_rows(conn, sql).await)? {
            Some(rows) => waits.extend(rows.iter().filter_map(wait)),
            None => locks = LockView::Denied,
        }
    }
    let mut activity = Activity {
        sessions,
        waits,
        hidden,
        locks,
    };
    activity.sort();
    Ok(activity)
}

/// 권한이 없어 읽지 못한 것은 `None`이다.
fn allowed(rows: Result<Vec<TextRow>, QueryError>) -> Result<Option<Vec<TextRow>>, QueryError> {
    match rows {
        Ok(rows) => Ok(Some(rows)),
        Err(QueryError::Server(error))
            if error.native_code.is_some_and(|code| DENIED.contains(&code)) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn session(row: &TextRow) -> Option<ServerSession> {
    let text = |index| {
        cell(row, index)
            .filter(|text| !text.is_empty())
            .map(Into::into)
    };
    let state = match cell(row, 1) {
        Some("Sleep") => SessionState::Idle,
        _ => SessionState::Running,
    };
    // `주소:포트`. IPv6 주소에도 `:`가 있어 마지막 것에서 자른다.
    let client = cell(row, 5).map(|host| host.rsplit_once(':').map_or(host, |(host, _)| host));
    Some(ServerSession {
        key: SessionKey {
            id: whole(row, 0)?,
            // 서버는 다시 시작하기 전까지 번호를 다시 쓰지 않는다.
            since: Box::default(),
        },
        state,
        elapsed: seconds(row, 2),
        transaction: None,
        user: text(3),
        database: text(4),
        client: client.filter(|host| !host.is_empty()).map(Into::into),
        program: None,
        // 나머지 상태(`executing`, `Sending data`)는 하는 일이다.
        waiting: cell(row, 6)
            .filter(|state| state.starts_with("Waiting") || *state == "System lock")
            .map(Into::into),
        sql: text(7),
        is_self: cell(row, 8) == Some("1"),
    })
}

fn wait(row: &TextRow) -> Option<LockWait> {
    Some(LockWait {
        waiter: whole(row, 0)?,
        blocker: Some(whole(row, 1)?),
        object: cell(row, 2).map(Into::into),
        mode: cell(row, 3).map(Into::into),
    })
}

fn whole(row: &TextRow, index: usize) -> Option<i64> {
    cell(row, index)?.parse().ok()
}

/// 서버의 시계가 바뀌면 음수가 올 수 있다. 0으로 본다.
fn seconds(row: &TextRow, index: usize) -> Option<Duration> {
    let seconds = whole(row, index)?;
    Some(Duration::from_secs(u64::try_from(seconds).unwrap_or(0)))
}

/// 서버는 없는 번호에 `Unknown thread id`(1094)로 답한다.
pub(crate) async fn stop(
    conn: &mut MySqlConnection,
    key: &SessionKey,
    stop: SessionStop,
) -> Result<StopOutcome, QueryError> {
    let sql = match stop {
        SessionStop::Cancel => format!("KILL QUERY {}", key.id),
        SessionStop::End => format!("KILL {}", key.id),
    };
    match conn.command(&sql).await {
        Ok(_) => Ok(StopOutcome::Sent),
        Err(QueryError::Server(error)) if error.native_code == Some(1094) => Ok(StopOutcome::Gone),
        Err(error) => Err(error),
    }
}
