//! 자동완성 후보를 만든다. GPUI 엔티티 없이 테스트하는 순수 함수다.
//!
//! GPUI Kit 메뉴는 받은 후보를 거르지 않고 그대로 보인다. 그래서 거르기와 줄 세우기는 여기서 한다(core
//! [`rank_candidates`]). 넣을 범위는 `text_edit`로 정확히 준다. GPUI Kit이 넘기는 범위는 메뉴를 처음 띄운 자리에
//! 묶여 있어 친 단어와 다를 수 있다.
//!
//! 이름(스키마, 관계, 열)은 연결의 스키마 트리 저장소([`CatalogTree`])에서 빌려 거르고 줄 세운다. 글자는 메뉴에
//! 남긴 행만 만든다. 아직 불러오지 않은 자리는 [`Suggestions::missing`]으로 알려, 부르는 쪽이 불러온 뒤 다시
//! 채운다.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use dadb_config::CompletionSettings;
use dadb_core::{
    CandidateGroup, Completeness, CompletionSite, DerivedColumn, DerivedKind, ExpandedSnippet,
    FunctionKind, KeywordCase, MatchRank, ObjectDetail, ObjectGroup, Place, RelationKind,
    RelationPlace, RelationRef, RelationRole, RelationSource, RoutineKind, Snippet, SqlDialect,
    StarSources, StatementIndex, Text, builtin_functions, builtin_name, builtin_types,
    completion_keywords, completion_site, display_label, expand_snippet, is_exact_match,
    is_function_keyword, match_rank, plural, quote_identifier, rank_candidates, same_name,
    suggest_alias, tr, tr_format, type_may_be_omitted,
};
use gpui_kit::component::input::{Rope, RopeExt as _, highlight_contains};
use lsp_types::{CompletionItem, CompletionTextEdit, TextEdit};

use crate::catalog_tree::{CatalogTree, LoadState, NodeId, NodeKind, Parent};
use crate::panel_rows::relation_kind_text;

/// 메뉴에 남기는 후보 수. 관계가 1만 개인 스키마에서 `FROM t`처럼 거의 모두 맞아도 키마다 만드는 글자와 메뉴를
/// 이만큼으로 묶는다. 더 많으면 고르기보다 더 쳐서 거르는 편이 빠르다.
pub const MAX_ITEMS: usize = 500;

/// 보일 이름의 최대 글자 수. 스키마 트리 행과 같다.
const LABEL_CHARS: usize = 128;

/// 설명 글자.
const KEYWORD_DETAIL: Text = Text::new("키워드", "keyword");
const TYPE_DETAIL: Text = Text::new("타입", "type");
const SCHEMA_DETAIL: Text = Text::new("스키마", "schema");
/// 문장에 나왔지만 트리에서 찾지 못한 관계.
const UNKNOWN_RELATION_DETAIL: Text = Text::new("관계", "relation");
/// CTE와 파생 테이블, 그 열의 설명(#65 25-14).
const CTE_DETAIL: &str = "CTE";
const DERIVED_DETAIL: Text = Text::new("서브쿼리", "subquery");
/// `*` 펼치기 후보의 설명(#65 25-12).
const STAR_DETAIL: Text = Text::new("모든 열", "all columns");

/// 메뉴를 띄운 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// 글자를 쳐서 저절로 띄웠다. 친 단어가 후보와 똑같으면 띄우지 않는다.
    Typed,
    /// Ctrl+Space로 띄웠다.
    Invoked,
}

/// 커서 자리의 후보.
#[derive(Debug, Clone, Default)]
pub struct Suggestions {
    /// 바꿀 범위(커서 앞의 친 단어). 바이트 범위다.
    pub typed: Range<usize>,
    /// 메뉴에 보일 후보. 줄 세운 순서다.
    pub items: Vec<CompletionItem>,
    /// 아직 불러오지 않아 후보에 넣지 못한 트리 자리. 불러오는 중인 자리도 들어 있다.
    pub missing: Vec<Parent>,
    /// 후보에 든 템플릿(#178)을 펼친 글. 넣은 뒤 채울 자리를 여기서 찾는다.
    pub snippets: Vec<ExpandedSnippet>,
}

/// 거르기 전의 후보. 이름은 트리와 맥락에서 빌린다.
struct Candidate<'a> {
    /// 거르고 줄 세우는 글자. 이름은 DB가 준 원래 이름, 키워드는 대문자다.
    name: &'a str,
    kind: Kind<'a>,
}

enum Kind<'a> {
    Keyword,
    /// SQL 템플릿(#178)
    Snippet(&'a Snippet),
    /// 내장 함수(#84)
    Function(FunctionKind),
    /// 내장 타입. 타입 자리에서만 낸다(#84).
    Type,
    /// 트리 함수 폴더의 함수(#84). `arguments`는 처음 찾은 정의의 인자 표기, `overloads`는 같은 이름의 정의 수다.
    UserFunction {
        arguments: &'a str,
        overloads: usize,
    },
    Schema,
    /// 관계 자리나 `스키마.` 뒤의 관계. `alias`면 넣을 때 별칭을 붙인다.
    Relation {
        kind: RelationKind,
        alias: bool,
    },
    /// 문장의 별칭
    StatementAlias {
        relation: &'a str,
    },
    /// 문장의 관계 이름. `detail`은 종류(트리에서 찾지 못하면 "관계", CTE, 서브쿼리)다.
    StatementRelation {
        detail: &'static str,
    },
    /// 열. `qualifier`는 같은 이름의 열이 문장의 관계 여럿에 있을 때 앞에 붙일 글자다.
    Column {
        type_name: &'a str,
        relation: &'a str,
        qualifier: Option<String>,
    },
}

/// `cursor`(바이트) 자리의 후보를 만든다.
///
/// `names`가 없으면(연결이 없거나 트리 연결을 쓸 수 없음) 키워드와 내장 함수만 낸다. 있으면 관계 자리와 `이름.`
/// 뒤에서는 이름만, 그 밖에서는 키워드, 내장 함수, 문장의 관계에 딸린 이름, 사용자 함수를 낸다. 타입 자리에서는
/// 내장 타입만 낸다. 설정은 기본값이다.
#[cfg(test)]
pub fn suggest(
    text: &Rope,
    cursor: usize,
    trigger: Trigger,
    names: Option<&CatalogTree>,
    dialect: SqlDialect,
) -> Suggestions {
    suggest_in(
        text,
        cursor,
        trigger,
        names,
        &mut StatementIndex::new(dialect),
        CompletionSettings::default(),
        &[],
    )
}

/// 커서 자리의 후보. 커서의 문장만 꺼내 나눈다(#65 25-4). `index`는 에디터가 들고 있는 검사점이다. 글이 바뀌었으면
/// 부르기 전에 [`StatementIndex::keep_prefix`]로 맞춘다. 방언은 `index`의 방언이다. `settings`는 자동완성 설정이다
/// (#84). 저절로 띄우기와 하나면 바로 넣기는 부르는 쪽이 쓴다. `snippets`는 SQL 템플릿이다(#178).
pub fn suggest_in(
    text: &Rope,
    cursor: usize,
    trigger: Trigger,
    names: Option<&CatalogTree>,
    index: &mut StatementIndex,
    settings: CompletionSettings,
    snippets: &[Snippet],
) -> Suggestions {
    let dialect = index.dialect();
    let statement = index.statement_at(text.len(), cursor, |range| rope_text(text, range));
    // 아래에서 `sql`과 `site`의 자리는 문장 안의 자리(`local`)다. 글 전체의 자리는 `base`를 더한다.
    let base = statement.range.start;
    let sql = statement.text;
    let local = cursor.saturating_sub(base).min(sql.len());
    let mut site = completion_site(&sql, local, dialect);
    // 함수·타입 후보를 끄면 타입 자리는 그 밖 자리로 본다(#84).
    if !settings.functions && matches!(site.place, Place::Type(_)) {
        site.place = Place::General;
    }
    let typed = site.typed.start + base..site.typed.end + base;
    let member = matches!(site.place, Place::Member { .. });
    // 글자를 쳐서 띄웠는데 친 단어가 없으면(`1.` 뒤 등) 띄우지 않는다. `이름.` 뒤는 띄운다.
    // 별칭을 치는 자리(`FROM users u`, `SELECT 1 AS x`)도 저절로 띄우지 않는다. 별칭 뒤의 Enter가 후보를 넣는다.
    let alias = matches!(site.place, Place::RelationAlias | Place::ColumnAlias);
    let quiet = trigger == Trigger::Typed && ((typed.is_empty() && !member) || alias);
    if site.place == Place::Nothing || quiet {
        return Suggestions {
            typed,
            ..Suggestions::default()
        };
    }
    if matches!(site.place, Place::Star { .. }) {
        return star_suggestions(
            text,
            &sql,
            base,
            local,
            trigger,
            &site,
            names,
            dialect,
            settings.space_after,
        );
    }

    let mut missing = Vec::new();
    let mut candidates = candidates_at(&site, names, dialect, settings, &mut missing);
    let word = &sql[site.typed.clone()];
    if site.place == Place::General {
        candidates.extend(snippets_for(snippets, word));
    }
    rank_candidates(
        &mut candidates,
        word,
        |candidate| candidate.name,
        |candidate| group(candidate, word),
        MAX_ITEMS,
    );
    if trigger == Trigger::Typed && fully_typed(&candidates, word) {
        return Suggestions {
            typed,
            missing,
            ..Suggestions::default()
        };
    }

    let range = lsp_types::Range {
        start: text.offset_to_position(typed.start),
        end: text.offset_to_position(cursor),
    };
    let rest = &sql[local..];
    let indent = line_indent(text, typed.start);
    let style = Style {
        indent: &indent,
        space: if settings.space_after && needs_space_after(rest) {
            " "
        } else {
            ""
        },
        paren: if needs_paren_after(rest) { "(" } else { "" },
        keyword_case: settings.keyword_case.resolve(site.keyword_case),
        table_alias: settings.table_alias,
    };
    let taken = taken_names(&site);
    let items = candidates
        .iter()
        .map(|candidate| {
            let (label, detail, insert) = describe(candidate, &taken, style, dialect);
            CompletionItem {
                label,
                detail: Some(detail),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    range,
                    new_text: insert,
                })),
                ..CompletionItem::default()
            }
        })
        .collect();
    let snippets = candidates
        .iter()
        .filter_map(|candidate| match candidate.kind {
            Kind::Snippet(snippet) => Some(expand_snippet(&snippet.body, &indent)),
            _ => None,
        })
        .collect();
    Suggestions {
        typed,
        items,
        missing,
        snippets,
    }
}

/// 친 낱말이 후보와 똑같은지. 그러면 메뉴를 띄우지 않아 Enter가 줄을 바꾼다. 템플릿은 이름을 다 치고 고르는 것이라 세지 않는다.
fn fully_typed(candidates: &[Candidate<'_>], word: &str) -> bool {
    candidates.iter().any(|candidate| {
        !matches!(candidate.kind, Kind::Snippet(_)) && is_exact_match(candidate.name, word)
    })
}

/// 문장이 이미 쓰는 관계의 이름과 별칭. 새 별칭은 이것들과 겹치지 않게 짓는다.
fn taken_names(site: &CompletionSite) -> Vec<&str> {
    let names = site.relations.iter().flat_map(|relation| {
        let alias = relation.alias.as_deref();
        alias.into_iter().chain([&*relation.name])
    });
    names.collect()
}

/// `word`로 시작하는 템플릿. 이름의 가운데가 맞는 것은 내지 않는다. 짧은 이름이 아무 데나 끼어드는 것을 막는다.
fn snippets_for<'a>(snippets: &'a [Snippet], word: &'a str) -> impl Iterator<Item = Candidate<'a>> {
    snippets
        .iter()
        .filter(move |snippet| match_rank(&snippet.name, word) == Some(MatchRank::Prefix))
        .map(|snippet| Candidate {
            name: &snippet.name,
            kind: Kind::Snippet(snippet),
        })
}

/// 템플릿의 설명. 비어 있으면 종류만 보인다.
fn snippet_detail(snippet: &Snippet) -> String {
    let about = snippet.about.trim();
    if about.is_empty() {
        tr!("템플릿", "snippet").to_owned()
    } else {
        tr_format!(
            "템플릿 · {}",
            "snippet · {}",
            display_label(about, LABEL_CHARS)
        )
    }
}

/// `at`이 있는 줄의 들여쓰기. 템플릿의 둘째 줄부터 같은 만큼 들인다.
fn line_indent(text: &Rope, at: usize) -> String {
    let line = text.offset_to_position(at).line;
    let start = text.position_to_offset(&lsp_types::Position::new(line, 0));
    text.slice(start..at)
        .chars()
        .take_while(|letter| matches!(letter, ' ' | '\t'))
        .collect()
}

/// 거르기 전의 후보. 타입 자리는 그 자리의 내장 타입(타입을 빼도 되는 SQLite 열 정의는 키워드도), 식 자리는
/// 이름·키워드·내장 함수, 그 밖은 자리에 맞는 이름과 키워드다. 함수·타입 후보를 끄면(`settings.functions`) 내장·사용자
/// 함수를 내지 않는다.
fn candidates_at<'a>(
    site: &'a CompletionSite,
    names: Option<&'a CatalogTree>,
    dialect: SqlDialect,
    settings: CompletionSettings,
    missing: &mut Vec<Parent>,
) -> Vec<Candidate<'a>> {
    let mut candidates = match (&site.place, names) {
        (Place::Type(slot), _) => builtin_types(dialect, *slot)
            .map(|name| Candidate {
                name,
                kind: Kind::Type,
            })
            .collect(),
        (_, Some(tree)) => names_at(site, tree, dialect, settings.functions, missing),
        (_, None) => Vec::new(),
    };
    let wants_keywords = match site.place {
        Place::General | Place::RelationAlias | Place::ColumnAlias => true,
        Place::Relation(_) => names.is_none(),
        Place::Type(slot) => type_may_be_omitted(dialect, slot),
        Place::Nothing | Place::Member { .. } | Place::Star { .. } => false,
    };
    let functions = settings.functions && site.place == Place::General;
    if wants_keywords {
        // 함수를 내는 자리에서 함수로만 쓰는 키워드(`COALESCE`)는 함수 후보 하나로 둔다.
        candidates.extend(
            completion_keywords(dialect)
                .iter()
                .filter(|keyword| !(functions && is_function_keyword(dialect, keyword)))
                .map(|keyword| Candidate {
                    name: keyword,
                    kind: Kind::Keyword,
                }),
        );
    }
    // 키워드 뒤에 둔다. 키워드로도 쓰는 같은 이름(`LEFT`, `REPLACE`)이면 줄 세운 뒤에도 키워드가 앞이다.
    if functions {
        candidates.extend(builtin_functions(dialect).iter().map(|function| Candidate {
            name: function.name,
            kind: Kind::Function(function.kind),
        }));
    }
    candidates
}

/// 글의 `range` 바이트. 끝이 글자 중간이면 글자 경계로 줄인다.
pub fn rope_text(text: &Rope, range: Range<usize>) -> String {
    let end = text.floor_char_boundary(range.end.min(text.len()));
    text.slice(range.start.min(end)..end).to_string()
}

/// 내장 함수·타입은 키워드처럼 이름 뒤에 둔다. 몇 글자 친 이름이 수백 개에 밀려 메뉴 밖으로 나가지 않게 한다.
/// 이름을 다 친 템플릿은 맨 앞이다.
fn group(candidate: &Candidate<'_>, word: &str) -> CandidateGroup {
    match candidate.kind {
        Kind::Snippet(_) if is_exact_match(candidate.name, word) => CandidateGroup::Typed,
        Kind::Snippet(_) | Kind::Keyword | Kind::Function(_) | Kind::Type => {
            CandidateGroup::Keyword
        }
        _ => CandidateGroup::Name,
    }
}

/// 넣을 글자의 모양. 자리와 설정에서 정한다.
#[derive(Debug, Clone, Copy)]
struct Style<'a> {
    /// 템플릿의 둘째 줄부터 붙일 들여쓰기
    indent: &'a str,
    /// 이름·키워드 뒤의 공백([`needs_space_after`]). 설정에서 끄면 빈 글자다.
    space: &'static str,
    /// 함수 이름 뒤의 여는 괄호([`needs_paren_after`])
    paren: &'static str,
    /// 키워드와 내장 함수·타입의 대소문자. 설정의 모드를 자리의 규칙에 맞춘 값이다.
    keyword_case: KeywordCase,
    /// `FROM`·`JOIN` 관계에 별칭을 붙일지
    table_alias: bool,
}

fn function_kind_text(kind: FunctionKind) -> &'static str {
    match kind {
        FunctionKind::Scalar => tr!("함수", "function"),
        FunctionKind::Aggregate => tr!("집계 함수", "aggregate function"),
        FunctionKind::Window => tr!("창 함수", "window function"),
    }
}

/// 사용자 함수의 설명. 인자 표기이고, 같은 이름으로 겹쳐 정의했으면 나머지 수를 붙인다.
fn user_function_detail(arguments: &str, overloads: usize) -> String {
    let arguments = display_label(arguments, LABEL_CHARS);
    match overloads {
        0 | 1 => format!("({arguments})"),
        _ => tr_format!(
            "({arguments}) 외 {}개",
            "({arguments}) and {} more",
            overloads - 1
        ),
    }
}

/// 메뉴에 남긴 후보의 (보일 글자, 설명, 넣을 글자).
fn describe(
    candidate: &Candidate<'_>,
    taken: &[&str],
    style: Style<'_>,
    dialect: SqlDialect,
) -> (String, String, String) {
    let Style {
        indent,
        space,
        paren,
        keyword_case,
        table_alias,
    } = style;
    let name = candidate.name;
    let quoted = || quote_identifier(name, dialect);
    let label = || display_label(name, LABEL_CHARS);
    match &candidate.kind {
        Kind::Snippet(snippet) => (
            name.to_owned(),
            snippet_detail(snippet),
            expand_snippet(&snippet.body, indent).text,
        ),
        Kind::Keyword => {
            let keyword = keyword_case.apply(name);
            (
                keyword.clone().into_owned(),
                KEYWORD_DETAIL.get().to_owned(),
                format!("{keyword}{space}"),
            )
        }
        Kind::Function(kind) => {
            let function = builtin_name(name, keyword_case, dialect);
            (
                function.clone().into_owned(),
                function_kind_text(*kind).to_owned(),
                format!("{function}{paren}"),
            )
        }
        Kind::Type => {
            let type_name = builtin_name(name, keyword_case, dialect);
            (
                type_name.clone().into_owned(),
                TYPE_DETAIL.get().to_owned(),
                format!("{type_name}{space}"),
            )
        }
        Kind::UserFunction {
            arguments,
            overloads,
        } => (
            label(),
            user_function_detail(arguments, *overloads),
            format!("{}{paren}", quoted()),
        ),
        Kind::Schema => (
            label(),
            SCHEMA_DETAIL.get().to_owned(),
            format!("{}.", quoted()),
        ),
        Kind::Relation { kind, alias } => {
            let insert = if *alias && table_alias {
                format!(
                    "{} {}{space}",
                    quoted(),
                    suggest_alias(name, taken, dialect)
                )
            } else {
                format!("{}{space}", quoted())
            };
            (label(), relation_kind_text(*kind).to_owned(), insert)
        }
        Kind::StatementAlias { relation } => (
            label(),
            tr_format!(
                "별칭 · {}",
                "alias · {}",
                display_label(relation, LABEL_CHARS)
            ),
            format!("{}{space}", quoted()),
        ),
        Kind::StatementRelation { detail } => (
            label(),
            (*detail).to_owned(),
            format!("{}{space}", quoted()),
        ),
        Kind::Column {
            type_name,
            relation,
            qualifier,
        } => {
            let insert = match qualifier {
                Some(qualifier) => format!("{qualifier}.{}{space}", quoted()),
                None => format!("{}{space}", quoted()),
            };
            (
                label(),
                format!("{type_name} · {}", display_label(relation, LABEL_CHARS)),
                insert,
            )
        }
    }
}

/// 커서 자리의 이름 후보. 아직 불러오지 않은 자리는 `missing`에 넣는다. `functions`가 거짓이면 사용자 함수를 내지
/// 않는다.
fn names_at<'a>(
    site: &'a CompletionSite,
    tree: &'a CatalogTree,
    dialect: SqlDialect,
    functions: bool,
    missing: &mut Vec<Parent>,
) -> Vec<Candidate<'a>> {
    let mut out = Vec::new();
    match &site.place {
        // `*` 펼치기는 `star_suggestions`가, 타입 자리의 내장 타입은 `candidates_at`이 만든다.
        Place::Nothing | Place::Star { .. } | Place::Type(_) => {}
        Place::Relation(place) => {
            schema_names(tree, missing, &mut out);
            search_path_relations(tree, *place == RelationPlace::WithAlias, missing, &mut out);
        }
        Place::Member {
            path,
            relation: Some(place),
        } => {
            if let [schema] = path.as_slice() {
                schema_relations(
                    tree,
                    schema,
                    *place == RelationPlace::WithAlias,
                    dialect,
                    missing,
                    &mut out,
                );
            }
        }
        Place::Member {
            path,
            relation: None,
        } => member_names(site, tree, path, dialect, functions, missing, &mut out),
        Place::General => {
            statement_names(site, tree, dialect, missing, &mut out);
            if functions {
                search_path_functions(tree, missing, &mut out);
            }
        }
        Place::RelationAlias | Place::ColumnAlias => {
            statement_names(site, tree, dialect, missing, &mut out);
        }
    }
    out
}

/// `parent` 자리를 원한다고 적는다(한 번만).
fn want(missing: &mut Vec<Parent>, parent: Parent) {
    if !missing.contains(&parent) {
        missing.push(parent);
    }
}

/// 불러온 자식. 아직 불러오지 않았거나 불러오는 중이면 `missing`에 넣는다. 실패한 자리는 없는 것으로 본다(다시
/// 시도는 트리의 실패 행으로 한다). 낡은 자리는 남은 자식을 쓰면서 다시 원한다.
fn loaded_children<'t>(
    tree: &'t CatalogTree,
    parent: Parent,
    missing: &mut Vec<Parent>,
) -> &'t [NodeId] {
    match tree.state(parent) {
        LoadState::Loaded | LoadState::Refreshing(_) => tree.children(parent),
        LoadState::Stale => {
            want(missing, parent);
            tree.children(parent)
        }
        LoadState::NotLoaded | LoadState::Loading(_) => {
            want(missing, parent);
            &[]
        }
        LoadState::Failed(_) => &[],
    }
}

/// 스키마 목록을 불러왔는지. `search_path`는 스키마 목록보다 먼저 읽으므로 이것이 참이면 `search_path`도 끝났다.
fn root_ready(tree: &CatalogTree, missing: &mut Vec<Parent>) -> bool {
    match tree.state(Parent::Root) {
        LoadState::Loaded | LoadState::Refreshing(_) | LoadState::Stale => true,
        LoadState::NotLoaded | LoadState::Loading(_) => {
            want(missing, Parent::Root);
            false
        }
        LoadState::Failed(_) => false,
    }
}

/// 이름(자동완성 맥락이 준 서버가 읽는 이름)으로 스키마나 관계 자식을 찾는다. 비교는 방언 규칙을
/// 따른다([`same_name`]). 폴더(이름이 비어 있다)는 찾지 않는다.
fn find_child(
    tree: &CatalogTree,
    parent: Parent,
    name: &str,
    dialect: SqlDialect,
) -> Option<NodeId> {
    tree.children(parent).iter().copied().find(|id| {
        let node = tree.node(*id);
        matches!(node.kind, NodeKind::Schema | NodeKind::Relation(_))
            && same_name(name, &node.name, dialect)
    })
}

/// 관계를 트리에서 찾는다. 스키마가 없으면 `search_path` 순서로 찾고, 처음 찾은 것이다(서버와 같다).
///
/// 앞 스키마의 관계를 아직 불러오지 않았으면 거기서 멈춘다. 뒤 스키마에서 찾은 관계는 앞 스키마의 같은 이름에
/// 가려져 틀릴 수 있어서다.
fn find_relation(
    tree: &CatalogTree,
    schema: Option<&str>,
    name: &str,
    dialect: SqlDialect,
    missing: &mut Vec<Parent>,
) -> Option<NodeId> {
    if !root_ready(tree, missing) {
        return None;
    }
    let schemas: Vec<&str> = match schema {
        Some(schema) => vec![schema],
        None => tree.search_path().iter().map(|schema| &**schema).collect(),
    };
    for schema in schemas {
        let Some(id) = find_child(tree, Parent::Root, schema, dialect) else {
            continue;
        };
        let parent = Parent::Node(id);
        match tree.state(parent) {
            LoadState::Loaded | LoadState::Refreshing(_) => {}
            LoadState::Stale => want(missing, parent),
            LoadState::NotLoaded | LoadState::Loading(_) => {
                want(missing, parent);
                return None;
            }
            LoadState::Failed(_) => continue,
        }
        if let Some(found) = find_child(tree, parent, name, dialect) {
            return Some(found);
        }
    }
    None
}

fn relation_kind(tree: &CatalogTree, id: NodeId) -> Option<RelationKind> {
    match tree.node(id).kind {
        NodeKind::Relation(kind) => Some(kind),
        NodeKind::Databases
        | NodeKind::Database
        | NodeKind::Schema
        | NodeKind::Column { .. }
        | NodeKind::Group(_)
        | NodeKind::Object { .. } => None,
    }
}

/// CTE·파생 테이블의 설명.
fn derived_detail(kind: DerivedKind) -> &'static str {
    match kind {
        DerivedKind::Cte => CTE_DETAIL,
        DerivedKind::Subquery => DERIVED_DETAIL.get(),
    }
}

/// 문장 관계 하나의 열. 트리 관계는 트리에서, CTE·파생 테이블은 그 열 이름과 `*`로 펼칠 관계의 트리 열이다.
/// 트리에서 찾지 못한 관계는 열이 없다.
fn push_relation_columns<'a>(
    relation: &'a RelationRef,
    resolved: Option<NodeId>,
    tree: &'a CatalogTree,
    dialect: SqlDialect,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    match &relation.source {
        RelationSource::Catalog => {
            if let Some(id) = resolved {
                push_columns(tree, id, missing, out);
            }
        }
        RelationSource::Derived(columns) => {
            for column in &columns.columns {
                match column {
                    DerivedColumn::Name(name) => out.push(Candidate {
                        name,
                        kind: Kind::Column {
                            type_name: derived_detail(columns.kind),
                            relation: &relation.name,
                            qualifier: None,
                        },
                    }),
                    DerivedColumn::AllOf(all) => {
                        if let Some(id) =
                            find_relation(tree, all.schema.as_deref(), &all.name, dialect, missing)
                        {
                            push_columns(tree, id, missing, out);
                        }
                    }
                }
            }
        }
    }
}

/// 문장 관계를 트리에서 찾는다. CTE·파생 테이블은 찾지 않는다(같은 이름의 테이블을 가린다).
fn resolve(
    relation: &RelationRef,
    tree: &CatalogTree,
    dialect: SqlDialect,
    missing: &mut Vec<Parent>,
) -> Option<NodeId> {
    match relation.source {
        RelationSource::Catalog => find_relation(
            tree,
            relation.schema.as_deref(),
            &relation.name,
            dialect,
            missing,
        ),
        RelationSource::Derived(_) => None,
    }
}

fn schema_names<'a>(
    tree: &'a CatalogTree,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    if !root_ready(tree, missing) {
        return;
    }
    out.extend(tree.schemas().map(|id| Candidate {
        name: &tree.node(id).name,
        kind: Kind::Schema,
    }));
}

fn push_relations<'a>(
    tree: &'a CatalogTree,
    parent: Parent,
    alias: bool,
    seen: &mut HashSet<&'a str>,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    for id in loaded_children(tree, parent, missing) {
        let node = tree.node(*id);
        if let NodeKind::Relation(kind) = node.kind
            && seen.insert(&node.name)
        {
            out.push(Candidate {
                name: &node.name,
                kind: Kind::Relation { kind, alias },
            });
        }
    }
}

/// `search_path` 스키마의 관계. 앞 스키마의 같은 이름이 가리는 관계는 뺀다.
fn search_path_relations<'a>(
    tree: &'a CatalogTree,
    alias: bool,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    if !root_ready(tree, missing) {
        return;
    }
    let mut seen = HashSet::new();
    for schema in tree.search_path() {
        if let Some(id) = tree.find_schema(schema) {
            push_relations(tree, Parent::Node(id), alias, &mut seen, missing, out);
        }
    }
}

fn schema_relations<'a>(
    tree: &'a CatalogTree,
    schema: &str,
    alias: bool,
    dialect: SqlDialect,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    if !root_ready(tree, missing) {
        return;
    }
    if let Some(id) = find_child(tree, Parent::Root, schema, dialect) {
        push_relations(
            tree,
            Parent::Node(id),
            alias,
            &mut HashSet::new(),
            missing,
            out,
        );
    }
}

/// 스키마의 함수 폴더에 든 함수(프로시저가 아님). 같은 이름은 한 후보로 모아 정의 수를 센다(`seen`: 이름 →
/// `out`의 자리). 폴더나 그 자식을 아직 불러오지 않았으면 원한다.
fn push_functions<'a>(
    tree: &'a CatalogTree,
    schema: NodeId,
    seen: &mut HashMap<&'a str, usize>,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    // 폴더는 스키마 자식 중 관계 앞에 온다. 관계 1만 개인 스키마에서 키마다 다 훑지 않게 폴더까지만 본다.
    let folder = loaded_children(tree, Parent::Node(schema), missing)
        .iter()
        .copied()
        .take_while(|id| matches!(tree.node(*id).kind, NodeKind::Group(_)))
        .find(|id| matches!(tree.node(*id).kind, NodeKind::Group(ObjectGroup::Functions)));
    let Some(folder) = folder else {
        return;
    };
    for id in loaded_children(tree, Parent::Node(folder), missing) {
        let node = tree.node(*id);
        let NodeKind::Object { detail, .. } = &node.kind else {
            continue;
        };
        let ObjectDetail::Routine { kind, arguments } = &**detail else {
            continue;
        };
        if *kind == RoutineKind::Procedure || node.name.is_empty() {
            continue;
        }
        if let Some(&at) = seen.get(&*node.name) {
            if let Kind::UserFunction { overloads, .. } = &mut out[at].kind {
                *overloads += 1;
            }
            continue;
        }
        seen.insert(&node.name, out.len());
        out.push(Candidate {
            name: &node.name,
            kind: Kind::UserFunction {
                arguments,
                overloads: 1,
            },
        });
    }
}

/// `search_path` 스키마의 함수(#84). 서버는 함수를 모든 `search_path` 스키마에서 인자로 골라 부르므로, 같은 이름은
/// 스키마가 달라도 한 후보로 모은다.
fn search_path_functions<'a>(
    tree: &'a CatalogTree,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    if !root_ready(tree, missing) {
        return;
    }
    let mut seen = HashMap::new();
    for schema in tree.search_path() {
        if let Some(id) = tree.find_schema(schema) {
            push_functions(tree, id, &mut seen, missing, out);
        }
    }
}

/// `스키마.` 뒤의 그 스키마 함수(#84).
fn schema_functions<'a>(
    tree: &'a CatalogTree,
    schema: &str,
    dialect: SqlDialect,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    if !root_ready(tree, missing) {
        return;
    }
    if let Some(id) = find_child(tree, Parent::Root, schema, dialect) {
        push_functions(tree, id, &mut HashMap::new(), missing, out);
    }
}

/// 관계의 열(이름만 넣는다).
fn push_columns<'a>(
    tree: &'a CatalogTree,
    relation: NodeId,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    let relation_name = &*tree.node(relation).name;
    for id in loaded_children(tree, Parent::Node(relation), missing) {
        let node = tree.node(*id);
        if let NodeKind::Column { type_name, .. } = &node.kind {
            out.push(Candidate {
                name: &node.name,
                kind: Kind::Column {
                    type_name,
                    relation: relation_name,
                    qualifier: None,
                },
            });
        }
    }
}

/// `이름.` 뒤(관계 자리가 아님). 문장의 별칭, 문장의 관계 이름, 스키마, `스키마.관계` 순서로 찾는다.
fn member_names<'a>(
    site: &'a CompletionSite,
    tree: &'a CatalogTree,
    path: &[Box<str>],
    dialect: SqlDialect,
    functions: bool,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    match path {
        [name] => {
            let statement = site
                .relations
                .iter()
                .find(|relation| {
                    relation
                        .alias
                        .as_deref()
                        .is_some_and(|alias| same_name(name, alias, dialect))
                })
                .or_else(|| {
                    site.relations
                        .iter()
                        .find(|relation| same_name(name, &relation.name, dialect))
                });
            if let Some(relation) = statement {
                let resolved = resolve(relation, tree, dialect, missing);
                push_relation_columns(relation, resolved, tree, dialect, missing, out);
                return;
            }
            schema_relations(tree, name, false, dialect, missing, out);
            if functions {
                schema_functions(tree, name, dialect, missing, out);
            }
        }
        [schema, relation] => {
            if let Some(id) = find_relation(tree, Some(schema), relation, dialect, missing) {
                push_columns(tree, id, missing, out);
            }
        }
        _ => {}
    }
}

/// 그 밖의 자리. 문장 관계의 열, 문장의 별칭과 관계 이름.
fn statement_names<'a>(
    site: &'a CompletionSite,
    tree: &'a CatalogTree,
    dialect: SqlDialect,
    missing: &mut Vec<Parent>,
    out: &mut Vec<Candidate<'a>>,
) {
    let resolved: Vec<Option<NodeId>> = site
        .relations
        .iter()
        .map(|relation| resolve(relation, tree, dialect, missing))
        .collect();

    // 열. 같은 이름의 열이 둘 이상의 관계에 있으면 이름만 넣을 때 서버가 모호하다고 거절하므로 앞에 별칭(없으면
    // 관계 이름)을 붙인다. 같은 관계를 별칭 없이 다시 쓰면(바깥 쿼리와 서브쿼리의 `FROM t`) 열을 한 번만 낸다
    // (#65 25-7).
    let start = out.len();
    let mut owners = Vec::new();
    let mut plain: Vec<&str> = Vec::new();
    for (relation, id) in site.relations.iter().zip(&resolved) {
        if relation.alias.is_none() {
            let key = match id {
                Some(id) => &*tree.node(*id).name,
                None => &*relation.name,
            };
            if plain.iter().any(|seen| same_name(seen, key, dialect)) {
                continue;
            }
            plain.push(key);
        }
        let before = out.len();
        push_relation_columns(relation, *id, tree, dialect, missing, out);
        owners.extend(std::iter::repeat_n(relation, out.len() - before));
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for candidate in &out[start..] {
        *counts.entry(candidate.name).or_default() += 1;
    }
    for (candidate, relation) in out[start..].iter_mut().zip(owners) {
        if counts.get(candidate.name).copied().unwrap_or_default() > 1
            && let Kind::Column { qualifier, .. } = &mut candidate.kind
        {
            *qualifier = Some(match &relation.alias {
                Some(alias) => quote_identifier(alias, dialect).into_owned(),
                None => quote_identifier(&relation.name, dialect).into_owned(),
            });
        }
    }

    for relation in &site.relations {
        if let Some(alias) = &relation.alias {
            out.push(Candidate {
                name: alias,
                kind: Kind::StatementAlias {
                    relation: &relation.name,
                },
            });
        }
    }
    let mut seen = HashSet::new();
    for (relation, id) in site.relations.iter().zip(&resolved) {
        if seen.insert(&*relation.name) {
            let detail = match &relation.source {
                RelationSource::Derived(columns) => derived_detail(columns.kind),
                RelationSource::Catalog => id
                    .and_then(|id| relation_kind(tree, id))
                    .map_or(UNKNOWN_RELATION_DETAIL.get(), relation_kind_text),
            };
            out.push(Candidate {
                name: &relation.name,
                kind: Kind::StatementRelation { detail },
            });
        }
    }
}

/// `*` 자리에 열 이름을 모두 넣는 후보.
fn star_item(columns: &[String], range: lsp_types::Range, space: &str) -> CompletionItem {
    let columns_en = plural(columns.len(), "column", "columns");
    CompletionItem {
        label: tr_format!(
            "열 {}개로 펼치기",
            "Expand to {} {columns_en}",
            columns.len()
        ),
        detail: Some(STAR_DETAIL.get().to_owned()),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
            range,
            new_text: format!("{}{space}", columns.join(", ")),
        })),
        ..CompletionItem::default()
    }
}

/// `*` 펼치기(#65 25-12). 요청할 때만 후보 하나("열 N개로 펼치기")를 낸다. 넣으면 `*`나 `이름.*`를 열 목록으로
/// 바꾼다. 관계가 여럿이면 열 앞에 별칭(없으면 관계 이름)을, `이름.*`면 그 이름을 붙인다.
///
/// 열을 아직 불러오지 않았으면 기다린다(`missing`). 서버의 `*`와 같은 목록을 만들 수 없으면 틀린 목록을 넣지 않게
/// 후보를 내지 않는다: 트리에서 찾지 못한 관계, 이름을 모르는 열이 있는 CTE·파생 테이블, 읽지 못한 `FROM` 항목이나
/// `NATURAL`·`USING` 조인이 있는 블록이다. 쓰는 대상(`INSERT INTO t`)은 넣지 않는다(최종 검토).
#[expect(
    clippy::too_many_arguments,
    reason = "suggest_in의 같은 값들(문장 글과 그 자리)을 넘긴다"
)]
fn star_suggestions(
    text: &Rope,
    sql: &str,
    base: usize,
    local: usize,
    trigger: Trigger,
    site: &CompletionSite,
    names: Option<&CatalogTree>,
    dialect: SqlDialect,
    space_after: bool,
) -> Suggestions {
    let typed = site.typed.start + base..site.typed.end + base;
    let none = |missing| Suggestions {
        typed: typed.clone(),
        missing,
        ..Suggestions::default()
    };
    let (
        Place::Star {
            qualifier,
            sources: StarSources::Known,
        },
        Trigger::Invoked,
        Some(tree),
    ) = (&site.place, trigger, names)
    else {
        return none(Vec::new());
    };
    let sources = site
        .relations
        .iter()
        .filter(|relation| relation.role == RelationRole::Source);
    let chosen: Vec<&RelationRef> = match qualifier {
        Some(qualifier) => sources
            .filter(|relation| {
                let name = relation.alias.as_deref().unwrap_or(&relation.name);
                same_name(qualifier, name, dialect)
            })
            .take(1)
            .collect(),
        None => sources.collect(),
    };
    if chosen.is_empty() {
        return none(Vec::new());
    }
    let mut missing = Vec::new();
    let mut columns: Vec<String> = Vec::new();
    for relation in &chosen {
        let resolved = resolve(relation, tree, dialect, &mut missing);
        let known = match &relation.source {
            RelationSource::Catalog => resolved.is_some(),
            RelationSource::Derived(derived) => {
                derived.completeness == Completeness::Complete
                    && derived.columns.iter().all(|column| match column {
                        DerivedColumn::Name(_) => true,
                        DerivedColumn::AllOf(all) => find_relation(
                            tree,
                            all.schema.as_deref(),
                            &all.name,
                            dialect,
                            &mut missing,
                        )
                        .is_some(),
                    })
            }
        };
        if !known {
            return none(missing);
        }
        let mut found = Vec::new();
        push_relation_columns(relation, resolved, tree, dialect, &mut missing, &mut found);
        let prefix = match qualifier {
            // 쓴 그대로(`u.*` → `u.`)
            Some(_) => sql[site.typed.start..site.typed.end - 1].to_owned(),
            None if chosen.len() > 1 => format!(
                "{}.",
                quote_identifier(relation.alias.as_deref().unwrap_or(&relation.name), dialect)
            ),
            None => String::new(),
        };
        columns.extend(
            found
                .iter()
                .map(|column| format!("{prefix}{}", quote_identifier(column.name, dialect))),
        );
    }
    if !missing.is_empty() || columns.is_empty() {
        return none(missing);
    }
    let space = if space_after && needs_space_after(&sql[local..]) {
        " "
    } else {
        ""
    };
    let range = lsp_types::Range {
        start: text.offset_to_position(typed.start),
        end: text.offset_to_position(base + local),
    };
    let item = star_item(&columns, range, space);
    Suggestions {
        typed,
        items: vec![item],
        missing,
        ..Suggestions::default()
    }
}

/// 메뉴에서 친 글자와 맞는 부분을 칠한다. GPUI Kit이 넘기는 `query`에는 `o.i`처럼 메뉴를 처음 띄운 자리부터의
/// 글자가 들어 있어, 마지막 `.`이나 공백 뒤의 글자로 찾는다.
pub fn highlight_typed(query: &str, item: &CompletionItem) -> Vec<Range<usize>> {
    let tail = query
        .rfind(|c: char| c == '.' || c.is_whitespace())
        .map_or(query, |at| &query[at + 1..]);
    highlight_contains(tail, item)
}

/// 넣은 뒤 공백을 붙일지. 커서 바로 뒤가 공백이나 닫는 글자면 붙이지 않는다(`count(id)`, `a, b`). 단어 중간,
/// `.`·`(` 앞도 붙이지 않는다(`SELECT em|ail`에서 Ctrl+Space, `u|.id`, `coun|(*)`, #65 25-5).
fn needs_space_after(rest: &str) -> bool {
    rest.chars().next().is_none_or(|next| {
        !(next.is_whitespace()
            || matches!(next, ')' | ',' | ';' | '.' | '(' | '_' | '$')
            || next.is_alphanumeric())
    })
}

/// 함수 이름 뒤에 여는 괄호를 붙일지. 커서 바로 뒤가 이미 `(`이거나 단어 중간이면 붙이지 않는다(#84).
fn needs_paren_after(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|next| !(next == '(' || next == '_' || next == '$' || next.is_alphanumeric()))
}

#[cfg(test)]
mod tests {
    use dadb_core::SqlDialect;
    use gpui_kit::component::input::Rope;
    use lsp_types::{CompletionItem, CompletionTextEdit, Position};

    use super::{Trigger, highlight_typed, suggest};

    fn items(text: &str, cursor: usize, trigger: Trigger) -> Vec<CompletionItem> {
        suggest(
            &Rope::from(text),
            cursor,
            trigger,
            None,
            SqlDialect::Postgres,
        )
        .items
    }

    fn edit(item: &CompletionItem) -> (Position, Position, &str) {
        match item.text_edit.as_ref() {
            Some(CompletionTextEdit::Edit(edit)) => {
                (edit.range.start, edit.range.end, edit.new_text.as_str())
            }
            other => panic!("text_edit가 Edit이어야 한다: {other:?}"),
        }
    }

    #[test]
    fn keywords_replace_typed_word() {
        let items = items("SEL", 3, Trigger::Typed);
        let first = &items[0];
        assert_eq!(first.label, "SELECT");
        assert_eq!(first.detail.as_deref(), Some("키워드"));
        assert_eq!(
            edit(first),
            (Position::new(0, 0), Position::new(0, 3), "SELECT ")
        );
    }

    #[test]
    fn exact_word_gives_no_items_when_typed() {
        assert_eq!(items("from", 4, Trigger::Typed), [] as [CompletionItem; 0]);
        assert!(
            items("from", 4, Trigger::Invoked)
                .iter()
                .any(|item| item.label == "from")
        );
    }

    #[test]
    fn no_space_before_whitespace_or_closer() {
        let before_space = items("sel x", 3, Trigger::Typed);
        assert_eq!(edit(&before_space[0]).2, "select");
        let before_paren = items("count(i)", 7, Trigger::Typed);
        assert_ne!(before_paren, [] as [CompletionItem; 0]);
        assert!(before_paren.iter().all(|item| !edit(item).2.ends_with(' ')));
    }

    #[test]
    fn number_gives_no_items() {
        assert_eq!(
            items("LIMIT 20", 8, Trigger::Typed),
            [] as [CompletionItem; 0]
        );
        assert_eq!(
            items("LIMIT 20", 8, Trigger::Invoked),
            [] as [CompletionItem; 0]
        );
    }

    #[test]
    fn positions_count_characters() {
        let text = "한글 sel";
        let items = items(text, text.len(), Trigger::Typed);
        assert_eq!(
            (edit(&items[0]).0, edit(&items[0]).1),
            (Position::new(0, 3), Position::new(0, 6))
        );
    }

    #[test]
    fn no_items_inside_string() {
        let text = "SELECT 'sel";
        assert_eq!(
            items(text, text.len(), Trigger::Invoked),
            [] as [CompletionItem; 0]
        );
        let text = "SELECT 1 -- sel";
        assert_eq!(
            items(text, text.len(), Trigger::Typed),
            [] as [CompletionItem; 0]
        );
    }

    #[test]
    fn dot_without_names_gives_no_keywords() {
        let text = "SELECT o.";
        assert_eq!(
            items(text, text.len(), Trigger::Typed),
            [] as [CompletionItem; 0]
        );
        let text = "SELECT 1.";
        assert_eq!(
            items(text, text.len(), Trigger::Typed),
            [] as [CompletionItem; 0]
        );
        let text = "SELECT o.na";
        assert_eq!(
            items(text, text.len(), Trigger::Invoked),
            [] as [CompletionItem; 0]
        );
    }

    #[test]
    fn highlight_uses_word_after_dot() {
        let item = CompletionItem {
            label: "id".to_owned(),
            ..Default::default()
        };
        let ranges = highlight_typed("o.i", &item);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0], 0..1);
        assert_eq!(
            highlight_typed("sel", &item),
            [] as [std::ops::Range<usize>; 0]
        );
    }

    // ---- 이름 후보(스키마 트리)

    use dadb_core::{
        ColumnFill, ColumnKey, ColumnMeta, DatabaseInfo, GroupParent, Nullability, ObjectDetail,
        ObjectGroup, ObjectInfo, OtherDatabases, QueryError, RelationInfo, RelationKind,
        RoutineKind, SchemaInfo,
    };

    use super::{MAX_ITEMS, Suggestions};
    use crate::catalog_session::{CatalogEvent, Loaded};
    use crate::catalog_tree::{CatalogTree, GroupTable, NodeId, Parent};

    fn schema_infos(names: &[&str]) -> Vec<SchemaInfo> {
        names
            .iter()
            .map(|name| SchemaInfo {
                name: (*name).into(),
            })
            .collect()
    }

    /// 스키마 목록과 `search_path`를 불러 둔 트리.
    fn tree(schemas: &[&str], search_path: &[&str]) -> CatalogTree {
        let mut tree = CatalogTree::new();
        let (id, _) = tree.request_search_path().unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::SearchPath(schema_infos(search_path))),
        });
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Schemas(schema_infos(schemas))),
        });
        tree
    }

    fn child(tree: &CatalogTree, parent: Parent, name: &str) -> NodeId {
        *tree
            .children(parent)
            .iter()
            .find(|id| &*tree.node(**id).name == name)
            .unwrap_or_else(|| panic!("{name}이 있어야 한다"))
    }

    fn load_relations(tree: &mut CatalogTree, schema: &str, relations: &[(&str, RelationKind)]) {
        let parent = Parent::Node(child(tree, Parent::Root, schema));
        let (id, _) = tree.request(parent).unwrap();
        let infos = relations
            .iter()
            .map(|(name, kind)| RelationInfo {
                name: (*name).into(),
                kind: *kind,
            })
            .collect();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Relations(infos)),
        });
    }

    fn relation_parent(tree: &CatalogTree, schema: &str, relation: &str) -> Parent {
        let schema = child(tree, Parent::Root, schema);
        Parent::Node(child(tree, Parent::Node(schema), relation))
    }

    fn load_columns(
        tree: &mut CatalogTree,
        schema: &str,
        relation: &str,
        columns: &[(&str, &str)],
    ) {
        let parent = relation_parent(tree, schema, relation);
        let (id, _) = tree.request(parent).unwrap();
        let metas = columns
            .iter()
            .map(|(name, type_name)| ColumnMeta {
                name: (*name).into(),
                type_name: (*type_name).into(),
                nullability: Nullability::Nullable,
                key: ColumnKey::Plain,
                fill: ColumnFill::Client,
            })
            .collect();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Columns(metas)),
        });
    }

    /// fake 드라이버 기본 카탈로그와 같은 트리. `orders`의 열을 더했다.
    fn fixture() -> CatalogTree {
        let mut tree = tree(&["audit", "public"], &["public"]);
        load_relations(
            &mut tree,
            "audit",
            &[("log", RelationKind::PartitionedTable)],
        );
        load_relations(
            &mut tree,
            "public",
            &[
                ("active_users", RelationKind::View),
                ("orders", RelationKind::Table),
                ("users", RelationKind::Table),
            ],
        );
        load_columns(
            &mut tree,
            "public",
            "users",
            &[("id", "int8"), ("email", "text"), ("note", "text")],
        );
        load_columns(
            &mut tree,
            "public",
            "orders",
            &[("id", "int8"), ("user_id", "int8"), ("total", "numeric")],
        );
        tree
    }

    /// `|` 자리를 커서로 후보를 만든다.
    fn named(tree: &CatalogTree, marked: &str, trigger: Trigger) -> Suggestions {
        let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
        let text = marked.replacen('|', "", 1);
        suggest(
            &Rope::from(text.as_str()),
            cursor,
            trigger,
            Some(tree),
            SqlDialect::Postgres,
        )
    }

    fn labels(found: &Suggestions) -> Vec<&str> {
        found.items.iter().map(|item| item.label.as_str()).collect()
    }

    /// `label`인 행들의 (설명, 넣을 글자).
    fn rows<'s>(found: &'s Suggestions, label: &str) -> Vec<(&'s str, &'s str)> {
        found
            .items
            .iter()
            .filter(|item| item.label == label)
            .map(|item| (item.detail.as_deref().unwrap_or(""), edit(item).2))
            .collect()
    }

    #[test]
    fn columns_of_statement_relations() {
        let found = named(&fixture(), "SELECT e| FROM users", Trigger::Typed);
        assert_eq!(found.items[0].label, "email");
        assert_eq!(rows(&found, "email"), [("text · users", "email")]);
        assert!(labels(&found).contains(&"ELSE"), "키워드도 함께 낸다");
    }

    #[test]
    fn ambiguous_column_is_qualified() {
        let found = named(
            &fixture(),
            "SELECT i| FROM orders o JOIN users u ON true",
            Trigger::Typed,
        );
        assert_eq!(
            rows(&found, "id"),
            [("int8 · orders", "o.id"), ("int8 · users", "u.id")]
        );
        assert_eq!(rows(&found, "user_id"), [("int8 · orders", "user_id")]);
    }

    #[test]
    fn member_after_alias_gives_columns() {
        let found = named(&fixture(), "SELECT u.| FROM users u", Trigger::Typed);
        assert_eq!(labels(&found), ["email", "id", "note"]);
        assert_eq!(found.missing, [] as [crate::catalog_tree::Parent; 0]);
    }

    #[test]
    fn member_after_relation_name_gives_columns() {
        let found = named(&fixture(), "SELECT users.e| FROM users", Trigger::Typed);
        assert_eq!(labels(&found), ["email", "note"]);
        let found = named(&fixture(), "SELECT public.orders.t| FROM x", Trigger::Typed);
        assert_eq!(labels(&found), ["total"]);
    }

    #[test]
    fn relation_place_offers_search_path_relations_with_alias() {
        let found = named(&fixture(), "SELECT * FROM o|", Trigger::Typed);
        assert_eq!(labels(&found), ["orders"]);
        assert_eq!(rows(&found, "orders"), [("테이블", "orders o ")]);
        let found = named(&fixture(), "UPDATE o|", Trigger::Typed);
        assert_eq!(rows(&found, "orders"), [("테이블", "orders ")]);
    }

    /// 다른 DB 폴더(#161)와 그 안의 DB는 스키마 후보에도, `이름.` 뒤 찾기에도 섞이지 않는다.
    #[test]
    fn other_databases_stay_out_of_schemas() {
        let mut tree = CatalogTree::new();
        tree.set_other_databases(OtherDatabases::Listed);
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Schemas(schema_infos(&["sample"]))),
        });
        let folder = tree.children(Parent::Root)[0];
        let (id, _) = tree.request(Parent::Node(folder)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Databases(vec![DatabaseInfo {
                name: "sales".into(),
            }])),
        });

        let found = named(&tree, "SELECT * FROM |", Trigger::Invoked);
        assert_eq!(rows(&found, "sample").len(), 1);
        assert_eq!(rows(&found, "sales"), []);
        assert_eq!(rows(&found, ""), []);
        let found = named(&tree, "SELECT * FROM sales.|", Trigger::Invoked);
        assert_eq!(labels(&found), [""; 0]);
    }

    /// 폴더(이름이 빈 노드)와 그 안의 객체는 관계·열 후보와 `이름.` 뒤 찾기에 섞이지 않는다. 관계 이름이
    /// `함수`이고 같은 이름의 함수가 있어도 그렇다(Task #68).
    #[test]
    fn folders_and_objects_stay_out_of_names() {
        let mut tree = tree(&["public"], &["public"]);
        tree.set_groups(GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Functions],
            GroupParent::Relation(_) => &[ObjectGroup::Indexes],
        }));
        load_relations(&mut tree, "public", &[("함수", RelationKind::Table)]);
        load_columns(&mut tree, "public", "함수", &[("id", "int8")]);
        let public = child(&tree, Parent::Root, "public");
        let functions = tree.children(Parent::Node(public))[0];
        let (id, _) = tree.request(Parent::Node(functions)).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Ok(Loaded::Objects(vec![ObjectInfo {
                name: Some("함수".into()),
                detail: ObjectDetail::Routine {
                    kind: RoutineKind::Function,
                    arguments: "".into(),
                },
            }])),
        });

        let found = named(&tree, "SELECT * FROM 함|", Trigger::Typed);
        assert_eq!(labels(&found), ["함수"]);
        let found = named(&tree, "SELECT 함수.| FROM 함수", Trigger::Typed);
        assert_eq!(labels(&found), ["id"]);
        let found = named(&tree, "SELECT public.함수.| FROM x", Trigger::Typed);
        assert_eq!(labels(&found), ["id"]);
    }

    #[test]
    fn alias_avoids_taken_names() {
        let found = named(&fixture(), "SELECT * FROM orders o JOIN o|", Trigger::Typed);
        assert_eq!(rows(&found, "orders"), [("테이블", "orders o2 ")]);
    }

    #[test]
    fn schema_names_end_with_dot() {
        let found = named(&fixture(), "SELECT * FROM au|", Trigger::Typed);
        assert_eq!(labels(&found), ["audit"]);
        assert_eq!(rows(&found, "audit"), [("스키마", "audit.")]);
    }

    #[test]
    fn schema_member_offers_its_relations() {
        let found = named(&fixture(), "SELECT * FROM audit.|", Trigger::Typed);
        assert_eq!(labels(&found), ["log"]);
        assert_eq!(rows(&found, "log"), [("파티션 테이블", "log l ")]);
    }

    #[test]
    fn statement_aliases_and_relations_are_candidates() {
        let found = named(&fixture(), "SELECT | FROM orders o", Trigger::Invoked);
        assert_eq!(rows(&found, "o"), [("별칭 · orders", "o")]);
        assert_eq!(rows(&found, "orders"), [("테이블", "orders")]);
    }

    #[test]
    fn search_path_order_and_shadowing() {
        let mut tree = tree(&["app", "public"], &["app", "public"]);
        load_relations(&mut tree, "app", &[("orders", RelationKind::Table)]);
        load_relations(&mut tree, "public", &[("orders", RelationKind::Table)]);
        load_columns(&mut tree, "app", "orders", &[("app_col", "int4")]);
        load_columns(&mut tree, "public", "orders", &[("id", "int8")]);

        let found = named(&tree, "SELECT * FROM ord|", Trigger::Typed);
        assert_eq!(labels(&found), ["orders"]);
        let found = named(&tree, "SELECT | FROM orders", Trigger::Invoked);
        assert!(labels(&found).contains(&"app_col"));
        assert!(!labels(&found).contains(&"id"));
    }

    #[test]
    fn missing_names_are_reported() {
        let mut tree = tree(&["audit", "public"], &["public"]);
        let public = child(&tree, Parent::Root, "public");

        let found = named(&tree, "SELECT | FROM users", Trigger::Invoked);
        assert_eq!(found.missing, [Parent::Node(public)]);

        load_relations(&mut tree, "public", &[("users", RelationKind::Table)]);
        let found = named(&tree, "SELECT | FROM users", Trigger::Invoked);
        assert_eq!(found.missing, [relation_parent(&tree, "public", "users")]);
    }

    #[test]
    fn unloaded_root_is_reported() {
        let tree = CatalogTree::new();
        let found = named(&tree, "SELECT * FROM u|", Trigger::Typed);
        assert_eq!(found.missing, [Parent::Root]);
    }

    #[test]
    fn failed_parent_is_not_requested() {
        let mut tree = tree(&["public"], &["public"]);
        load_relations(&mut tree, "public", &[("users", RelationKind::Table)]);
        let users = relation_parent(&tree, "public", "users");
        let (id, _) = tree.request(users).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Err(QueryError::Cancelled),
        });

        let found = named(&tree, "SELECT | FROM users", Trigger::Invoked);
        assert_eq!(found.missing, [] as [crate::catalog_tree::Parent; 0]);
        assert!(!labels(&found).contains(&"email"));
    }

    #[test]
    fn quoted_names_are_inserted_quoted() {
        let mut tree = tree(&["Mixed", "public"], &["public"]);
        load_relations(&mut tree, "Mixed", &[("My Table", RelationKind::Table)]);
        load_columns(&mut tree, "Mixed", "My Table", &[("한글", "text")]);

        let found = named(&tree, "SELECT * FROM Mi|", Trigger::Typed);
        assert_eq!(rows(&found, "Mixed"), [("스키마", "\"Mixed\".")]);
        let found = named(&tree, "SELECT * FROM \"Mixed\".|", Trigger::Typed);
        assert_eq!(rows(&found, "My Table"), [("테이블", "\"My Table\" m ")]);
        let found = named(
            &tree,
            "SELECT | FROM \"Mixed\".\"My Table\"",
            Trigger::Invoked,
        );
        assert_eq!(rows(&found, "한글"), [("text · My Table", "\"한글\"")]);
    }

    fn ten_thousand_tables() -> CatalogTree {
        let names: Vec<String> = (1..=10_000).map(|i| format!("t{i:05}")).collect();
        let relations: Vec<(&str, RelationKind)> = names
            .iter()
            .map(|name| (name.as_str(), RelationKind::Table))
            .collect();
        let mut tree = tree(&["public"], &["public"]);
        load_relations(&mut tree, "public", &relations);
        tree
    }

    #[test]
    fn alias_slot_opens_only_on_request() {
        let found = named(&fixture(), "SELECT * FROM users u|", Trigger::Typed);
        assert!(
            found.items.is_empty(),
            "별칭을 칠 때는 저절로 띄우지 않는다"
        );
        let found = named(&fixture(), "SELECT * FROM users u|", Trigger::Invoked);
        assert!(labels(&found).contains(&"users"));
        assert!(labels(&found).contains(&"UNION"));
    }

    // ---- #65 후보 다듬기

    /// 25-5: 단어 중간, `.`·`(` 앞에서는 넣은 뒤 공백을 붙이지 않는다.
    #[test]
    fn no_space_before_word_dot_or_paren() {
        for rest in ["ail", ".id", "(*)", "_x", "한", " FROM", ")", ","] {
            assert!(!super::needs_space_after(rest), "{rest:?}");
        }
        for rest in ["", "+1"] {
            assert!(super::needs_space_after(rest), "{rest:?}");
        }
        assert!(!super::needs_space_after("\n"));
        let found = named(&fixture(), "SELECT em|ail FROM users", Trigger::Invoked);
        assert_eq!(rows(&found, "email"), [("text · users", "email")]);
    }

    /// 25-7: 같은 관계를 별칭 없이 다시 쓰면(바깥 쿼리와 서브쿼리) 열을 한 번만 낸다. 한정자도 붙이지 않는다.
    #[test]
    fn same_relation_twice_gives_columns_once() {
        let found = named(
            &fixture(),
            "SELECT * FROM users WHERE id IN (SELECT id FROM users WHERE em|)",
            Trigger::Typed,
        );
        assert_eq!(rows(&found, "email"), [("text · users", "email")]);
    }

    /// 25-13: 키워드는 친 단어의 대소문자를 따른다. 친 글자가 없으면 앞 예약어를 따른다.
    #[test]
    fn keywords_follow_typed_case() {
        let found = named(&fixture(), "sel|", Trigger::Typed);
        assert_eq!(edit(&found.items[0]).2, "select ");
        assert_eq!(found.items[0].label, "select");
        let found = named(&fixture(), "SEL|", Trigger::Typed);
        assert_eq!(edit(&found.items[0]).2, "SELECT ");
        let found = named(&fixture(), "select * from users |", Trigger::Invoked);
        assert!(labels(&found).contains(&"where"), "{:?}", labels(&found));
        assert!(!labels(&found).contains(&"WHERE"));
    }

    /// 25-12: `*` 바로 뒤에서 Ctrl+Space를 누르면 열 목록으로 펼치는 후보 하나를 낸다.
    #[test]
    fn star_expands_to_columns_on_request() {
        let found = named(&fixture(), "SELECT *| FROM users", Trigger::Invoked);
        assert_eq!(labels(&found), ["열 3개로 펼치기"]);
        let (start, end, insert) = edit(&found.items[0]);
        assert_eq!((start.character, end.character), (7, 8));
        assert_eq!(insert, "id, email, note");

        let found = named(
            &fixture(),
            "SELECT *| FROM orders o JOIN users u ON true",
            Trigger::Invoked,
        );
        assert_eq!(
            edit(&found.items[0]).2,
            "o.id, o.user_id, o.total, u.id, u.email, u.note"
        );
        let found = named(
            &fixture(),
            "SELECT o.total, u.*| FROM orders o JOIN users u ON true",
            Trigger::Invoked,
        );
        assert_eq!(edit(&found.items[0]).2, "u.id, u.email, u.note");
        let (start, _, _) = edit(&found.items[0]);
        assert_eq!(start.character, 16);

        // 글자를 쳐서는 띄우지 않는다. 열을 아직 불러오지 않았으면 기다린다. 모르는 관계면 내지 않는다.
        assert_eq!(
            named(&fixture(), "SELECT *| FROM users", Trigger::Typed).items,
            [] as [CompletionItem; 0]
        );
        let waiting = named(&fixture(), "SELECT *| FROM active_users", Trigger::Invoked);
        assert_eq!(waiting.items, [] as [CompletionItem; 0]);
        assert_eq!(waiting.missing.len(), 1);
        let unknown = named(&fixture(), "SELECT *| FROM users, nope", Trigger::Invoked);
        assert_eq!(unknown.items, [] as [CompletionItem; 0]);
    }

    /// `*` 펼치기는 쓰는 대상을 넣지 않고, CTE의 열은 서버 순서로 펼친다. 서버의 `*`와 같은 목록을 만들 수 없으면
    /// 내지 않는다(최종 검토).
    #[test]
    fn star_matches_server_columns_or_stays_quiet() {
        let expand = |marked: &str| {
            let found = named(&fixture(), marked, Trigger::Invoked);
            found.items.first().map(|item| edit(item).2.to_owned())
        };
        assert_eq!(
            expand("INSERT INTO archive SELECT *| FROM orders").as_deref(),
            Some("id, user_id, total")
        );
        assert_eq!(
            expand("WITH c AS (SELECT *, 1 AS extra FROM users) SELECT *| FROM c").as_deref(),
            Some("id, email, note, extra")
        );
        for marked in [
            "WITH c AS (SELECT id, count(*) FROM orders GROUP BY 1) SELECT *| FROM c",
            "SELECT *| FROM users u JOIN orders o USING (id)",
            "SELECT *| FROM users u, generate_series(1, 3) g",
            "WITH c AS (SELECT * FROM nope) SELECT *| FROM c",
        ] {
            assert_eq!(expand(marked), None, "{marked}");
        }
    }

    /// 25-14: CTE와 파생 테이블의 열을 낸다. CTE는 같은 이름의 테이블을 가린다.
    #[test]
    fn cte_and_derived_columns_are_candidates() {
        let found = named(
            &fixture(),
            "WITH c AS (SELECT id, total AS amount FROM orders) SELECT | FROM c",
            Trigger::Invoked,
        );
        assert_eq!(rows(&found, "amount"), [("CTE · c", "amount")]);
        assert_eq!(rows(&found, "c"), [("CTE", "c")]);
        assert!(
            !labels(&found).contains(&"user_id"),
            "CTE 안의 관계는 보이지 않는다"
        );

        let found = named(
            &fixture(),
            "SELECT x.| FROM (SELECT u.email FROM users u) x",
            Trigger::Typed,
        );
        assert_eq!(rows(&found, "email"), [("서브쿼리 · x", "email")]);

        let found = named(
            &fixture(),
            "WITH c AS (SELECT * FROM users) SELECT c.| FROM c",
            Trigger::Typed,
        );
        assert_eq!(labels(&found), ["email", "id", "note"]);

        let found = named(
            &fixture(),
            "WITH users AS (SELECT 1 AS one) SELECT | FROM users",
            Trigger::Invoked,
        );
        assert!(labels(&found).contains(&"one"));
        assert!(!labels(&found).contains(&"email"), "CTE가 테이블을 가린다");
    }

    /// 열 별칭 자리(`SELECT 1 AS x`)도 저절로 띄우지 않는다. 별칭 뒤의 Enter가 키워드를 넣지 않게 한다(#65 25-10).
    #[test]
    fn column_alias_slot_opens_only_on_request() {
        let found = named(&fixture(), "SELECT 1 AS f|", Trigger::Typed);
        assert!(
            found.items.is_empty(),
            "열 별칭을 칠 때는 저절로 띄우지 않는다"
        );
        let found = named(&fixture(), "SELECT 1 AS f|", Trigger::Invoked);
        assert!(labels(&found).contains(&"FROM"));
        let found = named(&fixture(), "SELECT CAST(1 AS inte|", Trigger::Typed);
        assert!(
            labels(&found).contains(&"INTEGER"),
            "타입 자리는 그대로 띄운다"
        );
    }

    #[test]
    fn relation_place_is_capped() {
        let found = named(&ten_thousand_tables(), "SELECT * FROM t|", Trigger::Typed);
        assert_eq!(found.items.len(), MAX_ITEMS);
        assert_eq!(found.items[0].label, "t00001");
    }

    /// 측정용: 관계 1만 개(`t00001`의 열 20개)에서 키 한 번의 후보 만들기 시간.
    /// `cargo test -p dadb-app --release -- --ignored ten_thousand_relations_suggest_time --nocapture`
    #[test]
    #[ignore = "측정용: 관계 1만 개 후보 만들기(release로 돌린다)"]
    fn ten_thousand_relations_suggest_time() {
        let mut tree = ten_thousand_tables();
        let columns: Vec<String> = (1..=20).map(|i| format!("c{i:02}")).collect();
        let specs: Vec<(&str, &str)> = columns.iter().map(|name| (name.as_str(), "int4")).collect();
        load_columns(&mut tree, "public", "t00001", &specs);

        for marked in ["SELECT * FROM t|", "SELECT c| FROM t00001"] {
            let mut times = Vec::new();
            for _ in 0..20 {
                let start = std::time::Instant::now();
                let found = named(&tree, marked, Trigger::Typed);
                times.push(start.elapsed());
                assert_ne!(found.items, [] as [CompletionItem; 0]);
            }
            times.sort();
            println!(
                "{marked}: 중앙값 {:?}, 최대 {:?}",
                times[times.len() / 2],
                times[times.len() - 1]
            );
        }
    }

    /// 측정용(#65 25-4): 큰 스크립트(1 MB, 10 MB)의 맨 끝 문장에서 키 한 번의 후보 만들기 시간.
    /// `cargo test -p dadb-app --release -- --ignored big_script_suggest_time --nocapture`
    #[test]
    #[ignore = "측정용: 큰 스크립트 후보 만들기(release로 돌린다)"]
    fn big_script_suggest_time() {
        let tree = fixture();
        let line = "INSERT INTO orders (id, user_id, total) VALUES (1, 2, 3.5); -- 주문\n";
        for megabytes in [1, 10] {
            let mut text = line.repeat(megabytes * 1024 * 1024 / line.len());
            text.push_str("SELECT u. FROM users u");
            let cursor = text.len() - " FROM users u".len();
            let rope = Rope::from(text.as_str());
            let mut times = Vec::new();
            for _ in 0..20 {
                let start = std::time::Instant::now();
                let found = suggest(
                    &rope,
                    cursor,
                    Trigger::Typed,
                    Some(&tree),
                    SqlDialect::Postgres,
                );
                times.push(start.elapsed());
                assert_eq!(labels(&found), ["email", "id", "note"]);
            }
            times.sort();
            println!(
                "{megabytes} MB(검사점 없이 처음부터): 중앙값 {:?}, 최대 {:?}",
                times[times.len() / 2],
                times[times.len() - 1]
            );

            // 에디터처럼 검사점을 들고 맨 끝 문장에서 글자를 하나씩 친다(키마다 같은 앞부분 비교 포함).
            let mut index = dadb_core::StatementIndex::new(SqlDialect::Postgres);
            let mut old = rope.clone();
            let mut rope = rope;
            let mut cursor = cursor;
            let mut times = Vec::new();
            for key in "emailx".chars().cycle().take(40) {
                rope.insert(cursor, &key.to_string());
                cursor += 1;
                let start = std::time::Instant::now();
                index.keep_prefix(crate::completion::same_prefix(&old, &rope));
                let found = super::suggest_in(
                    &rope,
                    cursor,
                    Trigger::Typed,
                    Some(&tree),
                    &mut index,
                    dadb_config::CompletionSettings::default(),
                    &dadb_core::builtin_snippets(),
                );
                times.push(start.elapsed());
                drop(found);
                old = rope.clone();
            }
            times.sort();
            println!(
                "{megabytes} MB(검사점, 키마다): 중앙값 {:?}, 최대 {:?}",
                times[times.len() / 2],
                times[times.len() - 1]
            );
        }
    }

    /// MySQL 방언은 따옴표 없는 이름을 바꾸지 않고 대소문자를 가리지 않고 트리 이름과 맞춘다.
    #[test]
    fn mysql_names_match_ignoring_case() {
        let mut tree = tree(&["Shop"], &["Shop"]);
        load_relations(&mut tree, "Shop", &[("Orders", RelationKind::Table)]);
        load_columns(&mut tree, "Shop", "Orders", &[("Total", "decimal")]);
        let suggest_my = |marked: &str| {
            let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
            let text = marked.replacen('|', "", 1);
            suggest(
                &Rope::from(text.as_str()),
                cursor,
                Trigger::Invoked,
                Some(&tree),
                SqlDialect::MySql,
            )
        };

        let found = suggest_my("SELECT o.| FROM orders o");
        assert_eq!(labels(&found), ["Total"]);
        let found = suggest_my("SELECT * FROM shop.|");
        assert_eq!(labels(&found), ["Orders"]);
        let found = suggest_my("SELECT ORDERS.| FROM orders");
        assert_eq!(labels(&found), ["Total"]);
    }

    // ---- 함수·타입 후보(#84)

    fn items_in(text: &str, dialect: SqlDialect, trigger: Trigger) -> Vec<CompletionItem> {
        suggest(&Rope::from(text), text.len(), trigger, None, dialect).items
    }

    /// `label`인 행들의 (설명, 넣을 글자). 트리 없이 만든다.
    fn item_rows(items: &[CompletionItem], label: &str) -> Vec<(String, String)> {
        items
            .iter()
            .filter(|item| item.label == label)
            .map(|item| {
                (
                    item.detail.clone().unwrap_or_default(),
                    edit(item).2.to_owned(),
                )
            })
            .collect()
    }

    /// 식 자리에 내장 함수가 나오고, 넣으면 여는 괄호가 붙는다. 대소문자는 키워드를 따른다.
    #[test]
    fn builtin_functions_in_expression_place() {
        let found = items_in("select coun", SqlDialect::Postgres, Trigger::Typed);
        assert_eq!(
            item_rows(&found, "count"),
            [("집계 함수".to_owned(), "count(".to_owned())]
        );
        let found = items_in("SELECT ROW_N", SqlDialect::Postgres, Trigger::Typed);
        assert_eq!(
            item_rows(&found, "ROW_NUMBER"),
            [("창 함수".to_owned(), "ROW_NUMBER(".to_owned())]
        );
        let found = items_in(
            "SELECT * FROM t WHERE low",
            SqlDialect::Postgres,
            Trigger::Typed,
        );
        assert_eq!(
            item_rows(&found, "LOWER"),
            [("함수".to_owned(), "LOWER(".to_owned())]
        );
        let found = items_in("select group_c", SqlDialect::MySql, Trigger::Typed);
        assert_eq!(
            item_rows(&found, "group_concat"),
            [("집계 함수".to_owned(), "group_concat(".to_owned())]
        );
        let found = items_in("select strf", SqlDialect::Sqlite, Trigger::Typed);
        assert_eq!(
            item_rows(&found, "strftime"),
            [("함수".to_owned(), "strftime(".to_owned())]
        );
    }

    /// 커서 바로 뒤가 `(`이거나 단어 중간이면 괄호를 붙이지 않는다.
    #[test]
    fn function_paren_is_not_doubled() {
        let found = items("SELECT coun(x)", 11, Trigger::Invoked);
        assert_eq!(
            item_rows(&found, "COUNT"),
            [("집계 함수".to_owned(), "COUNT".to_owned())]
        );
        let found = items("SELECT counx", 10, Trigger::Invoked);
        assert_eq!(
            item_rows(&found, "COUNT"),
            [("집계 함수".to_owned(), "COUNT".to_owned())]
        );
    }

    /// 키워드와 같은 이름의 함수는 둘 다 내고 키워드를 앞에 둔다(`LEFT JOIN`과 `left(…)`).
    #[test]
    fn keyword_comes_before_function_of_same_name() {
        let found = items_in("SELECT 1, lef", SqlDialect::Postgres, Trigger::Invoked);
        let left: Vec<_> = item_rows(&found, "LEFT");
        assert_eq!(
            left,
            [
                ("키워드".to_owned(), "LEFT ".to_owned()),
                ("함수".to_owned(), "LEFT(".to_owned())
            ]
        );
    }

    /// 함수는 식 자리에서만 낸다. 관계 자리, 별칭 자리, `이름.` 뒤에는 없다.
    #[test]
    fn functions_only_in_expression_place() {
        for text in [
            "SELECT * FROM cou",
            "SELECT * FROM t AS cou",
            "SELECT 1 AS cou",
        ] {
            let found = items_in(text, SqlDialect::Postgres, Trigger::Invoked);
            assert!(
                found
                    .iter()
                    .all(|item| item.detail.as_deref() != Some("집계 함수")),
                "{text}"
            );
        }
    }

    /// 타입 자리에는 내장 타입만 나온다. 여러 낱말 타입도 한 후보이고, 넣으면 공백이 붙는다.
    #[test]
    fn type_place_offers_builtin_types_only() {
        let found = items_in("SELECT x::tim", SqlDialect::Postgres, Trigger::Typed);
        assert_ne!(found, [] as [CompletionItem; 0]);
        assert!(
            found
                .iter()
                .all(|item| item.detail.as_deref() == Some("타입")),
            "{:?}",
            found.iter().map(|item| &item.label).collect::<Vec<_>>()
        );
        assert_eq!(
            item_rows(&found, "TIMESTAMP WITH TIME ZONE"),
            [("타입".to_owned(), "TIMESTAMP WITH TIME ZONE ".to_owned())]
        );
        let found = items_in(
            "create table t (id in",
            SqlDialect::Postgres,
            Trigger::Typed,
        );
        let labels: Vec<&str> = found.iter().map(|item| item.label.as_str()).collect();
        assert!(labels.contains(&"integer"), "{labels:?}");
        assert!(
            !labels.contains(&"initcap"),
            "함수는 내지 않는다: {labels:?}"
        );
        assert!(
            !labels.contains(&"index"),
            "키워드는 내지 않는다: {labels:?}"
        );
        let found = items_in("SELECT CAST(x AS sig", SqlDialect::MySql, Trigger::Typed);
        assert_eq!(
            item_rows(&found, "SIGNED"),
            [("타입".to_owned(), "SIGNED ".to_owned())]
        );
    }

    /// 타입 자리마다 서버가 받는 타입만 낸다. PostgreSQL `SERIAL`은 열 정의에만, MySQL `SIGNED`는 `CAST`에만 있고
    /// MySQL `CAST`는 몇 가지 타입만 받는다.
    #[test]
    fn type_slots_offer_types_valid_there() {
        let labels_in = |text: &str, dialect| -> Vec<String> {
            items_in(text, dialect, Trigger::Invoked)
                .into_iter()
                .map(|item| item.label)
                .collect()
        };
        let column = labels_in("CREATE TABLE t (id ", SqlDialect::Postgres);
        assert!(column.contains(&"BIGSERIAL".to_owned()), "{column:?}");
        for text in [
            "SELECT x::",
            "SELECT CAST(x AS ",
            "ALTER TABLE t ALTER COLUMN c TYPE ",
        ] {
            let conversion = labels_in(text, SqlDialect::Postgres);
            assert!(conversion.contains(&"INTEGER".to_owned()), "{text}");
            assert!(
                !conversion.iter().any(|label| label.ends_with("SERIAL")),
                "{text}: {conversion:?}"
            );
        }
        let column = labels_in("CREATE TABLE t (id ", SqlDialect::MySql);
        assert!(column.contains(&"VARCHAR".to_owned()), "{column:?}");
        assert!(!column.contains(&"SIGNED".to_owned()), "{column:?}");
        let cast = labels_in("SELECT CAST(x AS ", SqlDialect::MySql);
        assert!(cast.contains(&"UNSIGNED".to_owned()), "{cast:?}");
        assert!(!cast.contains(&"VARCHAR".to_owned()), "{cast:?}");
        assert!(!cast.contains(&"INT".to_owned()), "{cast:?}");
    }

    /// SQLite 열 정의는 타입을 빼도 되어 열 제약 키워드도 낸다. PostgreSQL 방언은 타입을 꼭 써서 타입만이다.
    #[test]
    fn sqlite_column_definition_offers_keywords_too() {
        let found = items_in("CREATE TABLE t (id pri", SqlDialect::Sqlite, Trigger::Typed);
        assert_eq!(
            item_rows(&found, "PRIMARY"),
            [("키워드".to_owned(), "PRIMARY ".to_owned())]
        );
        let found = items_in(
            "CREATE TABLE t (id inte",
            SqlDialect::Sqlite,
            Trigger::Typed,
        );
        assert_eq!(
            item_rows(&found, "INTEGER"),
            [("타입".to_owned(), "INTEGER ".to_owned())]
        );
        let found = items_in(
            "CREATE TABLE t (id pri",
            SqlDialect::Postgres,
            Trigger::Typed,
        );
        assert_eq!(item_rows(&found, "PRIMARY"), [] as [(String, String); 0]);
        let found = items_in("SELECT CAST(x AS pri", SqlDialect::Sqlite, Trigger::Typed);
        assert_eq!(item_rows(&found, "PRIMARY"), [] as [(String, String); 0]);
    }

    /// 트리에 함수 폴더가 있는 `public`(관계 `orders`). 함수 `fn_total`은 두 번 겹쳐 정의했고, 프로시저
    /// `fn_proc`과 대소문자가 섞인 `Fn_Mixed`가 있다.
    fn function_tree() -> CatalogTree {
        let mut tree = tree(&["public", "other"], &["public"]);
        tree.set_groups(GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Functions],
            GroupParent::Relation(_) => &[],
        }));
        load_relations(&mut tree, "public", &[("orders", RelationKind::Table)]);
        load_relations(&mut tree, "other", &[]);
        let routine = |name: &str, kind, arguments: &str| ObjectInfo {
            name: Some(name.into()),
            detail: ObjectDetail::Routine {
                kind,
                arguments: arguments.into(),
            },
        };
        for (schema, objects) in [
            (
                "public",
                vec![
                    routine("fn_total", RoutineKind::Function, "integer"),
                    routine("fn_total", RoutineKind::Function, "text"),
                    routine("fn_proc", RoutineKind::Procedure, ""),
                    routine("Fn_Mixed", RoutineKind::Aggregate, "numeric"),
                ],
            ),
            (
                "other",
                vec![routine("fn_other", RoutineKind::Function, "")],
            ),
        ] {
            let schema = child(&tree, Parent::Root, schema);
            let folder = tree.children(Parent::Node(schema))[0];
            let (id, _) = tree.request(Parent::Node(folder)).unwrap();
            tree.apply(CatalogEvent {
                id,
                result: Ok(Loaded::Objects(objects)),
            });
        }
        tree
    }

    /// `search_path` 스키마의 함수 폴더에서 사용자 함수를 낸다. 겹쳐 정의한 함수는 한 번, 프로시저는 내지 않는다.
    /// 이름은 따옴표 규칙을 따르고 뒤에 여는 괄호가 붙는다.
    #[test]
    fn user_functions_from_search_path() {
        let tree = function_tree();
        let found = named(&tree, "SELECT fn|", Trigger::Typed);
        assert_eq!(
            rows(&found, "fn_total"),
            [("(integer) 외 1개", "fn_total(")]
        );
        assert_eq!(rows(&found, "Fn_Mixed"), [("(numeric)", "\"Fn_Mixed\"(")]);
        assert!(
            !labels(&found).contains(&"fn_proc"),
            "프로시저는 내지 않는다"
        );
        assert!(
            !labels(&found).contains(&"fn_other"),
            "search_path 밖 스키마의 함수는 내지 않는다"
        );
        assert_eq!(found.missing, [] as [Parent; 0]);

        let found = named(&tree, "SELECT other.fn|", Trigger::Typed);
        assert_eq!(rows(&found, "fn_other"), [("()", "fn_other(")]);
    }

    /// 함수 폴더를 아직 불러오지 않았으면 원한다(`missing`).
    #[test]
    fn unloaded_function_folder_is_requested() {
        let mut tree = tree(&["public"], &["public"]);
        tree.set_groups(GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Functions],
            GroupParent::Relation(_) => &[],
        }));
        load_relations(&mut tree, "public", &[("orders", RelationKind::Table)]);
        let public = child(&tree, Parent::Root, "public");
        let folder = tree.children(Parent::Node(public))[0];

        let found = named(&tree, "SELECT fn|", Trigger::Typed);
        assert_eq!(found.missing, [Parent::Node(folder)]);
        let found = named(&tree, "SELECT * FROM o|", Trigger::Typed);
        assert_eq!(
            found.missing,
            [] as [Parent; 0],
            "관계 자리는 함수를 원하지 않는다"
        );
    }

    // ---- 자동완성 설정(#84)

    use dadb_config::CompletionSettings;
    use dadb_core::{KeywordCaseMode, Snippet, StatementIndex};

    use super::suggest_in;

    /// `|` 자리를 커서로, 설정 `settings`로 후보를 만든다. `tree`가 없으면 키워드와 내장 함수·타입만 낸다.
    fn with_settings(
        tree: Option<&CatalogTree>,
        marked: &str,
        trigger: Trigger,
        settings: CompletionSettings,
    ) -> Suggestions {
        with_snippets(tree, marked, trigger, settings, &[])
    }

    /// 위와 같고 SQL 템플릿도 낸다.
    fn with_snippets(
        tree: Option<&CatalogTree>,
        marked: &str,
        trigger: Trigger,
        settings: CompletionSettings,
        snippets: &[Snippet],
    ) -> Suggestions {
        let cursor = marked.find('|').expect("커서 표시 `|`가 있어야 한다");
        let text = marked.replacen('|', "", 1);
        suggest_in(
            &Rope::from(text.as_str()),
            cursor,
            trigger,
            tree,
            &mut StatementIndex::new(SqlDialect::Postgres),
            settings,
            snippets,
        )
    }

    fn details(found: &Suggestions) -> Vec<&str> {
        found
            .items
            .iter()
            .filter_map(|item| item.detail.as_deref())
            .collect()
    }

    /// 키워드 대소문자 설정이 대문자·소문자면 앞 글자와 상관없이 그 대소문자로 넣는다. 내장 함수·타입도 같다.
    #[test]
    fn keyword_case_setting() {
        let upper = CompletionSettings {
            keyword_case: KeywordCaseMode::Upper,
            ..CompletionSettings::default()
        };
        let lower = CompletionSettings {
            keyword_case: KeywordCaseMode::Lower,
            ..CompletionSettings::default()
        };
        let found = with_settings(None, "sel|", Trigger::Typed, upper);
        assert_eq!(rows(&found, "SELECT"), [("키워드", "SELECT ")]);
        let found = with_settings(None, "SEL|", Trigger::Typed, lower);
        assert_eq!(rows(&found, "select"), [("키워드", "select ")]);
        let found = with_settings(None, "SELECT coun|", Trigger::Typed, lower);
        assert_eq!(rows(&found, "count"), [("집계 함수", "count(")]);
        let found = with_settings(None, "select 1::inte|", Trigger::Typed, upper);
        assert_eq!(rows(&found, "INTEGER"), [("타입", "INTEGER ")]);
        let found = with_settings(None, "SELECT 1::INTE|", Trigger::Typed, lower);
        assert_eq!(rows(&found, "integer"), [("타입", "integer ")]);
    }

    /// ClickHouse(#185)의 함수와 타입은 이름의 대소문자를 가려, 키워드를 어떻게 쓰든 서버의 이름 그대로 넣는다.
    #[test]
    fn clickhouse_names_keep_their_case() {
        for (sql, label, inserted) in [
            ("SELECT todatet", "toDateTime", "toDateTime("),
            ("select UNIQEX", "uniqExact", "uniqExact("),
            ("SELECT x::lowc", "LowCardinality", "LowCardinality "),
        ] {
            let text = Rope::from(sql);
            let dialect = SqlDialect::ClickHouse;
            let found = suggest(&text, sql.len(), Trigger::Typed, None, dialect);
            let inserts: Vec<&str> = rows(&found, label).iter().map(|row| row.1).collect();
            assert_eq!(inserts, [inserted], "{sql}: {:?}", labels(&found));
        }
    }

    /// 별칭 붙이기를 끄면 관계 이름만 넣는다.
    #[test]
    fn table_alias_setting() {
        let off = CompletionSettings {
            table_alias: false,
            ..CompletionSettings::default()
        };
        let found = with_settings(Some(&fixture()), "SELECT * FROM o|", Trigger::Typed, off);
        assert_eq!(rows(&found, "orders"), [("테이블", "orders ")]);
        let found = with_settings(
            Some(&fixture()),
            "SELECT * FROM public.o|",
            Trigger::Typed,
            off,
        );
        assert_eq!(rows(&found, "orders"), [("테이블", "orders ")]);
    }

    /// 공백 붙이기를 끄면 이름·키워드·타입·`*` 펼치기 뒤에 공백을 붙이지 않는다. 함수의 여는 괄호와 스키마 뒤의
    /// `.`은 그대로다.
    #[test]
    fn space_after_setting() {
        let off = CompletionSettings {
            space_after: false,
            ..CompletionSettings::default()
        };
        let tree = fixture();
        let found = with_settings(Some(&tree), "SELECT * FROM o|", Trigger::Typed, off);
        assert_eq!(rows(&found, "orders"), [("테이블", "orders o")]);
        let found = with_settings(None, "sel|", Trigger::Typed, off);
        assert_eq!(rows(&found, "select"), [("키워드", "select")]);
        let found = with_settings(None, "select coun|", Trigger::Typed, off);
        assert_eq!(rows(&found, "count"), [("집계 함수", "count(")]);
        let found = with_settings(None, "select 1::inte|", Trigger::Typed, off);
        assert_eq!(rows(&found, "integer"), [("타입", "integer")]);
        let found = with_settings(Some(&tree), "SELECT * FROM pub|", Trigger::Typed, off);
        assert_eq!(rows(&found, "public"), [("스키마", "public.")]);
        let found = with_settings(Some(&tree), "SELECT *| FROM users", Trigger::Invoked, off);
        assert_eq!(edit(&found.items[0]).2, "id, email, note");
        let found = with_settings(
            Some(&tree),
            "SELECT * FROM users u WHERE u.em|",
            Trigger::Typed,
            off,
        );
        assert_eq!(rows(&found, "email"), [("text · users", "email")]);
    }

    /// 함수·타입 후보를 끄면 내장·사용자 함수를 내지 않고 함수 폴더도 원하지 않는다. 타입 자리는 그 밖 자리처럼
    /// 키워드를 낸다.
    #[test]
    fn functions_setting_off() {
        let off = CompletionSettings {
            functions: false,
            ..CompletionSettings::default()
        };
        let function_kinds = ["함수", "집계 함수", "창 함수", "타입"];
        let found = with_settings(None, "select coun|", Trigger::Typed, off);
        assert!(
            details(&found)
                .iter()
                .all(|detail| !function_kinds.contains(detail)),
            "{:?}",
            details(&found)
        );

        let tree = function_tree();
        let found = with_settings(Some(&tree), "SELECT fn|", Trigger::Typed, off);
        assert!(!labels(&found).contains(&"fn_total"));
        let found = with_settings(Some(&tree), "SELECT other.fn|", Trigger::Typed, off);
        assert!(!labels(&found).contains(&"fn_other"));

        let mut unloaded = self::tree(&["public"], &["public"]);
        unloaded.set_groups(GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Functions],
            GroupParent::Relation(_) => &[],
        }));
        load_relations(&mut unloaded, "public", &[("orders", RelationKind::Table)]);
        let found = with_settings(Some(&unloaded), "SELECT fn|", Trigger::Typed, off);
        assert_eq!(found.missing, [] as [Parent; 0]);

        // 친 단어와 똑같은 키워드(`IN`)가 있어 Ctrl+Space로 띄운다.
        for marked in ["SELECT 1::in|", "CREATE TABLE t (id in|"] {
            let found = with_settings(None, marked, Trigger::Invoked, off);
            assert!(
                details(&found).iter().all(|detail| *detail == "키워드"),
                "{marked}: {:?}",
                details(&found)
            );
            assert_ne!(found.items, [] as [CompletionItem; 0], "{marked}");
        }
    }

    /// 함수로만 쓰는 키워드(`COALESCE`)는 함수를 내는 자리에서 함수 후보 하나다. 그래서 Ctrl+Space가 바로 넣는다.
    /// 함수·타입 후보를 끄면 키워드로 낸다. 키워드로도 쓰는 이름(`LEFT`)은 둘 다다.
    #[test]
    fn function_only_keyword_is_one_candidate() {
        let found = with_settings(
            None,
            "select coales|",
            Trigger::Invoked,
            CompletionSettings::default(),
        );
        assert_eq!(rows(&found, "coalesce"), [("함수", "coalesce(")]);
        assert_eq!(found.items.len(), 1, "{:?}", labels(&found));
        for (dialect, text) in [
            (SqlDialect::MySql, "SELECT coales"),
            (SqlDialect::Sqlite, "SELECT coales"),
        ] {
            let found = items_in(text, dialect, Trigger::Invoked);
            assert_eq!(
                item_rows(&found, "COALESCE"),
                [("함수".to_owned(), "COALESCE(".to_owned())],
                "{dialect:?}"
            );
        }
        let off = CompletionSettings {
            functions: false,
            ..CompletionSettings::default()
        };
        let found = with_settings(None, "select coales|", Trigger::Invoked, off);
        assert_eq!(rows(&found, "coalesce"), [("키워드", "coalesce ")]);
        // 함수를 내지 않는 자리(열 별칭)에서는 키워드다.
        let found = with_settings(
            None,
            "select 1 as coales|",
            Trigger::Invoked,
            CompletionSettings::default(),
        );
        assert_eq!(rows(&found, "coalesce"), [("키워드", "coalesce ")]);
    }

    // ---- SQL 템플릿(#178)

    fn snippet(name: &str, about: &str, body: &str) -> Snippet {
        Snippet {
            name: name.into(),
            about: about.into(),
            body: body.into(),
        }
    }

    fn snippets_at(marked: &str, trigger: Trigger) -> Suggestions {
        let snippets = [
            snippet("em", "이메일", "email = ${값}"),
            snippet("emx", "", "a\nb"),
            snippet("sel", "", "x"),
        ];
        let settings = CompletionSettings::default();
        with_snippets(Some(&fixture()), marked, trigger, settings, &snippets)
    }

    /// 이름을 다 친 템플릿은 맨 앞이고 메뉴를 닫지 않는다. 앞부분만 쳤으면 이름(열) 뒤에 온다.
    #[test]
    fn snippets_follow_what_is_typed() {
        let found = snippets_at("SELECT e| FROM users", Trigger::Typed);
        let at = |label| labels(&found).iter().position(|found| *found == label);
        assert!(at("email") < at("em"), "{:?}", labels(&found));

        let found = snippets_at("SELECT EM| FROM users", Trigger::Typed);
        assert_eq!(labels(&found)[..2], ["em", "email"]);
        assert_eq!(rows(&found, "em"), [("템플릿 · 이메일", "email = 값")]);
        assert_eq!(rows(&found, "emx"), [("템플릿", "a\nb")]);
        let texts: Vec<&str> = found.snippets.iter().map(|found| &*found.text).collect();
        assert_eq!(texts, ["email = 값", "a\nb"]);

        // 이름의 가운데가 맞는 것은 내지 않는다.
        let found = snippets_at("SELECT mx| FROM users", Trigger::Typed);
        assert_eq!(rows(&found, "emx"), []);
    }

    /// 다 친 낱말이 다른 후보와도 같으면 지금처럼 메뉴를 띄우지 않는다. 줄을 바꾸려던 Enter를 가로채지 않는다.
    #[test]
    fn other_names_come_before_snippets() {
        let found = snippets_at("SELECT em| FROM users em", Trigger::Typed);
        assert_eq!(labels(&found), [""; 0]);
        let found = snippets_at("SELECT em| FROM users em", Trigger::Invoked);
        assert_eq!(rows(&found, "em").len(), 2);
    }

    /// 식이나 키워드를 치는 자리에서만 낸다.
    #[test]
    fn snippets_stay_out_of_other_places() {
        for marked in [
            "SELECT * FROM em|",
            "SELECT users.em| FROM users",
            "SELECT 1::em|",
            "SELECT 'em|'",
            "SELECT * FROM users em|",
        ] {
            let found = snippets_at(marked, Trigger::Invoked);
            assert_eq!(rows(&found, "emx"), [], "{marked}");
        }
        assert_eq!(rows(&snippets_at("em|", Trigger::Typed), "emx").len(), 1);
    }

    /// 둘째 줄부터 친 줄의 들여쓰기를 붙인다. 이름 앞의 글은 들여쓰기가 아니다.
    #[test]
    fn snippets_keep_the_indent() {
        for (marked, insert) in [
            ("SELECT 1;\n  \temx|", "a\n  \tb"),
            ("  SELECT emx|", "a\n  b"),
            ("SELECT emx|", "a\nb"),
        ] {
            let found = snippets_at(marked, Trigger::Typed);
            assert_eq!(rows(&found, "emx"), [("템플릿", insert)], "{marked}");
        }
    }
}
