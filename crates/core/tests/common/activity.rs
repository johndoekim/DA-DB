//! 서버의 세션과 락(#175)을 실제 서버에서 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use std::time::{Duration, Instant};

use dadb_core::{
    Activity, ChunkLimit, Connection, Execution, HiddenSessions, LockView, LockWait, QueryError,
    ServerSession, SessionFilter, SessionKey, SessionState, SessionStop, StopOutcome,
};
use tokio::task::JoinHandle;

/// 서버에 알린 일이 세션 목록에 보일 때까지 기다리는 시간. 느린 컴퓨터에서도 넉넉하다.
const WAIT: Duration = Duration::from_secs(30);

pub async fn activity(conn: &mut dyn Connection) -> Activity {
    conn.activity()
        .await
        .unwrap_or_else(|err| panic!("세션을 읽어야 한다: {err:?}"))
}

/// 자기 세션. 하나만 있다.
pub async fn own(conn: &mut dyn Connection) -> ServerSession {
    let activity = activity(conn).await;
    let mut own = activity.sessions.into_iter().filter(|found| found.is_self);
    let session = own.next().expect("자기 세션이 보여야 한다");
    assert_eq!(own.next(), None, "자기 세션은 하나다");
    session
}

fn find(activity: &Activity, id: i64) -> Option<&ServerSession> {
    activity.sessions.iter().find(|found| found.key.id == id)
}

/// `ready`가 될 때까지 되풀이해 읽는다.
pub async fn until(
    viewer: &mut dyn Connection,
    what: &str,
    ready: impl Fn(&Activity) -> bool,
) -> Activity {
    let started = Instant::now();
    loop {
        let seen = activity(viewer).await;
        if ready(&seen) {
            return seen;
        }
        // `Debug`는 SQL을 가린다.
        assert!(started.elapsed() < WAIT, "{what}: {seen:#?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub async fn run(conn: &mut dyn Connection, sql: &str) -> Result<(), QueryError> {
    if let Execution::Rows(mut stream) = conn.execute(sql).await? {
        let limit = ChunkLimit {
            rows: 1_000,
            bytes: usize::MAX,
        };
        while stream.next_chunk(limit).await?.is_some() {}
    }
    Ok(())
}

/// 다른 작업에서 돌리는 문장. 끝나면 연결을 돌려준다.
pub type Running = JoinHandle<(Box<dyn Connection>, Result<(), QueryError>)>;

pub fn spawn(mut conn: Box<dyn Connection>, sql: &str) -> Running {
    let sql = sql.to_owned();
    tokio::spawn(async move {
        let result = run(conn.as_mut(), &sql).await;
        (conn, result)
    })
}

async fn stop(viewer: &mut dyn Connection, key: &SessionKey, how: SessionStop) -> StopOutcome {
    viewer
        .stop_session(key, how)
        .await
        .unwrap_or_else(|err| panic!("멈출 수 있어야 한다: {err:?}"))
}

/// 막는 문장과 막히는 문장.
pub struct Blocking<'a> {
    /// 트랜잭션을 여는 문장.
    pub begin: &'a str,
    /// 트랜잭션 안에서 락을 얻는 문장.
    pub hold: &'a str,
    /// 그 락을 기다리게 되는 문장.
    pub wait: &'a str,
    /// 화면에 보일 대상.
    pub object: &'a str,
}

/// 하나가 다른 하나를 막게 하고, 누가 누구를 무엇으로 막는지 본다. 막힌 쪽과 막는 쪽의 세션을 돌려준다.
async fn blocked(
    viewer: &mut dyn Connection,
    holder: &mut dyn Connection,
    mut waiter: Box<dyn Connection>,
    sql: &Blocking<'_>,
) -> (Running, [ServerSession; 2]) {
    let holder_id = own(holder).await.key.id;
    let waiter_id = own(waiter.as_mut()).await.key.id;
    for statement in [sql.begin, sql.hold] {
        run(holder, statement).await.expect("막는 쪽이 락을 얻는다");
    }
    let running = spawn(waiter, sql.wait);
    // MySQL은 트랜잭션 목록을 0.1초 동안 다시 만들지 않아, 막 연 트랜잭션이 락보다 늦게 보인다.
    // SQL Server는 세션을 락보다 먼저 읽어, 그 사이에 막히면 세션이 아직 기다린다고 보이지 않는다.
    let seen = until(viewer, "락 대기가 보여야 한다", |seen| {
        !seen.waits.is_empty()
            && find(seen, holder_id).is_some_and(|holding| holding.transaction.is_some())
            && find(seen, waiter_id).is_some_and(|waiting| waiting.waiting.is_some())
    })
    .await;

    let [
        LockWait {
            waiter,
            blocker,
            object,
            mode,
        },
    ] = &seen.waits[..]
    else {
        panic!("대기는 하나다: {:?}", seen.waits);
    };
    assert_eq!((*waiter, *blocker), (waiter_id, Some(holder_id)));
    assert_eq!(object.as_deref(), Some(sql.object));
    assert_ne!(mode.as_deref().unwrap_or_default(), "", "락의 종류");
    assert_eq!(seen.blockers(waiter_id), [holder_id]);
    assert_eq!(seen.blocked(holder_id), [waiter_id]);
    let mut ids: Vec<i64> = seen
        .filtered(SessionFilter::Blocked)
        .into_iter()
        .map(|at| seen.sessions[at].key.id)
        .collect();
    ids.sort_unstable();
    let mut both = [holder_id, waiter_id];
    both.sort_unstable();
    assert_eq!(ids, both, "막힌 것만 보기");

    let holding = find(&seen, holder_id).expect("막는 세션이 보여야 한다");
    assert_eq!(holding.state, SessionState::InTransaction);
    assert!(holding.transaction.is_some(), "트랜잭션의 시간");
    let waiting = find(&seen, waiter_id).expect("막힌 세션이 보여야 한다");
    assert_eq!(waiting.state, SessionState::Running);
    assert_ne!(waiting.waiting, None, "기다린다고 보여야 한다");
    assert_eq!(waiting.sql.as_deref(), Some(sql.wait));
    let sessions = [waiting.clone(), holding.clone()];
    (running, sessions)
}

/// 막힌 쪽의 쿼리만 취소한다. 세션은 남는다. 서버에 그런 명령이 없으면 막는 쪽을 끊어 풀어 준다.
pub async fn waits_are_seen_and_stopped(
    connections: [Box<dyn Connection>; 3],
    sql: &Blocking<'_>,
    can_cancel: bool,
) {
    let [mut viewer, mut holder, waiter] = connections;
    let viewer = viewer.as_mut();
    let (running, [waiting, holding]) = blocked(viewer, holder.as_mut(), waiter, sql).await;
    assert!(!waiting.is_self && !holding.is_self);

    // 같은 번호의 다른 세션은 끊지 않는다. 번호를 다시 쓰지 않는 서버는 연결한 때를 보지 않는다.
    if !holding.key.since.is_empty() {
        let stranger = SessionKey {
            since: "2001-01-01T00:00:00".into(),
            ..holding.key.clone()
        };
        assert_eq!(
            stop(viewer, &stranger, SessionStop::End).await,
            StopOutcome::Gone
        );
        let seen = activity(viewer).await;
        assert!(find(&seen, holding.key.id).is_some(), "그대로 있어야 한다");
    }

    let mut waiter = if can_cancel {
        let sent = stop(viewer, &waiting.key, SessionStop::Cancel).await;
        assert_eq!(sent, StopOutcome::Sent);
        let (mut waiter, result) = running.await.expect("작업이 끝나야 한다");
        // 이 앱의 다른 연결이 취소한 것이라, 그 연결에는 서버의 에러로 온다.
        assert!(matches!(result, Err(QueryError::Server(_))), "{result:?}");
        run(waiter.as_mut(), "SELECT 1")
            .await
            .expect("세션은 남아야 한다");
        stop(viewer, &holding.key, SessionStop::End).await;
        waiter
    } else {
        let sent = stop(viewer, &holding.key, SessionStop::End).await;
        assert_eq!(sent, StopOutcome::Sent);
        let (waiter, result) = running.await.expect("작업이 끝나야 한다");
        result.expect("막던 세션이 끊기면 이어서 실행된다");
        waiter
    };

    until(viewer, "끊은 세션이 사라져야 한다", |seen| {
        find(seen, holding.key.id).is_none() && seen.waits.is_empty()
    })
    .await;
    let lost = run(holder.as_mut(), "SELECT 1").await;
    assert!(
        matches!(lost, Err(QueryError::ConnectionLost(_))),
        "{lost:?}"
    );
    assert_eq!(
        stop(viewer, &holding.key, SessionStop::End).await,
        StopOutcome::Gone,
        "이미 끝난 세션"
    );
    // 막던 트랜잭션은 서버가 되돌렸다.
    run(waiter.as_mut(), sql.wait)
        .await
        .expect("이제 막히지 않는다");
}

/// 오래 도는 문장을 실행하는 세션을 끊는다.
pub async fn running_session_is_ended(
    viewer: &mut dyn Connection,
    mut other: Box<dyn Connection>,
    sleep: &str,
) {
    let key = own(other.as_mut()).await.key;
    let before = activity(viewer).await;
    let idle = find(&before, key.id).expect("쉬는 세션도 보여야 한다");
    assert_eq!(idle.state, SessionState::Idle);
    assert_eq!((idle.waiting.as_ref(), idle.transaction), (None, None));

    let running = spawn(other, sleep);
    let seen = until(viewer, "실행 중으로 보여야 한다", |seen| {
        find(seen, key.id).is_some_and(|found| {
            found.state == SessionState::Running
                && found.elapsed.is_some_and(|elapsed| !elapsed.is_zero())
        })
    })
    .await;
    let session = find(&seen, key.id).expect("방금 보였다");
    assert_eq!(session.key, key, "연결한 때는 바뀌지 않는다");
    assert_eq!(session.sql.as_deref(), Some(sleep));
    let shown = [&session.user, &session.database, &session.client];
    assert!(shown.iter().all(|text| text.is_some()), "{session:?}");
    assert_eq!(
        (seen.hidden, seen.locks),
        (HiddenSessions::None, LockView::Seen)
    );
    let active: Vec<i64> = seen
        .filtered(SessionFilter::Active)
        .into_iter()
        .map(|at| seen.sessions[at].key.id)
        .collect();
    assert!(active.contains(&key.id), "{active:?}");

    assert_eq!(
        stop(viewer, &key, SessionStop::End).await,
        StopOutcome::Sent
    );
    let (_, result) = running.await.expect("작업이 끝나야 한다");
    assert!(
        matches!(result, Err(QueryError::ConnectionLost(_))),
        "{result:?}"
    );
    until(viewer, "끊은 세션이 사라져야 한다", |seen| {
        find(seen, key.id).is_none()
    })
    .await;
}
