use super::{
    CandidateGroup, MatchRank, completion_keywords, is_exact_match, match_rank, rank_candidates,
};
use crate::sql_check::SqlDialect;

#[test]
fn keyword_list_is_sorted_uppercase() {
    let keywords = completion_keywords(SqlDialect::Postgres);
    for pair in keywords.windows(2) {
        assert!(pair[0] < pair[1], "{} < {}", pair[0], pair[1]);
    }
    for word in keywords {
        assert!(
            word.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'),
            "{word}"
        );
    }
    for word in ["SELECT", "FROM", "ABORT"] {
        assert!(keywords.binary_search(&word).is_ok(), "{word}");
    }
}

#[test]
fn match_rank_prefers_prefix() {
    assert_eq!(match_rank("SELECT", "sel"), Some(MatchRank::Prefix));
    assert_eq!(match_rank("CASE", "se"), Some(MatchRank::Contains));
    assert_eq!(match_rank("FROM", "x"), None);
    assert_eq!(match_rank("FROM", ""), Some(MatchRank::Prefix));
    assert_eq!(match_rank("주문", "주"), Some(MatchRank::Prefix));
}

#[test]
fn ranking_orders_prefix_group_then_name() {
    let mut items = vec![
        ("CASE", CandidateGroup::Keyword),
        ("select", CandidateGroup::Keyword),
        ("session_id", CandidateGroup::Name),
        ("base", CandidateGroup::Name),
        ("SET", CandidateGroup::Keyword),
    ];
    rank_candidates(&mut items, "se", |item| item.0, |item| item.1, 10);
    let labels: Vec<&str> = items.iter().map(|item| item.0).collect();
    assert_eq!(labels, ["session_id", "select", "SET", "base", "CASE"]);
}

#[test]
fn ranking_keeps_order_of_equal_labels() {
    let mut items = vec![("id", "orders"), ("id", "users"), ("idx", "a")];
    rank_candidates(
        &mut items,
        "id",
        |item| item.0,
        |_| CandidateGroup::Name,
        10,
    );
    assert_eq!(items, [("id", "orders"), ("id", "users"), ("idx", "a")]);
}

#[test]
fn ranking_truncates_to_limit() {
    let names: Vec<String> = (0..1000).map(|i| format!("t{i:04}")).collect();
    let mut items: Vec<&str> = names.iter().map(String::as_str).collect();
    items.push("other");
    rank_candidates(&mut items, "t", |item| *item, |_| CandidateGroup::Name, 500);
    assert_eq!(items.len(), 500);
    assert_eq!(items[0], "t0000");
    assert!(items.iter().all(|item| item.starts_with('t')));
}

#[test]
fn exact_match_ignores_ascii_case() {
    assert!(is_exact_match("FROM", "from"));
    assert!(!is_exact_match("FROM", "fro"));
    assert!(!is_exact_match("FROM", ""));
}
