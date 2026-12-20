//! T-SQL(SQL Server)의 문장 나누기와 판별(#76).
//!
//! T-SQL은 실행 단위가 배치다. 배치는 `GO` 줄로 나누고([`TokenKind::Separator`]), 안의 문장 끝에는 대개 `;`를 쓰지
//! 않는다. 커서가 있는 문장만 실행하려면 배치도 나눠야 하므로 `;`와, 문장을 시작하는 예약어 앞의 빈 줄에서 나눈다.
//! 나눈 문장은 하나씩 배치로 보낸다. 나누면 뜻이 달라지는 곳은 한 문장으로 묶는다.
//!
//! - `BEGIN … END`, `BEGIN TRY … END CATCH`, `IF … ELSE …`
//! - `CREATE`·`ALTER` `PROCEDURE`·`FUNCTION`·`TRIGGER`·`VIEW`: 서버가 배치 끝까지 본문으로 읽는다.
//! - 변수와 커서: 선언한 문장부터 그 이름을 마지막으로 쓰는 문장까지. 변수는 배치를 넘지 못한다.
//! - `RETURN`: 그 문장부터 배치 끝까지. 나누면 `IF … RETURN` 보호 장치 뒤의 문장이 실행된다. `GOTO`가 있으면 배치 전체다.
//!
//! `@@ROWCOUNT`·`@@ERROR`·`SCOPE_IDENTITY()`·임시 테이블·트랜잭션·`SET` 설정은 세션에 남아 나눠도 같다.
//!
//! 문장을 시작하는 예약어([`Lead`])를 찾는 일은 나누기와 판별이 같이 쓴다. `;` 없이 이어 쓴 문장도 하나씩 판별한다.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use super::lexer::{Token, TokenKind, identifier_name};
use super::{
    Found, RiskKind, SqlDialect, Statement, find_risks, is_read_only_sql, lifts_read_only,
};

/// 문장을 시작하는 예약어(바이트 순서). `WITH`는 앞 문장이 끝난 자리에서만 문장을 시작해 따로 본다.
const STARTERS: [&str; 45] = [
    "ALTER",
    "BACKUP",
    "BEGIN",
    "BREAK",
    "BULK",
    "CHECKPOINT",
    "CLOSE",
    "COMMIT",
    "CONTINUE",
    "CREATE",
    "DBCC",
    "DEALLOCATE",
    "DECLARE",
    "DELETE",
    "DENY",
    "DROP",
    "EXEC",
    "EXECUTE",
    "FETCH",
    "GOTO",
    "GRANT",
    "IF",
    "INSERT",
    "KILL",
    "MERGE",
    "OPEN",
    "PRINT",
    "RAISERROR",
    "READTEXT",
    "RECONFIGURE",
    "RESTORE",
    "RETURN",
    "REVERT",
    "REVOKE",
    "ROLLBACK",
    "SAVE",
    "SELECT",
    "SET",
    "SHUTDOWN",
    "TRUNCATE",
    "UPDATE",
    "UPDATETEXT",
    "USE",
    "WAITFOR",
    "WHILE",
];

/// 잃을 작업이 없는 문장의 첫 예약어. `SELECT`는 `INTO`가 없을 때, `EXEC`는 [`READ_PROCEDURES`]일 때만 읽기다.
const READ_LEADS: [&str; 16] = [
    "BREAK",
    "CLOSE",
    "CONTINUE",
    "DEALLOCATE",
    "DECLARE",
    "FETCH",
    "GOTO",
    "IF",
    "OPEN",
    "PRINT",
    "RETURN",
    "SET",
    "USE",
    "WAITFOR",
    "WHILE",
    "WITH",
];

/// `BEGIN` 뒤에 오면 블록이 아니라 문장인 단어(`BEGIN TRAN`, Service Broker).
const BEGIN_STATEMENTS: [&str; 5] = [
    "TRAN",
    "TRANSACTION",
    "DISTRIBUTED",
    "DIALOG",
    "CONVERSATION",
];

/// `CREATE`·`ALTER` 뒤에 오면 배치 끝까지 본문인 객체.
pub(super) const MODULES: [&str; 7] = [
    "PROC",
    "PROCEDURE",
    "FUNCTION",
    "TRIGGER",
    "VIEW",
    "RULE",
    "DEFAULT",
];

/// `DROP` 뒤에서 객체 종류로 보는 단어. `ALTER … DROP` 뒤에 오면 새 문장이다.
const DROP_KINDS: [&str; 43] = [
    "AGGREGATE",
    "ASSEMBLY",
    "ASYMMETRIC",
    "AVAILABILITY",
    "BROKER",
    "CERTIFICATE",
    "CONTRACT",
    "CREDENTIAL",
    "DATABASE",
    "DEFAULT",
    "ENDPOINT",
    "EVENT",
    "EXTERNAL",
    "FULLTEXT",
    "FUNCTION",
    "INDEX",
    "KEY",
    "LOGIN",
    "MASTER",
    "MESSAGE",
    "PARTITION",
    "PROC",
    "PROCEDURE",
    "QUEUE",
    "RESOURCE",
    "ROLE",
    "ROUTE",
    "RULE",
    "SCHEMA",
    "SEARCH",
    "SECURITY",
    "SEQUENCE",
    "SERVER",
    "SERVICE",
    "STATISTICS",
    "SYMMETRIC",
    "SYNONYM",
    "TABLE",
    "TRIGGER",
    "TYPE",
    "USER",
    "VIEW",
    "XML",
];

/// 데이터를 바꾸지도 트랜잭션을 끝내지도 않는 시스템 프로시저(소문자, 바이트 순서). 읽기 전용 연결에서 부를 수 있다.
/// SQL Server 2022에서 본문에 `ROLLBACK`이 없음을 확인했다(2026-12-19).
const READ_PROCEDURES: [&str; 40] = [
    "sp_column_privileges",
    "sp_columns",
    "sp_columns_ex",
    "sp_databases",
    "sp_datatype_info",
    "sp_depends",
    "sp_describe_first_result_set",
    "sp_describe_undeclared_parameters",
    "sp_fkeys",
    "sp_help",
    "sp_helpconstraint",
    "sp_helpdb",
    "sp_helpfile",
    "sp_helpfilegroup",
    "sp_helpindex",
    "sp_helplanguage",
    "sp_helplogins",
    "sp_helprole",
    "sp_helprolemember",
    "sp_helpserver",
    "sp_helpsort",
    "sp_helpsrvrole",
    "sp_helpsrvrolemember",
    "sp_helpstats",
    "sp_helptext",
    "sp_helptrigger",
    "sp_helpuser",
    "sp_linkedservers",
    "sp_lock",
    "sp_pkeys",
    "sp_server_info",
    "sp_spaceused",
    "sp_special_columns",
    "sp_sproc_columns",
    "sp_statistics",
    "sp_stored_procedures",
    "sp_table_privileges",
    "sp_tables",
    "sp_who",
    "sp_who2",
];

/// 문장을 시작하는 예약어 하나.
#[derive(Debug, Clone, Copy)]
struct Lead {
    /// 토큰 위치.
    at: usize,
    /// 예약어(대문자).
    word: &'static str,
}

/// 배치 하나를 훑은 결과.
#[derive(Debug, Default)]
struct Scan {
    leads: Vec<Lead>,
    /// 문장을 나눌 수 있는 자리. 뒤 문장의 첫 토큰 위치이고 오름차순이다.
    breaks: Vec<usize>,
    /// 배치 끝까지 본문인 `CREATE`·`ALTER`의 위치.
    module: Option<usize>,
}

/// 열려 있는 `BEGIN`이나 `CASE`. 둘 다 `END`가 닫는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Block,
    Case,
}

/// 지금 문장이 뒤에 오는 예약어를 자기 것으로 삼키는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Absorbs {
    Nothing,
    /// `INSERT … SELECT`·`INSERT … EXEC` 하나. `VALUES`가 나오면 끝난다.
    InsertSource,
    /// `UPDATE … SET` 하나.
    UpdateSet,
    /// `ALTER … DROP COLUMN`, `ALTER COLUMN`, `ALTER DATABASE … SET`.
    AlterAction {
        database: bool,
    },
    /// `GRANT SELECT, UPDATE ON … TO …`: `TO`나 `FROM`까지 모두.
    Permissions,
    /// `BULK INSERT`
    BulkInsert,
    /// `WITH x AS (…)` 뒤의 본문 문장 하나. 본문도 [`Lead`]이지만 앞에서 나누지 않는다.
    WithMain,
}

/// 배치 하나(구분 줄이 없는 토큰들)를 보내는 단위로 나눈 토큰 범위들.
pub(super) fn batch_ranges(sql: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let scan = scan(sql, tokens);
    let mut units: Vec<Range<usize>> = Vec::with_capacity(scan.breaks.len() + 1);
    let mut start = 0;
    for &end in scan.breaks.iter().chain([&tokens.len()]) {
        let unit = trim_semicolons(tokens, start..end);
        if !unit.is_empty() {
            units.push(unit);
        }
        start = end;
    }
    let last_of = joined_until(sql, tokens, &scan, &units);
    let mut out = Vec::with_capacity(units.len());
    let mut unit = 0;
    while unit < units.len() {
        let mut last = last_of[unit];
        let mut seen = unit;
        while seen < last {
            seen += 1;
            last = last.max(last_of[seen]);
        }
        let mut range = units[unit].start..units[last].end;
        // `MERGE`는 `;`로 끝나야 한다(에러 10713).
        let leads_before = scan.leads.partition_point(|lead| lead.at < range.end);
        let last_lead = scan.leads[..leads_before].last();
        if scan.module.is_none()
            && last_lead.is_some_and(|lead| lead.word == "MERGE")
            && tokens
                .get(range.end)
                .is_some_and(|token| token.kind == TokenKind::Semicolon)
        {
            range.end += 1;
        }
        out.push(range);
        unit = last + 1;
    }
    out
}

/// 범위 앞뒤의 `;`를 뺀다.
fn trim_semicolons(tokens: &[Token], range: Range<usize>) -> Range<usize> {
    let is_semicolon = |index: &usize| tokens[*index].kind == TokenKind::Semicolon;
    let start = range.start + range.clone().take_while(is_semicolon).count();
    let end = range.end - (start..range.end).rev().take_while(is_semicolon).count();
    start..end
}

/// 문장마다, 함께 보내야 하는 마지막 문장의 번호(묶을 것이 없으면 자기 번호).
fn joined_until(sql: &str, tokens: &[Token], scan: &Scan, units: &[Range<usize>]) -> Vec<usize> {
    let mut until: Vec<usize> = (0..units.len()).collect();
    let Some(last) = units.len().checked_sub(1) else {
        return until;
    };
    // 이름마다 마지막으로 선언한 문장. 같은 이름을 다시 선언하면 거기서 새로 묶는다.
    let mut declared: HashMap<String, usize> = HashMap::new();
    let mut leads = scan.leads.iter().peekable();
    let mut lead = "";
    let mut unit = 0;
    for index in 0..scan.module.unwrap_or(tokens.len()) {
        while unit < last && units[unit].end <= index {
            unit += 1;
        }
        if let Some(next) = leads.next_if(|next| next.at == index) {
            lead = next.word;
            match lead {
                "RETURN" => until[unit] = last,
                "GOTO" => until[0] = last,
                "DECLARE" => {
                    let end = leads.peek().map_or(tokens.len(), |next| next.at);
                    for name in declared_names(sql, tokens, index + 1..end) {
                        declared.insert(name, unit);
                    }
                }
                _ => {}
            }
            continue;
        }
        if let Some(name) = used_name(sql, tokens, index, lead)
            && let Some(&from) = declared.get(&name)
        {
            until[from] = until[from].max(unit);
        }
    }
    until
}

/// `DECLARE` 뒤(`range`, 다음 문장 앞까지)에서 선언한 변수나 커서 이름들(소문자). 변수는 쉼표로 여러 개를 선언한다.
fn declared_names(sql: &str, tokens: &[Token], range: Range<usize>) -> Vec<String> {
    let tokens = &tokens[range];
    let Some(first) = tokens.first() else {
        return Vec::new();
    };
    if first.is_name() {
        return vec![cursor_key(sql, first)];
    }
    let mut names = Vec::new();
    let mut parens = 0_usize;
    let mut expects_name = true;
    for token in tokens {
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = parens.saturating_sub(1),
            TokenKind::Semicolon if parens == 0 => break,
            TokenKind::Comma if parens == 0 => {
                expects_name = true;
                continue;
            }
            TokenKind::Other if expects_name && is_variable(sql, token) => {
                names.push(sql[token.span.clone()].to_lowercase());
            }
            _ => {}
        }
        expects_name = false;
    }
    names
}

/// `index`의 토큰이 변수나 커서를 쓰는 자리면 그 이름(소문자). `EXEC p @id = 1`의 `@id`는 매개변수 이름이라 아니다.
fn used_name(sql: &str, tokens: &[Token], index: usize, lead: &str) -> Option<String> {
    let token = &tokens[index];
    let previous = index.checked_sub(1).map(|at| &tokens[at]);
    if is_variable(sql, token) {
        let assigned = tokens
            .get(index + 1)
            .is_some_and(|next| &sql[next.span.clone()] == "=");
        let returns = previous.is_some_and(|p| p.is_word(sql, "EXEC") || p.is_word(sql, "EXECUTE"));
        let parameter = matches!(lead, "EXEC" | "EXECUTE") && assigned && !returns;
        return (!parameter).then(|| sql[token.span.clone()].to_lowercase());
    }
    let cursor_place = previous.is_some_and(|p| {
        ["OPEN", "CLOSE", "DEALLOCATE", "GLOBAL", "OF", "FETCH"]
            .iter()
            .any(|word| p.is_word(sql, word))
            || (lead == "FETCH" && p.is_word(sql, "FROM"))
    });
    (cursor_place && token.is_name()).then(|| cursor_key(sql, token))
}

fn is_variable(sql: &str, token: &Token) -> bool {
    let text = &sql[token.span.clone()];
    token.kind == TokenKind::Other && text.starts_with('@') && !text.starts_with("@@")
}

fn cursor_key(sql: &str, token: &Token) -> String {
    identifier_name(sql, token, SqlDialect::SqlServer).to_lowercase()
}

/// 자동완성이 문장을 가르는 자리: 문장을 시작하는 예약어의 토큰 위치(오름차순).
///
/// 실행([`batch_ranges`])과 달리 빈 줄이 없어도 가르고 블록과 프로시저 본문 안도 가른다. 앞 문장의 별칭이 뒤 문장의
/// 후보에 섞이지 않게 하려는 것이라 좁게 볼수록 낫다. `WITH x AS (…)`와 본문, `INSERT … SELECT`는 한 문장이다.
///
/// 가른 자리마다 처음부터 다시 훑는다. 그래서 어느 자리부터 나눠도 글 전체를 나눈 것과 같다. 예약어가 문장을
/// 시작하는지는 뒤 토큰 [`START_LOOKAHEAD`]개까지만 보고 안다.
pub(crate) fn statement_starts(sql: &str, tokens: &[Token]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut scanner = Scanner::new(sql, tokens);
    let mut parens = 0_usize;
    for (index, token) in tokens.iter().enumerate() {
        let was_fresh = std::mem::replace(&mut scanner.fresh, false);
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = parens.saturating_sub(1),
            TokenKind::Semicolon | TokenKind::Separator => {
                scanner = Scanner::new(sql, tokens);
                parens = 0;
            }
            TokenKind::Word if parens == 0 && scanner.reads(index) => {
                let main_of_with = scanner.absorbs == Absorbs::WithMain;
                if !scanner.block_word(index, was_fresh) {
                    scanner.lead(index, was_fresh || names_cte(sql, tokens, index));
                }
                let lead = scanner.out.leads.last().copied();
                if let Some(lead) = lead.filter(|lead| lead.at == index && !main_of_with) {
                    starts.push(index);
                    scanner = Scanner::new(sql, tokens);
                    scanner.fresh = false;
                    scanner.open_statement(index, lead.word);
                }
            }
            _ => {}
        }
    }
    starts
}

/// [`statement_starts`]가 예약어 뒤에서 보는 토큰 수(`CREATE OR ALTER VIEW`, `WITH x AS (`).
pub(crate) const START_LOOKAHEAD: usize = 3;

/// `index`의 `WITH`가 CTE를 정의하는지(`WITH x AS (`, `WITH x (a, b) AS`). 테이블 힌트(`WITH (NOLOCK)`)나
/// `WITH EXECUTE AS OWNER`는 아니다.
fn names_cte(sql: &str, tokens: &[Token], index: usize) -> bool {
    let kind = |index: usize| tokens.get(index).map(|token| token.kind.clone());
    tokens[index].is_word(sql, "WITH")
        && tokens.get(index + 1).is_some_and(Token::is_name)
        && (kind(index + 2) == Some(TokenKind::LParen)
            || (tokens
                .get(index + 2)
                .is_some_and(|token| token.is_word(sql, "AS"))
                && kind(index + 3) == Some(TokenKind::LParen)))
}

/// 배치의 토큰들을 훑어 문장을 시작하는 예약어와 나눌 수 있는 자리를 찾는다. 괄호 안은 보지 않는다.
fn scan(sql: &str, tokens: &[Token]) -> Scan {
    let mut scanner = Scanner::new(sql, tokens);
    let mut parens = 0_usize;
    for (index, token) in tokens.iter().enumerate() {
        let was_fresh = std::mem::replace(&mut scanner.fresh, false);
        match token.kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => parens = parens.saturating_sub(1),
            TokenKind::Semicolon if parens == 0 => scanner.semicolon(index),
            TokenKind::Word
                if parens == 0 && scanner.reads(index) && !scanner.block_word(index, was_fresh) =>
            {
                scanner.lead(index, was_fresh);
                if scanner.out.module.is_some() {
                    break;
                }
            }
            _ => {}
        }
    }
    scanner.out
}

/// [`STARTERS`]에서 가장 긴 예약어의 길이(`RECONFIGURE`).
pub(crate) const LONGEST_STARTER: usize = 11;

/// `text`가 [`STARTERS`]의 예약어면 그 예약어. 단어마다 부르므로 하나씩 견주지 않는다.
fn starter(text: &str) -> Option<&'static str> {
    let mut upper = [0; LONGEST_STARTER];
    let upper = upper.get_mut(..text.len())?;
    upper.copy_from_slice(text.as_bytes());
    upper.make_ascii_uppercase();
    STARTERS
        .binary_search_by(|word| word.as_bytes().cmp(upper))
        .ok()
        .map(|at| STARTERS[at])
}

/// [`scan`]이 훑으며 들고 있는 것.
struct Scanner<'a> {
    sql: &'a str,
    tokens: &'a [Token],
    out: Scan,
    open: Vec<Open>,
    absorbs: Absorbs,
    /// `IF`·`WHILE`의 조건이나 `ELSE` 뒤라, 다음 문장이 그 본문이다.
    expects_body: bool,
    /// 앞 문장이 끝난 것이 확실한 자리(배치 처음, `;`·`BEGIN`·`ELSE` 뒤). `WITH`는 여기서만 문장을 시작한다.
    fresh: bool,
}

impl<'a> Scanner<'a> {
    fn new(sql: &'a str, tokens: &'a [Token]) -> Self {
        Self {
            sql,
            tokens,
            out: Scan::default(),
            open: Vec::new(),
            absorbs: Absorbs::Nothing,
            expects_body: false,
            fresh: true,
        }
    }

    /// `index`의 낱말을 예약어로 읽는지. `.` 뒤의 낱말은 이름이다.
    fn reads(&self, index: usize) -> bool {
        index == 0 || self.tokens[index - 1].kind != TokenKind::Dot
    }

    fn is(&self, index: usize, word: &str) -> bool {
        self.tokens
            .get(index)
            .is_some_and(|token| token.is_word(self.sql, word))
    }

    fn semicolon(&mut self, index: usize) {
        // 닫히지 않은 `CASE`는 문법 오류다. 뒤 문장까지 묶지 않는다.
        while self.open.last() == Some(&Open::Case) {
            self.open.pop();
        }
        self.absorbs = Absorbs::Nothing;
        self.expects_body = false;
        self.fresh = true;
        if self.open.is_empty() && !self.is(index + 1, "ELSE") {
            self.out.breaks.push(index + 1);
        }
    }

    /// 블록을 열고 닫는 낱말(`CASE`, `TRY`·`CATCH`, `ELSE`, `END`)이면 처리하고 `true`.
    fn block_word(&mut self, index: usize, was_fresh: bool) -> bool {
        if self.is(index, "CASE") {
            self.open.push(Open::Case);
        } else if was_fresh && (self.is(index, "TRY") || self.is(index, "CATCH")) {
            self.fresh = true;
        } else if self.is(index, "ELSE") {
            if self.open.last() != Some(&Open::Case) {
                self.absorbs = Absorbs::Nothing;
                self.expects_body = true;
                self.fresh = true;
            }
        } else if self.is(index, "END") && !self.is(index + 1, "CONVERSATION") {
            if self.open.pop() == Some(Open::Block) {
                self.absorbs = Absorbs::Nothing;
                self.expects_body = false;
            }
        } else {
            return false;
        }
        true
    }

    /// 문장을 시작하는 예약어면 기록하고, 앞에 빈 줄이 있으면 나눌 자리로 둔다.
    fn lead(&mut self, index: usize, was_fresh: bool) {
        match self.absorbs {
            Absorbs::InsertSource if self.is(index, "VALUES") => self.absorbs = Absorbs::Nothing,
            Absorbs::Permissions if self.is(index, "TO") || self.is(index, "FROM") => {
                self.absorbs = Absorbs::Nothing;
            }
            _ => {}
        }
        let word = if self.is(index, "WITH") {
            was_fresh.then_some("WITH")
        } else {
            starter(&self.sql[self.tokens[index].span.clone()])
        };
        let Some(word) = word else {
            return;
        };
        if continues_previous(self.sql, self.tokens, index, word) {
            return;
        }
        let with_main = self.absorbs == Absorbs::WithMain;
        if !with_main && takes(self.sql, self.tokens, index, word, &mut self.absorbs) {
            return;
        }
        let is_body = std::mem::replace(&mut self.expects_body, false);
        let complete = !with_main && !is_body && !self.open.contains(&Open::Block);
        // `;` 바로 뒤의 빈 줄이면 이미 나눈 자리다.
        if complete
            && index > 0
            && blank_line_before(self.sql, self.tokens, index)
            && self.out.breaks.last() != Some(&index)
        {
            self.out.breaks.push(index);
        }
        self.out.leads.push(Lead { at: index, word });
        self.absorbs = Absorbs::Nothing;
        self.open_statement(index, word);
    }

    /// 방금 시작한 문장이 무엇을 이어 갖는지.
    fn open_statement(&mut self, index: usize, word: &str) {
        match word {
            "BEGIN" if !BEGIN_STATEMENTS.iter().any(|next| self.is(index + 1, next)) => {
                self.open.push(Open::Block);
                self.fresh = true;
            }
            "IF" | "WHILE" => self.expects_body = true,
            "INSERT" => self.absorbs = Absorbs::InsertSource,
            "UPDATE" => self.absorbs = Absorbs::UpdateSet,
            "BULK" => self.absorbs = Absorbs::BulkInsert,
            "GRANT" | "DENY" | "REVOKE" => self.absorbs = Absorbs::Permissions,
            "WITH" => self.absorbs = Absorbs::WithMain,
            "CREATE" | "ALTER" if module_kind(self.sql, self.tokens, index) => {
                self.out.module = Some(index);
            }
            "ALTER" => {
                self.absorbs = Absorbs::AlterAction {
                    database: self.is(index + 1, "DATABASE"),
                };
            }
            _ => {}
        }
    }
}

/// 문장이 배치 끝까지 본문인 객체를 만들거나 고치는지.
pub(crate) fn creates_module(sql: &str, statement: &[Token]) -> bool {
    statement
        .first()
        .is_some_and(|token| token.is_word(sql, "CREATE") || token.is_word(sql, "ALTER"))
        && module_kind(sql, statement, 0)
}

/// `index`의 `CREATE`·`ALTER`가 배치 끝까지 본문인 객체를 만드는지.
fn module_kind(sql: &str, tokens: &[Token], index: usize) -> bool {
    let is = |index: usize, word: &str| tokens.get(index).is_some_and(|t| t.is_word(sql, word));
    let kind = if is(index + 1, "OR") && is(index + 2, "ALTER") {
        index + 3
    } else {
        index + 1
    };
    MODULES.iter().any(|word| is(kind, word))
}

/// 예약어가 문장의 시작이 아니라 앞 글에 이어지는 자리인지. 앞뒤 낱말만으로 안다.
fn continues_previous(sql: &str, tokens: &[Token], index: usize, word: &str) -> bool {
    let is = |index: usize, word: &str| tokens.get(index).is_some_and(|t| t.is_word(sql, word));
    let before = |back: usize, words: &[&str]| {
        index
            .checked_sub(back)
            .is_some_and(|at| words.iter().any(|word| is(at, word)))
    };
    match word {
        // `UNION ALL SELECT`, `CURSOR FOR SELECT`, `CREATE TABLE … AS SELECT`
        "SELECT" => {
            before(1, &["UNION", "EXCEPT", "INTERSECT", "FOR", "AS"])
                || (before(1, &["ALL"]) && before(2, &["UNION"]))
        }
        // `MERGE … THEN UPDATE`, 외래 키 `ON DELETE CASCADE`, 커서 `FOR UPDATE`
        "UPDATE" | "DELETE" | "INSERT" => {
            before(1, &["THEN", "FOR"])
                || (before(1, &["ON"])
                    && ["CASCADE", "NO", "SET"]
                        .iter()
                        .any(|next| is(index + 1, next)))
        }
        // `MERGE … UPDATE SET`, `ON DELETE SET NULL`
        "SET" => before(1, &["UPDATE", "DELETE"]),
        // `OFFSET 10 ROWS FETCH NEXT 5 ROWS ONLY`
        "FETCH" => before(1, &["ROW", "ROWS"]),
        // `DROP TABLE IF EXISTS t`. `IF EXISTS (SELECT …)`은 문장이다.
        "IF" => {
            is(index + 1, "EXISTS")
                && tokens
                    .get(index + 2)
                    .is_none_or(|token| token.kind != TokenKind::LParen)
        }
        "ALTER" => before(1, &["OR"]),
        // 조인 힌트 `INNER MERGE JOIN`
        "MERGE" => is(index + 1, "JOIN"),
        // `WITH EXECUTE AS OWNER`
        "EXEC" | "EXECUTE" => before(1, &["WITH"]),
        _ => false,
    }
}

/// 지금 문장이 예약어를 삼키는지. 삼키면 상태를 바꾼다.
fn takes(sql: &str, tokens: &[Token], index: usize, word: &str, absorbs: &mut Absorbs) -> bool {
    let next = tokens.get(index + 1);
    let next_is = |word: &str| next.is_some_and(|token| token.is_word(sql, word));
    match *absorbs {
        Absorbs::InsertSource if matches!(word, "SELECT" | "EXEC" | "EXECUTE") => {
            *absorbs = Absorbs::Nothing;
            true
        }
        Absorbs::UpdateSet if word == "SET" => {
            *absorbs = Absorbs::Nothing;
            true
        }
        Absorbs::BulkInsert if word == "INSERT" => {
            *absorbs = Absorbs::Nothing;
            true
        }
        Absorbs::Permissions => true,
        Absorbs::AlterAction { database } => {
            let taken = match word {
                "DROP" => !DROP_KINDS.iter().any(|kind| next_is(kind)),
                "ALTER" => next_is("COLUMN"),
                "SET" => database || next.is_some_and(|token| token.kind == TokenKind::LParen),
                _ => false,
            };
            if taken {
                *absorbs = Absorbs::Nothing;
            }
            taken
        }
        _ => false,
    }
}

/// `index`의 토큰 앞에 빈 줄이 있는지. `END TRY` 뒤의 `BEGIN CATCH`는 이어지는 글이라 빈 줄로 보지 않는다.
fn blank_line_before(sql: &str, tokens: &[Token], index: usize) -> bool {
    if index >= 2 && tokens[index - 1].is_word(sql, "TRY") && tokens[index - 2].is_word(sql, "END")
    {
        return false;
    }
    let gap = &sql[tokens[index - 1].span.end..tokens[index].span.start];
    let mut lines = gap.split('\n');
    // 첫 조각은 앞 토큰이 있는 줄이고 마지막 조각은 이 토큰이 있는 줄이다.
    lines.next();
    lines.next_back();
    lines.any(|line| line.trim().is_empty())
}

/// 문장 하나의 위험한 곳들. `;` 없이 이어 쓴 문장도 하나씩 본다.
pub(super) fn risks(statement: &Statement<'_>) -> Vec<Found> {
    let tokens = statement.tokens;
    let scan = scan(statement.sql, tokens);
    let mut found: Vec<Found> = extents(statement, &scan)
        .filter_map(|(lead, end)| risk_at(statement, lead, end))
        .collect();
    if calls_procedure(statement.sql, tokens) {
        let end = scan.leads.first().map_or(tokens.len(), |lead| lead.at);
        found.extend(executed_risk(statement, 0, end));
    }
    // `INSERT … SELECT … FROM (DELETE FROM t OUTPUT …) AS d`.
    let nested = (1..scan.module.unwrap_or(tokens.len())).filter_map(|at| {
        let word = ["UPDATE", "DELETE"]
            .into_iter()
            .find(|word| statement.is(at, word))?;
        (tokens[at - 1].kind == TokenKind::LParen)
            .then(|| risk_at(statement, Lead { at, word }, statement.close[at - 1]))
            .flatten()
    });
    found.extend(nested);
    found.sort_by_key(|found| found.at);
    found
}

/// 문장을 시작하는 예약어마다 그 문장의 끝(다음 예약어나 `;` 앞). 본문이 있는 `CREATE PROCEDURE` 등은 빼므로 본문은
/// 판별하지 않는다(만들 뿐 실행하지 않는다).
fn extents<'a>(
    statement: &'a Statement<'_>,
    scan: &'a Scan,
) -> impl Iterator<Item = (Lead, usize)> + 'a {
    scan.leads.iter().enumerate().filter_map(|(index, &lead)| {
        if scan.module == Some(lead.at) {
            return None;
        }
        let next = scan
            .leads
            .get(index + 1)
            .map_or(statement.tokens.len(), |next| next.at);
        let end = statement
            .same_depth(lead.at, next)
            .find(|&at| statement.tokens[at].kind == TokenKind::Semicolon)
            .unwrap_or(next);
        Some((lead, end))
    })
}

fn risk_at(statement: &Statement<'_>, lead: Lead, end: usize) -> Option<Found> {
    let start = lead.at;
    let found = |kind, at: usize, target| Found {
        kind,
        at: statement.byte_at(at),
        target,
    };
    // `TOP (10) PERCENT`
    let after_top = |from: usize| {
        if !statement.is(from, "TOP") {
            return from;
        }
        let after = match statement.tokens.get(from + 1).map(|token| &token.kind) {
            Some(TokenKind::LParen) => statement.close[from + 1] + 1,
            _ => from + 2,
        };
        after + usize::from(statement.is(after, "PERCENT"))
    };
    match lead.word {
        "UPDATE" | "DELETE" => {
            if statement.is(start + 1, "STATISTICS")
                || statement
                    .same_depth(start + 1, end)
                    .any(|index| statement.is(index, "WHERE"))
            {
                return None;
            }
            let name = after_top(start + 1);
            Some(if lead.word == "UPDATE" {
                found(RiskKind::UpdateWithoutWhere, start, statement.name_at(name))
            } else {
                let name = name + usize::from(statement.is(name, "FROM"));
                found(RiskKind::DeleteWithoutWhere, start, statement.name_at(name))
            })
        }
        "TRUNCATE" => Some(found(
            RiskKind::Truncate,
            start,
            statement.name_after_skipping(start + 1, &["TABLE"]),
        )),
        "DROP" => {
            let kinds = (start + 1..end)
                .take_while(|&index| {
                    statement.is_any(index, &DROP_KINDS)
                        || statement.is_any(index, &["IF", "EXISTS"])
                })
                .count();
            let target = (kinds > 0)
                .then(|| statement.name_at(start + 1 + kinds))
                .flatten();
            Some(found(RiskKind::Drop, start, target))
        }
        "ALTER" if statement.is(start + 1, "TABLE") => {
            let drop = statement
                .same_depth(start + 2, end)
                .find(|&index| statement.is(index, "DROP"))?;
            // `DROP COLUMN a`, `DROP CONSTRAINT c, COLUMN a`
            statement
                .same_depth(drop + 1, end)
                .any(|index| statement.is(index, "COLUMN"))
                .then(|| found(RiskKind::DropColumn, drop, statement.name_at(start + 2)))
        }
        "EXEC" | "EXECUTE" => executed_risk(statement, start + 1, end),
        _ => None,
    }
}

/// `EXEC`가 실행하는 문자열 안의 첫 위험. `target`과 `end`는 [`executed`]와 같다.
fn executed_risk(statement: &Statement<'_>, target: usize, end: usize) -> Option<Found> {
    let run = executed(statement, target, end);
    run.literals.into_iter().find_map(|body| {
        let raw = &statement.sql[body.clone()];
        find_risks(&unescaped(raw), SqlDialect::SqlServer)
            .into_iter()
            .next()
            .map(|risk| Found {
                kind: risk.kind,
                at: body.start + raw_offset(raw, risk.at),
                target: risk.target,
            })
    })
}

/// `EXEC` 없이 프로시저를 부르는 글인지. 서버는 배치의 첫 문장이 이름으로 시작하면 프로시저로 읽는다(`sp_help 't'`).
pub(super) fn calls_procedure(sql: &str, tokens: &[Token]) -> bool {
    let Some(first) = tokens.first().filter(|first| first.is_name()) else {
        return false;
    };
    let statement = first.kind == TokenKind::Word
        && (starter(&sql[first.span.clone()]).is_some()
            || ["END", "THROW", "WITH"]
                .iter()
                .any(|word| first.is_word(sql, word)));
    let label = tokens
        .get(1)
        .is_some_and(|next| &sql[next.span.clone()] == ":");
    !statement && !label
}

/// 문자열 안쪽 글(`raw`)이 뜻하는 글. 겹친 `''`는 `'` 하나다.
fn unescaped(raw: &str) -> Cow<'_, str> {
    if raw.contains("''") {
        Cow::Owned(raw.replace("''", "'"))
    } else {
        Cow::Borrowed(raw)
    }
}

/// [`unescaped`] 글의 바이트 위치 `at`이 원래 글 `raw`에서 있는 자리.
fn raw_offset(raw: &str, at: usize) -> usize {
    let bytes = raw.as_bytes();
    let mut offset = 0;
    for _ in 0..at {
        offset += if bytes[offset..].starts_with(b"''") {
            2
        } else {
            1
        };
    }
    offset
}

/// `EXEC`가 실행하는 것.
struct Executed {
    /// 실행할 SQL 문자열의 안쪽 범위(`EXEC ('…')`, `sp_executesql N'…'`).
    literals: Vec<Range<usize>>,
    /// 문장만 보고 무엇을 실행하는지 다 아는지. 변수에 든 SQL, 이어 붙인 글, 다른 서버에서 실행하는 것, 시스템 프로시저와
    /// 이름만 같을 수 있는 다른 스키마의 프로시저는 모른다.
    known: bool,
    /// 부르는 프로시저의 마지막 이름(소문자). 문자열을 실행하면 `None`이다.
    procedure: Option<String>,
}

/// 서버가 문자열 리터럴을 쓴 그대로 읽는지. `\`와 줄바꿈이 이어지면 둘을 지우고, `N`이 없으면 DB의 코드 페이지로 바꾸며
/// 없는 글자를 비슷한 글자로 만든다(켈빈 기호 U+212A가 `K`가 된다). 그러면 보이는 글과 실행되는 글이 다르다.
fn reads_verbatim(sql: &str, literal: &Token, body: &Range<usize>) -> bool {
    let text = &sql[body.clone()];
    let national = sql[literal.span.clone()].starts_with(['N', 'n']);
    !text.contains("\\\n") && !text.contains("\\\r\n") && (national || text.is_ascii())
}

/// `EXEC`가 실행하는 것을 읽는다. `target`은 `EXEC` 다음 토큰이고 `end`는 그 문장의 끝이다.
fn executed(statement: &Statement<'_>, target: usize, end: usize) -> Executed {
    let (sql, tokens) = (statement.sql, statement.tokens);
    let kind = |index: usize| {
        (index < end)
            .then(|| tokens.get(index).map(|token| &token.kind))
            .flatten()
    };
    let text = |index: usize| tokens.get(index).map(|token| statement.text(token));
    let verbatim = |index: usize| {
        tokens.get(index).is_some_and(|token| match &token.kind {
            TokenKind::Str { body } => reads_verbatim(sql, token, body),
            _ => false,
        })
    };
    let mut name = target;
    if kind(name) == Some(&TokenKind::LParen) {
        let close = statement.close[name].min(end);
        let literals: Vec<Range<usize>> = tokens[name + 1..close]
            .iter()
            .filter_map(|token| match &token.kind {
                TokenKind::Str { body } => Some(body.clone()),
                _ => None,
            })
            .collect();
        // 뒤에 `AT 서버`나 `AS LOGIN = … AT 서버`가 올 수 있다.
        let known =
            close == name + 2 && verbatim(name + 1) && !statement.is_any(close + 1, &["AT", "AS"]);
        return Executed {
            literals,
            known,
            procedure: None,
        };
    }
    // `EXEC @rc = p`
    if tokens
        .get(name)
        .is_some_and(|token| is_variable(sql, token))
        && text(name + 1) == Some("=")
    {
        name += 2;
    }
    // `master..sp_who`처럼 가운데를 비울 수 있다.
    let mut parts = 1;
    while kind(name + 1) == Some(&TokenKind::Dot) {
        parts += 1;
        name += 1;
        if kind(name + 1) != Some(&TokenKind::Dot) {
            name += 1;
        }
    }
    let procedure = tokens
        .get(name)
        .filter(|token| name < end && token.is_name())
        .map(|token| identifier_name(sql, token, SqlDialect::SqlServer).to_lowercase());
    // 이름만 쓰거나 `sys`·`dbo`로 쓰면 서버가 시스템 프로시저를 먼저 찾는다.
    let system = parts == 1
        || name.checked_sub(2).is_some_and(|at| {
            tokens[at].kind == TokenKind::Dot
                || ["sys", "dbo"].contains(
                    &&*identifier_name(sql, &tokens[at], SqlDialect::SqlServer).to_lowercase(),
                )
        });
    let mut literals = Vec::new();
    // 네 부분 이름은 다른 서버에서 실행한다.
    let mut known = procedure.is_some() && parts < 4 && system;
    if procedure.as_deref() == Some("sp_executesql") {
        // `sp_executesql N'…', …`, `sp_executesql @stmt = N'…'`. 서버는 이름과 상관없이 첫 인자를 실행한다.
        let named = text(name + 2) == Some("=");
        let first = if named { name + 3 } else { name + 1 };
        if let Some(TokenKind::Str { body }) = kind(first) {
            literals.push(body.clone());
        }
        let statement_named = ["@stmt", "@statement"]
            .iter()
            .any(|stmt| text(name + 1).is_some_and(|text| text.eq_ignore_ascii_case(stmt)));
        known &= verbatim(first) && (!named || statement_named);
    }
    Executed {
        literals,
        known,
        procedure,
    }
}

impl Executed {
    /// 실행하는 것이 조회뿐임을 아는지. `reads`는 문자열 안의 SQL을 판별한다. `sql`은 전체 글이다.
    fn only_reads(&self, sql: &str, reads: impl Fn(&str) -> bool) -> bool {
        let procedure = self.procedure.as_deref().is_none_or(|name| {
            name == "sp_executesql" || READ_PROCEDURES.binary_search(&name).is_ok()
        });
        self.known
            && procedure
            && self
                .literals
                .iter()
                .all(|body| reads(&unescaped(&sql[body.clone()])))
    }
}

/// 읽기 문장인지. 예약어로 시작하지 않는 문장(`EXEC` 없이 부른 프로시저)은 쓰기로 본다.
pub(super) fn is_read(statement: &Statement<'_>) -> bool {
    let scan = scan(statement.sql, statement.tokens);
    if scan.module.is_some() || scan.leads.first().is_none_or(|lead| lead.at != 0) {
        return false;
    }
    if (0..statement.tokens.len()).any(|index| writes_elsewhere(statement, index)) {
        return false;
    }
    extents(statement, &scan).all(|(lead, end)| match lead.word {
        "SELECT" => !statement
            .same_depth(lead.at + 1, end)
            .any(|index| statement.is(index, "INTO")),
        "BEGIN" => !statement.is_any(lead.at + 1, &BEGIN_STATEMENTS),
        "EXEC" | "EXECUTE" => executed(statement, lead.at + 1, end)
            .only_reads(statement.sql, |body| {
                is_read_only_sql(body, SqlDialect::SqlServer)
            }),
        word => READ_LEADS.contains(&word),
    })
}

/// `index`가 다른 서버에 글을 그대로 보내는 `OPENQUERY`·`OPENROWSET`이고 그 글이 조회인지 모르는지. 그 서버는 이
/// 연결의 트랜잭션 밖에서 실행하므로 쓰기를 막지 못한다(글 안에서 `COMMIT`하면 남는다).
fn writes_elsewhere(statement: &Statement<'_>, index: usize) -> bool {
    let tokens = statement.tokens;
    if !statement.is_any(index, &["OPENQUERY", "OPENROWSET"])
        || tokens
            .get(index + 1)
            .is_none_or(|next| next.kind != TokenKind::LParen)
        // `OPENROWSET(BULK '파일', …)`
        || statement.is(index + 2, "BULK")
    {
        return false;
    }
    let last = &tokens[statement.close[index + 1].min(tokens.len()) - 1];
    match &last.kind {
        TokenKind::Str { body } => {
            !reads_verbatim(statement.sql, last, body)
                || !is_read_only_sql(
                    &unescaped(&statement.sql[body.clone()]),
                    SqlDialect::SqlServer,
                )
        }
        // `OPENROWSET(…, DB.스키마.테이블)`은 조회다. 큰따옴표는 `QUOTED_IDENTIFIER`를 끄면 글이 된다.
        _ => statement.is(index, "OPENQUERY") || statement.text(last).starts_with('"'),
    }
}

/// 읽기 전용 연결에서 막을 문장인지. 드라이버는 배치마다 머리글로 트랜잭션을 커밋할 수 없는 상태로 만들어 서버가 쓰기를
/// 거절하게 한다. 빠져나가는 길은 셋이다.
/// - `ROLLBACK`. 안에서 `ROLLBACK`을 할지 모르는 프로시저도 막는다. `CATCH`에서 `ROLLBACK`한 뒤 에러 표에 쓰는 모양이 흔하다.
/// - `SET NOEXEC ON`·`SET FMTONLY ON`. 다음 배치의 머리글이 실행되지 않는다.
/// - 다른 서버에 보내는 글([`writes_elsewhere`]).
pub(super) fn lifts(statement: &Statement<'_>) -> bool {
    let (sql, tokens) = (statement.sql, statement.tokens);
    let only_reads = |target: usize| {
        executed(statement, target, tokens.len())
            .only_reads(sql, |body| !lifts_read_only(body, SqlDialect::SqlServer))
    };
    if calls_procedure(sql, tokens) && !only_reads(0) {
        return true;
    }
    (0..tokens.len()).any(|index| {
        if statement.is_any(index, &["ROLLBACK", "NOEXEC", "FMTONLY"])
            || writes_elsewhere(statement, index)
        {
            return true;
        }
        if !statement.is_any(index, &["EXEC", "EXECUTE"]) {
            return false;
        }
        // `GRANT EXECUTE ON`, `EXECUTE AS USER`
        let runs = tokens.get(index + 1).is_some_and(|next| {
            next.kind != TokenKind::Comma
                && !["ON", "TO", "AS"]
                    .iter()
                    .any(|word| next.is_word(sql, word))
        });
        runs && !only_reads(index + 1)
    })
}

#[cfg(test)]
mod tests {
    use super::{READ_PROCEDURES, STARTERS, starter};

    #[test]
    fn every_starter_is_found() {
        for word in STARTERS {
            assert_eq!(starter(word), Some(word));
            assert_eq!(starter(&word.to_ascii_lowercase()), Some(word));
        }
        assert_eq!(starter("RECONFIGURES"), None);
        assert_eq!(starter("SEL"), None);
        assert!(READ_PROCEDURES.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
