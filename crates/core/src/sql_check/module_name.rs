//! 서버가 저장한 T-SQL 모듈(뷰, 함수, 프로시저, 트리거)의 글에서 만드는 이름을 지금 이름으로 맞춘다(#77).

use std::borrow::Cow;
use std::ops::Range;

use super::SqlDialect;
use super::lexer::{Token, TokenKind, identifier_name, tokenize};
use crate::ident::qualified_name;

const DIALECT: SqlDialect = SqlDialect::SqlServer;

/// `definition`(`CREATE VIEW …` 등)이 만드는 이름을 `schema.name`으로 바꾼 글. 트리거면 걸린 관계(`relation`, 같은 스키마에 있다)의
/// 이름도 바꾼다. 이미 그 이름이면 그대로다.
///
/// SQL Server는 `sp_rename`과 `ALTER SCHEMA … TRANSFER` 뒤에도 만들 때의 글을 그대로 둔다. 스키마 없이 만든 글은 실행하는 사람의 기본
/// 스키마에 만든다. 어느 쪽이든 그 글을 다시 실행하면 다른 객체가 생기거나 다른 관계에 걸린다.
#[must_use]
pub fn rename_module<'a>(
    definition: &'a str,
    schema: &str,
    name: &str,
    relation: Option<&str>,
) -> Cow<'a, str> {
    let tokens = tokenize(definition, DIALECT);
    let Some(created) = created_name(definition, &tokens) else {
        return Cow::Borrowed(definition);
    };
    // 트리거의 이름 바로 뒤는 `ON`이다.
    let target = relation.and_then(|relation| Some((name_at(&tokens, created.end + 1)?, relation)));
    let mut text = Cow::Borrowed(definition);
    // 뒤에서부터 바꿔야 앞의 자리가 맞는다.
    for (found, name) in target.into_iter().chain([(created, name)]) {
        let parts = &tokens[found];
        if !is_named(definition, parts, schema, name)
            && let (Some(first), Some(last)) = (parts.first(), parts.last())
        {
            text.to_mut().replace_range(
                first.span.start..last.span.end,
                &qualified_name(schema, name, DIALECT),
            );
        }
    }
    text
}

/// `definition`(`CREATE VIEW …` 등)에서 만드는 이름까지를 뺀 글(#174). 이름이 다르거나 이름을 다르게 적은(`dbo.v`, `[dbo].[v]`) 두 객체의
/// 정의를 견줄 때 쓴다. 이름을 찾지 못하면 전체다.
#[must_use]
pub fn module_body(definition: &str) -> &str {
    let tokens = tokenize(definition, DIALECT);
    created_name(definition, &tokens)
        .and_then(|name| tokens.get(name)?.last())
        .and_then(|last| definition.get(last.span.end..))
        .unwrap_or(definition)
        .trim()
}

/// `parts`(이름과 점)가 바로 `schema.name`인지.
fn is_named(sql: &str, parts: &[Token], schema: &str, name: &str) -> bool {
    let [first, _, last] = parts else {
        return false;
    };
    *identifier_name(sql, first, DIALECT) == *schema
        && *identifier_name(sql, last, DIALECT) == *name
}

/// `CREATE [OR ALTER] <종류>` 뒤 이름의 토큰 범위.
fn created_name(sql: &str, tokens: &[Token]) -> Option<Range<usize>> {
    let is = |index: usize, word: &str| tokens.get(index).is_some_and(|t| t.is_word(sql, word));
    if !is(0, "CREATE") {
        return None;
    }
    let kind = if is(1, "OR") && is(2, "ALTER") { 3 } else { 1 };
    if !super::tsql::MODULES.iter().any(|word| is(kind, word)) {
        return None;
    }
    name_at(tokens, kind + 1)
}

/// `index`에서 시작하는 이름(`a`, `a.b`)의 토큰 범위.
fn name_at(tokens: &[Token], index: usize) -> Option<Range<usize>> {
    tokens.get(index).filter(|token| token.is_name())?;
    let (pairs, _) = tokens[index + 1..].as_chunks();
    let more = pairs
        .iter()
        .take_while(|[dot, name]| dot.kind == TokenKind::Dot && name.is_name())
        .count();
    Some(index..index + 1 + 2 * more)
}

#[cfg(test)]
mod tests {
    use super::{module_body, rename_module};

    #[test]
    fn stored_name_follows_the_object() {
        for (stored, expected) in [
            // 이름을 바꿨거나 다른 스키마로 옮겼다.
            (
                "CREATE VIEW app.old AS SELECT 1 AS a",
                "CREATE VIEW app.[new v] AS SELECT 1 AS a",
            ),
            (
                "create or alter proc dbo.[new v] @a int AS SELECT @a",
                "create or alter proc app.[new v] @a int AS SELECT @a",
            ),
            // 스키마를 적지 않았다.
            (
                "CREATE FUNCTION [new v](@a int) RETURNS int AS BEGIN RETURN 1 END",
                "CREATE FUNCTION app.[new v](@a int) RETURNS int AS BEGIN RETURN 1 END",
            ),
            // 앞의 주석과 줄은 그대로 둔다. 본문의 같은 이름도 건드리지 않는다.
            (
                "-- CREATE VIEW x\r\nCREATE  /* v */ TRIGGER  old -- 이름\n ON app.t FOR INSERT \
                 AS EXEC old",
                "-- CREATE VIEW x\r\nCREATE  /* v */ TRIGGER  app.[new v] -- 이름\n ON app.t FOR \
                 INSERT AS EXEC old",
            ),
        ] {
            assert_eq!(rename_module(stored, "app", "new v", None), expected);
        }
    }

    /// 테이블의 이름을 바꾸거나 다른 스키마로 옮겨도 트리거의 글에는 옛 이름이 남는다.
    #[test]
    fn trigger_follows_its_table() {
        for (stored, expected) in [
            (
                "CREATE TRIGGER app.tr ON dbo.old FOR INSERT AS SELECT 1 -- old",
                "CREATE TRIGGER app.tr ON app.[new t] FOR INSERT AS SELECT 1 -- old",
            ),
            (
                "CREATE TRIGGER tr /* ON x */ ON [old] AFTER DELETE AS DELETE old",
                "CREATE TRIGGER app.tr /* ON x */ ON app.[new t] AFTER DELETE AS DELETE old",
            ),
            (
                "CREATE TRIGGER old ON app.[new t] FOR INSERT AS SELECT 1",
                "CREATE TRIGGER app.tr ON app.[new t] FOR INSERT AS SELECT 1",
            ),
        ] {
            assert_eq!(rename_module(stored, "app", "tr", Some("new t")), expected);
        }
        let same = "CREATE TRIGGER app.tr ON app.[new t] FOR INSERT AS SELECT 1";
        assert_eq!(rename_module(same, "app", "tr", Some("new t")), same);
    }

    #[test]
    fn matching_or_unknown_text_is_kept() {
        for text in [
            "CREATE VIEW app.[new v] AS SELECT 1 AS a",
            "CREATE VIEW [app] . \"new v\" AS SELECT 1 AS a",
            "CREATE TABLE app.old (a int)",
            "CREATE VIEW",
            "",
        ] {
            assert_eq!(rename_module(text, "app", "new v", None), text);
        }
    }

    #[test]
    fn body_does_not_hold_the_name() {
        for name in ["v", "dbo.v", "[dbo] . [v]", "\"dbo\".\"v\""] {
            for create in ["CREATE VIEW", "create or alter /* x */ view"] {
                let text = format!("{create} {name} WITH SCHEMABINDING AS SELECT 1 AS a\n");
                assert_eq!(module_body(&text), "WITH SCHEMABINDING AS SELECT 1 AS a");
            }
        }
        // 이름을 찾지 못하면 전체다.
        assert_eq!(module_body(" SELECT 1 "), "SELECT 1");
    }
}
