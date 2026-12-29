//! 고친 내용으로 문장을 만들 수 없는 까닭.

use std::collections::HashSet;

use super::fragment::fragment_problem;
use super::write::{Changes, PrimaryChange, constraint_kind};
use super::{DesignFeature, KeySpec, Numbering, ShapeValue, TableDesign, TableDraft, supports};
use crate::catalog::{ColumnKey, ConstraintKind};
use crate::sql_check::SqlDialect;
use crate::{tr, tr_format};

/// 문장을 만들 수 없는 까닭. 화면에 [`Self::text`]를 보인다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftProblem {
    /// 테이블의 이름이 비었다.
    NoTableName,
    /// 열이 없다.
    NoColumns,
    /// 이름이 빈 열이 있다. 몇 번째 열인지(1부터).
    NoColumnName(usize),
    /// 이름이 같은 열이 있다.
    DuplicateColumn(String),
    /// 타입이 빈 열이 있다.
    NoType(String),
    /// 조각을 그대로 쓸 수 없다.
    Fragment {
        /// 어디에 쓴 조각인지.
        place: FragmentPlace,
        /// 까닭.
        problem: FragmentProblem,
    },
    /// 새 제약이나 인덱스에 열이 없다.
    NoKeyColumns,
    /// 검사 제약의 조건이 비었다.
    NoCondition,
    /// 외래 키의 열이나, 가리킬 테이블과 열을 고르지 않았다.
    ForeignColumns,
    /// 자동 번호 열이 혼자 기본 키가 아니다(SQLite).
    AutoNumberKey(String),
    /// 자동 번호 열에 기본값이 있다.
    AutoNumberDefault(String),
    /// 자동 번호가 없는 DB다.
    NoAutoNumber,
    /// 이 DB의 이미 있는 테이블에서는 할 수 없다.
    Unsupported,
}

/// 조각을 쓴 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FragmentPlace {
    /// 이 열의 타입.
    Type(String),
    /// 이 열의 기본값.
    Default(String),
    /// 이 열의 변환식.
    Conversion(String),
    /// 검사 제약의 조건.
    Condition,
}

/// 조각을 그대로 쓸 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentProblem {
    /// 괄호의 짝이 맞지 않는다.
    Parentheses,
    /// 따옴표가 닫히지 않았다.
    Quote,
    /// `;`가 있다.
    Semicolon,
    /// 주석이 있다.
    Comment,
    /// 괄호 밖에 `,`가 있다.
    Comma,
}

impl DraftProblem {
    /// 화면에 보일 글.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::NoTableName => tr!("테이블 이름을 입력하세요", "Enter a table name").into(),
            Self::NoColumns => tr!("열을 하나 이상 추가하세요", "Add at least one column").into(),
            Self::NoColumnName(at) => tr_format!(
                "{at}번째 열의 이름을 입력하세요",
                "Enter a name for column {at}"
            ),
            Self::DuplicateColumn(name) => tr_format!(
                "이름이 같은 열이 있습니다: {name}",
                "Two columns have the same name: {name}"
            ),
            Self::NoType(name) => tr_format!(
                "열의 타입을 입력하세요: {name}",
                "Enter a type for the column: {name}"
            ),
            Self::Fragment { place, problem } => {
                let (place, problem) = (place.text(), problem.text());
                format!("{place}: {problem}")
            }
            Self::NoKeyColumns => tr!(
                "새 제약과 인덱스마다 열을 고르세요",
                "Choose columns for every new constraint and index"
            )
            .into(),
            Self::NoCondition => tr!(
                "검사 제약의 조건을 입력하세요",
                "Enter a condition for the check constraint"
            )
            .into(),
            Self::ForeignColumns => tr!(
                "외래 키마다 이 테이블의 열과, 가리킬 테이블과 열을 고르세요",
                "For every foreign key, choose the columns of this table and the table and columns \
                 they refer to"
            )
            .into(),
            Self::AutoNumberKey(name) => tr_format!(
                "SQLite의 자동 번호는 INTEGER 타입이고 혼자 기본 키인 열에만 쓸 수 있습니다: {name}",
                "In SQLite, auto-numbering needs an INTEGER column that is the only primary key \
                 column: {name}"
            ),
            Self::AutoNumberDefault(name) => tr_format!(
                "자동 번호 열에는 기본값을 쓸 수 없습니다: {name}",
                "An auto-numbered column cannot have a default value: {name}"
            ),
            Self::NoAutoNumber => tr!(
                "이 데이터베이스에는 자동 번호가 없습니다",
                "This database has no auto-numbering"
            )
            .into(),
            Self::Unsupported => tr!(
                "이 데이터베이스에서는 이미 있는 테이블을 그렇게 바꿀 수 없습니다",
                "This database cannot change an existing table that way"
            )
            .into(),
        }
    }
}

impl FragmentPlace {
    fn text(&self) -> String {
        match self {
            Self::Type(name) => tr_format!("{name} 열의 타입", "Type of {name}"),
            Self::Default(name) => tr_format!("{name} 열의 기본값", "Default of {name}"),
            Self::Conversion(name) => tr_format!("{name} 열의 변환식", "Conversion of {name}"),
            Self::Condition => tr!("검사 제약의 조건", "Check condition").into(),
        }
    }
}

impl FragmentProblem {
    fn text(self) -> &'static str {
        match self {
            Self::Parentheses => tr!("괄호의 짝이 맞지 않습니다", "Parentheses do not match"),
            Self::Quote => tr!("따옴표가 닫히지 않았습니다", "A quote is not closed"),
            Self::Semicolon => tr!("세미콜론을 쓸 수 없습니다", "Semicolons are not allowed"),
            Self::Comment => tr!("주석을 쓸 수 없습니다", "Comments are not allowed"),
            Self::Comma => tr!(
                "괄호 밖에 쉼표를 쓸 수 없습니다",
                "Commas are not allowed outside parentheses"
            ),
        }
    }
}

/// `draft`로 문장을 만들 수 있는지. `design`이 있으면 이미 있는 테이블을 고친다.
///
/// 고치지 않은 열은 보지 않는다. 서버가 준 글은 앱의 규칙에 맞지 않아도 그대로 두면 된다.
pub(super) fn check(
    draft: &TableDraft,
    design: Option<&TableDesign>,
    dialect: SqlDialect,
) -> Result<(), DraftProblem> {
    if draft.name.trim().is_empty() {
        return Err(DraftProblem::NoTableName);
    }
    if draft.columns.is_empty() {
        return Err(DraftProblem::NoColumns);
    }
    check_names(draft, dialect)?;
    for (ix, column) in draft.columns.iter().enumerate() {
        let was = design
            .zip(column.origin)
            .and_then(|(design, origin)| design.shape.columns.get(origin));
        let name = || match column.name.trim() {
            "" => (ix + 1).to_string(),
            name => name.to_owned(),
        };
        let changed = |now: &str, was: Option<&str>| was != Some(now.trim());
        let fragment = |text: &str, place: fn(String) -> FragmentPlace| match fragment_problem(
            text, dialect,
        ) {
            Some(problem) => Err(DraftProblem::Fragment {
                place: place(name()),
                problem,
            }),
            None => Ok(()),
        };
        if changed(&column.type_text, was.map(|was| &*was.type_text)) {
            // SQLite의 열은 타입이 없어도 된다.
            if column.type_text.trim().is_empty() && dialect != SqlDialect::Sqlite {
                return Err(DraftProblem::NoType(name()));
            }
            fragment(&column.type_text, FragmentPlace::Type)?;
            fragment(&column.conversion, FragmentPlace::Conversion)?;
        }
        if was.is_none() {
            check_new_column(draft, ix, dialect)?;
        }
        let old_default = was.map(|was| match &was.value {
            ShapeValue::Given(Some(default)) => &*default.text,
            _ => "",
        });
        if changed(&column.default, old_default) {
            fragment(&column.default, FragmentPlace::Default)?;
        }
    }
    check_keys(draft, dialect)?;
    design.map_or(Ok(()), |design| check_supported(design, draft, dialect))
}

fn check_names(draft: &TableDraft, dialect: SqlDialect) -> Result<(), DraftProblem> {
    let mut seen = HashSet::new();
    for (ix, column) in draft.columns.iter().enumerate() {
        let name = column.name.trim();
        if name.is_empty() {
            return Err(DraftProblem::NoColumnName(ix + 1));
        }
        // PostgreSQL과 ClickHouse는 대소문자가 다른 두 이름을 다른 열로 본다. SQL Server는 DB의 정렬 규칙에 따르므로 서버에 맡긴다.
        let key = match dialect {
            SqlDialect::Postgres | SqlDialect::SqlServer | SqlDialect::ClickHouse => {
                name.to_owned()
            }
            SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::DuckDb => name.to_lowercase(),
        };
        if !seen.insert(key) {
            return Err(DraftProblem::DuplicateColumn(name.to_owned()));
        }
    }
    Ok(())
}

fn check_new_column(
    draft: &TableDraft,
    ix: usize,
    dialect: SqlDialect,
) -> Result<(), DraftProblem> {
    let column = &draft.columns[ix];
    if column.numbering == Numbering::None {
        return Ok(());
    }
    if !supports(dialect, DesignFeature::AutoNumber) {
        return Err(DraftProblem::NoAutoNumber);
    }
    let name = column.name.trim().to_owned();
    if !column.default.trim().is_empty() {
        return Err(DraftProblem::AutoNumberDefault(name));
    }
    let primary = draft
        .columns
        .iter()
        .filter(|column| column.key == ColumnKey::Primary)
        .count();
    let alone = primary == 1 && column.key == ColumnKey::Primary;
    let integer = column.type_text.trim().eq_ignore_ascii_case("integer");
    if dialect == SqlDialect::Sqlite && !(alone && integer) {
        return Err(DraftProblem::AutoNumberKey(name));
    }
    Ok(())
}

fn check_keys(draft: &TableDraft, dialect: SqlDialect) -> Result<(), DraftProblem> {
    for key in &draft.keys {
        match &key.spec {
            KeySpec::Unique(columns) | KeySpec::Index { columns, .. } => {
                if columns.is_empty() {
                    return Err(DraftProblem::NoKeyColumns);
                }
            }
            KeySpec::Check(condition) => {
                if condition.trim().is_empty() {
                    return Err(DraftProblem::NoCondition);
                }
                // 조건은 괄호 안에 쓰지만 쉼표가 있으면 어차피 틀린 조건이다.
                if let Some(problem) = fragment_problem(condition, dialect) {
                    return Err(DraftProblem::Fragment {
                        place: FragmentPlace::Condition,
                        problem,
                    });
                }
            }
            KeySpec::Foreign(foreign) => {
                if !foreign.is_complete() {
                    return Err(DraftProblem::ForeignColumns);
                }
            }
        }
    }
    Ok(())
}

/// 화면이 꺼 둔 칸을 다시 본다.
fn check_supported(
    design: &TableDesign,
    draft: &TableDraft,
    dialect: SqlDialect,
) -> Result<(), DraftProblem> {
    let changes = Changes::new(design, draft);
    let comments = supports(dialect, DesignFeature::Comments);
    let changes_column = changes.changed.iter().any(|change| {
        (change.redefined() && !change.was.can_redefine(dialect))
            || (change.new_comment().is_some() && !change.was.can_comment(dialect))
    });
    let adds_constraint = draft
        .keys
        .iter()
        .any(|key| !matches!(key.spec, KeySpec::Index { .. }));
    let changes_constraint = changes.primary != PrimaryChange::Same
        || adds_constraint
        || !changes.dropped_constraints.is_empty();
    // 이름이 없는 제약은 가리킬 수 없다. 기본 키는 열에서 바꾼다.
    let unnamed = changes.dropped_constraints.iter().any(|constraint| {
        constraint.name.is_none()
            || constraint_kind(constraint) == Some(&ConstraintKind::PrimaryKey)
    });
    if changes_column
        || (changes_constraint && !supports(dialect, DesignFeature::ChangeConstraints))
        || unnamed
        || (changes.new_comment().is_some() && !comments)
    {
        return Err(DraftProblem::Unsupported);
    }
    Ok(())
}
