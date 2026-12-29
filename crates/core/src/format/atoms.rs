//! 문장 하나의 토큰과 주석을 차례대로 늘어놓고, 괄호와 `CASE … END`의 짝을 찾는다.

use std::ops::Range;

use super::FormatGap;
use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{Token, TokenKind};

/// 괄호와 `CASE`가 이보다 깊으면 정리하지 않는다. 배치가 재귀로 돈다.
const DEEPEST: usize = 100;

/// 앞뒤에 공백을 넣는 연산자. 긴 것이 앞이다.
const SPACED: [&str; 11] = [
    "<=>", "<=", ">=", "<>", "!=", "||", ":=", "=>", "=", "<", ">",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Word,
    Quoted,
    Str,
    Open,
    Close,
    Comma,
    Dot,
    Semicolon,
    /// 연산자 글자 하나.
    Symbol,
    /// 숫자, `$1`, 실행 주석의 표시.
    Other,
    LineComment,
    BlockComment,
}

/// 앞 낱말과의 사이.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Gap {
    None,
    Space,
    Newline,
}

#[derive(Debug, Clone)]
pub(super) struct Atom {
    pub kind: Kind,
    pub span: Range<usize>,
    pub gap: Gap,
    /// 키워드일 수 있는 단어. `이름.단어`, `@단어`처럼 이름의 일부이면 아니다.
    pub key: bool,
    /// 여는 괄호와 `CASE`의 짝.
    pub mate: Option<usize>,
}

impl Atom {
    pub fn is_comment(&self) -> bool {
        matches!(self.kind, Kind::LineComment | Kind::BlockComment)
    }
}

/// `tokens`와 그 사이의 주석(`comments`)을 낱말로 늘어놓는다. 괄호의 짝이 맞지 않으면 [`FormatGap::Unreadable`]이다.
pub(super) fn atoms(
    sql: &str,
    tokens: &[Token],
    comments: &[Range<usize>],
    dialect: SqlDialect,
) -> Result<Vec<Atom>, FormatGap> {
    let mut atoms = merge(sql, tokens, comments, dialect);
    mark_keys(sql, &mut atoms);
    match_pairs(sql, &mut atoms)?;
    space_operators(sql, &mut atoms, dialect);
    Ok(atoms)
}

fn merge(sql: &str, tokens: &[Token], comments: &[Range<usize>], dialect: SqlDialect) -> Vec<Atom> {
    let mut comments = comments.iter().peekable();
    let mut atoms: Vec<Atom> = Vec::with_capacity(tokens.len() + comments.len());
    let mut push = |kind, span: Range<usize>| {
        let gap = match atoms
            .last()
            .map(|last: &Atom| &sql[last.span.end..span.start])
        {
            None | Some("") => Gap::None,
            Some(between) if between.contains(['\n', '\r']) => Gap::Newline,
            Some(_) => Gap::Space,
        };
        atoms.push(Atom {
            kind,
            span,
            gap,
            key: false,
            mate: None,
        });
    };
    for token in tokens {
        while let Some(comment) = comments.next_if(|comment| comment.start < token.span.start) {
            let kind = if sql[comment.clone()].starts_with("/*") {
                Kind::BlockComment
            } else {
                Kind::LineComment
            };
            push(kind, comment.clone());
        }
        push(
            kind_of(&sql[token.span.clone()], &token.kind, dialect),
            token.span.clone(),
        );
    }
    atoms
}

/// 둥근 괄호 말고 값을 묶는 괄호: (여는 것, 닫는 것).
fn brackets(dialect: SqlDialect) -> (&'static [&'static str], &'static [&'static str]) {
    match dialect {
        SqlDialect::Postgres => (&["["], &["]"]),
        SqlDialect::ClickHouse | SqlDialect::DuckDb => (&["[", "{"], &["]", "}"]),
        SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::SqlServer => (&[], &[]),
    }
}

fn kind_of(text: &str, kind: &TokenKind, dialect: SqlDialect) -> Kind {
    match kind {
        TokenKind::Word => Kind::Word,
        TokenKind::QuotedIdent => Kind::Quoted,
        TokenKind::Str { .. } => Kind::Str,
        TokenKind::LParen => Kind::Open,
        TokenKind::RParen => Kind::Close,
        TokenKind::Comma => Kind::Comma,
        TokenKind::Dot => Kind::Dot,
        TokenKind::Semicolon => Kind::Semicolon,
        // 배열과 첨자, ClickHouse의 맵과 DuckDB의 구조체(`{'a': 1}`), ClickHouse의 매개변수. 안의 쉼표가 바깥 목록을 가르지 않게 괄호로 본다.
        TokenKind::Other if brackets(dialect).0.contains(&text) => Kind::Open,
        TokenKind::Other if brackets(dialect).1.contains(&text) => Kind::Close,
        TokenKind::Other
            if text.len() == 1 && text.starts_with(|ch| "=<>!|+-*/%&^~@#?:".contains(ch)) =>
        {
            Kind::Symbol
        }
        TokenKind::Other | TokenKind::ExecutableComment | TokenKind::Separator => Kind::Other,
    }
}

fn mark_keys(sql: &str, atoms: &mut [Atom]) {
    for index in 0..atoms.len() {
        if atoms[index].kind != Kind::Word {
            continue;
        }
        let after_name = index.checked_sub(1).is_some_and(|before| {
            let before = &atoms[before];
            before.kind == Kind::Dot
                || (atoms[index].gap == Gap::None
                    && matches!(&sql[before.span.clone()], "@" | ":" | "#" | "$" | "?"))
        });
        let before_dot = atoms
            .get(index + 1)
            .is_some_and(|after| after.kind == Kind::Dot);
        atoms[index].key = !after_name && !before_dot;
    }
}

/// 짝을 찾는다. 짝이 없는 `CASE`와 `END`는 보통 단어로 둔다.
fn match_pairs(sql: &str, atoms: &mut [Atom]) -> Result<(), FormatGap> {
    let mut open: Vec<usize> = Vec::new();
    for index in 0..atoms.len() {
        let is =
            |word| atoms[index].key && sql[atoms[index].span.clone()].eq_ignore_ascii_case(word);
        match atoms[index].kind {
            Kind::Open => open.push(index),
            Kind::Word if is("CASE") => open.push(index),
            Kind::Word if is("END") => {
                if let Some(start) = open.pop_if(|start| atoms[*start].kind == Kind::Word) {
                    atoms[start].mate = Some(index);
                }
            }
            Kind::Close => {
                while open
                    .pop_if(|start| atoms[*start].kind == Kind::Word)
                    .is_some()
                {}
                let start = open.pop().ok_or(FormatGap::Unreadable)?;
                atoms[start].mate = Some(index);
            }
            _ => {}
        }
        if open.len() > DEEPEST {
            return Err(FormatGap::Unreadable);
        }
    }
    if open.iter().any(|start| atoms[*start].kind == Kind::Open) {
        return Err(FormatGap::Unreadable);
    }
    Ok(())
}

/// 붙여 쓴 비교 연산자의 앞뒤를 띄운다. 이어진 연산자 글자가 아는 모양일 때만이다. 모르는 연산자는 쓴 대로 둔다.
fn space_operators(sql: &str, atoms: &mut [Atom], dialect: SqlDialect) {
    let mut start = 0;
    while start < atoms.len() {
        let mut end = start + 1;
        if atoms[start].kind == Kind::Symbol {
            while end < atoms.len()
                && atoms[end].kind == Kind::Symbol
                && atoms[end].gap == Gap::None
            {
                end += 1;
            }
            let run = &sql[atoms[start].span.start..atoms[end - 1].span.end];
            let after_dot = start > 0 && atoms[start - 1].kind == Kind::Dot;
            if let Some(length) = spaced_operator(run, dialect).filter(|_| !after_dot) {
                atoms[start].gap = atoms[start].gap.max(Gap::Space);
                if let Some(next) = atoms.get_mut(start + length) {
                    next.gap = next.gap.max(Gap::Space);
                }
            }
        }
        start = end;
    }
}

/// `run`이 띄울 연산자로 시작하고 나머지가 없거나 값의 앞 글자(`=-1`, `=@이름`, `=?`)면 그 연산자의 길이.
///
/// `PostgreSQL`은 `=-`를 `=`와 `-`로 읽지만, `!`나 `|`가 든 연산자 뒤의 `-`는 한 연산자로 읽는다. `@`와 `?`도 `PostgreSQL`에서는
/// 연산자 글자다.
fn spaced_operator(run: &str, dialect: SqlDialect) -> Option<usize> {
    let operator = SPACED.iter().find(|operator| run.starts_with(**operator))?;
    let postgres = dialect == SqlDialect::Postgres;
    let rest = &run[operator.len()..];
    let splits = match rest {
        "" | ":" => true,
        "-" | "+" => !(postgres && operator.contains(['!', '|'])),
        "@" | "@@" | "?" => !postgres,
        _ => false,
    };
    splits.then_some(operator.len())
}
