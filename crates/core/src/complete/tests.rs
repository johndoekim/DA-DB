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

// ---- 맥락 판정. `|`는 커서 자리다.

use super::{CompletionSite, Place, RelationPlace, RelationRef, completion_site, suggest_alias};

fn site(marked: &str) -> CompletionSite {
    let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
    let sql = marked.replacen('|', "", 1);
    completion_site(&sql, cursor, SqlDialect::Postgres)
}

fn place(marked: &str) -> Place {
    site(marked).place
}

fn rel(schema: Option<&str>, name: &str, alias: Option<&str>) -> RelationRef {
    RelationRef {
        schema: schema.map(Into::into),
        name: name.into(),
        alias: alias.map(Into::into),
    }
}

fn member(path: &[&str], relation: Option<RelationPlace>) -> Place {
    Place::Member {
        path: path.iter().map(|name| (*name).into()).collect(),
        relation,
    }
}

#[test]
fn nothing_inside_strings_and_comments() {
    for marked in [
        "SELECT 'a.b|",
        "SELECT 'x' -- c|",
        "SELECT /* a.| */ 1",
        "DO $$ BEGIN x.|",
        "SELECT \"My T|",
        "LIMIT 20|",
        "SELECT /* x|",
    ] {
        assert_eq!(place(marked), Place::Nothing, "{marked}");
    }
    assert_eq!(place("SELECT 'x' |"), Place::General);
    assert_eq!(place("SELECT /* x */|"), Place::General);
    assert_eq!(place("SELECT \"a\"|"), Place::General);
}

#[test]
fn relation_places() {
    for marked in [
        "SELECT * FROM o|",
        "SELECT * FROM a JOIN b|",
        "SELECT * FROM a LEFT JOIN b|",
        "SELECT * FROM a, b|",
        "select * from ONLY t|",
        "DELETE FROM o|",
    ] {
        assert_eq!(
            place(marked),
            Place::Relation(RelationPlace::WithAlias),
            "{marked}"
        );
    }
    for marked in ["UPDATE o|", "INSERT INTO o|", "TRUNCATE TABLE o|"] {
        assert_eq!(
            place(marked),
            Place::Relation(RelationPlace::Plain),
            "{marked}"
        );
    }
    for marked in [
        "SELECT a, b|",
        "SELECT * FROM a WHERE x = 1 AND y|",
        "SELECT * FROM orders o |",
        "SELECT f(a, b|",
        "INSERT INTO t (a, b|",
    ] {
        assert_eq!(place(marked), Place::General, "{marked}");
    }
}

#[test]
fn alias_slots_after_from_relations() {
    for marked in [
        "SELECT * FROM orders o|",
        "SELECT * FROM orders |",
        "SELECT * FROM orders AS o|",
        "SELECT * FROM public.orders o|",
        "SELECT * FROM \"My T\" m|",
        "SELECT * FROM a JOIN b x|",
        "SELECT * FROM a, b c|",
        "SELECT * FROM ONLY t x|",
    ] {
        assert_eq!(place(marked), Place::RelationAlias, "{marked}");
    }
    for marked in [
        "UPDATE t s|",
        "INSERT INTO t v|",
        "SELECT * FROM orders o W|",
        "SELECT * FROM (SELECT 1) s|",
        "SELECT a AS x|",
    ] {
        assert_ne!(place(marked), Place::RelationAlias, "{marked}");
    }
}

#[test]
fn member_paths() {
    let dotted = site("SELECT o.|");
    assert_eq!(dotted.place, member(&["o"], None));
    assert_eq!(dotted.typed, 9..9);
    let typed = site("SELECT o.na|");
    assert_eq!(typed.place, member(&["o"], None));
    assert_eq!(typed.typed, 9..11);
    assert_eq!(
        place("SELECT * FROM sales.|"),
        member(&["sales"], Some(RelationPlace::WithAlias))
    );
    assert_eq!(place("SELECT s.o.|"), member(&["s", "o"], None));
    assert_eq!(place("SELECT \"My T\".|"), member(&["My T"], None));
    assert_eq!(place("SELECT Orders.|"), member(&["orders"], None));
    assert_eq!(place("SELECT 1.|"), Place::General);
}

#[test]
fn names_fold_like_postgres() {
    assert_eq!(
        site("SELECT * FROM Public.\"Order Items\" AS OI WHERE |").relations,
        [rel(Some("public"), "Order Items", Some("oi"))]
    );
}

#[test]
fn relations_are_collected_at_any_depth() {
    let found = site(
        "SELECT * FROM public.orders o JOIN users AS u ON o.uid = u.id, items \
         WHERE x IN (SELECT 1 FROM audit.log) AND |",
    )
    .relations;
    assert_eq!(
        found,
        [
            rel(Some("public"), "orders", Some("o")),
            rel(None, "users", Some("u")),
            rel(None, "items", None),
            rel(Some("audit"), "log", None),
        ]
    );
}

#[test]
fn subqueries_and_keywords_are_not_relations() {
    assert_eq!(site("SELECT * FROM (SELECT 1) s, ONLY t|").relations, []);
    assert_eq!(
        site("SELECT * FROM ONLY t WHERE |").relations,
        [rel(None, "t", None)]
    );
    assert_eq!(site("UPDATE t SET |").relations, [rel(None, "t", None)]);
    assert_eq!(
        site("SELECT * FROM a LEFT JOIN b ON true WHERE |").relations,
        [rel(None, "a", None), rel(None, "b", None)]
    );
}

#[test]
fn statement_bounds_follow_semicolons() {
    assert_eq!(
        site("SELECT * FROM a;\nSELECT | FROM b").relations,
        [rel(None, "b", None)]
    );
    assert_eq!(site("SELECT * FROM a; |").relations, []);
    assert_eq!(
        site("SELECT ';' FROM a WHERE |").relations,
        [rel(None, "a", None)]
    );
}

#[test]
fn typed_word_is_not_a_relation() {
    assert_eq!(site("SELECT * FROM ord|").relations, []);
}

#[test]
fn alias_rules() {
    let pg = SqlDialect::Postgres;
    assert_eq!(suggest_alias("order_items", &[], pg), "oi");
    assert_eq!(suggest_alias("users", &[], pg), "u");
    assert_eq!(suggest_alias("Users", &[], pg), "u");
    assert_eq!(suggest_alias("users", &["U"], pg), "u2");
    assert_eq!(suggest_alias("orders", &["o", "o2"], pg), "o3");
    assert_eq!(suggest_alias("orders_new", &[], pg), "on2");
    assert_eq!(suggest_alias("_x", &[], pg), "x");
    assert_eq!(suggest_alias("___", &[], pg), "t");
    assert_eq!(suggest_alias("한글_표", &[], pg), "한표");
}

#[test]
fn functions_in_from_are_not_relations() {
    assert_eq!(
        site("SELECT * FROM generate_series(1, 3) g, t WHERE |").relations,
        [rel(None, "t", None)]
    );
    assert_eq!(
        site("INSERT INTO t (a, |").relations,
        [rel(None, "t", None)]
    );
}

fn my_site(marked: &str) -> CompletionSite {
    let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
    let sql = marked.replacen('|', "", 1);
    completion_site(&sql, cursor, SqlDialect::MySql)
}

#[test]
fn mysql_keyword_list_is_sorted_uppercase() {
    let keywords = completion_keywords(SqlDialect::MySql);
    for pair in keywords.windows(2) {
        assert!(pair[0] < pair[1], "{} < {}", pair[0], pair[1]);
    }
    for word in keywords {
        assert!(
            word.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'),
            "{word}"
        );
    }
    for word in ["SELECT", "STRAIGHT_JOIN", "AUTO_INCREMENT"] {
        assert!(keywords.binary_search(&word).is_ok(), "{word}");
    }
}

#[test]
fn mysql_completion_inside_backtick_and_comments_has_no_candidates() {
    for marked in [
        "SELECT `My T|",
        "SELECT 1 # c|",
        r"SELECT 'a\'b|",
        "SELECT \"x.|",
    ] {
        assert_eq!(my_site(marked).place, Place::Nothing, "{marked}");
    }
    assert_eq!(my_site("SELECT `a`|").place, Place::General);
    assert_eq!(my_site("SELECT 1--|").place, Place::General);
}

#[test]
fn mysql_names_keep_case() {
    assert_eq!(
        my_site("SELECT * FROM Shop.`Order Items` AS OI WHERE |").relations,
        [rel(Some("Shop"), "Order Items", Some("OI"))]
    );
    assert_eq!(my_site("SELECT `a``b`.|").place, member(&["a`b"], None));
}

#[test]
fn mysql_relation_places() {
    assert_eq!(
        my_site("SELECT * FROM a STRAIGHT_JOIN |").place,
        Place::Relation(RelationPlace::WithAlias)
    );
    assert_eq!(
        my_site("DESCRIBE |").place,
        Place::Relation(RelationPlace::Plain)
    );
    assert_eq!(
        my_site("REPLACE INTO |").place,
        Place::Relation(RelationPlace::Plain)
    );
}

#[test]
fn same_name_rules() {
    use super::same_name;

    assert!(same_name("users", "users", SqlDialect::Postgres));
    assert!(!same_name("users", "Users", SqlDialect::Postgres));
    assert!(same_name("users", "Users", SqlDialect::MySql));
    assert!(same_name("ORDERS", "orders", SqlDialect::MySql));
    assert!(!same_name("주문", "주문2", SqlDialect::MySql));
}

fn lite_site(marked: &str) -> CompletionSite {
    let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
    let sql = marked.replacen('|', "", 1);
    completion_site(&sql, cursor, SqlDialect::Sqlite)
}

#[test]
fn sqlite_keyword_list_is_sorted_uppercase() {
    let keywords = completion_keywords(SqlDialect::Sqlite);

    assert_eq!(keywords.len(), 147);
    assert!(keywords.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(
        keywords
            .iter()
            .all(|word| word.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
    );
}

#[test]
fn sqlite_completion_inside_quotes_and_comments_has_no_candidates() {
    for marked in [
        "SELECT [a b|",
        "SELECT [a b|]",
        "SELECT \"a|",
        "SELECT `a|",
        "SELECT 'a|",
        "SELECT 1 --c|",
    ] {
        assert_eq!(lite_site(marked).place, Place::Nothing, "{marked}");
    }
    assert_eq!(lite_site("SELECT [a]|").place, Place::General);
    assert_eq!(lite_site("SELECT 'a\'|").place, Place::General);
}

#[test]
fn sqlite_bracket_names_are_unquoted() {
    assert_eq!(
        lite_site("SELECT * FROM main.[Order Items] AS OI WHERE |").relations,
        [rel(Some("main"), "Order Items", Some("OI"))]
    );
    assert_eq!(lite_site("SELECT [a[b].|").place, member(&["a[b"], None));
    assert_eq!(lite_site("SELECT `a``b`.|").place, member(&["a`b"], None));
}

#[test]
fn sqlite_join_words_are_not_aliases() {
    let site = lite_site("SELECT * FROM users LEFT JOIN |");

    assert_eq!(site.place, Place::Relation(RelationPlace::WithAlias));
    assert_eq!(site.relations, [rel(None, "users", None)]);
}

#[test]
fn sqlite_names_ignore_ascii_case() {
    use super::same_name;

    assert!(same_name("users", "Users", SqlDialect::Sqlite));
    assert!(!same_name("주문", "주문2", SqlDialect::Sqlite));
}
