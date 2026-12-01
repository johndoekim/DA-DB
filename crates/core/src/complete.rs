//! 에디터 자동완성의 판단 로직. I/O가 없는 순수 함수다.
//!
//! 무엇을 후보로 낼지(키워드)와 후보를 거르고 줄 세우는 규칙을 둔다. 이름(스키마, 관계, 열)은 화면이 스키마
//! 트리에서 모아 같은 규칙으로 거른다.

mod keywords;

use std::cmp::Ordering;

use crate::sql_check::SqlDialect;

/// 친 글자가 후보와 맞는 방식. 앞의 것이 먼저 온다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchRank {
    /// 후보가 친 글자로 시작한다.
    Prefix,
    /// 후보 안에 친 글자가 있다.
    Contains,
}

/// 후보의 묶음. 앞의 것이 먼저 온다.
///
/// 키워드는 500개 가까이 된다. 이름을 키워드 뒤에 두면 몇 글자 친 열 이름이 키워드에 밀려 메뉴 밖으로 나간다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CandidateGroup {
    /// 스키마, 관계, 별칭, 열
    Name,
    /// SQL 키워드
    Keyword,
}

/// 자동완성 후보로 내는 키워드. 대문자이고 바이트 순서로 정렬되어 있다.
#[must_use]
pub fn completion_keywords(dialect: SqlDialect) -> &'static [&'static str] {
    match dialect {
        SqlDialect::Postgres => keywords::COMPLETION_KEYWORDS,
    }
}

/// `typed`가 `label`과 어떻게 맞는지. 맞지 않으면 `None`이다. 빈 `typed`는 모든 후보의 앞과 맞는다.
///
/// 대소문자는 ASCII만 무시한다. 한글은 대소문자가 없고, 키를 칠 때마다 후보마다 새 글자를 만들지 않으려는 것이다.
#[must_use]
pub fn match_rank(label: &str, typed: &str) -> Option<MatchRank> {
    let (label, typed) = (label.as_bytes(), typed.as_bytes());
    if label.len() >= typed.len() && label[..typed.len()].eq_ignore_ascii_case(typed) {
        return Some(MatchRank::Prefix);
    }
    // UTF-8은 글자 중간에서 다른 글자의 시작과 맞을 수 없으므로 바이트로 찾아도 글자 경계에서만 맞는다.
    let contains = label.len() > typed.len()
        && label
            .windows(typed.len())
            .skip(1)
            .any(|window| window.eq_ignore_ascii_case(typed));
    contains.then_some(MatchRank::Contains)
}

/// `typed`와 맞지 않는 후보를 빼고 줄 세운 뒤 앞에서 `limit`개만 남긴다.
///
/// 순서는 맞는 방식([`MatchRank`]), 묶음([`CandidateGroup`]), 글자(ASCII 대소문자 무시)다. 모두 같으면 넣은
/// 순서를 지킨다. 두 관계의 같은 이름 열처럼 글자가 같은 후보가 문장에 나온 순서대로 남는다.
pub fn rank_candidates<T>(
    items: &mut Vec<T>,
    typed: &str,
    label: impl Fn(&T) -> &str,
    group: impl Fn(&T) -> CandidateGroup,
    limit: usize,
) {
    let mut ranked: Vec<(MatchRank, T)> = items
        .drain(..)
        .filter_map(|item| match_rank(label(&item), typed).map(|rank| (rank, item)))
        .collect();
    ranked.sort_by(|(rank_a, a), (rank_b, b)| {
        rank_a
            .cmp(rank_b)
            .then_with(|| group(a).cmp(&group(b)))
            .then_with(|| cmp_ignore_ascii_case(label(a), label(b)))
    });
    items.extend(ranked.into_iter().take(limit).map(|(_, item)| item));
}

/// 친 단어가 후보와 똑같은지(ASCII 대소문자 무시). 자동으로 띄운 메뉴를 닫는 데 쓴다.
#[must_use]
pub fn is_exact_match(label: &str, typed: &str) -> bool {
    label.eq_ignore_ascii_case(typed)
}

fn cmp_ignore_ascii_case(a: &str, b: &str) -> Ordering {
    a.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests;
