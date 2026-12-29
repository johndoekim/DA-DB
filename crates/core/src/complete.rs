//! 에디터 자동완성의 판단 로직. I/O가 없는 순수 함수다.
//!
//! 커서 자리의 맥락([`completion_site`]), 무엇을 후보로 낼지(키워드, 별칭), 후보를 거르고 줄 세우는 규칙을 둔다.
//! 이름(스키마, 관계, 열)은 화면이 스키마 트리에서 모아 같은 규칙으로 거른다.

mod builtins;
mod keywords;
mod name;
mod scope;
mod site;
mod statement_index;

pub use name::{ExpectedObject, NameSite, NameTarget, ObjectName, name_at};
pub use statement_index::{CursorStatement, StatementIndex};

use std::borrow::Cow;
use std::cmp::Ordering;
use std::ops::Range;

use crate::ident::is_quoted_keyword;
use crate::sql_check::SqlDialect;

/// 커서 자리의 맥락. [`completion_site`]가 돌려준다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionSite {
    /// 바꿀 범위. 커서 바로 앞의 친 단어(`.` 뒤부터)이고 빈 범위일 수 있다. 바이트 범위다.
    pub typed: Range<usize>,
    /// 커서 자리의 종류
    pub place: Place,
    /// 커서에서 보이는 관계. 커서가 든 쿼리 블록부터 바깥으로, 블록 안에서는 나온 순서다. 안쪽 서브쿼리, 다른
    /// `UNION` 가지의 관계는 보이지 않는다. CTE 본문과 파생 테이블 안에서는 바깥 관계를 보지 않는다(`LATERAL`은 본다).
    /// [`Place::Star`]에서 한정자 없는 `*`면 커서 블록의 관계만이다.
    pub relations: Vec<RelationRef>,
    /// 키워드를 넣을 대소문자
    pub keyword_case: KeywordCase,
}

/// 키워드를 넣을 대소문자(#65 25-13). 친 단어에 대문자가 있으면 대문자다. 아니면 커서 앞의 가장 가까운 절·연산자
/// 키워드(`SELECT`, `FROM`, `AND` 등. 리터럴·타입·함수 키워드는 보지 않는다)를 따른다. 그것도 없으면(문장 맨 앞)
/// 친 단어가 소문자일 때 소문자다. 기본은 대문자다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeywordCase {
    /// 대문자(`SELECT`)
    #[default]
    Upper,
    /// 소문자(`select`)
    Lower,
}

impl KeywordCase {
    /// `keyword`(대문자)를 이 대소문자로 쓴다.
    #[must_use]
    pub fn apply(self, keyword: &str) -> Cow<'_, str> {
        match self {
            Self::Upper => Cow::Borrowed(keyword),
            Self::Lower => Cow::Owned(keyword.to_ascii_lowercase()),
        }
    }
}

/// 키워드 대소문자 설정(#84). 내장 함수·타입 이름도 따른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeywordCaseMode {
    /// 맥락을 따른다([`KeywordCase`]의 규칙).
    #[default]
    Auto,
    /// 늘 대문자
    Upper,
    /// 늘 소문자
    Lower,
}

impl KeywordCaseMode {
    /// 맥락이 정한 대소문자(`auto`)에 이 설정을 적용한다.
    #[must_use]
    pub fn resolve(self, auto: KeywordCase) -> KeywordCase {
        self.fixed().unwrap_or(auto)
    }

    /// 맥락과 상관없이 정해진 대소문자. SQL 정리(#162)는 정해졌을 때만 바꾼다.
    #[must_use]
    pub fn fixed(self) -> Option<KeywordCase> {
        match self {
            Self::Auto => None,
            Self::Upper => Some(KeywordCase::Upper),
            Self::Lower => Some(KeywordCase::Lower),
        }
    }
}

/// 커서 자리의 종류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// 후보를 내지 않는다. 문자열·주석·따옴표 식별자 안이거나 숫자를 치는 중이다.
    Nothing,
    /// 관계 이름이 오는 자리(`FROM`, `JOIN`, `UPDATE`, `INTO`, `TABLE`, `FROM` 목록의 쉼표 뒤).
    Relation(RelationPlace),
    /// `이름.` 뒤. `path`는 점 앞의 이름(1~2개, 서버가 읽는 이름)이다. `relation`은 그 이름들이 관계 자리에 있을 때 그
    /// 종류다(`FROM 스키마.`).
    Member {
        /// 점 앞의 이름. 앞에서부터다.
        path: Vec<Box<str>>,
        /// 이름들이 관계 자리에 있으면 그 종류
        relation: Option<RelationPlace>,
    },
    /// `FROM`·`JOIN` 관계 이름 바로 뒤나 그 뒤의 `AS` 뒤. 별칭을 치는 자리라, 글자를 칠 때 저절로 띄우면 별칭 뒤의
    /// Enter가 후보를 넣는다(`FROM users u` + Enter → `users users`). 요청할 때(Ctrl+Space)만 [`Place::General`]처럼
    /// 후보를 낸다.
    RelationAlias,
    /// `SELECT`·`RETURNING` 목록의 `AS` 뒤(열 별칭 자리). [`Place::RelationAlias`]처럼 글자를 칠 때 저절로 띄우지
    /// 않는다(`SELECT 1 AS x` + Enter가 키워드를 넣지 않게, #65 25-10). 요청할 때만 [`Place::General`]처럼 후보를 낸다.
    /// `CAST(… AS 타입)`과 `WITH c AS`는 아니다.
    ColumnAlias,
    /// `SELECT`·`RETURNING` 목록의 `*`나 `[스키마.]이름.*` 바로 뒤(#65 25-12). 요청할 때(Ctrl+Space) 열 목록으로
    /// 펼치는 후보 하나를 낸다. 바꿀 범위(`typed`)는 `*`나 `이름.*`다.
    Star {
        /// `이름.*`의 이름(서버가 읽는 이름)
        qualifier: Option<Box<str>>,
        /// 커서 블록의 `FROM` 항목을 다 읽었는지. 함수(`FROM f(…)`), 별칭 없는 서브쿼리, `NATURAL`·`USING` 조인이 있으면
        /// 서버의 `*`와 같은 목록을 만들 수 없다.
        sources: StarSources,
    },
    /// 타입 이름이 오는 자리(#84). `::` 뒤(PostgreSQL 방언), `CAST(… AS` 뒤, `CREATE TABLE 이름 (`의 열 이름 뒤,
    /// `ALTER TABLE … ADD [COLUMN] [IF NOT EXISTS] 이름` 뒤, `ALTER [COLUMN] 이름 [SET DATA] TYPE` 뒤. 타입 낱말을
    /// 하나 친 뒤(`int ` 다음)는 [`Place::General`]이다. 자리마다 쓸 수 있는 타입이 달라 종류를 든다.
    Type(TypeSlot),
    /// 그 밖. 키워드와 문장의 관계에 딸린 이름이 온다.
    General,
}

/// 타입 자리의 종류(#84). 서버가 받는 타입이 다르다(PostgreSQL `SERIAL`은 열 정의에만, MySQL `CAST`는 몇 가지만).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeSlot {
    /// 열 정의: `CREATE TABLE … (이름`, `ADD [COLUMN] 이름`.
    Column,
    /// 값을 바꾸는 자리: `::`, `CAST(… AS`, `ALTER … TYPE`.
    Conversion,
}

/// `*` 펼치기 자리의 `FROM` 항목을 다 읽었는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarSources {
    /// 모두 관계로 읽었다.
    Known,
    /// 읽지 못한 항목(함수, 별칭 없는 서브쿼리)이나 `NATURAL`·`USING` 조인이 있다.
    Unknown,
}

/// 관계 자리의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationPlace {
    /// 넣을 때 별칭을 붙인다(`FROM`, `JOIN`).
    WithAlias,
    /// 별칭을 붙이지 않는다(`UPDATE`, `INTO`, `TABLE`).
    Plain,
}

/// 문장에 나온 관계 하나. 이름은 서버가 읽는 이름이다(PostgreSQL 방언은 따옴표 없는 이름을 소문자로 바꾸고, MySQL·SQLite
/// 방언은 그대로 둔다). 트리 이름과는 [`same_name`]으로 비교한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationRef {
    /// 쓴 데이터베이스(T-SQL `DB.스키마.이름`). 자동완성은 보지 않고 지금 데이터베이스에서 찾는다.
    pub database: Option<Box<str>>,
    /// 쓴 스키마. 없으면 서버가 `search_path`로 찾는다.
    pub schema: Option<Box<str>>,
    /// 관계 이름. 파생 테이블은 그 별칭이다.
    pub name: Box<str>,
    /// 별칭
    pub alias: Option<Box<str>>,
    /// 열을 어디서 찾는지
    pub source: RelationSource,
    /// 문장에서 읽는 관계인지 쓰는 대상인지
    pub role: RelationRole,
}

/// 관계가 문장에서 맡는 몫(#65 최종 검토).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationRole {
    /// 읽는 관계(`FROM`, `JOIN`, `UPDATE`)
    Source,
    /// 쓰는 대상(`INSERT INTO`, `SELECT … INTO`, `CREATE TABLE … AS`). `*` 펼치기에 넣지 않는다.
    Target,
}

/// 관계의 열을 어디서 찾는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelationSource {
    /// 스키마 트리에서 찾는 관계(테이블, 뷰 등)
    Catalog,
    /// 문장 안에서 만든 관계(CTE, `FROM (…) 별칭`). 트리에서 찾지 않는다. 같은 이름의 테이블을 가린다.
    Derived(DerivedColumns),
}

/// CTE나 파생 테이블의 열. 그 `SELECT` 목록에서 뽑는다(#65 25-14).
///
/// 열 목록(`WITH c(a, b)`, `AS v(a, b)`)이 있으면 그것이다. 아니면 항목마다 `AS` 별칭, 별칭, 열 참조의 마지막
/// 이름이다. `*`와 `t.*`는 그 자리에 그 관계의 모든 열이 온다. 서버가 내는 순서다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedColumns {
    /// CTE인지 파생 테이블인지
    pub kind: DerivedKind,
    /// 열. 서버가 내는 순서다.
    pub columns: Vec<DerivedColumn>,
    /// 열을 다 아는지. 별칭 없는 식(`count(*)`), 읽지 못한 `*`가 있으면 모르는 열이 있다.
    pub completeness: Completeness,
}

/// CTE와 파생 테이블.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerivedKind {
    /// `WITH 이름 AS (…)`
    Cte,
    /// `FROM (…) 별칭`
    Subquery,
}

/// 파생 관계의 열 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DerivedColumn {
    /// 이름을 아는 열
    Name(Box<str>),
    /// 이 트리 관계의 모든 열(`*`, `t.*`). 중첩된 파생 관계는 그 열을 펼쳐 넣는다.
    AllOf(RelationRef),
}

/// 열을 다 아는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completeness {
    /// 모든 열의 이름을 안다.
    Complete,
    /// 이름을 모르는 열이 있다. `*` 펼치기에 쓰지 않는다.
    Partial,
}

/// `cursor`(바이트) 자리의 맥락을 판정한다.
///
/// 커서 앞의 마지막 `;`와 커서 뒤의 첫 `;` 사이를 커서의 문장으로 본다(문자열·주석 안의 `;`는 세지 않는다). 커서가
/// 글자 경계가 아니거나 `sql` 밖이면 [`Place::Nothing`]이다.
#[must_use]
pub fn completion_site(sql: &str, cursor: usize, dialect: SqlDialect) -> CompletionSite {
    site::completion_site(sql, cursor, dialect)
}

/// 관계에 붙일 별칭. 이름을 `_`로 나눈 낱말마다 첫 글자를 소문자로 잇는다(`order_items` → `oi`). 영문이 아닌
/// 글자는 그대로 쓰고, 글자(한글 포함)로 시작하지 않는 낱말(`2024`)은 건너뛴다. 숫자로 시작하는 별칭은 따옴표 없이는
/// 식별자가 아니기 때문이다(#65 25-6). 비면 `t`다.
///
/// `taken`(대소문자 무시)이나 예약어와 겹치면 `2`부터 번호를 붙여 처음 비는 것을 쓴다(`o2`). `taken`에는 문장의
/// 별칭과 관계 이름을 넣는다.
#[must_use]
pub fn suggest_alias(relation: &str, taken: &[&str], dialect: SqlDialect) -> String {
    let mut base: String = relation
        .split('_')
        .filter_map(|part| part.chars().next())
        .filter(|first| first.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    if base.is_empty() {
        base.push('t');
    }
    let free = |alias: &str| {
        !is_quoted_keyword(alias, dialect)
            && !taken.iter().any(|name| name.eq_ignore_ascii_case(alias))
    };
    if free(&base) {
        return base;
    }
    // `taken`은 유한하고 예약어는 숫자로 끝나지 않으므로 몇 번 안에 빈 별칭이 나온다.
    let mut number = 2_usize;
    loop {
        let alias = format!("{base}{number}");
        if free(&alias) {
            return alias;
        }
        number += 1;
    }
}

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
    /// 이름을 다 친 템플릿(#178)
    Typed,
    /// 스키마, 관계, 별칭, 열
    Name,
    /// SQL 키워드
    Keyword,
}

/// 내장 함수의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    /// 일반 함수
    Scalar,
    /// 집계 함수(`count`, `sum`). 창 함수로도 쓸 수 있다.
    Aggregate,
    /// 창 함수(`row_number`, `lag`). `OVER`와 함께 쓴다.
    Window,
}

/// 자동완성 후보로 내는 내장 함수 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinFunction {
    /// 이름. 대문자다. 이름의 대소문자를 가리는 `ClickHouse`는 서버의 이름 그대로다.
    pub name: &'static str,
    /// 종류
    pub kind: FunctionKind,
}

/// 자동완성 후보로 내는 내장 함수(#84). 이름은 대문자이고(`ClickHouse`는 서버의 이름 그대로) 바이트 순서로 정렬되어 있다. DB마다 자주 쓰는 것을 고른
/// 목록이고, 드라이버 통합 테스트가 서버에 있는지 확인한다.
#[must_use]
pub fn builtin_functions(dialect: SqlDialect) -> &'static [BuiltinFunction] {
    match dialect {
        SqlDialect::Postgres => builtins::POSTGRES_FUNCTIONS,
        SqlDialect::MySql => builtins::MYSQL_FUNCTIONS,
        SqlDialect::Sqlite => builtins::SQLITE_FUNCTIONS,
        SqlDialect::SqlServer => builtins::SQLSERVER_FUNCTIONS,
        SqlDialect::ClickHouse => builtins::CLICKHOUSE_FUNCTIONS,
        SqlDialect::DuckDb => builtins::DUCKDB_FUNCTIONS,
    }
}

/// 내장 함수나 타입의 `name`을 에디터에 넣을 글. 키워드처럼 `case`를 따른다. `ClickHouse`는 이름의 대소문자를 가려 목록에 적힌
/// 그대로다.
#[must_use]
pub fn builtin_name(name: &str, case: KeywordCase, dialect: SqlDialect) -> Cow<'_, str> {
    match dialect {
        SqlDialect::ClickHouse => Cow::Borrowed(name),
        SqlDialect::Postgres
        | SqlDialect::MySql
        | SqlDialect::Sqlite
        | SqlDialect::SqlServer
        | SqlDialect::DuckDb => case.apply(name),
    }
}

/// 타입 자리([`Place::Type`]) `slot`에 내는 내장 타입(#84). 대문자이고(`ClickHouse`는 서버의 이름 그대로) 바이트 순서로 정렬되어 있다. 여러 낱말
/// 타입(`DOUBLE PRECISION`)은 낱말 사이에 공백 하나를 둔다. 드라이버 통합 테스트가 그 자리에서 서버가 받는지
/// 확인한다.
pub fn builtin_types(dialect: SqlDialect, slot: TypeSlot) -> impl Iterator<Item = &'static str> {
    let (list, column_only): (&'static [&'static str], &'static [&'static str]) =
        match (dialect, slot) {
            (SqlDialect::Postgres, TypeSlot::Column) => (builtins::POSTGRES_TYPES, &[]),
            (SqlDialect::Postgres, TypeSlot::Conversion) => (
                builtins::POSTGRES_TYPES,
                builtins::POSTGRES_COLUMN_ONLY_TYPES,
            ),
            (SqlDialect::MySql, TypeSlot::Column) => (builtins::MYSQL_TYPES, &[]),
            (SqlDialect::MySql, TypeSlot::Conversion) => (builtins::MYSQL_CAST_TYPES, &[]),
            (SqlDialect::Sqlite, _) => (builtins::SQLITE_TYPES, &[]),
            (SqlDialect::SqlServer, _) => (builtins::SQLSERVER_TYPES, &[]),
            (SqlDialect::ClickHouse, _) => (builtins::CLICKHOUSE_TYPES, &[]),
            (SqlDialect::DuckDb, _) => (builtins::DUCKDB_TYPES, &[]),
        };
    list.iter()
        .copied()
        .filter(move |name| !column_only.contains(name))
}

/// 타입 자리 `slot`에서 타입을 빼고 다음 낱말을 써도 되는지(#84). SQLite 방언은 열 타입이 없어도 되어 열 이름 뒤에
/// 열 제약(`PRIMARY KEY`, `NOT NULL`)이 바로 올 수 있다. 그러면 타입과 함께 키워드도 낸다.
#[must_use]
pub fn type_may_be_omitted(dialect: SqlDialect, slot: TypeSlot) -> bool {
    dialect == SqlDialect::Sqlite && slot == TypeSlot::Column
}

/// 키워드 목록에 있지만 함수로만 쓰는 이름인지(#84, `COALESCE`, `EXTRACT`). 내장 함수를 내는 자리에서는 이 키워드를
/// 내지 않고 함수(`이름(`)만 낸다. `LEFT`·`REPLACE`처럼 키워드로도 쓰는 이름은 아니다.
#[must_use]
pub fn is_function_keyword(dialect: SqlDialect, keyword: &str) -> bool {
    let list = match dialect {
        SqlDialect::Postgres => builtins::POSTGRES_FUNCTION_KEYWORDS,
        SqlDialect::MySql => builtins::MYSQL_FUNCTION_KEYWORDS,
        SqlDialect::Sqlite => builtins::SQLITE_FUNCTION_KEYWORDS,
        SqlDialect::SqlServer => builtins::SQLSERVER_FUNCTION_KEYWORDS,
        SqlDialect::ClickHouse => builtins::CLICKHOUSE_FUNCTION_KEYWORDS,
        SqlDialect::DuckDb => builtins::DUCKDB_FUNCTION_KEYWORDS,
    };
    list.binary_search(&keyword).is_ok()
}

/// 자동완성 후보로 내는 키워드. 대문자이고 바이트 순서로 정렬되어 있다.
#[must_use]
pub fn completion_keywords(dialect: SqlDialect) -> &'static [&'static str] {
    match dialect {
        SqlDialect::Postgres => keywords::COMPLETION_KEYWORDS,
        SqlDialect::MySql => keywords::MYSQL_COMPLETION_KEYWORDS,
        SqlDialect::Sqlite => keywords::SQLITE_COMPLETION_KEYWORDS,
        SqlDialect::SqlServer => keywords::SQLSERVER_COMPLETION_KEYWORDS,
        SqlDialect::ClickHouse => keywords::CLICKHOUSE_COMPLETION_KEYWORDS,
        SqlDialect::DuckDb => keywords::DUCKDB_COMPLETION_KEYWORDS,
    }
}

/// 자동완성 맥락이 준 이름(서버가 읽는 이름)과 트리의 이름이 같은 대상을 가리키는지.
///
/// PostgreSQL 방언은 맥락이 이미 서버처럼 이름을 바꿔 주므로 글자가 같아야 한다. MySQL 방언은 열 이름이 대소문자를 가리지
/// 않고 테이블 이름은 서버 설정(`lower_case_table_names`)에 따라 다르므로 ASCII 대소문자를 가리지 않는다. `SQLite`와 `DuckDB`
/// 방언도 모든 이름에서 ASCII 대소문자를 가리지 않는다. SQL Server는 DB의 콜레이션을 따르는데 기본값은 가리지 않는다. `ClickHouse`는 모든
/// 이름의 대소문자를 가린다.
#[must_use]
pub fn same_name(name: &str, stored: &str, dialect: SqlDialect) -> bool {
    match dialect {
        SqlDialect::Postgres | SqlDialect::ClickHouse => name == stored,
        SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::SqlServer | SqlDialect::DuckDb => {
            name.eq_ignore_ascii_case(stored)
        }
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
