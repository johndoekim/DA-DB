//! 서버의 세션과 락(#175). 드라이버가 [`Connection::activity`](crate::Connection::activity)로 준다.
//!
//! 여기에는 다른 사용자가 실행한 SQL이 들어 있다. 비밀번호가 든 문장일 수 있으므로 로그와 파일에 남기지 않는다. 그래서
//! [`ServerSession`]의 `Debug`는 SQL을 가린다.

use std::fmt;
use std::time::Duration;

/// 이 연결로 다른 세션에 할 수 있는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionTools {
    /// 서버에 세션이 없다(SQLite).
    None,
    /// 실행 중인 쿼리를 보고 멈춘다. 쿼리와 따로 있는 세션이 없다(`ClickHouse`).
    Cancel,
    /// 세션을 보고 끊는다. 다른 세션의 쿼리만 멈추는 명령은 없다(SQL Server).
    End,
    /// 세션을 보고 끊고, 쿼리만 취소할 수도 있다.
    CancelAndEnd,
}

/// 세션 하나를 가리키는 값. 서버는 끝난 세션의 번호를 다시 쓰므로 연결한 때도 견준다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionKey {
    /// 서버가 매긴 번호(PostgreSQL 서버의 `pid`, MySQL 서버의 연결 번호, SQL Server의 `session_id`). 번호가 없는
    /// 서버(`ClickHouse`)는 쿼리의 이름에서 만든 짧은 수라 둘이 같을 수 있다.
    pub id: i64,
    /// 연결한 때를 서버가 적은 글. 번호를 다시 쓰지 않는 서버(MySQL)는 비어 있다. 번호가 없는 서버(`ClickHouse`)는 쿼리의 이름이다.
    pub since: Box<str>,
}

/// 세션이 하고 있는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionState {
    /// 문장을 실행하고 있다. 락을 기다리는 것도 여기에 든다.
    Running,
    /// 트랜잭션을 연 채 다음 문장을 기다린다. 얻은 락을 놓지 않아 남을 막는 일이 많다.
    InTransaction,
    /// 다음 문장을 기다린다.
    Idle,
    /// 볼 권한이 없어 알 수 없다.
    Hidden,
}

/// 세션 하나.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerSession {
    /// 가리키는 값.
    pub key: SessionKey,
    /// 하고 있는 일.
    pub state: SessionState,
    /// 그 일을 한 시간. 서버가 알려 주지 않으면 `None`이다.
    pub elapsed: Option<Duration>,
    /// 트랜잭션을 연 뒤의 시간. 트랜잭션이 없거나 알 수 없으면 `None`이다.
    pub transaction: Option<Duration>,
    /// 로그인한 사용자. 서버가 띄운 세션이면 `None`이다.
    pub user: Option<Box<str>>,
    /// 쓰고 있는 DB.
    pub database: Option<Box<str>>,
    /// 연결해 온 곳(주소나 컴퓨터 이름).
    pub client: Option<Box<str>>,
    /// 연결한 프로그램이 알린 이름.
    pub program: Option<Box<str>>,
    /// 기다리는 것을 서버가 적은 글(`Lock: transactionid`, `LCK_M_X`). 기다리지 않으면 `None`이다.
    pub waiting: Option<Box<str>>,
    /// 실행하고 있는 SQL. 실행하고 있지 않으면 마지막 것이다. 없거나 볼 수 없으면 `None`이다.
    pub sql: Option<Box<str>>,
    /// 이것을 물은 세션인지. 끊을 수 없다.
    pub is_self: bool,
}

/// 실행한 SQL은 가린다.
impl fmt::Debug for ServerSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerSession")
            .field("key", &self.key)
            .field("state", &self.state)
            .field("elapsed", &self.elapsed)
            .field("transaction", &self.transaction)
            .field("waiting", &self.waiting)
            .field("sql", &self.sql.as_ref().map(|_| "…"))
            .field("is_self", &self.is_self)
            .finish_non_exhaustive()
    }
}

/// 락 하나를 기다리는 관계. 기다리는 세션 하나를 여럿이 막으면 여러 개다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockWait {
    /// 기다리는 세션의 번호.
    pub waiter: i64,
    /// 막고 있는 세션의 번호. 세션이 아니면(PostgreSQL 서버의 준비된 트랜잭션, SQL Server의 주인 없는 분산 트랜잭션) `None`이다.
    pub blocker: Option<i64>,
    /// 락을 건 대상(`public.orders`). 모르면 `None`이다.
    pub object: Option<Box<str>>,
    /// 얻으려는 락의 종류를 서버가 적은 글(`ShareLock`, `X,REC_NOT_GAP`). 모르면 `None`이다.
    pub mode: Option<Box<str>>,
}

/// 권한이 없어 보지 못한 세션.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HiddenSessions {
    /// 없다.
    #[default]
    None,
    /// 이만큼이다. 목록에 없거나, 있지만 하는 일이 가려져 있다.
    Some(usize),
    /// 있는지 알 수 없다. 자기 세션만 보인다.
    Unknown,
}

/// 락을 볼 수 있었는지.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LockView {
    /// 보았다.
    #[default]
    Seen,
    /// 볼 권한이 없다. [`Activity::waits`]가 비어 있어도 막힌 세션이 있을 수 있다.
    Denied,
}

/// 한때의 세션과 락.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Activity {
    /// 세션. [`Self::sort`]의 순서다.
    pub sessions: Vec<ServerSession>,
    /// 막고 막힌 관계.
    pub waits: Vec<LockWait>,
    /// 보지 못한 세션.
    pub hidden: HiddenSessions,
    /// 락을 볼 수 있었는지.
    pub locks: LockView,
}

/// 다른 세션을 멈추는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStop {
    /// 실행 중인 문장만 멈춘다. 연결은 남는다.
    Cancel,
    /// 연결을 끊는다. 열린 트랜잭션은 서버가 되돌린다.
    End,
}

/// 멈추라고 한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    /// 서버가 받아들였다. 멈추기까지 시간이 걸릴 수 있다.
    Sent,
    /// 그 세션은 이미 끝났다. 같은 번호의 다른 세션은 건드리지 않았다.
    Gone,
}

/// 보일 세션.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SessionFilter {
    /// 모두.
    #[default]
    All,
    /// 문장을 실행하고 있거나 트랜잭션을 연 것.
    Active,
    /// 막고 있거나 막힌 것.
    Blocked,
}

impl Activity {
    /// 보일 순서로 놓는다: 하는 일이 있는 것이 앞이고, 그 안에서는 오래된 것이 앞이다.
    pub fn sort(&mut self) {
        let rank = |state| match state {
            SessionState::Running => 0,
            SessionState::InTransaction => 1,
            SessionState::Hidden => 2,
            SessionState::Idle => 3,
        };
        self.sessions.sort_by(|a, b| {
            rank(a.state)
                .cmp(&rank(b.state))
                .then(b.elapsed.cmp(&a.elapsed))
                .then(a.key.id.cmp(&b.key.id))
        });
    }

    /// `id`를 막고 있는 세션들. 같은 세션이 여러 락으로 막아도 한 번이다. 번호순이다.
    #[must_use]
    pub fn blockers(&self, id: i64) -> Vec<i64> {
        self.linked(|wait| wait.blocker.filter(|_| wait.waiter == id))
    }

    /// `id`가 막고 있는 세션들. 번호순이다.
    #[must_use]
    pub fn blocked(&self, id: i64) -> Vec<i64> {
        self.linked(|wait| (wait.blocker == Some(id)).then_some(wait.waiter))
    }

    fn linked(&self, other: impl Fn(&LockWait) -> Option<i64>) -> Vec<i64> {
        let mut found: Vec<i64> = self.waits.iter().filter_map(other).collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// 거른 세션이 [`Self::sessions`]의 몇 번째인지.
    #[must_use]
    pub fn filtered(&self, filter: SessionFilter) -> Vec<usize> {
        let shown = |session: &ServerSession| match filter {
            SessionFilter::All => true,
            SessionFilter::Active => matches!(
                session.state,
                SessionState::Running | SessionState::InTransaction
            ),
            SessionFilter::Blocked => self
                .waits
                .iter()
                .any(|wait| [Some(wait.waiter), wait.blocker].contains(&Some(session.key.id))),
        };
        self.sessions
            .iter()
            .enumerate()
            .filter(|(_, session)| shown(session))
            .map(|(at, _)| at)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Activity, LockWait, ServerSession, SessionFilter, SessionKey, SessionState};

    const NONE: [i64; 0] = [];

    fn session(id: i64, state: SessionState, secs: u64) -> ServerSession {
        ServerSession {
            key: SessionKey {
                id,
                since: "start".into(),
            },
            state,
            elapsed: Some(Duration::from_secs(secs)),
            transaction: None,
            user: None,
            database: None,
            client: None,
            program: None,
            waiting: None,
            sql: Some("ALTER ROLE app PASSWORD 'secret'".into()),
            is_self: false,
        }
    }

    fn wait(waiter: i64, blocker: Option<i64>) -> LockWait {
        LockWait {
            waiter,
            blocker,
            object: None,
            mode: None,
        }
    }

    /// 2가 3과 4를 막고 5는 세션이 아닌 것에 막혔다. 4는 락 둘로 2에 막혔다.
    fn activity() -> Activity {
        let mut activity = Activity {
            sessions: vec![
                session(1, SessionState::Idle, 900),
                session(2, SessionState::InTransaction, 60),
                session(3, SessionState::Running, 10),
                session(4, SessionState::Running, 40),
                session(5, SessionState::Running, 10),
                session(6, SessionState::Hidden, 0),
            ],
            waits: vec![
                wait(4, Some(2)),
                wait(3, Some(2)),
                wait(4, Some(2)),
                wait(5, None),
            ],
            ..Activity::default()
        };
        activity.sort();
        activity
    }

    fn ids(activity: &Activity, filter: SessionFilter) -> Vec<i64> {
        let shown = activity.filtered(filter).into_iter();
        shown.map(|at| activity.sessions[at].key.id).collect()
    }

    #[test]
    fn busy_and_old_sessions_come_first() {
        let activity = activity();
        assert_eq!(ids(&activity, SessionFilter::All), [4, 3, 5, 2, 6, 1]);
    }

    #[test]
    fn filters_keep_the_order() {
        let activity = activity();
        assert_eq!(ids(&activity, SessionFilter::Active), [4, 3, 5, 2]);
        assert_eq!(ids(&activity, SessionFilter::Blocked), [4, 3, 5, 2]);
        assert_eq!(ids(&Activity::default(), SessionFilter::Blocked), NONE);
    }

    #[test]
    fn blocking_sessions_are_counted_once() {
        let activity = activity();
        assert_eq!(activity.blocked(2), [3, 4]);
        assert_eq!(activity.blockers(4), [2]);
        assert_eq!(activity.blockers(5), NONE);
        assert_eq!(activity.blocked(4), NONE);
    }

    #[test]
    fn debug_hides_the_sql() {
        let shown = format!("{:?}", activity());
        assert!(!shown.contains("secret"), "{shown}");
    }
}
