//! 스키마 전체를 한 번에 읽은 것(#173)이 테이블마다 읽은 것과 같은지 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use dadb_core::{
    Connection, ConstraintKind, ObjectDetail, ObjectGroup, ObjectScope, RelationKind, SchemaMap,
    TableLink,
};

/// `schema`를 읽고, 테이블과 열이 따로 읽은 것과 같은지 본다.
pub async fn read_whole(conn: &mut dyn Connection, schema: &str) -> SchemaMap {
    let map = conn.schema_map(schema).await.expect("스키마를 읽어야 한다");
    let relations = conn
        .relations(schema)
        .await
        .expect("관계 목록을 읽어야 한다");
    let is_view =
        |kind: RelationKind| matches!(kind, RelationKind::View | RelationKind::MaterializedView);
    let expected: Vec<_> = relations
        .iter()
        .filter(|relation| !is_view(relation.kind))
        .map(|relation| (&relation.name, relation.kind))
        .collect();
    let found: Vec<_> = map
        .tables
        .iter()
        .map(|table| (&table.name, table.kind))
        .collect();
    assert_eq!(found, expected, "테이블과 그 순서");
    for table in &map.tables {
        let columns = conn
            .columns(schema, &table.name)
            .await
            .expect("열을 읽어야 한다");
        assert_eq!(table.columns, columns, "{}의 열", table.name);
    }
    map
}

/// `schema`의 테이블이 가진 외래 키가 테이블마다 읽은 제약과 같은지 본다.
pub async fn own_links_match(conn: &mut dyn Connection, schema: &str, map: &SchemaMap) {
    let mut one_by_one = Vec::new();
    for table in &map.tables {
        let scope = ObjectScope::Relation {
            schema,
            relation: &table.name,
        };
        let constraints = conn
            .objects(scope, ObjectGroup::Constraints)
            .await
            .expect("제약을 읽어야 한다");
        one_by_one.extend(constraints.into_iter().filter_map(|constraint| {
            let ObjectDetail::Constraint {
                kind: ConstraintKind::ForeignKey(target),
                columns,
            } = constraint.detail
            else {
                return None;
            };
            Some(TableLink {
                schema: schema.into(),
                table: table.name.clone(),
                columns,
                target,
            })
        }));
    }
    let own = map.links.iter().filter(|link| &*link.schema == schema);
    assert_eq!(shown(own), shown(&one_by_one));
}

/// 외래 키마다 `스키마.테이블(열) → 스키마.테이블(열)`. 이름순이다.
pub fn shown<'a>(links: impl IntoIterator<Item = &'a TableLink>) -> Vec<String> {
    let mut links: Vec<String> = links
        .into_iter()
        .map(|link| {
            format!(
                "{}.{}({}) → {}.{}({})",
                link.schema,
                link.table,
                link.columns.join(", "),
                link.target.schema,
                link.target.relation,
                link.target.columns.join(", ")
            )
        })
        .collect();
    links.sort_unstable();
    links
}
