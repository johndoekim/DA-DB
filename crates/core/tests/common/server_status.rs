//! 서버 상태의 표본(#176)을 실제 서버에서 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use std::time::{Duration, Instant};

use dadb_core::{ChunkLimit, Connection, Execution, StatusSample, StatusSource, status_values};

/// 한 일이 서버의 통계에 보일 때까지 기다리는 시간. 느린 컴퓨터에서도 넉넉하다.
const WAIT: Duration = Duration::from_secs(30);

/// 문장을 실행하고 결과를 끝까지 받아 버린다.
pub async fn run(conn: &mut dyn Connection, sql: &str) {
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: usize::MAX,
    };
    if let Execution::Rows(mut stream) = conn.execute(sql).await.expect("실행해야 한다") {
        while stream
            .next_chunk(limit)
            .await
            .expect("받아야 한다")
            .is_some()
        {}
    }
}

pub async fn sample(conn: &mut dyn Connection) -> StatusSample {
    let sample = conn
        .status_sample()
        .await
        .unwrap_or_else(|err| panic!("상태를 읽어야 한다: {err:?}"));
    let lines = conn.status_graphs();
    let lines = lines.iter().map(|graph| graph.lines.len()).sum::<usize>();
    assert_eq!(sample.values.len(), lines, "선마다 값이 하나씩이다");
    sample
}

/// 그래프의 제목과 선의 이름으로 값의 자리를 찾는다.
pub fn place(conn: &dyn Connection, graph: &str, line: &str) -> usize {
    let graphs = conn.status_graphs();
    let lines = graphs.iter().flat_map(|found| {
        let title = found.title.get();
        found
            .lines
            .iter()
            .map(move |line| (title, line.label.get()))
    });
    let mut lines = lines.enumerate();
    let found = lines.find(|(_, found)| *found == (graph, line));
    found
        .unwrap_or_else(|| panic!("{graph}의 {line}이 있어야 한다"))
        .0
}

/// `line`의 값이 `ready`가 될 때까지 되풀이해 읽는다.
pub async fn until(
    conn: &mut dyn Connection,
    (graph, line): (&str, &str),
    ready: impl Fn(u64) -> bool,
) -> u64 {
    let at = place(conn, graph, line);
    let started = Instant::now();
    loop {
        let value = sample(conn).await.values[at];
        if let Some(value) = value.filter(|value| ready(*value)) {
            return value;
        }
        assert!(started.elapsed() < WAIT, "{graph} {line}: {value:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 한 일과 그만큼 늘어야 하는 값.
pub struct Growth {
    pub line: (&'static str, &'static str),
    pub at_least: u64,
    /// 서버가 스스로 한 일(통계 모으기)까지 넉넉히 잡은 끝.
    pub below: u64,
}

/// `before` 뒤로 값마다 정해진 만큼 늘었는지 본다.
pub async fn grown(viewer: &mut dyn Connection, before: &StatusSample, growths: &[Growth]) {
    for growth in growths {
        let at = place(viewer, growth.line.0, growth.line.1);
        let start = before.values[at].expect("앞의 값이 있다");
        let now = until(viewer, growth.line, |value| {
            value >= start + growth.at_least
        })
        .await;
        let more = now - start;
        assert!(more < growth.below, "{:?}: {more}", growth.line);
    }
}

/// 잇달아 읽은 표본으로 모든 선의 값이 나온다. 하나를 읽는 시간도 돌려준다.
pub async fn every_line_has_a_value(conn: &mut dyn Connection) -> Duration {
    let first = sample(conn).await;
    let started = Instant::now();
    let next = sample(conn).await;
    let took = started.elapsed();
    let graphs = conn.status_graphs();
    let shown = status_values(&graphs, Some(&first), &next);
    assert!(shown.iter().all(Option::is_some), "{shown:?}");
    let alone = status_values(&graphs, None, &first);
    let lines = graphs.iter().flat_map(|graph| &graph.lines);
    let now = lines.map(|line| line.source == StatusSource::Now);
    assert_eq!(
        Vec::from_iter(alone.iter().map(Option::is_some)),
        Vec::from_iter(now)
    );
    took
}
