//! 화면에서 테이블을 만들고 고칠 때의 구조와 SQL(#172). I/O가 없는 순수 함수다.
//!
//! 드라이버가 지금 구조([`TableShape`])를 읽고, 화면이 그 사본([`TableDraft`])을 고친다. [`create_table_sql`]과
//! [`alter_table_sql`]이 고친 것을 문장으로 바꾼다. **바뀐 것만 문장에 쓴다.** 앱이 모르는 속성을 잃지 않게 하려는 것이다.
//!
//! 타입, 기본값, 검사 조건은 사용자가 쓴 SQL 조각 그대로 쓴다. 뒤의 글까지 바꾸는 조각은 [`DraftProblem`]으로 거절한다.

mod duckdb;
mod fragment;
mod mysql;
mod objects;
mod postgres;
mod problem;
mod shown;
mod sqlite;
mod sqlserver;
#[cfg(test)]
mod tests;
mod write;

use std::collections::BTreeSet;

pub use objects::{DropTarget, can_drop, drop_sql, rename_relation_sql};
pub use problem::{DraftProblem, FragmentPlace, FragmentProblem};
pub use shown::shown_columns;

use crate::catalog::{
    ColumnDetail, ColumnKey, ColumnSource, ConstraintKind, IndexKey, Nullability, ObjectDetail,
    ObjectInfo,
};
use crate::sql_check::SqlDialect;

/// 드라이버가 읽은 테이블의 구조. 제약과 인덱스는 [`ObjectInfo`]로 따로 읽는다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableShape {
    /// 테이블 주석.
    pub comment: Option<Box<str>>,
    /// 열. 정의 순서다.
    pub columns: Vec<ColumnShape>,
}

/// 드라이버가 읽은 열 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnShape {
    /// 열 이름.
    pub name: Box<str>,
    /// 타입. 다시 적지 않으면 기본으로 돌아가는 정렬 규칙과 문자 집합도 적는다.
    pub type_text: Box<str>,
    /// NULL을 받는지.
    pub nullability: Nullability,
    /// 기본 키에 드는지.
    pub key: ColumnKey,
    /// 값이 어디서 오는지.
    pub value: ShapeValue,
    /// 열 주석.
    pub comment: Option<Box<str>>,
    /// 정의를 다시 적어야 하는 DB(MySQL)에서 그대로 옮겨 적을 속성.
    pub kept: KeptAttributes,
    /// 고칠 수 있는 것.
    pub scope: EditScope,
}

impl From<ColumnDetail> for ColumnShape {
    /// 관계 정보의 열. 이름 있는 기본값 제약과 옮겨 적을 속성은 없다.
    fn from(column: ColumnDetail) -> Self {
        let value = match column.source {
            None => ShapeValue::Given(None),
            Some(ColumnSource::Default(text)) => ShapeValue::Given(Some(DefaultShape {
                text,
                constraint: None,
            })),
            Some(ColumnSource::Identity(_)) => ShapeValue::AutoNumber,
            Some(ColumnSource::Generated { .. }) => ShapeValue::Computed,
        };
        Self {
            name: column.meta.name,
            type_text: column.meta.type_name,
            nullability: column.meta.nullability,
            key: column.meta.key,
            scope: if value == ShapeValue::Computed {
                EditScope::NameOnly
            } else {
                EditScope::Whole
            },
            value,
            comment: column.comment,
            kept: KeptAttributes::default(),
        }
    }
}

impl ColumnShape {
    /// 타입, NULL, 기본값을 바꿀 수 있는지.
    #[must_use]
    pub fn can_redefine(&self, dialect: SqlDialect) -> bool {
        self.scope == EditScope::Whole && supports(dialect, DesignFeature::ChangeColumn)
    }

    /// 주석을 바꿀 수 있는지. `MySQL`은 주석만 바꿔도 열의 정의를 모두 다시 적어야 해서, 다시 적을 수 없는 열이면 안 된다.
    #[must_use]
    pub fn can_comment(&self, dialect: SqlDialect) -> bool {
        supports(dialect, DesignFeature::Comments)
            && (dialect != SqlDialect::MySql || self.scope == EditScope::Whole)
    }
}

/// 열의 값이 어디서 오는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShapeValue {
    /// 넣는 쪽이 주거나 기본값이다.
    Given(Option<DefaultShape>),
    /// 서버가 번호를 매긴다.
    AutoNumber,
    /// 다른 열로 계산한다.
    Computed,
}

/// 기본값.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultShape {
    /// 식. DB가 준 글 그대로다.
    pub text: Box<str>,
    /// 기본값이 이름 있는 제약인 DB(SQL Server)의 그 이름.
    pub constraint: Option<DefaultConstraint>,
}

/// 기본값 제약의 이름.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultConstraint {
    /// 지금 이름.
    pub name: Box<str>,
    /// 누가 지었는지.
    pub named_by: NamedBy,
}

/// 제약의 이름을 누가 지었는지. 사용자가 지은 이름은 다시 만들 때 지킨다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedBy {
    /// 사용자.
    User,
    /// 서버.
    Server,
}

/// 앱이 해석하지 않고 그대로 옮겨 적는 열 속성(MySQL).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeptAttributes {
    /// `ON UPDATE …`, `INVISIBLE`, `SRID` 등.
    pub attributes: Box<str>,
    /// `MariaDB`의 열 `CHECK (…)`. 다른 속성 뒤에만 쓸 수 있다.
    pub check: Box<str>,
}

/// 이미 있는 열에서 고칠 수 있는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditScope {
    /// DB가 되는 것은 모두([`supports`]).
    Whole,
    /// 이름만. 계산 열이나, 타입을 다시 적으면 속성을 잃는 열(SQL Server의 희소 열, 가린 열 등).
    NameOnly,
}

/// 고치기 시작할 때의 테이블.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDesign {
    /// 스키마.
    pub schema: Box<str>,
    /// 테이블.
    pub name: Box<str>,
    /// 열과 주석.
    pub shape: TableShape,
    /// 제약.
    pub constraints: Vec<ObjectInfo>,
    /// 제약이 만든 것을 뺀 인덱스.
    pub indexes: Vec<ObjectInfo>,
}

impl TableDesign {
    /// 읽은 것을 모은다. 기본 키와 고유 제약이 만든 인덱스는 뺀다. 그 인덱스는 제약을 지워야 없어진다.
    #[must_use]
    pub fn new(
        (schema, name): (&str, &str),
        shape: TableShape,
        constraints: Vec<ObjectInfo>,
        mut indexes: Vec<ObjectInfo>,
    ) -> Self {
        let backs_constraint = |index: &ObjectInfo| {
            let ObjectDetail::Index { key, .. } = &index.detail else {
                return true;
            };
            let named_alike = constraints.iter().any(|constraint| {
                constraint.name == index.name
                    && matches!(
                        constraint.detail,
                        ObjectDetail::Constraint {
                            kind: ConstraintKind::PrimaryKey
                                | ConstraintKind::Unique
                                | ConstraintKind::Exclusion,
                            ..
                        }
                    )
            });
            // SQLite는 제약이 만든 인덱스에 스스로 이름을 붙이고, 그 제약의 이름은 알려 주지 않는다.
            let automatic = index
                .name
                .as_deref()
                .is_none_or(|name| name.starts_with("sqlite_autoindex_"));
            *key == IndexKey::Primary || named_alike || automatic
        };
        indexes.retain(|index| !backs_constraint(index));
        Self {
            schema: schema.into(),
            name: name.into(),
            shape,
            constraints,
            indexes,
        }
    }

    /// 나중에 다시 읽은 `now`가 이 구조 그대로인지. 고치는 창을 연 뒤 다른 곳에서 바꿨는지 볼 때 쓴다.
    ///
    /// `PostgreSQL`은 이름을 찾는 스키마(`search_path`)에 있는 것의 이름 앞에는 스키마를 붙이지 않는다. 둘을 서로 다른 연결에서
    /// 읽을 수 있으므로 타입과 식에 붙은 스키마는 견주지 않는다.
    #[must_use]
    pub fn is_same(&self, now: &Self, dialect: SqlDialect) -> bool {
        if dialect == SqlDialect::Postgres {
            self.without_schemas() == now.without_schemas()
        } else {
            self == now
        }
    }

    /// 타입과 식에서 이름 앞의 스키마를 뺀 사본.
    fn without_schemas(&self) -> Self {
        let mut design = self.clone();
        for column in &mut design.shape.columns {
            column.type_text = fragment::without_schemas(&column.type_text).into();
            if let ShapeValue::Given(Some(default)) = &mut column.value {
                default.text = fragment::without_schemas(&default.text).into();
            }
        }
        for index in &mut design.indexes {
            if let ObjectDetail::Index { columns, .. } = &mut index.detail {
                for column in columns {
                    *column = fragment::without_schemas(column).into();
                }
            }
        }
        design
    }

    /// 고치기 시작할 사본. 바꾸지 않으면 [`alter_table_sql`]이 문장을 만들지 않는다.
    #[must_use]
    pub fn draft(&self) -> TableDraft {
        let columns = self.shape.columns.iter().enumerate();
        TableDraft {
            name: self.name.to_string(),
            comment: text_of(self.shape.comment.as_deref()),
            columns: columns
                .map(|(origin, column)| ColumnDraft::of(origin, column))
                .collect(),
            keys: Vec::new(),
            dropped_constraints: BTreeSet::new(),
            dropped_indexes: BTreeSet::new(),
            next_id: u32::try_from(self.shape.columns.len()).unwrap_or(u32::MAX),
        }
    }

    /// 기본 키 제약의 이름.
    fn primary_name(&self) -> Option<&str> {
        self.constraints.iter().find_map(|constraint| {
            matches!(
                constraint.detail,
                ObjectDetail::Constraint {
                    kind: ConstraintKind::PrimaryKey,
                    ..
                }
            )
            .then_some(constraint.name.as_deref()?)
        })
    }
}

fn text_of(text: Option<&str>) -> String {
    text.unwrap_or_default().to_owned()
}

/// 사본의 열을 가리키는 번호. 열을 옮기거나 지워도 바뀌지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ColumnId(u32);

impl ColumnId {
    /// 화면에서 줄을 가릴 번호.
    #[must_use]
    pub fn number(self) -> u32 {
        self.0
    }
}

/// 고치는 중인 테이블.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableDraft {
    /// 테이블 이름.
    pub name: String,
    /// 테이블 주석. 비면 없다.
    pub comment: String,
    /// 열. 새 테이블이면 이 순서로 만든다.
    pub columns: Vec<ColumnDraft>,
    /// 새로 만들 제약과 인덱스.
    pub keys: Vec<KeyDraft>,
    /// 지울 제약. [`TableDesign::constraints`]의 자리다. 기본 키는 열의 [`ColumnDraft::key`]로 바꾼다.
    pub dropped_constraints: BTreeSet<usize>,
    /// 지울 인덱스. [`TableDesign::indexes`]의 자리다.
    pub dropped_indexes: BTreeSet<usize>,
    next_id: u32,
}

/// 고치는 중인 열.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDraft {
    /// 이 열의 번호.
    pub id: ColumnId,
    /// 처음 구조의 자리([`TableShape::columns`]). 새 열은 `None`이다.
    pub origin: Option<usize>,
    /// 이름.
    pub name: String,
    /// 타입.
    pub type_text: String,
    /// NULL을 받는지. 기본 키에 들면 늘 받지 않는다.
    pub nullability: Nullability,
    /// 기본 키에 드는지.
    pub key: ColumnKey,
    /// 서버가 번호를 매기는지. 이미 있는 열은 바꿀 수 없다.
    pub numbering: Numbering,
    /// 기본값 식. 비면 없다.
    pub default: String,
    /// 주석. 비면 없다.
    pub comment: String,
    /// 타입을 바꿀 때 값을 옮길 식([`DesignFeature::Conversion`]). 비면 서버가 저절로 바꾼다.
    pub conversion: String,
}

/// 새 행의 번호를 서버가 매기는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Numbering {
    /// 매기지 않는다.
    #[default]
    None,
    /// 매긴다.
    Auto,
}

impl ColumnDraft {
    fn of(origin: usize, column: &ColumnShape) -> Self {
        let (numbering, default) = match &column.value {
            ShapeValue::Given(default) => (
                Numbering::None,
                text_of(default.as_ref().map(|default| &*default.text)),
            ),
            ShapeValue::AutoNumber => (Numbering::Auto, String::new()),
            ShapeValue::Computed => (Numbering::None, String::new()),
        };
        Self {
            id: ColumnId(u32::try_from(origin).unwrap_or(u32::MAX)),
            origin: Some(origin),
            name: column.name.to_string(),
            type_text: column.type_text.to_string(),
            nullability: column.nullability,
            key: column.key,
            numbering,
            default,
            comment: text_of(column.comment.as_deref()),
            conversion: String::new(),
        }
    }

    /// 만들 열이 NULL을 받는지. 기본 키에 들면 받지 않는다.
    fn accepts(&self) -> Nullability {
        if self.key == ColumnKey::Primary {
            Nullability::NotNull
        } else {
            self.nullability
        }
    }
}

/// 새로 만들 제약이나 인덱스.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyDraft {
    /// 이름. 비면 서버가 짓는다. 인덱스는 앱이 짓는다([`TableDraft::index_name`]).
    pub name: String,
    /// 내용.
    pub spec: KeySpec,
}

/// 새 제약이나 인덱스의 내용.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySpec {
    /// 고유 제약.
    Unique(Vec<ColumnId>),
    /// 외래 키.
    Foreign(ForeignDraft),
    /// 검사 제약의 조건. 괄호는 쓰지 않는다.
    Check(String),
    /// 인덱스.
    Index {
        /// 열. 순서대로다.
        columns: Vec<ColumnId>,
        /// 겹치는 값을 막는지.
        kind: IndexKind,
    },
}

/// 인덱스가 겹치는 값을 막는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IndexKind {
    /// 막지 않는다.
    #[default]
    Plain,
    /// 막는다.
    Unique,
}

/// 새 외래 키.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForeignDraft {
    /// 가리키는 테이블의 스키마.
    pub schema: String,
    /// 가리키는 테이블. 비면 아직 고르지 않았다.
    pub relation: String,
    /// 짝지은 열.
    pub pairs: Vec<ForeignPair>,
    /// 가리키는 행을 지울 때.
    pub on_delete: ReferentialAction,
    /// 가리키는 행의 키를 바꿀 때.
    pub on_update: ReferentialAction,
}

/// 외래 키의 열과 그 열이 가리키는 열.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForeignPair {
    /// 이 테이블의 열. 고르기 전에는 `None`이다.
    pub from: Option<ColumnId>,
    /// 가리키는 열. 고르기 전에는 비어 있다.
    pub to: String,
}

/// 외래 키가 가리키는 행이 바뀔 때 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReferentialAction {
    /// 막는다. 적지 않으면 이것이다.
    #[default]
    NoAction,
    /// 막는다. 미룰 수 없다.
    Restrict,
    /// 함께 지우거나 바꾼다.
    Cascade,
    /// NULL로 바꾼다.
    SetNull,
    /// 기본값으로 바꾼다.
    SetDefault,
}

impl ReferentialAction {
    /// SQL의 글.
    #[must_use]
    pub const fn sql(self) -> &'static str {
        match self {
            Self::NoAction => "NO ACTION",
            Self::Restrict => "RESTRICT",
            Self::Cascade => "CASCADE",
            Self::SetNull => "SET NULL",
            Self::SetDefault => "SET DEFAULT",
        }
    }

    /// `dialect`에서 고를 수 있는 것.
    #[must_use]
    pub const fn offered(dialect: SqlDialect) -> &'static [Self] {
        match dialect {
            SqlDialect::Postgres | SqlDialect::Sqlite => &[
                Self::NoAction,
                Self::Restrict,
                Self::Cascade,
                Self::SetNull,
                Self::SetDefault,
            ],
            // InnoDB는 `SET DEFAULT`를 받지 않는다.
            SqlDialect::MySql => &[Self::NoAction, Self::Restrict, Self::Cascade, Self::SetNull],
            SqlDialect::SqlServer => &[
                Self::NoAction,
                Self::Cascade,
                Self::SetNull,
                Self::SetDefault,
            ],
            // 가리키는 행이 바뀔 때 함께 바꾸는 것이 없다.
            SqlDialect::DuckDb => &[Self::NoAction, Self::Restrict],
            // 외래 키가 없다.
            SqlDialect::ClickHouse => &[],
        }
    }
}

impl TableDraft {
    /// 열이 없는 새 테이블.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// 새 열을 끝에 더하고 그 번호를 준다.
    pub fn add_column(&mut self) -> ColumnId {
        let id = ColumnId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.columns.push(ColumnDraft {
            id,
            origin: None,
            name: String::new(),
            type_text: String::new(),
            nullability: Nullability::Nullable,
            key: ColumnKey::Plain,
            numbering: Numbering::None,
            default: String::new(),
            comment: String::new(),
            conversion: String::new(),
        });
        id
    }

    /// `id` 열.
    #[must_use]
    pub fn column(&self, id: ColumnId) -> Option<&ColumnDraft> {
        self.columns.iter().find(|column| column.id == id)
    }

    /// `id` 열을 고칠 자리.
    pub fn column_mut(&mut self, id: ColumnId) -> Option<&mut ColumnDraft> {
        self.columns.iter_mut().find(|column| column.id == id)
    }

    /// 열을 지운다. 그 열을 쓰던 새 제약과 인덱스에서도 뺀다.
    pub fn remove_column(&mut self, id: ColumnId) {
        self.columns.retain(|column| column.id != id);
        for key in &mut self.keys {
            match &mut key.spec {
                KeySpec::Unique(columns) | KeySpec::Index { columns, .. } => {
                    columns.retain(|column| *column != id);
                }
                KeySpec::Foreign(foreign) => foreign.forget(id),
                KeySpec::Check(_) => {}
            }
        }
    }

    /// 지운 열을 처음 모습으로 되살린다. `origin`은 처음 구조의 자리다. 지우지 않은 열이면 그대로 둔다.
    pub fn restore_column(&mut self, design: &TableDesign, origin: usize) -> Option<ColumnId> {
        let column = ColumnDraft::of(origin, design.shape.columns.get(origin)?);
        let id = column.id;
        if self.column(id).is_none() {
            // 처음 순서대로 둔다. 새 열은 모두 뒤에 있다.
            let after = |other: &ColumnDraft| other.origin.is_none_or(|other| other > origin);
            let at = self.columns.iter().position(after);
            self.columns
                .insert(at.unwrap_or(self.columns.len()), column);
        }
        Some(id)
    }

    /// 열을 한 자리 앞이나 뒤로 옮긴다. 끝이면 그대로 둔다.
    pub fn move_column(&mut self, id: ColumnId, step: MoveStep) {
        let Some(from) = self.columns.iter().position(|column| column.id == id) else {
            return;
        };
        let to = match step {
            MoveStep::Up => from.checked_sub(1),
            MoveStep::Down => (from + 1 < self.columns.len()).then_some(from + 1),
        };
        if let Some(to) = to {
            self.columns.swap(from, to);
        }
    }

    /// `key` 인덱스의 이름. 적지 않았으면 테이블과 열의 이름으로 짓는다.
    #[must_use]
    pub fn index_name(&self, key: &KeyDraft) -> String {
        /// `PostgreSQL`이 받는 이름의 바이트 수. 다섯 DB 가운데 가장 짧다.
        const LONGEST: usize = 63;
        if !key.name.trim().is_empty() {
            return key.name.trim().to_owned();
        }
        let columns = match &key.spec {
            KeySpec::Index { columns, .. } => columns.as_slice(),
            KeySpec::Unique(_) | KeySpec::Foreign(_) | KeySpec::Check(_) => &[],
        };
        let mut name = format!("idx_{}", self.name.trim());
        for column in columns.iter().filter_map(|id| self.column(*id)) {
            name.push('_');
            name.push_str(column.name.trim());
        }
        name.truncate(name.floor_char_boundary(LONGEST));
        name
    }
}

/// 열을 옮길 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveStep {
    /// 한 자리 앞으로.
    Up,
    /// 한 자리 뒤로.
    Down,
}

impl ForeignDraft {
    /// 열을 쓰던 짝에서 그 열을 비운다. 무엇을 가리킬지는 남겨 다른 열을 고르게 한다.
    fn forget(&mut self, id: ColumnId) {
        for pair in &mut self.pairs {
            pair.from.take_if(|from| *from == id);
        }
    }

    /// 모든 짝을 골랐는지.
    fn is_complete(&self) -> bool {
        let paired = |pair: &ForeignPair| pair.from.is_some() && !pair.to.is_empty();
        !self.relation.is_empty() && !self.pairs.is_empty() && self.pairs.iter().all(paired)
    }
}

/// DB에 따라 되거나 안 되는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesignFeature {
    /// 화면에서 테이블을 만들고 고치기. 되지 않는 DB(ClickHouse)는 엔진과 정렬 키를 정해야 해서 SQL로 만든다. 이름을 바꾸거나
    /// 지우는 것은 된다.
    Tables,
    /// 이미 있는 열의 타입, NULL, 기본값을 바꾸기.
    ChangeColumn,
    /// 이미 있는 테이블의 제약과 기본 키를 바꾸기.
    ChangeConstraints,
    /// 테이블과 열의 주석.
    Comments,
    /// 타입을 바꿀 때 값을 옮길 식(`USING`).
    Conversion,
    /// 딸린 객체까지 지우기(`CASCADE`).
    Cascade,
    /// 여러 문장을 트랜잭션으로 묶어 되돌리기. 없으면 문장마다 바로 저장된다.
    Transaction,
    /// 넣을 때마다 서버가 번호를 매기는 열.
    AutoNumber,
}

/// `dialect`에서 `feature`가 되는지.
#[must_use]
pub const fn supports(dialect: SqlDialect, feature: DesignFeature) -> bool {
    match feature {
        DesignFeature::Tables => !matches!(dialect, SqlDialect::ClickHouse),
        DesignFeature::ChangeColumn | DesignFeature::Comments => {
            !matches!(dialect, SqlDialect::Sqlite | SqlDialect::ClickHouse)
        }
        // DuckDB는 이미 있는 테이블의 제약을 지울 수 없고, 외래 키와 검사 제약을 더할 수도 없다.
        DesignFeature::ChangeConstraints => !matches!(
            dialect,
            SqlDialect::Sqlite | SqlDialect::ClickHouse | SqlDialect::DuckDb
        ),
        DesignFeature::Conversion => matches!(dialect, SqlDialect::Postgres | SqlDialect::DuckDb),
        DesignFeature::Cascade => matches!(dialect, SqlDialect::Postgres),
        // DuckDB에서는 시퀀스를 만들어 기본값에 `nextval('…')`을 적는다.
        DesignFeature::AutoNumber => {
            !matches!(dialect, SqlDialect::ClickHouse | SqlDialect::DuckDb)
        }
        DesignFeature::Transaction => {
            !matches!(dialect, SqlDialect::MySql) && dialect.has_transactions()
        }
    }
}

/// 타입 칸의 목록에 보일 흔한 타입.
#[must_use]
pub const fn common_types(dialect: SqlDialect) -> &'static [&'static str] {
    match dialect {
        SqlDialect::Postgres => &[
            "integer",
            "bigint",
            "numeric(12, 2)",
            "double precision",
            "boolean",
            "varchar(100)",
            "text",
            "date",
            "timestamp",
            "timestamptz",
            "uuid",
            "jsonb",
            "bytea",
        ],
        SqlDialect::MySql => &[
            "int",
            "bigint",
            "decimal(12, 2)",
            "double",
            "tinyint(1)",
            "varchar(100)",
            "text",
            "longtext",
            "date",
            "datetime",
            "timestamp",
            "json",
            "blob",
        ],
        SqlDialect::Sqlite => &["INTEGER", "REAL", "TEXT", "NUMERIC", "BLOB"],
        SqlDialect::SqlServer => &[
            "int",
            "bigint",
            "decimal(12, 2)",
            "float",
            "bit",
            "nvarchar(100)",
            "nvarchar(max)",
            "date",
            "datetime2",
            "datetimeoffset",
            "uniqueidentifier",
            "varbinary(max)",
        ],
        SqlDialect::DuckDb => &[
            "INTEGER",
            "BIGINT",
            "DECIMAL(12, 2)",
            "DOUBLE",
            "BOOLEAN",
            "VARCHAR",
            "DATE",
            "TIMESTAMP",
            "TIMESTAMP WITH TIME ZONE",
            "UUID",
            "JSON",
            "BLOB",
            "INTEGER[]",
        ],
        // 화면에서 테이블을 만들지 않는다([`DesignFeature::Tables`]).
        SqlDialect::ClickHouse => &[],
    }
}

/// 만든 문장과, 실행하기 전에 알릴 것.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableChange {
    /// 차례로 실행할 문장. 끝에 `;`가 없다. 비면 바꾼 것이 없다.
    pub statements: Vec<String>,
    /// 지우는 열의 처음 이름. 그 열의 값도 사라진다.
    pub dropped_columns: Vec<String>,
    /// 지우는 제약과 인덱스의 이름.
    pub dropped_keys: Vec<String>,
    /// 타입을 바꾸는 열의 이름.
    pub retyped: Vec<String>,
}

/// `draft`대로 `schema`에 새 테이블을 만드는 문장.
///
/// # Errors
///
/// 문장을 만들 수 없으면 까닭.
pub fn create_table_sql(
    schema: &str,
    draft: &TableDraft,
    dialect: SqlDialect,
) -> Result<TableChange, DraftProblem> {
    problem::check(draft, None, dialect)?;
    let statements = match dialect {
        SqlDialect::Postgres => postgres::create(schema, draft),
        SqlDialect::MySql => mysql::create(schema, draft),
        SqlDialect::Sqlite => sqlite::create(schema, draft),
        SqlDialect::SqlServer => sqlserver::create(schema, draft),
        SqlDialect::DuckDb => duckdb::create(schema, draft),
        SqlDialect::ClickHouse => return Err(DraftProblem::Unsupported),
    };
    Ok(TableChange {
        statements,
        ..TableChange::default()
    })
}

/// `design`을 `draft`대로 바꾸는 문장.
///
/// # Errors
///
/// 문장을 만들 수 없으면 까닭.
pub fn alter_table_sql(
    design: &TableDesign,
    draft: &TableDraft,
    dialect: SqlDialect,
) -> Result<TableChange, DraftProblem> {
    problem::check(draft, Some(design), dialect)?;
    let changes = write::Changes::new(design, draft);
    let statements = match dialect {
        SqlDialect::Postgres => postgres::alter(&changes),
        SqlDialect::MySql => mysql::alter(&changes),
        SqlDialect::Sqlite => sqlite::alter(&changes),
        SqlDialect::SqlServer => sqlserver::alter(&changes),
        SqlDialect::DuckDb => duckdb::alter(&changes),
        SqlDialect::ClickHouse => return Err(DraftProblem::Unsupported),
    };
    let names = |objects: &[&ObjectInfo]| -> Vec<String> {
        let named = objects.iter().filter_map(|object| object.name.as_deref());
        named.map(str::to_owned).collect()
    };
    Ok(TableChange {
        statements,
        dropped_columns: changes
            .dropped_columns
            .iter()
            .map(|column| column.name.to_string())
            .collect(),
        dropped_keys: [
            names(&changes.dropped_constraints),
            names(&changes.dropped_indexes),
        ]
        .concat(),
        retyped: changes
            .changed
            .iter()
            .filter(|change| change.retyped())
            .map(|change| change.now.name.trim().to_owned())
            .collect(),
    })
}
