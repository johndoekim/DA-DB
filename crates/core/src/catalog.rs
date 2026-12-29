//! DB 구조(스키마, 관계, 열과 함수·시퀀스·제약·인덱스·트리거)를 나타내는 타입. 드라이버가 카탈로그를 읽어 이 타입으로 넘기고, 화면은 이
//! 타입으로 스키마 트리를 그린다.
//!
//! 이름은 DB가 준 원래 이름이다. 따옴표를 붙이지 않는다. SQL에 넣을 때는
//! [`quote_identifier`](crate::quote_identifier)가 붙인다.

use crate::SqlDialect;
use crate::sql_check::lexer::{TokenKind, lex};

/// 스키마 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaInfo {
    /// 스키마 이름.
    pub name: Box<str>,
}

/// 스키마 안의 관계(테이블, 뷰 등) 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationInfo {
    /// 관계 이름.
    pub name: Box<str>,
    /// 관계 종류.
    pub kind: RelationKind,
}

/// 관계 종류. 파티션은 부모만 보이므로 따로 두지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RelationKind {
    /// 보통 테이블.
    Table,
    /// 파티션으로 나뉜 테이블(부모).
    PartitionedTable,
    /// 뷰.
    View,
    /// 구체화 뷰.
    MaterializedView,
    /// 외부 테이블.
    ForeignTable,
}

/// 관계의 열 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMeta {
    /// 열 이름.
    pub name: Box<str>,
    /// DB가 쓰는 타입 표기(예: PostgreSQL `character varying(255)`).
    pub type_name: Box<str>,
    /// NULL을 받는지.
    pub nullability: Nullability,
    /// 기본 키에 드는지.
    pub key: ColumnKey,
    /// 새 행의 값을 누가 정하는지.
    pub fill: ColumnFill,
}

/// 새 행에서 열의 값을 누가 정하는지(#157). 기본값 식이 있는 열은 값을 줄 수 있으므로 [`Self::Client`]다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnFill {
    /// 넣는 쪽이 준다.
    Client,
    /// 서버가 정한다: 자동 번호, 다른 열로 계산하는 열, 행 버전.
    Server,
}

impl ColumnFill {
    /// 서버가 정하는 열이면 [`Self::Server`].
    #[must_use]
    pub fn from_server(server: bool) -> Self {
        if server { Self::Server } else { Self::Client }
    }
}

/// 열이 NULL을 받는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nullability {
    /// NOT NULL 제약이 있다.
    NotNull,
    /// NULL을 받는다.
    Nullable,
}

/// 열이 기본 키에 드는지. 복합 기본 키면 그 열마다 `Primary`다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKey {
    /// 기본 키에 든다.
    Primary,
    /// 기본 키가 아니다.
    Plain,
}

/// 스키마나 관계 아래의 객체 묶음. 트리의 폴더 하나다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectGroup {
    /// 함수(집계·윈도 함수 포함). 스키마 아래.
    Functions,
    /// 프로시저. 스키마 아래.
    Procedures,
    /// 시퀀스. 스키마 아래.
    Sequences,
    /// 제약(기본 키, 고유, 외래 키, 검사, 배제). 관계 아래.
    Constraints,
    /// 인덱스. 관계 아래.
    Indexes,
    /// 트리거. 관계 아래.
    Triggers,
}

/// 묶음이 놓이는 높이.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupLevel {
    /// 스키마 바로 아래.
    Schema,
    /// 관계 바로 아래.
    Relation,
}

impl ObjectGroup {
    /// 이 묶음이 놓이는 높이.
    #[must_use]
    pub fn level(self) -> GroupLevel {
        match self {
            Self::Functions | Self::Procedures | Self::Sequences => GroupLevel::Schema,
            Self::Constraints | Self::Indexes | Self::Triggers => GroupLevel::Relation,
        }
    }
}

/// 묶음을 둘 부모. 관계는 종류마다 가질 수 있는 묶음이 다르다(뷰에는 인덱스가 없다 등).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupParent {
    /// 스키마.
    Schema,
    /// 이 종류의 관계.
    Relation(RelationKind),
}

/// 객체를 읽을 자리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectScope<'a> {
    /// 스키마 안(함수, 프로시저, 시퀀스).
    Schema(&'a str),
    /// 관계 안(제약, 인덱스, 트리거).
    Relation {
        /// 관계가 있는 스키마.
        schema: &'a str,
        /// 관계 이름.
        relation: &'a str,
    },
}

/// 객체 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    /// DB가 준 원래 이름. DB가 이름을 알려 주지 않는 객체(SQLite 제약)는 `None`이다.
    pub name: Option<Box<str>>,
    /// 종류별 정보.
    pub detail: ObjectDetail,
}

/// 객체 종류별 정보. 트리 행에 보일 만큼이다. 트리가 이름 없는 객체를 새로고침 앞뒤로 맞출 때 열쇠로 쓴다(`Hash`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ObjectDetail {
    /// 함수나 프로시저.
    Routine {
        /// 종류.
        kind: RoutineKind,
        /// 인자 표기(예: `integer, text`). 같은 이름으로 겹쳐 정의한 함수를 가른다. 인자가 없으면 빈 글자다.
        arguments: Box<str>,
    },
    /// 시퀀스.
    Sequence,
    /// 인덱스.
    Index {
        /// 기본 키·고유 여부.
        key: IndexKey,
        /// 인덱스의 열. 식 인덱스는 그 자리에 식 글자가 온다.
        columns: Box<[Box<str>]>,
    },
    /// 제약.
    Constraint {
        /// 종류.
        kind: ConstraintKind,
        /// 제약이 거는 열. 검사 제약처럼 DB가 열을 알려 주지 않으면 비어 있다.
        columns: Box<[Box<str>]>,
    },
    /// 트리거.
    Trigger {
        /// 언제 도는지.
        timing: TriggerTiming,
        /// 어떤 일에 도는지. `INSERT`, `UPDATE`, `DELETE`, `TRUNCATE` 순이다.
        events: Box<[TriggerEvent]>,
    },
}

impl ObjectDetail {
    /// 이 정보가 드는 묶음.
    #[must_use]
    pub fn group(&self) -> ObjectGroup {
        match self {
            Self::Routine {
                kind: RoutineKind::Procedure,
                ..
            } => ObjectGroup::Procedures,
            Self::Routine { .. } => ObjectGroup::Functions,
            Self::Sequence => ObjectGroup::Sequences,
            Self::Index { .. } => ObjectGroup::Indexes,
            Self::Constraint { .. } => ObjectGroup::Constraints,
            Self::Trigger { .. } => ObjectGroup::Triggers,
        }
    }
}

/// 함수·프로시저 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoutineKind {
    /// 보통 함수.
    Function,
    /// 집계 함수.
    Aggregate,
    /// 윈도 함수.
    Window,
    /// 프로시저.
    Procedure,
}

/// 인덱스가 키인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IndexKey {
    /// 기본 키 인덱스.
    Primary,
    /// 고유 인덱스.
    Unique,
    /// 고유하지 않다.
    Plain,
}

/// 제약 종류.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ConstraintKind {
    /// 기본 키.
    PrimaryKey,
    /// 고유.
    Unique,
    /// 외래 키와 그 대상.
    ForeignKey(ForeignTarget),
    /// 검사(CHECK).
    Check,
    /// 배제(PostgreSQL `EXCLUDE`).
    Exclusion,
}

/// 외래 키가 가리키는 관계와 열.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ForeignTarget {
    /// 대상 관계의 스키마.
    pub schema: Box<str>,
    /// 대상 관계.
    pub relation: Box<str>,
    /// 대상 열. 제약의 열과 같은 순서다. DB가 알려 주지 않으면(SQLite에서 대상의 기본 키를 쓰는 경우) 비어 있다.
    pub columns: Box<[Box<str>]>,
}

/// 트리거가 도는 때.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriggerTiming {
    /// 일 앞.
    Before,
    /// 일 뒤.
    After,
    /// 일 대신(뷰).
    InsteadOf,
}

/// 트리거가 도는 일. 순서(`Ord`)는 트리거 정보에 놓는 순서다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TriggerEvent {
    /// `INSERT`.
    Insert,
    /// `UPDATE`.
    Update,
    /// `DELETE`.
    Delete,
    /// `TRUNCATE`.
    Truncate,
}

/// 객체 이름이 어디서 하나인지. SQL에 넣을 때 스키마를 붙일지 정한다(`DROP INDEX 스키마.이름`과
/// `ALTER TABLE 관계 DROP CONSTRAINT 이름`). 같은 묶음도 DB마다 다르다(PostgreSQL 인덱스는 스키마, MySQL 인덱스는
/// 관계).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameScope {
    /// 스키마 안에서 하나다. `스키마.이름`으로 쓴다.
    Schema,
    /// 관계 안에서 하나다. 관계를 정하는 문장 안에서 이름만 쓴다.
    Relation,
    /// 서버 전체에서 하나다. 스키마에 들지 않아 이름만 쓴다(`ClickHouse`의 함수).
    Server,
}

/// DDL을 볼 대상.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DdlTarget<'a> {
    /// 관계(테이블, 파티션 테이블, 뷰, 구체화 뷰, 외부 테이블).
    Relation {
        /// 관계가 있는 스키마.
        schema: &'a str,
        /// 관계 이름.
        name: &'a str,
        /// 관계 종류. 드라이버가 만드는 글이 종류마다 다르다.
        kind: RelationKind,
    },
    /// 스키마나 관계 안의 객체.
    Object {
        /// 객체가 있는 자리.
        scope: ObjectScope<'a>,
        /// 객체 묶음.
        group: ObjectGroup,
        /// 객체 이름.
        name: &'a str,
        /// 함수·프로시저의 인자 표기([`ObjectDetail::Routine`]의 `arguments`). 같은 이름으로 겹쳐 정의한 함수를
        /// 가른다. 다른 객체는 `None`이다.
        arguments: Option<&'a str>,
    },
}

/// DDL 조회의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ddl {
    /// DDL 글([`Ddl::from_statements`]).
    Text(String),
    /// 대상이 없다(지워졌거나 이름이 바뀌었다).
    Missing,
    /// 대상은 있지만 DDL을 보일 수 없다.
    Unavailable(DdlGap),
}

impl Ddl {
    /// 문장들로 DDL 글을 만든다. 에디터의 문장 나누기(#22)가 그대로 나눈다.
    ///
    /// T-SQL은 `GO` 줄로 가르고 문장은 고치지 않는다. `CREATE VIEW`나 `CREATE PROCEDURE`는 배치의 첫 문장이어야 하고, 그
    /// 글은 배치 끝까지라 붙인 `;`도 저장된다. 다른 방언은 문장마다 끝의 공백을 지우고 `;`로 끝내며(마지막 토큰이 이미 `;`면 그대로), 문장
    /// 사이에 빈 줄 하나를 둔다.
    ///
    /// 끝에 주석이 있으면 `;`를 다음 줄에 둔다. DB에 저장된 글(SQLite 뷰·인덱스 등)은 줄 주석으로 끝날 수 있고, 그
    /// 뒤에 붙인 `;`는 주석 안에 들어 다음 문장과 합쳐진다. 그래서 `dialect`로 토큰을 나눠 본다.
    #[must_use]
    pub fn from_statements<S: AsRef<str>>(
        dialect: SqlDialect,
        statements: impl IntoIterator<Item = S>,
    ) -> Self {
        let (end, between): (fn(&str, SqlDialect) -> String, _) = match dialect {
            SqlDialect::SqlServer => (|statement, _| statement.to_owned(), "\nGO\n\n"),
            SqlDialect::Postgres
            | SqlDialect::MySql
            | SqlDialect::Sqlite
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb => (ended_statement, "\n\n"),
        };
        let statements: Vec<String> = statements
            .into_iter()
            .map(|statement| end(statement.as_ref().trim_end(), dialect))
            .collect();
        Self::Text(statements.join(between))
    }
}

/// `statement`를 `;`로 끝낸 글. 마지막 토큰 뒤에 주석이 있으면 줄을 바꿔 붙인다.
fn ended_statement(statement: &str, dialect: SqlDialect) -> String {
    let lexed = lex(statement, dialect);
    let last = lexed.tokens.last();
    if last.is_some_and(|token| token.kind == TokenKind::Semicolon) {
        return statement.to_owned();
    }
    let end = last.map_or(0, |token| token.span.end);
    if lexed
        .comments
        .last()
        .is_some_and(|comment| comment.start >= end)
    {
        format!("{statement}\n;")
    } else {
        format!("{statement};")
    }
}

/// DDL을 보일 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DdlGap {
    /// 서버가 권한이 없어 글을 주지 않았다(MySQL 서버의 남이 만든 함수 등).
    NoPrivilege,
    /// 만든 사람이 글을 암호화했다(SQL Server `WITH ENCRYPTION`). 권한이 있어도 볼 수 없다.
    Encrypted,
    /// 따로 된 문장이 없고 테이블 정의의 일부다(SQLite 제약, 테이블 정의가 만든 SQLite 인덱스).
    PartOfTable,
    /// 이 종류의 DDL은 드라이버가 만들지 않는다(PostgreSQL 집계 함수 등).
    Unsupported,
}

/// 관계 하나의 정보. 객체 정보 화면이 보인다. 제약·인덱스·트리거는 [`ObjectInfo`]로 따로 읽는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationDetails {
    /// 열. 정의 순서다.
    pub columns: Vec<ColumnDetail>,
    /// 행 수 어림(통계). DB가 모르면(통계를 모은 적이 없다 등) `None`이다.
    pub estimated_rows: Option<u64>,
    /// 크기. DB가 알려 주지 않거나 크기가 없는 관계(뷰)는 `None`이다.
    pub sizes: Option<RelationSizes>,
    /// 저장 방식(PostgreSQL 접근 방식 `heap`, MySQL 엔진 `InnoDB` 등). 없으면 `None`이다. `ClickHouse`는 엔진 뒤에 파티션과 정렬
    /// 키 같은 설정을 붙인다.
    pub storage: Option<Box<str>>,
    /// 관계 주석. 없으면 `None`이다.
    pub comment: Option<Box<str>>,
}

/// 열 하나의 정보. 트리의 열 정보([`ColumnMeta`])에 값이 어디서 오는지와 주석을 더한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDetail {
    /// 이름, 타입, NOT NULL, 기본 키.
    pub meta: ColumnMeta,
    /// 값을 넣지 않았을 때 어디서 오는지. 없으면 `None`이다.
    pub source: Option<ColumnSource>,
    /// 열 주석. 없으면 `None`이다.
    pub comment: Option<Box<str>>,
}

/// 열의 값이 어디서 오는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnSource {
    /// 기본값 식(DB가 준 글 그대로).
    Default(Box<str>),
    /// 자동으로 매기는 번호.
    Identity(IdentityKind),
    /// 다른 열로 계산하는 열.
    Generated {
        /// 식(DB가 준 글 그대로).
        expression: Box<str>,
        /// 저장하는지(아니면 읽을 때 계산한다).
        stored: bool,
    },
}

impl ColumnSource {
    /// 이 출처의 값을 누가 정하는지.
    #[must_use]
    pub fn fill(&self) -> ColumnFill {
        match self {
            Self::Default(_) => ColumnFill::Client,
            Self::Identity(_) | Self::Generated { .. } => ColumnFill::Server,
        }
    }
}

/// 자동 번호의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityKind {
    /// `GENERATED ALWAYS AS IDENTITY`(PostgreSQL). 값을 넣을 수 없다.
    Always,
    /// `GENERATED BY DEFAULT AS IDENTITY`(PostgreSQL). 값을 넣지 않을 때만 매긴다.
    ByDefault,
    /// `AUTO_INCREMENT`(MySQL), `AUTOINCREMENT`(SQLite), `IDENTITY`(SQL Server).
    AutoIncrement,
}

/// 관계의 크기(바이트).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelationSizes {
    /// 테이블 자체(PostgreSQL TOAST 포함).
    pub table: u64,
    /// 인덱스 모두.
    pub indexes: u64,
    /// 모두.
    pub total: u64,
}

/// 객체를 이름순으로 놓는다: 이름은 바이트 순, 같은 이름은 함수 인자 순이다. 이름이 없는 것은 뒤에 원래
/// 순서대로 둔다. 드라이버가 받은 순서가 이름순이 아닐 때 쓴다.
pub fn sort_objects(objects: &mut [ObjectInfo]) {
    objects.sort_by(|a, b| match (&a.name, &b.name) {
        (Some(left), Some(right)) => left
            .as_bytes()
            .cmp(right.as_bytes())
            .then_with(|| routine_arguments(a).cmp(routine_arguments(b))),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

fn routine_arguments(object: &ObjectInfo) -> &[u8] {
    match &object.detail {
        ObjectDetail::Routine { arguments, .. } => arguments.as_bytes(),
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConstraintKind, Ddl, ForeignTarget, GroupLevel, IndexKey, ObjectDetail, ObjectGroup,
        ObjectInfo, RoutineKind, TriggerEvent, TriggerTiming, sort_objects,
    };
    use crate::SqlDialect;

    /// 문장마다 끝의 공백을 지우고 `;`로 끝낸다(이미 있으면 그대로). 문장 사이는 빈 줄 하나다.
    #[test]
    fn ddl_text_ends_statements_and_separates_them() {
        assert_eq!(
            Ddl::from_statements(
                SqlDialect::Postgres,
                [
                    "CREATE FUNCTION f()\nAS $$x$$\n",
                    "CREATE TABLE t (a int);",
                    "  CREATE TRIGGER tg BEFORE INSERT ON t BEGIN SELECT 1; END  ",
                ]
            ),
            Ddl::Text(
                "CREATE FUNCTION f()\nAS $$x$$;\n\nCREATE TABLE t (a int);\n\n  \
                 CREATE TRIGGER tg BEFORE INSERT ON t BEGIN SELECT 1; END;"
                    .into()
            )
        );
        assert_eq!(
            Ddl::from_statements(SqlDialect::Postgres, Vec::<String>::new()),
            Ddl::Text(String::new())
        );
    }

    /// T-SQL은 `GO` 줄로 가른다. 저장되는 글이 달라지지 않게 `;`도 붙이지 않는다.
    #[test]
    fn tsql_ddl_text_is_separated_by_go() {
        let statements = [
            "CREATE TABLE [t] (a int)",
            "CREATE VIEW v AS SELECT a FROM t -- 활성만",
            "SET QUOTED_IDENTIFIER OFF",
            "\nCREATE PROC p AS BEGIN SELECT 1; SELECT 2 END\n",
        ];
        let Ddl::Text(text) = Ddl::from_statements(SqlDialect::SqlServer, statements) else {
            panic!("글이어야 한다");
        };
        assert_eq!(
            text,
            "CREATE TABLE [t] (a int)\nGO\n\n\
             CREATE VIEW v AS SELECT a FROM t -- 활성만\nGO\n\n\
             SET QUOTED_IDENTIFIER OFF\nGO\n\n\
             \nCREATE PROC p AS BEGIN SELECT 1; SELECT 2 END"
        );
        let batches = crate::split_statements(&text, SqlDialect::SqlServer);
        assert_eq!(batches.len(), statements.len(), "{batches:?}");
    }

    /// 저장된 글이 주석으로 끝나면 `;`를 다음 줄에 둬, 에디터의 문장 나누기가 문장을 합치지 않는다.
    #[test]
    fn ddl_text_ends_after_a_trailing_comment() {
        let text = |statements: &[&str]| match Ddl::from_statements(SqlDialect::Sqlite, statements)
        {
            Ddl::Text(text) => text,
            other => panic!("글이어야 한다: {other:?}"),
        };
        let joined = text(&[
            "CREATE VIEW v AS SELECT * FROM t -- 활성만",
            "CREATE INDEX i ON t (a) /* 메모; */",
            "CREATE VIEW w AS SELECT '-- 글' -- 끝;",
            "CREATE VIEW x AS SELECT ';'",
        ]);
        assert_eq!(
            joined,
            "CREATE VIEW v AS SELECT * FROM t -- 활성만\n;\n\n\
             CREATE INDEX i ON t (a) /* 메모; */\n;\n\n\
             CREATE VIEW w AS SELECT '-- 글' -- 끝;\n;\n\n\
             CREATE VIEW x AS SELECT ';';"
        );
        let statements = crate::split_statements(&joined, SqlDialect::Sqlite);
        assert_eq!(statements.len(), 4, "{statements:?}");
    }

    fn routine(name: &str, kind: RoutineKind, arguments: &str) -> ObjectInfo {
        ObjectInfo {
            name: Some(name.into()),
            detail: ObjectDetail::Routine {
                kind,
                arguments: arguments.into(),
            },
        }
    }

    fn constraint(name: Option<&str>, kind: ConstraintKind) -> ObjectInfo {
        ObjectInfo {
            name: name.map(Into::into),
            detail: ObjectDetail::Constraint {
                kind,
                columns: Box::new([]),
            },
        }
    }

    #[test]
    fn groups_sit_under_schema_or_relation() {
        for group in [
            ObjectGroup::Functions,
            ObjectGroup::Procedures,
            ObjectGroup::Sequences,
        ] {
            assert_eq!(group.level(), GroupLevel::Schema, "{group:?}");
        }
        for group in [
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ] {
            assert_eq!(group.level(), GroupLevel::Relation, "{group:?}");
        }
    }

    #[test]
    fn detail_tells_its_group() {
        let cases = [
            (
                ObjectDetail::Routine {
                    kind: RoutineKind::Function,
                    arguments: "".into(),
                },
                ObjectGroup::Functions,
            ),
            (
                ObjectDetail::Routine {
                    kind: RoutineKind::Aggregate,
                    arguments: "integer".into(),
                },
                ObjectGroup::Functions,
            ),
            (
                ObjectDetail::Routine {
                    kind: RoutineKind::Window,
                    arguments: "".into(),
                },
                ObjectGroup::Functions,
            ),
            (
                ObjectDetail::Routine {
                    kind: RoutineKind::Procedure,
                    arguments: "".into(),
                },
                ObjectGroup::Procedures,
            ),
            (ObjectDetail::Sequence, ObjectGroup::Sequences),
            (
                ObjectDetail::Index {
                    key: IndexKey::Unique,
                    columns: Box::new(["a".into()]),
                },
                ObjectGroup::Indexes,
            ),
            (
                ObjectDetail::Constraint {
                    kind: ConstraintKind::ForeignKey(ForeignTarget {
                        schema: "s".into(),
                        relation: "t".into(),
                        columns: Box::new([]),
                    }),
                    columns: Box::new(["a".into()]),
                },
                ObjectGroup::Constraints,
            ),
            (
                ObjectDetail::Trigger {
                    timing: TriggerTiming::Before,
                    events: Box::new([TriggerEvent::Insert]),
                },
                ObjectGroup::Triggers,
            ),
        ];
        for (detail, group) in cases {
            assert_eq!(detail.group(), group, "{detail:?}");
        }
    }

    #[test]
    fn objects_sort_by_name_then_arguments_with_unnamed_last() {
        let mut objects = vec![
            constraint(None, ConstraintKind::Check),
            routine("b", RoutineKind::Function, ""),
            routine("a", RoutineKind::Function, "text"),
            constraint(None, ConstraintKind::Unique),
            routine("B", RoutineKind::Function, ""),
            routine("a", RoutineKind::Function, "integer"),
        ];
        sort_objects(&mut objects);
        let shown: Vec<_> = objects
            .iter()
            .map(|object| {
                let arguments = match &object.detail {
                    ObjectDetail::Routine { arguments, .. } => arguments.to_string(),
                    ObjectDetail::Constraint { kind, .. } => format!("{kind:?}"),
                    _ => String::new(),
                };
                (object.name.as_deref().map(str::to_owned), arguments)
            })
            .collect();
        assert_eq!(
            shown,
            [
                (Some("B".into()), String::new()),
                (Some("a".into()), "integer".into()),
                (Some("a".into()), "text".into()),
                (Some("b".into()), String::new()),
                (None, "Check".into()),
                (None, "Unique".into()),
            ]
        );
    }
}
