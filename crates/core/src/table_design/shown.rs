//! `MySQL`과 `MariaDB`의 `SHOW CREATE TABLE` 글에서 열 정의를 읽는다.
//!
//! `information_schema`는 기본값의 따옴표를 떼어 주고 `MariaDB`의 열 `CHECK`는 주지 않는다. 열을 고치려면 정의 전체를 다시
//! 적어야 하므로 서버가 적어 준 글을 나눠 쓴다. 모르는 속성은 해석하지 않고 그대로 든다.

use std::collections::HashSet;
use std::ops::Range;

use super::{ColumnShape, DefaultShape, EditScope, KeptAttributes, ShapeValue};
use crate::catalog::{ColumnKey, Nullability};
use crate::sql_check::SqlDialect;
use crate::sql_check::create_table_items;
use crate::sql_check::lexer::{Token, TokenKind};

/// 속성이 시작하는 단어. 이 앞까지가 타입이고, 속성의 값은 다음 속성 앞까지다.
const ATTRIBUTES: [&str; 14] = [
    "NOT",
    "NULL",
    "DEFAULT",
    "AUTO_INCREMENT",
    "COMMENT",
    "ON",
    "GENERATED",
    "AS",
    "CHECK",
    "INVISIBLE",
    "COLUMN_FORMAT",
    "STORAGE",
    "WITHOUT",
    "REF_SYSTEM_ID",
];

/// `create`(`SHOW CREATE TABLE`의 글)의 열. 글의 모양을 모르면 `None`이다.
#[must_use]
pub fn shown_columns(create: &str) -> Option<Vec<ColumnShape>> {
    let items = create_table_items(create, SqlDialect::MySql)?;
    // 열의 이름만 줄의 처음에 따옴표로 온다. 키와 제약은 단어로 시작한다.
    let (columns, others): (Vec<_>, Vec<_>) = items.iter().partition(|item| {
        item.first()
            .and_then(|name| unquoted(create, name))
            .is_some()
    });
    let primary: HashSet<String> = others
        .iter()
        .find(|item| {
            item.first()
                .is_some_and(|word| word.is_word(create, "PRIMARY"))
        })
        .into_iter()
        .flat_map(|item| item.iter().filter_map(|token| unquoted(create, token)))
        .collect();
    columns
        .into_iter()
        .map(|item| Definition { sql: create, item }.read(&primary))
        .collect()
}

/// 따옴표로 감싼 이름. 서버가 `ANSI_QUOTES`면 큰따옴표를 쓴다.
fn unquoted(sql: &str, token: &Token) -> Option<String> {
    let text = &sql[token.span.clone()];
    let quote = text.chars().next().filter(|ch| matches!(ch, '`' | '"'))?;
    let body = text.strip_prefix(quote)?.strip_suffix(quote)?;
    Some(body.replace(&format!("{quote}{quote}"), &quote.to_string()))
}

/// 열 정의 한 줄.
struct Definition<'a> {
    sql: &'a str,
    item: &'a [Token],
}

impl<'a> Definition<'a> {
    fn read(&self, primary: &HashSet<String>) -> Option<ColumnShape> {
        let name = unquoted(self.sql, self.item.first()?)?;
        let type_end = self.next_attribute(1);
        let mut shape = ColumnShape {
            key: if primary.contains(&name) {
                ColumnKey::Primary
            } else {
                ColumnKey::Plain
            },
            name: name.into(),
            type_text: self.text(1..type_end)?.into(),
            nullability: Nullability::Nullable,
            value: ShapeValue::Given(None),
            comment: None,
            kept: KeptAttributes::default(),
            scope: EditScope::Whole,
        };
        let mut kept: Vec<&str> = Vec::new();
        let mut at = type_end;
        while at < self.item.len() {
            let word = |word: &str| self.item[at].is_word(self.sql, word);
            // 속성 이름 뒤의 첫 토큰은 무엇이든 값이다(`DEFAULT NULL`, `ON UPDATE`). `INVISIBLE`에는 값이 없다.
            let value = if word("INVISIBLE") { 1 } else { 2 };
            let end = self.next_attribute(at + value).max(at + 1);
            if word("NOT") {
                shape.nullability = Nullability::NotNull;
                at += 2;
                continue;
            }
            if word("NULL") {
                at += 1;
                continue;
            }
            if word("AUTO_INCREMENT") {
                shape.value = ShapeValue::AutoNumber;
                at += 1;
                continue;
            }
            if word("DEFAULT") {
                let text = self.text(at + 1..end)?;
                if !text.eq_ignore_ascii_case("NULL") {
                    shape.value = ShapeValue::Given(Some(DefaultShape {
                        text: text.into(),
                        constraint: None,
                    }));
                }
            } else if word("COMMENT") {
                shape.comment = Some(self.string(at + 1)?.into());
            } else if word("GENERATED") || word("AS") {
                shape.value = ShapeValue::Computed;
                shape.scope = EditScope::NameOnly;
                // `GENERATED ALWAYS AS (…) VIRTUAL`의 `AS`도 속성의 단어라 괄호 뒤까지 건너뛴다.
                at = self.after_group(at)?;
                continue;
            } else if word("CHECK") {
                shape.kept.check = self.text(at..end)?.into();
            } else if self.item[at].kind == TokenKind::ExecutableComment {
                let close = self.after_comment(at);
                kept.push(self.text(at..close)?);
                at = close;
                continue;
            } else {
                kept.push(self.text(at..end)?);
            }
            at = end;
        }
        shape.kept.attributes = kept.join(" ").into();
        Some(shape)
    }

    fn text(&self, range: Range<usize>) -> Option<&'a str> {
        let tokens = self.item.get(range)?;
        let (first, last) = (tokens.first()?, tokens.last()?);
        Some(&self.sql[first.span.start..last.span.end])
    }

    /// `from`이나 그 뒤에서 괄호 밖의 속성이 시작하는 자리. 없으면 끝이다.
    fn next_attribute(&self, from: usize) -> usize {
        let mut depth = 0_usize;
        for (ix, token) in self.item.iter().enumerate().skip(from) {
            match token.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => depth = depth.saturating_sub(1),
                TokenKind::ExecutableComment if depth == 0 && !self.belongs_to_type(ix) => {
                    return ix;
                }
                _ if depth == 0 && ATTRIBUTES.iter().any(|word| token.is_word(self.sql, word)) => {
                    return ix;
                }
                _ => {}
            }
        }
        self.item.len()
    }

    /// `MariaDB`의 압축 표시(`/*M!100301 COMPRESSED*/`)는 타입 바로 뒤에만 쓸 수 있다. 닫는 표시도 여기에 든다.
    fn belongs_to_type(&self, ix: usize) -> bool {
        let opening = |ix: usize| {
            self.item
                .get(ix)
                .is_some_and(|token| self.sql[token.span.clone()].starts_with("/*M!"))
        };
        opening(ix) || (ix >= 2 && opening(ix - 2))
    }

    /// `from` 뒤의 첫 괄호 묶음과 저장 방식(`VIRTUAL` 등)의 다음 자리.
    fn after_group(&self, from: usize) -> Option<usize> {
        let mut depth = 0_usize;
        for (ix, token) in self.item.iter().enumerate().skip(from) {
            match token.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(self.next_attribute(ix + 1));
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// 실행 주석의 닫는 표시 다음 자리.
    fn after_comment(&self, open: usize) -> usize {
        self.item
            .iter()
            .enumerate()
            .skip(open + 1)
            .find(|(_, token)| token.kind == TokenKind::ExecutableComment)
            .map_or(self.item.len(), |(ix, _)| ix + 1)
    }

    /// 따옴표를 떼고 이스케이프를 푼 글.
    fn string(&self, at: usize) -> Option<String> {
        let TokenKind::Str { body } = &self.item.get(at)?.kind else {
            return None;
        };
        let mut out = String::with_capacity(body.len());
        let mut chars = self.sql[body.clone()].chars();
        while let Some(ch) = chars.next() {
            match ch {
                // 안의 따옴표는 둘로 적는다.
                '\'' => {
                    chars.next();
                    out.push('\'');
                }
                '\\' => out.push(match chars.next()? {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    '0' => '\0',
                    'Z' => '\u{1a}',
                    other => other,
                }),
                ch => out.push(ch),
            }
        }
        Some(out)
    }
}
