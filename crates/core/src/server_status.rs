//! 서버 상태의 표본(#176). 무엇을 그릴지는 드라이버가 정하고([`Connection::status_graphs`](crate::Connection::status_graphs)), 화면은
//! 받은 대로 그린다. DB를 더해도 화면을 고치지 않는다.
//!
//! 서버는 대부분을 켜진 뒤의 합계로 알려 준다. 초당 값은 표본 둘의 차이로 [`status_values`]가 만든다.

use std::time::Instant;

use crate::Text;

/// 그래프 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusGraph {
    /// 제목(`초당 트랜잭션`).
    pub title: Text,
    /// 값의 단위.
    pub unit: StatusUnit,
    /// 선. 색으로 가려지게 셋까지만 둔다.
    pub lines: Vec<StatusLine>,
}

/// 그래프의 선 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusLine {
    /// 범례의 이름.
    pub label: Text,
    /// 서버가 주는 값의 뜻.
    pub source: StatusSource,
}

impl StatusLine {
    /// 그때의 값을 그리는 선.
    #[must_use]
    pub const fn now(label: Text) -> Self {
        Self {
            label,
            source: StatusSource::Now,
        }
    }

    /// 합계가 초당 얼마나 느는지 그리는 선.
    #[must_use]
    pub const fn total(label: Text) -> Self {
        Self {
            label,
            source: StatusSource::Total,
        }
    }
}

/// 서버가 주는 값의 뜻.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusSource {
    /// 그때의 값(세션 수). 그대로 그린다.
    Now,
    /// 서버가 켜진 뒤의 합계(커밋 수). 초당 얼마나 늘었는지를 그린다.
    Total,
}

/// 값의 단위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusUnit {
    /// 개수.
    Count,
    /// 초당 개수.
    PerSecond,
    /// 초당 바이트.
    BytesPerSecond,
}

/// 한때의 값.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusSample {
    /// 읽은 때.
    pub taken: Instant,
    /// 그래프와 선의 순서로 늘어놓은 값. 서버에 없거나 볼 권한이 없으면 `None`이다.
    pub values: Vec<Option<u64>>,
}

/// 그릴 값을 `next`의 순서로 준다. 합계는 `previous`와의 차이를 지난 초로 나눈다.
///
/// 앞의 표본이 없거나 합계가 줄었으면(서버가 다시 켜졌거나 통계를 지웠다) 알 수 없어 `None`이다.
#[must_use]
pub fn status_values(
    graphs: &[StatusGraph],
    previous: Option<&StatusSample>,
    next: &StatusSample,
) -> Vec<Option<f64>> {
    let elapsed = previous.map(|previous| next.taken.saturating_duration_since(previous.taken));
    let seconds = elapsed.map(|elapsed| elapsed.as_secs_f64());
    let seconds = seconds.filter(|seconds| *seconds > 0.);
    let lines = graphs.iter().flat_map(|graph| &graph.lines);
    lines
        .zip(&next.values)
        .enumerate()
        .map(|(at, (line, value))| match line.source {
            StatusSource::Now => value.map(to_f64),
            StatusSource::Total => {
                let before = (*previous?.values.get(at)?)?;
                Some(to_f64((*value)?.checked_sub(before)?) / seconds?)
            }
        })
        .collect()
}

/// 2의 53제곱이 넘는 값은 어림이 된다. 초당 얼마인지를 그리는 데에는 넉넉하다.
#[expect(
    clippy::cast_precision_loss,
    reason = "그래프에 그릴 값이라 어림이면 된다"
)]
fn to_f64(value: u64) -> f64 {
    value as f64
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const LABEL: Text = Text::new("선", "Line");

    fn graphs() -> Vec<StatusGraph> {
        let graph = |sources: &[StatusSource]| StatusGraph {
            title: LABEL,
            unit: StatusUnit::Count,
            lines: Vec::from_iter(sources.iter().map(|source| StatusLine {
                label: LABEL,
                source: *source,
            })),
        };
        vec![
            graph(&[StatusSource::Now]),
            graph(&[StatusSource::Total, StatusSource::Total]),
        ]
    }

    fn sample(start: Instant, millis: u64, values: [Option<u64>; 3]) -> StatusSample {
        StatusSample {
            taken: start + Duration::from_millis(millis),
            values: values.to_vec(),
        }
    }

    /// 견줄 수 있게 1,000배 한 정수로 바꾼다.
    fn shown(previous: Option<&StatusSample>, next: &StatusSample) -> Vec<Option<i64>> {
        #[expect(clippy::cast_possible_truncation, reason = "시험의 작은 값이다")]
        let whole = |value: f64| (value * 1000.).round() as i64;
        let values = status_values(&graphs(), previous, next);
        values.into_iter().map(|value| value.map(whole)).collect()
    }

    #[test]
    fn totals_become_rates() {
        let start = Instant::now();
        let first = sample(start, 0, [Some(7), Some(100), Some(1_000)]);
        // 앞의 것이 없으면 합계의 선은 비운다.
        assert_eq!(shown(None, &first), [Some(7_000), None, None]);
        // 답이 늦어도 지난 시간으로 나눈다.
        let next = sample(start, 2_500, [Some(3), Some(105), Some(1_000)]);
        assert_eq!(
            shown(Some(&first), &next),
            [Some(3_000), Some(2_000), Some(0)]
        );
    }

    #[test]
    fn unknown_values_stay_empty() {
        let start = Instant::now();
        let first = sample(start, 0, [None, Some(100), None]);
        // 서버가 다시 켜져 합계가 줄었다. 셋째는 이제야 알게 됐다.
        let next = sample(start, 1_000, [None, Some(4), Some(9)]);
        assert_eq!(shown(Some(&first), &next), [None, None, None]);
        // 같은 때의 표본 둘로는 초당 값을 알 수 없다.
        let same = sample(start, 1_000, [Some(1), Some(8), Some(9)]);
        assert_eq!(shown(Some(&next), &same), [Some(1_000), None, None]);
    }
}
