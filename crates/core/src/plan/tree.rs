//! `MySQL`의 `EXPLAIN FORMAT=TREE`와 `EXPLAIN ANALYZE`. 한 줄에 단계 하나이고 네 칸씩 들여쓴다.
//!
//! ```text
//! -> Nested loop inner join  (cost=4.95 rows=9) (actual time=0.03..0.04 rows=9 loops=1)
//!     -> Table scan on o  (cost=1.15 rows=9) (actual time=0.02..0.02 rows=9 loops=1)
//! ```

use super::{Draft, Spent};

/// 한 단계의 들여쓰기.
const INDENT: usize = 4;

pub(super) fn read(text: &str) -> Option<Vec<Draft>> {
    let mut lines: Vec<(usize, String)> = Vec::new();
    for line in text.lines() {
        let body = line.trim_start_matches(' ');
        if let Some(step) = body.strip_prefix("-> ") {
            lines.push(((line.len() - body.len()) / INDENT, step.to_owned()));
        } else if let Some((_, last)) = lines.last_mut() {
            // 조건의 문자열에 든 줄바꿈이다.
            last.push(' ');
            last.push_str(body);
        } else if !body.is_empty() {
            return None;
        }
    }
    let mut drafts: Vec<Draft> = Vec::with_capacity(lines.len());
    for (depth, step) in lines {
        // 글을 잘못 읽어도 깊이는 하나씩만 는다.
        let deepest = drafts.last().map_or(0, |last| last.node.depth + 1);
        drafts.push(draft(&step, depth.min(deepest)));
    }
    Some(drafts)
}

fn draft(step: &str, depth: usize) -> Draft {
    let mut draft = Draft::default();
    draft.node.depth = depth;
    let mut rest = step.trim_end();
    if let Some(before) = rest.strip_suffix("(never executed)") {
        draft.node.loops = Some(0.0);
        rest = before.trim_end();
    } else if let Some((before, actual)) = figures(rest, "(actual ") {
        let loops = number(actual, "loops=");
        draft.node.actual_rows = number(actual, "rows=");
        draft.node.loops = loops;
        // `time=첫 행..마지막 행`, 한 번 돌 때의 평균이다.
        if let (Some(time), Some(loops)) = (number(actual, "time="), loops) {
            draft.set_time(Spent::Total(time * loops));
        }
        rest = before;
    }
    if let Some((before, estimate)) = figures(rest, "(cost=") {
        if let Some(cost) = number(estimate, "cost=") {
            draft.set_cost(Spent::Total(cost));
        }
        draft.node.rows = number(estimate, "rows=");
        rest = before;
    }
    draft.node.operation = rest.into();
    draft
}

/// 끝에 붙은 `(…)` 묶음. 앞의 글과 괄호 안의 글로 나눈다.
fn figures<'a>(text: &'a str, open: &str) -> Option<(&'a str, &'a str)> {
    let inside = text.strip_suffix(')')?;
    let start = inside.rfind(open)?;
    Some((text[..start].trim_end(), &inside[start + 1..]))
}

/// `name` 뒤의 수. `a..b`면 `b`다.
fn number(text: &str, name: &str) -> Option<f64> {
    let start = text.find(name)? + name.len();
    let word = text[start..].split(' ').next()?;
    let last = word.rsplit_once("..").map_or(word, |(_, last)| last);
    last.parse().ok().filter(|number: &f64| number.is_finite())
}
