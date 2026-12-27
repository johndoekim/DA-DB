//! SQL 템플릿(#178): 짧은 이름으로 넣는 SQL 조각과 그 안의 채울 자리.
//!
//! 채울 자리는 `${이름}`이고, 넣은 글에는 이름이 들어간다. `${cursor}`는 다 채운 뒤 커서가 갈 자리라 글을 남기지 않는다.
//! `PostgreSQL`의 `$1`과 `$$`는 채울 자리가 아니다.

use std::ops::Range;

use crate::lang::Text;

/// 다 채운 뒤 커서가 갈 자리의 이름.
const CURSOR: &str = "cursor";

/// SQL 템플릿 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// 자동완성에서 치는 짧은 이름([`snippet_name_problem`]).
    pub name: Box<str>,
    /// 메뉴에 보일 설명. 비어 있을 수 있다.
    pub about: Box<str>,
    /// 넣을 글. 채울 자리가 들어 있다.
    pub body: Box<str>,
}

/// 템플릿을 펼친 글. 자리는 `text`의 바이트 범위다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExpandedSnippet {
    /// 넣을 글.
    pub text: String,
    /// 채울 자리. 앞에서부터다.
    pub stops: Vec<Range<usize>>,
    /// 다 채운 뒤 커서가 갈 자리. 정하지 않았으면 글의 끝이다.
    pub end: usize,
}

/// `body`의 채울 자리를 이름으로 바꾸고, 줄마다 `indent`를 붙인다(첫 줄은 이미 있는 자리에 넣으므로 뺀다).
#[must_use]
pub fn expand_snippet(body: &str, indent: &str) -> ExpandedSnippet {
    let mut out = ExpandedSnippet::default();
    let mut end = None;
    let mut rest = body;
    while let Some(at) = rest.find("${") {
        push_indented(&mut out.text, &rest[..at], indent);
        let inside = &rest[at + 2..];
        let Some(name) = inside
            .split_once('}')
            .map(|(name, _)| name)
            .filter(|name| !name.trim().is_empty() && !name.contains(['\n', '{']))
        else {
            out.text.push_str("${");
            rest = inside;
            continue;
        };
        if name == CURSOR {
            end.get_or_insert(out.text.len());
        } else {
            let start = out.text.len();
            out.text.push_str(name);
            out.stops.push(start..out.text.len());
        }
        rest = &inside[name.len() + 1..];
    }
    push_indented(&mut out.text, rest, indent);
    out.end = end.unwrap_or(out.text.len());
    out
}

fn push_indented(out: &mut String, text: &str, indent: &str) {
    for (ix, line) in text.split('\n').enumerate() {
        if ix > 0 {
            out.push('\n');
            out.push_str(indent);
        }
        out.push_str(line);
    }
}

/// 템플릿 이름으로 쓸 수 없는 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnippetNameProblem {
    /// 비어 있다.
    Empty,
    /// 영문자로 시작하지 않거나 영문자, 숫자, `_`가 아닌 글자가 있다. 자동완성은 이런 글자로만 뜬다.
    Letters,
}

/// `name`을 템플릿 이름으로 쓸 수 있는지.
#[must_use]
pub fn snippet_name_problem(name: &str) -> Option<SnippetNameProblem> {
    let Some(first) = name.chars().next() else {
        return Some(SnippetNameProblem::Empty);
    };
    let usable = first.is_ascii_alphabetic()
        && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '_');
    (!usable).then_some(SnippetNameProblem::Letters)
}

struct Builtin {
    name: &'static str,
    about: Text,
    body: Text,
}

/// 기본 템플릿. 어느 DB에서나 되는 문장만 둔다. 이름은 키워드의 앞부분(`sel`, `ins`)과 겹치지 않게 짓는다. 키워드를 앞부분만 치고
/// 고르는 손버릇을 가로채지 않으려는 것이다.
const BUILTINS: &[Builtin] = &[
    Builtin {
        name: "sf",
        about: Text::new("모든 열 조회", "Select all columns"),
        body: Text::new("SELECT * FROM ${테이블};", "SELECT * FROM ${table};"),
    },
    Builtin {
        name: "sfw",
        about: Text::new("조건으로 조회", "Select with a condition"),
        body: Text::new(
            "SELECT * FROM ${테이블}\nWHERE ${조건};",
            "SELECT * FROM ${table}\nWHERE ${condition};",
        ),
    },
    Builtin {
        name: "cnt",
        about: Text::new("행 세기", "Count rows"),
        body: Text::new(
            "SELECT COUNT(*) FROM ${테이블};",
            "SELECT COUNT(*) FROM ${table};",
        ),
    },
    Builtin {
        name: "sg",
        about: Text::new("값마다 행 세기", "Count rows per value"),
        body: Text::new(
            "SELECT ${열}, COUNT(*)\nFROM ${테이블}\nGROUP BY ${열}\nORDER BY COUNT(*) DESC;",
            "SELECT ${column}, COUNT(*)\nFROM ${table}\nGROUP BY ${column}\nORDER BY COUNT(*) DESC;",
        ),
    },
    Builtin {
        name: "lj",
        about: Text::new("LEFT JOIN 붙이기", "Add a LEFT JOIN"),
        body: Text::new(
            "LEFT JOIN ${테이블} ON ${조건}",
            "LEFT JOIN ${table} ON ${condition}",
        ),
    },
    Builtin {
        name: "ij",
        about: Text::new("INNER JOIN 붙이기", "Add an INNER JOIN"),
        body: Text::new(
            "INNER JOIN ${테이블} ON ${조건}",
            "INNER JOIN ${table} ON ${condition}",
        ),
    },
    Builtin {
        name: "ii",
        about: Text::new("행 추가", "Insert a row"),
        body: Text::new(
            "INSERT INTO ${테이블} (${열})\nVALUES (${값});",
            "INSERT INTO ${table} (${columns})\nVALUES (${values});",
        ),
    },
    Builtin {
        name: "uw",
        about: Text::new("조건에 맞는 행 수정", "Update matching rows"),
        body: Text::new(
            "UPDATE ${테이블}\nSET ${열} = ${값}\nWHERE ${조건};",
            "UPDATE ${table}\nSET ${column} = ${value}\nWHERE ${condition};",
        ),
    },
    Builtin {
        name: "dw",
        about: Text::new("조건에 맞는 행 삭제", "Delete matching rows"),
        body: Text::new(
            "DELETE FROM ${테이블}\nWHERE ${조건};",
            "DELETE FROM ${table}\nWHERE ${condition};",
        ),
    },
    Builtin {
        name: "cw",
        about: Text::new("CASE 식", "CASE expression"),
        body: Text::new(
            "CASE WHEN ${조건} THEN ${값} ELSE ${다른 값} END",
            "CASE WHEN ${condition} THEN ${value} ELSE ${other value} END",
        ),
    },
    Builtin {
        name: "wq",
        about: Text::new("WITH로 이름 붙인 쿼리", "Query named with WITH"),
        body: Text::new(
            "WITH ${이름} AS (\n    ${쿼리}\n)\nSELECT * FROM ${이름};",
            "WITH ${name} AS (\n    ${query}\n)\nSELECT * FROM ${name};",
        ),
    },
];

/// 기본 템플릿. 화면의 언어로 준다.
#[must_use]
pub fn builtin_snippets() -> Vec<Snippet> {
    BUILTINS
        .iter()
        .map(|builtin| Snippet {
            name: builtin.name.into(),
            about: builtin.about.get().into(),
            body: builtin.body.get().into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{SnippetNameProblem, builtin_snippets, expand_snippet, snippet_name_problem};
    use crate::{SqlDialect, completion_keywords};

    /// 펼친 글, 채울 자리의 글, 끝 자리 뒤의 글.
    fn expanded(body: &str) -> (String, Vec<String>, String) {
        let found = expand_snippet(body, "");
        let stops = found.stops.iter();
        (
            found.text.clone(),
            stops
                .map(|stop| found.text[stop.clone()].to_owned())
                .collect(),
            found.text[found.end..].to_owned(),
        )
    }

    #[test]
    fn stops_hold_their_names() {
        assert_eq!(
            expanded("SELECT ${열} FROM ${my table};"),
            (
                "SELECT 열 FROM my table;".into(),
                vec!["열".into(), "my table".into()],
                String::new()
            )
        );
        assert_eq!(
            expanded("BEGIN ${cursor} END ${cursor}"),
            ("BEGIN  END ".into(), Vec::new(), " END ".into())
        );
    }

    #[test]
    fn other_dollars_are_text() {
        for body in [
            "SELECT $1, $$a$$",
            "${",
            "${}",
            "${ }",
            "${열",
            "${여러\n줄}",
            "a $ {b}",
        ] {
            assert_eq!(
                expanded(body),
                (body.to_owned(), Vec::new(), String::new()),
                "{body}"
            );
        }
        assert_eq!(expanded("${ ${열}").0, "${ 열");
    }

    #[test]
    fn later_lines_are_indented() {
        let found = expand_snippet("WITH ${a} AS (\n  ${b}\n)", "    ");
        assert_eq!(found.text, "WITH a AS (\n      b\n    )");
        assert_eq!(&found.text[found.stops[1].clone()], "b");
    }

    #[test]
    fn names_open_the_menu() {
        for name in ["sf", "my_1", "S"] {
            assert_eq!(snippet_name_problem(name), None, "{name}");
        }
        assert_eq!(snippet_name_problem(""), Some(SnippetNameProblem::Empty));
        for name in ["1a", "_a", "조회", "a b", "a-b"] {
            assert_eq!(
                snippet_name_problem(name),
                Some(SnippetNameProblem::Letters),
                "{name}"
            );
        }
    }

    /// 기본 이름은 겹치지 않고, 어느 DB에서도 키워드의 앞부분이 아니다.
    #[test]
    fn builtin_names_leave_keywords_alone() {
        let builtins = builtin_snippets();
        for (ix, snippet) in builtins.iter().enumerate() {
            assert_eq!(snippet_name_problem(&snippet.name), None);
            assert!(
                builtins[..ix]
                    .iter()
                    .all(|other| other.name != snippet.name),
                "{}",
                snippet.name
            );
            let upper = snippet.name.to_ascii_uppercase();
            for dialect in [
                SqlDialect::Postgres,
                SqlDialect::MySql,
                SqlDialect::Sqlite,
                SqlDialect::SqlServer,
            ] {
                let taken = completion_keywords(dialect)
                    .iter()
                    .find(|keyword| keyword.starts_with(&upper));
                assert_eq!(taken, None, "{}", snippet.name);
            }
        }
    }
}
