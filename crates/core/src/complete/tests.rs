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

use super::{
    Completeness, CompletionSite, DerivedColumn, DerivedColumns, DerivedKind, Place, RelationPlace,
    RelationRef, RelationRole, RelationSource, StarSources, TypeSlot, completion_site,
    suggest_alias,
};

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
        database: None,
        schema: schema.map(Into::into),
        name: name.into(),
        alias: alias.map(Into::into),
        source: RelationSource::Catalog,
        role: RelationRole::Source,
    }
}

/// 쓰는 대상 관계(`INSERT INTO t`).
fn target(relation: RelationRef) -> RelationRef {
    RelationRef {
        role: RelationRole::Target,
        ..relation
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

/// 관계는 나온 순서다. 안쪽 서브쿼리의 관계는 바깥에서 보이지 않고, 안에서는 바깥 관계도 보인다(#65 25-14).
#[test]
fn relations_follow_query_blocks() {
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
        ]
    );
    let inner = site(
        "SELECT * FROM public.orders o JOIN users AS u ON o.uid = u.id, items \
         WHERE x IN (SELECT 1 FROM audit.log WHERE |)",
    )
    .relations;
    assert_eq!(
        inner,
        [
            rel(Some("audit"), "log", None),
            rel(Some("public"), "orders", Some("o")),
            rel(None, "users", Some("u")),
            rel(None, "items", None),
        ]
    );
}

#[test]
fn subqueries_and_keywords_are_not_relations() {
    // 파생 테이블은 열 이름을 모르는 관계다(`SELECT 1`은 이름이 없다).
    assert_eq!(
        site("SELECT * FROM (SELECT 1) s, ONLY t|").relations,
        [derived(
            "s",
            DerivedKind::Subquery,
            Vec::new(),
            Completeness::Partial
        )]
    );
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
        [target(rel(None, "t", None))]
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

/// 매개변수의 이름은 사용자가 짓는다(#165).
#[test]
fn nothing_inside_parameters() {
    for site in [site, my_site, lite_site, tsql_site] {
        for marked in [
            "SELECT * FROM t WHERE a = :na|",
            "SELECT * FROM t WHERE a = :na|me AND b = 1",
        ] {
            assert_eq!(site(marked).place, Place::Nothing, "{marked}");
        }
        for marked in [
            "SELECT * FROM t WHERE a = :name AND na|",
            "SELECT * FROM t WHERE na| = :name",
        ] {
            assert_ne!(site(marked).place, Place::Nothing, "{marked}");
        }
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
fn sqlserver_keyword_list_is_sorted() {
    let keywords = completion_keywords(SqlDialect::SqlServer);

    assert!(keywords.windows(2).all(|pair| pair[0] < pair[1]));
    for word in ["SELECT", "TOP", "MERGE", "NOLOCK", "APPLY", "TRY"] {
        assert!(keywords.binary_search(&word).is_ok(), "{word}");
    }
}

fn tsql_site(marked: &str) -> CompletionSite {
    let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
    let sql = marked.replacen('|', "", 1);
    completion_site(&sql, cursor, SqlDialect::SqlServer)
}

/// 보이는 관계를 `[스키마.]이름[ 별칭]`으로.
fn tsql_relations(marked: &str) -> Vec<String> {
    tsql_site(marked)
        .relations
        .iter()
        .map(|relation| {
            let mut text = String::new();
            if let Some(schema) = &relation.schema {
                text.push_str(schema);
                text.push('.');
            }
            text.push_str(&relation.name);
            if let Some(alias) = &relation.alias {
                text.push(' ');
                text.push_str(alias);
            }
            text
        })
        .collect()
}

/// `;` 없이 이어 쓴 문장도 가른다. 앞뒤 문장의 테이블이 보이지 않는다.
#[test]
fn tsql_statement_starts_bound_the_statement() {
    for marked in [
        "SELECT * FROM a x\nGO\nSELECT | FROM b y",
        "SELECT * FROM a x;\nSELECT | FROM b y\nSELECT * FROM c z",
        "SELECT * FROM a x\n\nSELECT | FROM b y\n\nSELECT * FROM c z",
        "SELECT * FROM a x\nSELECT | FROM b y\nDELETE FROM c",
        "UPDATE a SET i = 1 SELECT | FROM b y",
        "IF EXISTS (SELECT 1 FROM a x) SELECT | FROM b y ELSE DELETE FROM c",
        "CREATE PROCEDURE p @i int AS\nBEGIN\n  SELECT * FROM a x\n  SELECT | FROM b y\nEND",
        "DECLARE c CURSOR FOR SELECT i FROM a\nOPEN c\nSELECT | FROM b y",
        "WITH a AS (SELECT 1 i) SELECT * FROM a\nSELECT | FROM b y",
    ] {
        assert_eq!(tsql_relations(marked), ["b y"], "{marked}");
    }
    // 새 문장을 칠 빈 자리에서는 다음 문장의 것도 보이지 않는다.
    for marked in ["|\n\nSELECT * FROM a x", "SELECT 1;\n|\nSELECT * FROM a x"] {
        assert!(tsql_relations(marked).is_empty(), "{marked}");
    }
}

/// 문장 안의 예약어에서는 가르지 않는다.
#[test]
fn tsql_statement_keeps_its_parts() {
    for (marked, relations) in [
        ("INSERT INTO a\n\nSELECT | FROM b y", vec!["a", "b y"]),
        ("INSERT a (|) SELECT i FROM b y", vec!["a", "b y"]),
        ("UPDATE a\n\nSET i = | FROM b y", vec!["a", "b y"]),
        (
            "SELECT i FROM a x UNION ALL\n\nSELECT | FROM b y",
            vec!["b y"],
        ),
        (
            "MERGE dbo.a AS x USING b AS y ON x.i = y.i\n\nWHEN MATCHED THEN UPDATE SET i = |",
            vec!["dbo.a x", "b y"],
        ),
        ("DROP TABLE IF EXISTS a, |", vec![]),
        (
            "SELECT * FROM a x INNER MERGE JOIN b y ON |",
            vec!["a x", "b y"],
        ),
        (
            "SELECT * FROM a x ORDER BY i OFFSET 1 ROWS FETCH NEXT | ROWS ONLY",
            vec!["a x"],
        ),
    ] {
        assert_eq!(tsql_relations(marked), relations, "{marked}");
    }
    // CTE와 본문은 한 문장이다. 앞에 `;`를 빠뜨려도 그렇다.
    for marked in [
        "WITH c AS (SELECT 1 AS n)\n\nSELECT | FROM c",
        "SELECT * FROM a x\nWITH c (n) AS (SELECT 1)\nSELECT | FROM c",
        "CREATE VIEW v AS WITH c AS (SELECT 1 AS n) SELECT | FROM c",
    ] {
        let site = tsql_site(marked);
        assert_eq!(site.relations.len(), 1, "{marked}");
        assert!(
            matches!(&site.relations[0].source, RelationSource::Derived(columns) if columns.columns.len() == 1),
            "{marked}"
        );
    }
}

/// 커서가 닿은 낱말은 아직 치는 중이다. 문장을 시작하는 예약어와 글자가 같아도 앞 문장에 있다.
#[test]
fn tsql_word_at_the_cursor_does_not_start_a_statement() {
    for marked in [
        "SELECT * FROM a x WHERE use|",
        "SELECT * FROM a x WHERE se|t",
        "SELECT * FROM a x WHERE x.i = 1 AND open|\nSELECT * FROM b y",
        "SELECT * FROM b y\nSELECT * FROM a x WHERE print|",
    ] {
        assert_eq!(tsql_relations(marked), ["a x"], "{marked}");
    }
    // 낱말을 다 치고 나면 새 문장이다. 낱말 앞도 그 문장이다.
    assert_eq!(tsql_relations("SELECT * FROM a x\nUSE |"), [""; 0]);
    assert_eq!(tsql_relations("SELECT * FROM a x\n|UPDATE b"), ["b"]);
}

/// 관계 이름과 별칭 사이의 힌트, 앞의 `TOP`, DB까지 적은 이름.
#[test]
fn tsql_relation_forms() {
    for (marked, relations) in [
        (
            "MERGE INTO dbo.a WITH (HOLDLOCK, INDEX(1)) AS x USING b y ON |",
            vec!["dbo.a x", "b y"],
        ),
        ("MERGE a USING b y ON |", vec!["a", "b y"]),
        ("MERGE a WITH (HOLDLOCK) USING b y ON |", vec!["a", "b y"]),
        ("DELETE a OUTPUT deleted.i WHERE |", vec!["a"]),
        ("SELECT | FROM a x WITH (NOLOCK)", vec!["a x"]),
        (
            "SELECT | FROM a WITH (NOLOCK) JOIN b y ON 1 = 1",
            vec!["a", "b y"],
        ),
        ("DELETE TOP (10) a WHERE |", vec!["a"]),
        ("DELETE TOP (@n + (1)) PERCENT a WHERE |", vec!["a"]),
        ("DELETE TOP (10) FROM a WHERE |", vec!["a"]),
        ("UPDATE TOP (10) dbo.a SET i = |", vec!["dbo.a"]),
        ("INSERT TOP (5) INTO a SELECT | FROM b y", vec!["a", "b y"]),
        ("SELECT | FROM shop.dbo.a x", vec!["dbo.a x"]),
        ("SELECT | FROM [my shop] . [dbo] . [a]", vec!["dbo.a"]),
        // 닫지 않은 괄호.
        ("SELECT | FROM a WITH (NOLOCK", vec!["a"]),
        ("DELETE TOP (10|", vec![]),
        ("DELETE TOP (abs(|", vec![]),
    ] {
        assert_eq!(tsql_relations(marked), relations, "{marked}");
    }
    // 다른 DB에서는 별칭으로 쓸 수 있다.
    assert_eq!(
        site("SELECT | FROM t output").relations,
        [rel(None, "t", Some("output"))]
    );
}

/// `UPDATE x … FROM t x`의 `x`는 별칭이라 관계로 세지 않는다.
#[test]
fn tsql_update_target_may_be_an_alias() {
    assert_eq!(
        tsql_relations("UPDATE x SET i = | FROM dbo.a x JOIN b y ON 1 = 1"),
        ["dbo.a x", "b y"]
    );
    assert_eq!(tsql_relations("DELETE x FROM dbo.a x WHERE |"), ["dbo.a x"]);
    assert_eq!(tsql_relations("DELETE a WHERE |"), ["a"]);
    // 스키마를 붙였으면 별칭이 아니라 테이블이다.
    assert_eq!(
        tsql_relations("UPDATE dbo.x SET i = | FROM dbo.a x"),
        ["dbo.x", "dbo.a x"]
    );
}

/// `INTO`·`FROM` 없이도 쓰지만, 치는 중에는 `INTO`·`FROM`·`TOP`도 낼 수 있어야 한다.
#[test]
fn tsql_insert_and_delete_without_into() {
    for marked in ["INSERT |", "DELETE |"] {
        assert_eq!(tsql_site(marked).place, Place::General, "{marked}");
    }
    // 넣는 테이블은 `*`가 내는 열이 아니다.
    assert_eq!(tsql_relations("INSERT a SELECT *| FROM b y"), ["b y"]);
}

/// `APPLY (…)`는 앞 관계를 보고, 붙인 별칭은 뒤에서 보인다.
#[test]
fn tsql_apply_is_lateral() {
    assert_eq!(
        tsql_relations("SELECT * FROM a x CROSS APPLY (SELECT | FROM b y) z"),
        ["b y", "a x"]
    );
    assert_eq!(
        tsql_relations("SELECT | FROM a x OUTER APPLY (SELECT i FROM b) z"),
        ["a x", "z"]
    );
    assert_eq!(
        tsql_site("SELECT * FROM a x CROSS APPLY |").place,
        Place::General
    );
}

/// 변수와 임시 테이블의 이름으로 카탈로그의 이름을 내지 않는다. `@`·`#`까지 친 단어다.
#[test]
fn tsql_variables_and_temporary_tables_are_typed_whole() {
    for (marked, typed) in [
        ("SELECT @na|", "@na"),
        ("SELECT @@ro|", "@@ro"),
        ("SELECT * FROM #te|", "#te"),
        ("SELECT * FROM ##te|", "##te"),
    ] {
        let site = tsql_site(marked);
        assert_eq!(&marked[site.typed], typed, "{marked}");
    }
    // 다른 방언에서는 연산자다.
    assert_eq!(site("SELECT a#b|").typed, 9..10);
    assert_eq!(tsql_relations("SELECT | FROM #temp t"), ["#temp t"]);
}

#[test]
fn tsql_star_after_top() {
    for marked in [
        "SELECT TOP 10 *| FROM a",
        "SELECT DISTINCT TOP (@n + 1) PERCENT *| FROM a",
        "SELECT TOP (5) WITH TIES *| FROM a ORDER BY i",
        "SELECT *| FROM a",
    ] {
        assert!(
            matches!(
                tsql_site(marked).place,
                Place::Star {
                    qualifier: None,
                    ..
                }
            ),
            "{marked}"
        );
    }
    for marked in [
        "SELECT 10 *| FROM a",
        "SELECT -1 *| FROM a",
        "SELECT TOP 10 i *| FROM a",
    ] {
        assert_eq!(tsql_site(marked).place, Place::General, "{marked}");
    }
}

#[test]
fn tsql_type_places() {
    for marked in [
        "DECLARE @a |",
        "DECLARE @a AS |",
        "DECLARE @a decimal(10, 2) = 1, @b |",
        "SET NOCOUNT ON DECLARE @a |",
        "CREATE PROCEDURE dbo.p @a |",
        "CREATE PROCEDURE dbo.p @a int = 1, @b |",
        "CREATE PROCEDURE dbo.p @a AS int, @b |",
        "CREATE OR ALTER FUNCTION dbo.f(@a |",
        "CREATE FUNCTION dbo.f(@a int, @b AS |",
        "CREATE TABLE #t (a |",
        "DECLARE @t TABLE (a int, b |",
        "CREATE TYPE dbo.tt AS TABLE (a |",
        "ALTER TABLE a ADD b |",
        "ALTER TABLE a ALTER COLUMN b |",
    ] {
        assert_eq!(
            tsql_site(marked).place,
            Place::Type(TypeSlot::Column),
            "{marked}"
        );
    }
    for marked in [
        "SELECT CONVERT(|",
        "SELECT TRY_CONVERT(va|",
        "SELECT CAST(a AS |",
        "SELECT TRY_CAST(a AS |",
        "SELECT TRY_PARSE('1' AS |",
    ] {
        assert_eq!(
            tsql_site(marked).place,
            Place::Type(TypeSlot::Conversion),
            "{marked}"
        );
    }
    for marked in [
        "SELECT CONVERT(int, |",
        "DECLARE @a int = |",
        "DECLARE @a decimal(10, |",
        "DECLARE @a int = dbo.f(1, @b |",
        "ALTER TABLE a DROP COLUMN b |",
        "SELECT @a |",
        "SELECT @@ROWCOUNT |",
        "CREATE PROCEDURE p @a int AS SELECT i, @a |",
        "SELECT (@a |",
    ] {
        assert_eq!(tsql_site(marked).place, Place::General, "{marked}");
    }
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

// ---- #65 맥락 판정 고치기

/// 25-3: 함수 괄호 안의 `FROM`, `IS [NOT] DISTINCT FROM`, `FOR [NO KEY] UPDATE`, `DO UPDATE`, `ON UPDATE`는 관계
/// 자리가 아니다.
#[test]
fn from_and_update_outside_relation_clauses() {
    for marked in [
        "SELECT extract(year FROM |",
        "SELECT extract(year FROM c|",
        "SELECT trim(both 'x' FROM |",
        "SELECT substring(s FROM |",
        "SELECT overlay(s PLACING 'x' FROM n|",
        "SELECT * FROM t WHERE a IS DISTINCT FROM |",
        "SELECT * FROM t WHERE a IS NOT DISTINCT FROM b|",
        "SELECT * FROM t FOR UPDATE |",
        "SELECT * FROM t FOR NO KEY UPDATE |",
        "INSERT INTO t VALUES (1) ON CONFLICT (id) DO UPDATE |",
        "CREATE TABLE t (u int REFERENCES u (id) ON UPDATE |",
    ] {
        assert_eq!(place(marked), Place::General, "{marked}");
    }
    // `FROM` 목록의 쉼표로 읽지 않는다.
    assert_eq!(place("SELECT extract(year FROM ts), |"), Place::General);
}

/// 함수 괄호 규칙이 서브쿼리와 조인 괄호의 관계 자리를 깨뜨리지 않는다.
#[test]
fn subquery_and_join_parens_keep_relation_places() {
    use RelationPlace::{Plain, WithAlias};
    for (marked, expected) in [
        ("SELECT * FROM (SELECT * FROM |", WithAlias),
        ("SELECT (SELECT max(a) FROM |", WithAlias),
        ("SELECT * FROM t WHERE x IN (SELECT y FROM |", WithAlias),
        (
            "SELECT * FROM t WHERE EXISTS (SELECT 1 FROM a, |",
            WithAlias,
        ),
        ("SELECT ARRAY(SELECT x FROM |", WithAlias),
        ("WITH c AS (SELECT 1 FROM |", WithAlias),
        ("WITH c AS (DELETE FROM |", WithAlias),
        ("DELETE FROM |", WithAlias),
        ("SELECT * FROM a JOIN (b JOIN |", WithAlias),
        ("UPDATE t SET a = 1 FROM |", WithAlias),
        ("UPDATE |", Plain),
        ("WITH c AS (SELECT 1) UPDATE |", Plain),
        ("SELECT a FROM t, |", WithAlias),
    ] {
        assert_eq!(place(marked), Place::Relation(expected), "{marked}");
    }
    assert_eq!(
        site("SELECT extract(year FROM ts) FROM orders o WHERE |").relations,
        [rel(None, "orders", Some("o"))]
    );
}

/// 25-2: `DISTINCT ON (…)`의 `ON`은 절을 바꾸지 않는다. 그 뒤의 쉼표는 `SELECT` 목록이다.
#[test]
fn distinct_on_stays_in_select_list() {
    assert_eq!(
        place("SELECT DISTINCT ON (u.id) u.name, u.| FROM users u"),
        member(&["u"], None)
    );
    assert_eq!(place("SELECT DISTINCT ON (a) a, |"), Place::General);
    assert_eq!(
        site("SELECT DISTINCT ON (u.id) u.name FROM users u WHERE |").relations,
        [rel(None, "users", Some("u"))]
    );
}

/// 25-9: PostgreSQL 블록 주석은 중첩된다. 안쪽만 닫힌 주석 끝은 아직 주석 안이다. MySQL·SQLite는 중첩이 없다.
#[test]
fn unclosed_nested_comment_is_inside() {
    assert_eq!(place("SELECT 1 /* a /* b */|"), Place::Nothing);
    assert_eq!(place("SELECT 1 /* a /* b */ */|"), Place::General);
    assert_eq!(my_site("SELECT 1 /* a /* b */|").place, Place::General);
    assert_eq!(lite_site("SELECT 1 /* a /* b */|").place, Place::General);
    assert_eq!(my_site("SELECT 1 /* a |").place, Place::Nothing);
}

/// 25-10: `SELECT` 목록의 `AS` 뒤는 열 별칭 자리다. `CAST(… AS 타입)`과 `WITH c AS`는 아니다.
#[test]
fn column_alias_slots() {
    for marked in [
        "SELECT 1 AS x|",
        "SELECT a AS |",
        "SELECT a, count(*) AS n|",
        "SELECT CASE WHEN a THEN 1 END AS k|",
        "SELECT * FROM t WHERE x IN (SELECT a AS b|",
        "INSERT INTO t VALUES (1) RETURNING id AS n|",
    ] {
        assert_eq!(place(marked), Place::ColumnAlias, "{marked}");
    }
    for marked in [
        "SELECT CAST(a AS |",
        "SELECT CAST(a AS in|",
        "WITH c AS |",
        "CREATE TABLE t AS |",
        "SELECT a AS x FROM t AS |",
    ] {
        assert_ne!(place(marked), Place::ColumnAlias, "{marked}");
    }
}

/// 25-6: 별칭은 글자로 시작하는 낱말에서만 만든다. 숫자로 시작하는 별칭은 따옴표 없이는 식별자가 아니다.
#[test]
fn alias_starts_with_a_letter() {
    let pg = SqlDialect::Postgres;
    assert_eq!(suggest_alias("2024_sales", &[], pg), "s");
    assert_eq!(suggest_alias("2024", &[], pg), "t");
    assert_eq!(suggest_alias("sales_2024", &[], pg), "s");
    assert_eq!(suggest_alias("q1_2024_report", &[], pg), "qr");
}

// ---- #65 25-14 서브쿼리·CTE 범위

fn derived(
    name: &str,
    kind: DerivedKind,
    columns: Vec<DerivedColumn>,
    completeness: Completeness,
) -> RelationRef {
    RelationRef {
        database: None,
        schema: None,
        name: name.into(),
        alias: None,
        source: RelationSource::Derived(DerivedColumns {
            kind,
            columns,
            completeness,
        }),
        role: RelationRole::Source,
    }
}

fn names(columns: &[&str]) -> Vec<DerivedColumn> {
    columns
        .iter()
        .map(|column| DerivedColumn::Name((*column).into()))
        .collect()
}

use Completeness::{Complete, Partial};
use DerivedKind::{Cte, Subquery};

/// 안쪽 서브쿼리의 관계는 바깥에서 보이지 않는다. 바깥 관계는 안에서 보인다(가까운 블록 먼저).
#[test]
fn subquery_relations_are_scoped() {
    assert_eq!(
        site("SELECT | FROM a WHERE id IN (SELECT a_id FROM b)").relations,
        [rel(None, "a", None)]
    );
    assert_eq!(
        site("SELECT * FROM a WHERE EXISTS (SELECT 1 FROM b WHERE b.x = |)").relations,
        [rel(None, "b", None), rel(None, "a", None)]
    );
    assert_eq!(
        site("SELECT * FROM a WHERE x IN (SELECT y FROM b WHERE z IN (SELECT w FROM c WHERE |))")
            .relations,
        [
            rel(None, "c", None),
            rel(None, "b", None),
            rel(None, "a", None)
        ]
    );
    // 조인 괄호는 쿼리 블록이 아니다.
    assert_eq!(
        site("SELECT | FROM (a JOIN b ON true) JOIN c ON true").relations,
        [
            rel(None, "a", None),
            rel(None, "b", None),
            rel(None, "c", None)
        ]
    );
}

/// `UNION`의 둘째 `SELECT`는 자기 관계만 본다.
#[test]
fn union_branches_are_separate_blocks() {
    assert_eq!(
        site("SELECT a FROM t UNION SELECT | FROM u").relations,
        [rel(None, "u", None)]
    );
    assert_eq!(
        site("SELECT | FROM t UNION ALL SELECT b FROM u").relations,
        [rel(None, "t", None)]
    );
}

/// CTE는 `SELECT` 목록의 열 이름을 가진 관계다. 열 목록을 쓰면 그것이다.
#[test]
fn cte_columns_come_from_select_list() {
    assert_eq!(
        site("WITH c AS (SELECT id, name AS n, count(*), t.k FROM t GROUP BY 1) SELECT | FROM c")
            .relations,
        // `count(*)`는 이름을 모른다.
        [derived("c", Cte, names(&["id", "n", "k"]), Partial)]
    );
    assert_eq!(
        site("WITH c(a, b) AS (SELECT 1, 2) SELECT | FROM c").relations,
        [derived("c", Cte, names(&["a", "b"]), Complete)]
    );
    assert_eq!(
        site("WITH RECURSIVE c AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM c) SELECT | FROM c")
            .relations,
        [derived("c", Cte, names(&["n"]), Complete)]
    );
    // 별칭을 붙여 쓰면 별칭으로 찾는다.
    let site = site("WITH c AS MATERIALIZED (SELECT 1 AS x) SELECT | FROM c AS cc");
    let [found] = site.relations.as_slice() else {
        panic!("{:?}", site.relations);
    };
    assert_eq!(found.alias.as_deref(), Some("cc"));
    assert!(
        matches!(&found.source, RelationSource::Derived(d) if d.kind == Cte && d.columns == names(&["x"]))
    );
}

/// CTE 안의 `*`는 그 안의 관계 열로 펼친다(app이 트리에서 읽는다).
#[test]
fn cte_star_points_to_inner_relations() {
    assert_eq!(
        site("WITH c AS (SELECT * FROM public.t x) SELECT | FROM c").relations,
        [derived(
            "c",
            Cte,
            vec![DerivedColumn::AllOf(rel(Some("public"), "t", Some("x")))],
            Complete
        )]
    );
    assert_eq!(
        site("WITH c AS (SELECT u.*, o.id FROM users u JOIN orders o ON true) SELECT | FROM c")
            .relations,
        [derived(
            "c",
            Cte,
            vec![
                DerivedColumn::AllOf(rel(None, "users", Some("u"))),
                DerivedColumn::Name("id".into())
            ],
            Complete
        )]
    );
}

/// 파생 테이블(`FROM (…) 별칭`)도 열 이름을 가진 관계다. 별칭 뒤 열 목록이 있으면 그것이다.
#[test]
fn derived_tables_have_select_list_columns() {
    assert_eq!(
        site("SELECT x.| FROM (SELECT u.id, u.name FROM users u) x").relations,
        [derived("x", Subquery, names(&["id", "name"]), Complete)]
    );
    assert_eq!(
        site("SELECT | FROM (VALUES (1, 2)) AS v(a, b)").relations,
        [derived("v", Subquery, names(&["a", "b"]), Complete)]
    );
    assert_eq!(
        site("SELECT | FROM t, (SELECT 1 AS one) s").relations,
        [
            rel(None, "t", None),
            derived("s", Subquery, names(&["one"]), Complete)
        ]
    );
}

/// CTE 본문과 파생 테이블 안에서는 바깥 관계를 보지 않는다. `LATERAL`은 본다.
#[test]
fn cte_and_derived_bodies_do_not_see_outer_relations() {
    assert_eq!(
        site("WITH c AS (SELECT | FROM t) SELECT * FROM c").relations,
        [rel(None, "t", None)]
    );
    assert_eq!(
        site("SELECT * FROM a, (SELECT | FROM b) s").relations,
        [rel(None, "b", None)]
    );
    assert_eq!(
        site("SELECT * FROM a, LATERAL (SELECT | FROM b) s").relations,
        [rel(None, "b", None), rel(None, "a", None)]
    );
}

/// 쓰기 문장의 관계는 그대로 보인다. `INSERT … SELECT`의 `SELECT`는 같은 블록이다.
#[test]
fn write_statements_keep_their_relations() {
    assert_eq!(
        site("INSERT INTO t (a) SELECT | FROM u").relations,
        [target(rel(None, "t", None)), rel(None, "u", None)]
    );
    assert_eq!(
        site("UPDATE t SET a = u.| FROM u WHERE t.id = u.id").relations,
        [rel(None, "t", None), rel(None, "u", None)]
    );
    assert_eq!(
        site("DELETE FROM t WHERE id IN (SELECT t_id FROM u WHERE |)").relations,
        [rel(None, "u", None), rel(None, "t", None)]
    );
}

/// CTE 이름은 같은 이름의 테이블을 가린다. 스키마를 붙이면 테이블이다.
#[test]
fn cte_shadows_table_of_same_name() {
    let found =
        site("WITH users AS (SELECT 1 AS one) SELECT | FROM users, public.users p").relations;
    assert_eq!(
        found,
        [
            derived("users", Cte, names(&["one"]), Complete),
            rel(Some("public"), "users", Some("p")),
        ]
    );
}

/// MySQL 방언도 같은 범위 규칙이다. 이름은 바꾸지 않는다.
#[test]
fn mysql_cte_and_derived_tables() {
    assert_eq!(
        my_site("WITH `C` AS (SELECT Id FROM T) SELECT | FROM c").relations,
        [derived("c", Cte, names(&["Id"]), Complete)]
    );
    assert_eq!(
        my_site("SELECT | FROM (SELECT Name FROM T) AS D").relations,
        [derived("D", Subquery, names(&["Name"]), Complete)]
    );
}

// ---- #65 25-12 `*` 펼치기, 25-13 키워드 대소문자

/// `SELECT` 목록의 `*`, `이름.*` 바로 뒤는 펼치기 자리다. 바꿀 범위는 `*`나 `이름.*`다. 한정자 없는 `*`는 커서 블록의
/// 관계만 본다.
#[test]
fn star_slots() {
    let star = site("SELECT *| FROM users u JOIN orders o ON true");
    assert_eq!(
        star.place,
        Place::Star {
            qualifier: None,
            sources: StarSources::Known
        }
    );
    assert_eq!(star.typed, 7..8);
    assert_eq!(
        star.relations,
        [
            rel(None, "users", Some("u")),
            rel(None, "orders", Some("o"))
        ]
    );
    let qualified = site("SELECT a, u.*| FROM users u");
    assert_eq!(
        qualified.place,
        Place::Star {
            qualifier: Some("u".into()),
            sources: StarSources::Known
        }
    );
    assert_eq!(qualified.typed, 10..13);
    // 안쪽 블록의 `*`는 바깥 관계를 펼치지 않는다.
    assert_eq!(
        site("SELECT * FROM a WHERE x IN (SELECT *| FROM b)").relations,
        [rel(None, "b", None)]
    );
    for marked in [
        "SELECT count(*|",
        "SELECT a *|",
        "SELECT * |",
        "SELECT 2 * 3|",
    ] {
        assert!(!matches!(place(marked), Place::Star { .. }), "{marked}");
    }
    assert_eq!(
        place("SELECT DISTINCT *| FROM t"),
        Place::Star {
            qualifier: None,
            sources: StarSources::Known
        }
    );
}

/// 키워드 대소문자: 친 단어에 대문자가 있으면 대문자, 아니면 커서 앞의 가장 가까운 예약어를 따른다. 앞 예약어가 없으면
/// 친 단어를 따른다. 기본은 대문자다.
#[test]
fn keyword_case_follows_typing() {
    use super::KeywordCase::{Lower, Upper};
    assert_eq!(site("sel|").keyword_case, Lower);
    assert_eq!(site("SEL|").keyword_case, Upper);
    assert_eq!(site("Sel|").keyword_case, Upper);
    assert_eq!(site("select * from t |").keyword_case, Lower);
    assert_eq!(site("SELECT * FROM t |").keyword_case, Upper);
    // `name`은 비예약 키워드라 보지 않는다. 그 앞의 `SELECT`를 따른다.
    assert_eq!(site("SELECT id, name |").keyword_case, Upper);
    assert_eq!(site("|").keyword_case, Upper);
    assert_eq!(site("select 1;\nSELECT 2 |").keyword_case, Upper);
    // 대문자 키워드를 쓰며 소문자로 열 이름을 치는 중이다.
    assert_eq!(site("SELECT e|").keyword_case, Upper);
    assert_eq!(site("select * from t WH|").keyword_case, Upper);
}

// ---- #65 최종 검토 반영

fn star_place(marked: &str) -> (Place, Vec<RelationRef>) {
    let found = site(marked);
    (found.place, found.relations)
}

/// `*` 펼치기는 쓰는 대상(`INSERT INTO`, `CREATE TABLE … AS`, `SELECT … INTO`)을 넣지 않는다.
#[test]
fn star_skips_target_relations() {
    let source = |name: &str| rel(None, name, None);
    for (marked, expected) in [
        ("INSERT INTO archive SELECT *| FROM orders", "orders"),
        ("CREATE TABLE t2 AS SELECT *| FROM t1", "t1"),
        ("SELECT *| INTO newt FROM t1", "t1"),
    ] {
        let (place, relations) = star_place(marked);
        assert!(matches!(place, Place::Star { .. }), "{marked}");
        assert_eq!(relations, [source(expected)], "{marked}");
    }
    let (_, relations) = star_place("WITH c AS (SELECT 1 AS x) INSERT INTO t SELECT *| FROM c");
    assert_eq!(relations.len(), 1);
    assert_eq!(&*relations[0].name, "c");
}

/// 읽지 못한 `FROM` 항목이나 `NATURAL`·`USING` 조인이 있으면 서버의 `*`와 같은 목록을 만들 수 없다.
#[test]
fn star_sources_unknown_for_functions_and_using() {
    for marked in [
        "SELECT *| FROM users u, LATERAL unnest(u.tags) AS t(tag)",
        "SELECT *| FROM users u CROSS JOIN generate_series(1, 3) g",
        "SELECT *| FROM users u, (SELECT 1)",
        "SELECT *| FROM users u JOIN orders o USING (id)",
        "SELECT *| FROM users NATURAL JOIN orders",
    ] {
        assert!(
            matches!(
                place(marked),
                Place::Star {
                    sources: StarSources::Unknown,
                    ..
                }
            ),
            "{marked}"
        );
    }
    assert!(matches!(
        place("SELECT *| FROM users u JOIN orders o ON o.uid = u.id"),
        Place::Star {
            sources: StarSources::Known,
            ..
        }
    ));
}

/// 파생 열은 서버가 내는 순서다. 이름 없는 식, 예약어 뒤의 이름, 읽지 못한 원본이 있으면 모르는 열이 있다.
#[test]
fn derived_columns_keep_order_and_completeness() {
    let source_of = |marked: &str| {
        let found = site(marked);
        match found
            .relations
            .into_iter()
            .next()
            .map(|relation| relation.source)
        {
            Some(RelationSource::Derived(columns)) => columns,
            other => panic!("{marked}: {other:?}"),
        }
    };
    let ordered = source_of("WITH c AS (SELECT *, 1 AS extra FROM users) SELECT | FROM c");
    assert_eq!(
        ordered.columns,
        [
            DerivedColumn::AllOf(rel(None, "users", None)),
            DerivedColumn::Name("extra".into())
        ]
    );
    assert_eq!(ordered.completeness, Complete);
    for marked in [
        "WITH c AS (SELECT user_id, count(*) FROM orders GROUP BY 1) SELECT | FROM c",
        "WITH c AS (SELECT id::text FROM t) SELECT | FROM c",
        "WITH c AS (SELECT a AND b FROM t) SELECT | FROM c",
        "WITH c AS (SELECT name COLLATE \"C\" FROM t) SELECT | FROM c",
        "WITH c AS (SELECT * FROM t, generate_series(1, 2) g) SELECT | FROM c",
        "SELECT | FROM (VALUES (1)) v",
    ] {
        assert_eq!(source_of(marked).completeness, Partial, "{marked}");
    }
    // `CASE … END x`, `DISTINCT x`의 이름은 별칭이다.
    assert_eq!(
        source_of("WITH c AS (SELECT DISTINCT a, CASE WHEN b THEN 1 END k FROM t) SELECT | FROM c")
            .columns,
        names(&["a", "k"])
    );
}

/// 중첩된 파생 테이블의 `*`는 블록마다 한 번만 계산한다. 깊이 20이면 거듭 계산할 때 끝나지 않는다(최종 검토).
#[test]
fn nested_derived_stars_are_computed_once() {
    let mut sql = String::from("SELECT 1 AS x");
    for _ in 0..20 {
        sql = format!("SELECT s.*, s.* FROM ({sql}) s");
    }
    sql.push_str(" WHERE |");
    let start = std::time::Instant::now();
    let found = site(&sql);
    assert_eq!(found.relations.len(), 1);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

/// `*` 자리는 `DISTINCT ON (…)` 뒤와 `스키마.관계.*`도 된다.
#[test]
fn more_star_slots() {
    assert!(matches!(
        place("SELECT DISTINCT ON (u.id) *| FROM users u"),
        Place::Star {
            qualifier: None,
            ..
        }
    ));
    let found = site("SELECT public.users.*| FROM public.users");
    assert!(
        matches!(&found.place, Place::Star { qualifier: Some(name), .. } if &**name == "users"),
        "{:?}",
        found.place
    );
    assert_eq!(found.typed, 7..21);
}

/// 키워드 대소문자는 절·연산자 키워드만 따른다. 소문자로 쓴 리터럴·타입·함수 키워드는 보지 않는다.
#[test]
fn keyword_case_ignores_literal_and_type_keywords() {
    use super::KeywordCase::Upper;
    for marked in [
        "SELECT * FROM t WHERE flag = true |",
        "SELECT * FROM t WHERE a IS NOT null |",
        "SELECT * FROM t WHERE c > now() - interval '1 day' a|",
        "CREATE TABLE t (id int, name varchar(20), c|",
        "SELECT cast(a AS int) |",
    ] {
        assert_eq!(site(marked).keyword_case, Upper, "{marked}");
    }
}

/// `SELECT DISTINCT FROM`은 관계 자리다(목록을 나중에 채운다). MERGE `THEN UPDATE`, 트리거의 `UPDATE`는 아니다.
#[test]
fn more_from_and_update_rules() {
    assert_eq!(
        place("SELECT DISTINCT FROM |"),
        Place::Relation(RelationPlace::WithAlias)
    );
    for marked in [
        "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN UPDATE |",
        "CREATE TRIGGER g BEFORE UPDATE |",
        "CREATE TRIGGER g AFTER INSERT OR UPDATE |",
        "GRANT UPDATE |",
    ] {
        assert_eq!(place(marked), Place::General, "{marked}");
    }
}

/// 내장 함수·타입 목록(#84): 비지 않고, 대문자이고, 바이트 순서로 정렬되어 겹침이 없다. 타입은 낱말 사이에 공백
/// 하나만 둔다. `ClickHouse`는 이름의 대소문자를 가려 서버가 쓰는 그대로 둔다.
#[test]
fn builtin_lists_are_sorted_uppercase() {
    use super::{builtin_functions, builtin_types};
    for dialect in [
        SqlDialect::Postgres,
        SqlDialect::MySql,
        SqlDialect::Sqlite,
        SqlDialect::SqlServer,
        SqlDialect::DuckDb,
    ] {
        let functions = builtin_functions(dialect);
        assert!(functions.len() > 50, "{dialect:?}: {}", functions.len());
        for pair in functions.windows(2) {
            assert!(
                pair[0].name < pair[1].name,
                "{dialect:?}: {} < {}",
                pair[0].name,
                pair[1].name
            );
        }
        for function in functions {
            assert!(
                !function.name.is_empty()
                    && function.name.starts_with(|c: char| c.is_ascii_uppercase())
                    && function
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'),
                "{dialect:?}: {}",
                function.name
            );
        }
        for slot in [TypeSlot::Column, TypeSlot::Conversion] {
            let types: Vec<&str> = builtin_types(dialect, slot).collect();
            assert!(types.len() > 8, "{dialect:?} {slot:?}: {}", types.len());
            for pair in types.windows(2) {
                assert!(pair[0] < pair[1], "{dialect:?}: {} < {}", pair[0], pair[1]);
            }
            for name in types {
                assert!(
                    name.split(' ').all(|word| {
                        word.starts_with(|c: char| c.is_ascii_uppercase())
                            && word
                                .bytes()
                                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                    }),
                    "{dialect:?}: {name:?}"
                );
            }
        }
    }
}

/// `ClickHouse`의 내장 함수와 타입은 서버의 이름 그대로 넣는다. 거의 모든 이름의 대소문자를 가린다.
#[test]
fn clickhouse_builtins_keep_the_server_spelling() {
    use super::{KeywordCase, builtin_functions, builtin_name, builtin_types};
    let clickhouse = SqlDialect::ClickHouse;
    let functions: Vec<&str> = builtin_functions(clickhouse)
        .iter()
        .map(|function| function.name)
        .collect();
    let types: Vec<&str> = builtin_types(clickhouse, TypeSlot::Column).collect();
    for list in [&functions, &types] {
        assert!(list.len() > 30, "{}", list.len());
        for pair in list.windows(2) {
            assert!(pair[0] < pair[1], "{} < {}", pair[0], pair[1]);
        }
        for name in list {
            assert!(
                name.starts_with(|c: char| c.is_ascii_alphabetic())
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "{name:?}"
            );
        }
    }
    for name in ["count", "toDate", "uniqExact", "arrayMap"] {
        assert!(functions.contains(&name), "{name}");
    }
    for name in ["LowCardinality", "UInt64", "DateTime64", "Nullable"] {
        assert!(types.contains(&name), "{name}");
    }
    for case in [KeywordCase::Upper, KeywordCase::Lower] {
        assert_eq!(builtin_name("toDate", case, clickhouse), "toDate");
    }
    assert_eq!(
        builtin_name("COUNT", KeywordCase::Lower, SqlDialect::Postgres),
        "count"
    );
}

/// 함수로만 쓰는 키워드는 키워드 목록과 내장 함수 목록에 모두 있고, 정렬되어 있다(이진 검색).
#[test]
fn function_keywords_are_keywords_and_functions() {
    use super::{builtin_functions, builtins, is_function_keyword};
    for (dialect, list) in [
        (SqlDialect::Postgres, builtins::POSTGRES_FUNCTION_KEYWORDS),
        (SqlDialect::MySql, builtins::MYSQL_FUNCTION_KEYWORDS),
        (SqlDialect::Sqlite, builtins::SQLITE_FUNCTION_KEYWORDS),
        (SqlDialect::SqlServer, builtins::SQLSERVER_FUNCTION_KEYWORDS),
    ] {
        for pair in list.windows(2) {
            assert!(pair[0] < pair[1], "{dialect:?}: {} < {}", pair[0], pair[1]);
        }
        for name in list {
            assert!(
                completion_keywords(dialect).contains(name),
                "{dialect:?} {name}"
            );
            assert!(
                builtin_functions(dialect)
                    .iter()
                    .any(|function| function.name == *name),
                "{dialect:?} {name}"
            );
            assert!(is_function_keyword(dialect, name), "{dialect:?} {name}");
        }
    }
    assert!(!is_function_keyword(SqlDialect::Postgres, "LEFT"));
    assert!(!is_function_keyword(SqlDialect::MySql, "IF"));
}

/// 흔히 쓰는 함수와 그 종류, 타입이 목록에 있다.
#[test]
fn builtin_lists_hold_common_names() {
    use super::{FunctionKind, TypeSlot, builtin_functions, builtin_types};
    let kind = |dialect, name: &str| {
        builtin_functions(dialect)
            .iter()
            .find(|function| function.name == name)
            .map(|function| function.kind)
    };
    let cases = [
        (SqlDialect::Postgres, "COUNT", FunctionKind::Aggregate),
        (SqlDialect::Postgres, "STRING_AGG", FunctionKind::Aggregate),
        (SqlDialect::Postgres, "ROW_NUMBER", FunctionKind::Window),
        (SqlDialect::Postgres, "LOWER", FunctionKind::Scalar),
        (SqlDialect::Postgres, "COALESCE", FunctionKind::Scalar),
        (
            SqlDialect::Postgres,
            "JSONB_BUILD_OBJECT",
            FunctionKind::Scalar,
        ),
        (SqlDialect::MySql, "GROUP_CONCAT", FunctionKind::Aggregate),
        (SqlDialect::MySql, "LAG", FunctionKind::Window),
        (SqlDialect::MySql, "DATE_FORMAT", FunctionKind::Scalar),
        (SqlDialect::MySql, "IFNULL", FunctionKind::Scalar),
        (SqlDialect::Sqlite, "TOTAL", FunctionKind::Aggregate),
        (SqlDialect::Sqlite, "NTILE", FunctionKind::Window),
        (SqlDialect::Sqlite, "STRFTIME", FunctionKind::Scalar),
        (SqlDialect::SqlServer, "STRING_AGG", FunctionKind::Aggregate),
        (SqlDialect::SqlServer, "ROW_NUMBER", FunctionKind::Window),
        (SqlDialect::SqlServer, "ISNULL", FunctionKind::Scalar),
        (SqlDialect::SqlServer, "GETDATE", FunctionKind::Scalar),
    ];
    for (dialect, name, expected) in cases {
        assert_eq!(kind(dialect, name), Some(expected), "{dialect:?} {name}");
    }
    let has = |dialect, slot, name| builtin_types(dialect, slot).any(|found| found == name);
    for (dialect, slot, name) in [
        (SqlDialect::Postgres, TypeSlot::Column, "INTEGER"),
        (SqlDialect::Postgres, TypeSlot::Column, "SERIAL"),
        (
            SqlDialect::Postgres,
            TypeSlot::Conversion,
            "TIMESTAMP WITH TIME ZONE",
        ),
        (
            SqlDialect::Postgres,
            TypeSlot::Conversion,
            "DOUBLE PRECISION",
        ),
        (SqlDialect::Postgres, TypeSlot::Conversion, "JSONB"),
        (SqlDialect::MySql, TypeSlot::Column, "VARCHAR"),
        (SqlDialect::MySql, TypeSlot::Column, "DATETIME"),
        (SqlDialect::MySql, TypeSlot::Conversion, "SIGNED"),
        (SqlDialect::MySql, TypeSlot::Conversion, "DATETIME"),
        (SqlDialect::Sqlite, TypeSlot::Column, "INTEGER"),
        (SqlDialect::Sqlite, TypeSlot::Conversion, "TEXT"),
    ] {
        assert!(has(dialect, slot, name), "{dialect:?} {slot:?} {name}");
    }
    // 그 자리에서 서버가 받지 않는 타입은 없다.
    for (dialect, slot, name) in [
        (SqlDialect::Postgres, TypeSlot::Conversion, "SERIAL"),
        (SqlDialect::Postgres, TypeSlot::Conversion, "BIGSERIAL"),
        (SqlDialect::MySql, TypeSlot::Column, "SIGNED"),
        (SqlDialect::MySql, TypeSlot::Conversion, "VARCHAR"),
    ] {
        assert!(!has(dialect, slot, name), "{dialect:?} {slot:?} {name}");
    }
}

/// 타입 자리(#84): `::` 뒤, `CAST(… AS` 뒤, `CREATE TABLE`의 열 이름 뒤, `ADD [COLUMN] 이름` 뒤,
/// `ALTER [COLUMN] 이름 [SET DATA] TYPE` 뒤.
#[test]
fn type_place() {
    for marked in [
        "CREATE TABLE t (id |",
        "CREATE TABLE t (id in|",
        "CREATE TABLE t(id int, name |",
        "create temp table if not exists s.t (\"Id\" |",
        "CREATE UNLOGGED TABLE t (a int NOT NULL, b |",
        "CREATE TABLE t (a int CHECK (a > 0), b |",
        "CREATE TABLE t (a numeric(10, 2), b |",
        "SELECT 1; CREATE TABLE t (id |",
        "ALTER TABLE t ADD c |",
        "ALTER TABLE t ADD COLUMN c |",
        "ALTER TABLE IF EXISTS ONLY s.t ADD COLUMN IF NOT EXISTS c |",
        "ALTER TABLE t ADD a int, ADD b |",
        "CREATE TABLE t (type |",
        "ALTER TABLE t ADD type |",
        // PostgreSQL에서 `key`·`index`는 따옴표 없는 열 이름이다.
        "CREATE TABLE kv (key |",
        "CREATE TABLE t (index |",
    ] {
        assert_eq!(place(marked), Place::Type(TypeSlot::Column), "{marked}");
    }
    for marked in [
        "SELECT x::|",
        "SELECT x::in|",
        "SELECT a.b :: |",
        "SELECT CAST(x AS |",
        "SELECT CAST(x AS va|",
        "SELECT cast((a + 1) * 2 AS |",
        "SELECT f(CAST(x AS |",
        "ALTER TABLE t ALTER COLUMN c TYPE |",
        "ALTER TABLE t ALTER c SET DATA TYPE |",
        "ALTER TABLE t ALTER COLUMN type TYPE |",
    ] {
        assert_eq!(place(marked), Place::Type(TypeSlot::Conversion), "{marked}");
    }
}

/// 타입 자리가 아닌 비슷한 자리: 타입을 친 뒤, 별칭 `AS`, 문자열 안의 `::`, 제약 절, 열 이름 자리, 괄호 없는
/// `CREATE TABLE … AS`, 다른 괄호 안.
#[test]
fn not_type_place() {
    for marked in [
        "SELECT x::int |",
        "SELECT CAST(x AS int) |",
        "SELECT CAST(x AS int |",
        "SELECT ':: ' |",
        "SELECT x FROM t WHERE y = 1 AND z |",
        "CREATE TABLE t (|",
        "CREATE TABLE t (id int, |",
        "CREATE TABLE t (id int |",
        "CREATE TABLE t (id int, PRIMARY |",
        "CREATE TABLE t (id int, UNIQUE |",
        "CREATE TABLE t (id int, CONSTRAINT pk |",
        "CREATE TABLE t (id int, FOREIGN |",
        "CREATE TABLE t (id int, CHECK |",
        "CREATE TABLE t (id int, EXCLUDE |",
        "CREATE TABLE t (LIKE |",
        "CREATE TABLE t (id int REFERENCES u (id |",
        "CREATE TABLE t (a int DEFAULT f(1, b |",
        "CREATE TABLE t AS SELECT a |",
        "CREATE VIEW v (a |",
        "CREATE INDEX i ON t (a |",
        "INSERT INTO t (a |",
        "ALTER TABLE t ADD |",
        "ALTER TABLE t ADD COLUMN |",
        "ALTER TABLE t ADD COLUMN IF |",
        "ALTER TABLE t ADD CONSTRAINT |",
        "ALTER TABLE t ADD PRIMARY |",
        "ALTER TABLE t ADD CONSTRAINT c |",
        "ALTER TABLE t ALTER COLUMN c TYPE int |",
        "ALTER TABLE t ALTER COLUMN c SET |",
        "ALTER TYPE |",
        "SELECT f(a, b AS |",
        // 열을 고치는 `ADD`(식별 열)
        "ALTER TABLE t ALTER COLUMN c ADD |",
        "ALTER TABLE t ALTER COLUMN c ADD GENERATED |",
        "ALTER TABLE t ALTER c ADD GENERATED |",
    ] {
        assert!(!matches!(place(marked), Place::Type(_)), "{marked}");
    }
    assert_eq!(place("SELECT '::|"), Place::Nothing);
    assert_eq!(place("SELECT CAST(x AS int), y AS |"), Place::ColumnAlias);
    assert_eq!(place("SELECT * FROM t AS |"), Place::RelationAlias);
    assert_eq!(place("SELECT ':: ' |"), Place::General);
}

/// 타입 자리의 바꿀 범위는 친 단어이고, 키워드 대소문자는 다른 자리와 같은 규칙을 따른다.
#[test]
fn type_place_range_and_case() {
    let site = site("create table t (id in|");
    assert_eq!(site.place, Place::Type(TypeSlot::Column));
    assert_eq!(site.typed, 19..21);
    assert_eq!(site.keyword_case, super::KeywordCase::Lower);
    assert_eq!(super::KeywordCase::Upper, site_case("SELECT x::|"));
}

fn site_case(marked: &str) -> super::KeywordCase {
    site(marked).keyword_case
}

/// MySQL·SQLite 방언의 타입 자리. `::`는 PostgreSQL 방언에만 있다. MySQL 제약 낱말(`INDEX`, `KEY`, `FULLTEXT`,
/// `SPATIAL`)과 MariaDB `ADD SYSTEM VERSIONING`·`PERIOD FOR`로 시작하는 요소는 열 정의가 아니다. SQLite 방언의
/// `key`는 열 이름이다.
#[test]
fn type_place_in_other_dialects() {
    let is_type = |place: &Place| matches!(place, Place::Type(_));
    assert_eq!(
        my_site("SELECT CAST(x AS |").place,
        Place::Type(TypeSlot::Conversion)
    );
    for marked in [
        "CREATE TABLE t (id |",
        "CREATE TEMPORARY TABLE `t` (`id` |",
        "ALTER TABLE t ADD COLUMN c |",
    ] {
        assert_eq!(
            my_site(marked).place,
            Place::Type(TypeSlot::Column),
            "{marked}"
        );
    }
    for marked in [
        "SELECT x::|",
        "CREATE TABLE t (id INT, INDEX |",
        "CREATE TABLE t (id INT, KEY |",
        "CREATE TABLE t (id INT, FULLTEXT |",
        "CREATE TABLE t (id INT, SPATIAL |",
        "CREATE TABLE t (id INT, PERIOD |",
        "ALTER TABLE t ADD SYSTEM |",
    ] {
        assert!(!is_type(&my_site(marked).place), "{marked}");
    }
    assert_eq!(
        lite_site("SELECT CAST(x AS |").place,
        Place::Type(TypeSlot::Conversion)
    );
    for marked in [
        "CREATE TABLE t (id |",
        "ALTER TABLE t ADD COLUMN c |",
        "CREATE TABLE kv (key |",
    ] {
        assert_eq!(
            lite_site(marked).place,
            Place::Type(TypeSlot::Column),
            "{marked}"
        );
    }
    assert!(!is_type(&lite_site("SELECT x::|").place));
}

/// 키워드 대소문자 설정(#84): 자동이면 맥락이 정한 대로, 대문자·소문자면 늘 그것이다.
#[test]
fn keyword_case_mode_overrides_site() {
    use super::{KeywordCase, KeywordCaseMode};
    for auto in [KeywordCase::Upper, KeywordCase::Lower] {
        assert_eq!(KeywordCaseMode::Auto.resolve(auto), auto);
        assert_eq!(KeywordCaseMode::Upper.resolve(auto), KeywordCase::Upper);
        assert_eq!(KeywordCaseMode::Lower.resolve(auto), KeywordCase::Lower);
    }
    assert_eq!(KeywordCaseMode::default(), KeywordCaseMode::Auto);
}

fn clickhouse_site(marked: &str) -> CompletionSite {
    let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
    let sql = marked.replacen('|', "", 1);
    completion_site(&sql, cursor, SqlDialect::ClickHouse)
}

#[test]
fn clickhouse_keywords_are_sorted_and_complete() {
    let keywords = completion_keywords(SqlDialect::ClickHouse);
    assert!(keywords.windows(2).all(|pair| pair[0] < pair[1]));
    for word in ["SELECT", "PREWHERE", "FINAL", "SETTINGS", "OPTIMIZE"] {
        assert!(keywords.binary_search(&word).is_ok(), "{word}");
    }
}

/// `ClickHouse`의 타입 자리(#185). `::`과 `CAST`, 열 정의, 다른 타입을 적는 괄호 안이다.
#[test]
fn clickhouse_type_places() {
    let place = |marked: &str| clickhouse_site(marked).place;
    for marked in ["SELECT x::|", "SELECT CAST(x AS |"] {
        assert_eq!(place(marked), Place::Type(TypeSlot::Conversion), "{marked}");
    }
    for marked in [
        "CREATE TABLE t (a |",
        "CREATE TABLE t (a Nullable(|",
        "CREATE TABLE t (a LowCardinality(Nullable(St|",
        "ALTER TABLE t ADD COLUMN a |",
        "SELECT x::Array(|",
    ] {
        assert_eq!(place(marked), Place::Type(TypeSlot::Column), "{marked}");
    }
    for marked in ["SELECT array(|", "SELECT map(|", "SELECT a ? b : |"] {
        assert!(!matches!(place(marked), Place::Type(_)), "{marked}");
    }
}

/// `ClickHouse`의 문장이 읽는 관계(#185). 절의 이름을 별칭으로 읽지 않는다.
#[test]
fn clickhouse_statement_relations() {
    let relations = |marked: &str| -> Vec<(String, Option<Box<str>>)> {
        clickhouse_site(marked)
            .relations
            .into_iter()
            .map(|relation| {
                let schema = relation.schema.unwrap_or_default();
                (format!("{schema}.{}", relation.name), relation.alias)
            })
            .collect()
    };
    let named = |name: &str, alias: Option<&str>| (name.to_owned(), alias.map(Into::into));
    for marked in [
        "SELECT | FROM db.events FINAL",
        "SELECT | FROM db.events SAMPLE 0.1",
        "SELECT a FROM db.events PREWHERE | WHERE b = 1",
        "SELECT a FROM db.events ARRAY JOIN tags WHERE |",
        "SELECT a FROM db.events LEFT ARRAY JOIN tags AS tag, names WHERE |",
        "SELECT * FROM (FROM db.events SELECT |",
        "SELECT a FROM db.events WHERE | SETTINGS max_threads = 1",
        "FROM db.events SELECT |",
        "WITH 1 AS x SELECT | FROM db.events",
        "DELETE FROM db.events WHERE |",
        "ALTER TABLE db.events DELETE WHERE |",
        "ALTER TABLE db.events UPDATE a = 1 WHERE |",
        "ALTER TABLE db.events UPDATE a = 1, b = | WHERE c = 2",
        "UPDATE db.events SET a = 1 WHERE |",
        "INSERT INTO db.events (|",
    ] {
        assert_eq!(relations(marked), [named("db.events", None)], "{marked}");
    }
    assert_eq!(
        relations("SELECT e.| FROM db.events AS e FINAL"),
        [named("db.events", Some("e"))]
    );
    assert_eq!(
        relations("SELECT | FROM db.events e ASOF LEFT JOIN db.users AS u USING (id)"),
        [named("db.events", Some("e")), named("db.users", Some("u"))]
    );
}

fn duckdb_site(marked: &str) -> CompletionSite {
    let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
    let sql = marked.replacen('|', "", 1);
    completion_site(&sql, cursor, SqlDialect::DuckDb)
}

#[test]
fn duckdb_keywords_are_sorted_and_complete() {
    let keywords = completion_keywords(SqlDialect::DuckDb);
    assert!(keywords.windows(2).all(|pair| pair[0] < pair[1]));
    for word in [
        "SELECT",
        "FROM",
        "QUALIFY",
        "PIVOT",
        "SUMMARIZE",
        "ATTACH",
        "PRAGMA",
    ] {
        assert!(keywords.binary_search(&word).is_ok(), "{word}");
    }
}

/// `DuckDB`의 자리(#186). `FROM`으로 시작해도 고르는 열은 그 테이블의 것이고, `SUMMARIZE`와 `PIVOT` 뒤에는 관계가 온다.
#[test]
fn duckdb_places() {
    let place = |marked: &str| duckdb_site(marked).place;
    for marked in [
        "SUMMARIZE |",
        "DESCRIBE |",
        "PIVOT |",
        "FROM |",
        "FROM t JOIN |",
    ] {
        assert!(matches!(place(marked), Place::Relation(_)), "{marked}");
    }
    for marked in [
        "SELECT x::|",
        "SELECT CAST(x AS |",
        "SELECT TRY_CAST(x AS |",
    ] {
        assert_eq!(place(marked), Place::Type(TypeSlot::Conversion), "{marked}");
    }
    assert_eq!(place("CREATE TABLE t (a |"), Place::Type(TypeSlot::Column));
    for marked in [
        "FROM shop.orders o SELECT |",
        "SELECT | FROM shop.orders AS o QUALIFY 1 = 1",
        "SELECT a FROM shop.orders o WHERE |",
    ] {
        let relations = duckdb_site(marked).relations;
        assert_eq!(relations.len(), 1, "{marked}");
        assert_eq!(relations[0].schema.as_deref(), Some("shop"), "{marked}");
        assert_eq!(&*relations[0].name, "orders", "{marked}");
        assert_eq!(relations[0].alias.as_deref(), Some("o"), "{marked}");
    }
}
