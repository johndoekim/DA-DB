//! DB 구조(스키마, 관계, 열)를 나타내는 타입. 드라이버가 카탈로그를 읽어 이 타입으로 넘기고, 화면은 이
//! 타입으로 스키마 트리를 그린다.
//!
//! 이름은 DB가 준 원래 이름이다. 따옴표를 붙이지 않는다. SQL에 넣을 때는
//! [`quote_identifier`](crate::quote_identifier)가 붙인다.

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
