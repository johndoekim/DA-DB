//! 스키마 하나의 테이블과 외래 키 전체(#173). ER 다이어그램이 쓴다.
//!
//! 드라이버가 [`Connection::schema_map`](crate::Connection::schema_map)으로 준다. 테이블마다 조회하지 않고 한꺼번에 읽는다.
//! 드라이버가 카탈로그에서 받은 줄은 [`SchemaMap::of`]와 [`links_of`]로 묶는다.

use std::collections::HashMap;

use crate::{ColumnMeta, ForeignTarget, RelationInfo, RelationKind};

/// 스키마 하나의 테이블과, 그 테이블에 걸린 외래 키.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaMap {
    /// 테이블(파티션 테이블의 부모와 외부 테이블 포함). 뷰는 외래 키가 없어 넣지 않는다. 이름순이다.
    pub tables: Vec<MappedTable>,
    /// 가진 쪽이나 가리키는 쪽이 이 스키마에 있는 외래 키.
    pub links: Vec<TableLink>,
}

/// 테이블 하나와 그 열.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedTable {
    /// 테이블 이름.
    pub name: Box<str>,
    /// 종류.
    pub kind: RelationKind,
    /// 열. 정의 순서다.
    pub columns: Vec<ColumnMeta>,
}

impl SchemaMap {
    /// `relations`의 테이블마다 `columns`에서 그 열을 나누어 담는다. 뷰와 뷰의 열은 뺀다. `columns`는 테이블 이름과 열이고,
    /// 테이블 안의 순서만 맞으면 테이블끼리는 섞여 있어도 된다.
    #[must_use]
    pub fn of(
        relations: Vec<RelationInfo>,
        columns: impl IntoIterator<Item = (Box<str>, ColumnMeta)>,
        links: Vec<TableLink>,
    ) -> Self {
        let mut found: HashMap<Box<str>, Vec<ColumnMeta>> = HashMap::new();
        for (table, column) in columns {
            found.entry(table).or_default().push(column);
        }
        let tables = relations
            .into_iter()
            .filter(|relation| {
                !matches!(
                    relation.kind,
                    RelationKind::View | RelationKind::MaterializedView
                )
            })
            .map(|RelationInfo { name, kind }| MappedTable {
                columns: found.remove(&name).unwrap_or_default(),
                name,
                kind,
            })
            .collect();
        Self { tables, links }
    }
}

/// 외래 키 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableLink {
    /// 외래 키를 가진 테이블의 스키마.
    pub schema: Box<str>,
    /// 외래 키를 가진 테이블.
    pub table: Box<str>,
    /// 외래 키의 열.
    pub columns: Box<[Box<str>]>,
    /// 가리키는 테이블과 열. 열은 `columns`와 같은 순서다. 없는 테이블을 가리켜(SQLite) 알 수 없으면 비어 있다.
    pub target: ForeignTarget,
}

/// 외래 키의 열 한 쌍. 외래 키마다 이어서, 키 안의 순서로 온다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRow<K> {
    /// 외래 키를 가르는 값. 이어진 줄의 값이 같으면 한 외래 키다.
    pub key: K,
    /// 가진 테이블의 스키마와 이름, 그 열.
    pub from: [Box<str>; 3],
    /// 가리키는 테이블의 스키마와 이름, 그 열.
    pub to: [Box<str>; 3],
}

/// [`LinkRow`]들을 외래 키마다 묶는다.
#[must_use]
pub fn links_of<K: PartialEq>(rows: impl IntoIterator<Item = LinkRow<K>>) -> Vec<TableLink> {
    /// 모으는 중인 외래 키 하나: 가르는 값, 두 테이블, 두 쪽의 열.
    struct Open<K> {
        key: K,
        from: [Box<str>; 2],
        to: [Box<str>; 2],
        columns: Vec<Box<str>>,
        targets: Vec<Box<str>>,
    }
    let mut keys: Vec<Open<K>> = Vec::new();
    for LinkRow { key, from, to } in rows {
        let ([schema, table, column], [to_schema, to_table, target]) = (from, to);
        match keys.last_mut() {
            Some(open) if open.key == key => {
                open.columns.push(column);
                open.targets.push(target);
            }
            _ => keys.push(Open {
                key,
                from: [schema, table],
                to: [to_schema, to_table],
                columns: vec![column],
                targets: vec![target],
            }),
        }
    }
    keys.into_iter()
        .map(|open| {
            let ([schema, table], [to_schema, relation]) = (open.from, open.to);
            TableLink {
                schema,
                table,
                columns: open.columns.into(),
                target: ForeignTarget {
                    schema: to_schema,
                    relation,
                    columns: open.targets.into(),
                },
            }
        })
        .collect()
}
