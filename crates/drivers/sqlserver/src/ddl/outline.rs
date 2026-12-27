//! 스키마 전체의 구조(#174). DDL을 짓는 조회를 스키마의 관계 모두에 쓴다. 테이블이 몇 개든 여섯 번 묻는다: DB의 정렬 규칙, 관계와 뷰의
//! 글, 열, 인덱스, 검사 제약, 외래 키. 가린 열이 있으면 한 번 더 묻는다.

use std::collections::HashMap;

use dadb_core::{
    ColumnSource, OutlinedColumn, OutlinedPart, OutlinedRelation, PartKind, QueryError,
    RelationInfo, RelationKind, SchemaOutline, SqlDialect, module_body, without_home,
};

use super::{
    COMMENT, Cells, ColumnRow, ColumnValue, IndexRow, Module, Uniqueness, column_detail, columns,
    comment_join, constraint_rows, index_rows, module_cells,
};
use crate::catalog::{cell, object_filter, relation_kind, text_literal, text_rows};
use crate::connection::SqlServerConnection;
use crate::script::Rule;

const COLLATION_SQL: &str =
    "SELECT CONVERT(nvarchar(128), DATABASEPROPERTYEX(DB_NAME(), 'Collation'))";

pub(crate) async fn schema_outline(
    conn: &mut SqlServerConnection,
    schema: &str,
    relation: Option<&str>,
) -> Result<SchemaOutline, QueryError> {
    let home =
        |text: &str| -> Box<str> { without_home(text, schema, SqlDialect::SqlServer).into() };
    let scope = relation.map_or_else(
        || format!("s.name = {}", text_literal(schema)),
        |relation| object_filter(schema, relation),
    );
    let scope = format!("{scope} AND o.type IN ('U', 'V', 'ET') AND o.is_ms_shipped = 0");
    let (names, mut relations) = relations(conn, &scope, &home).await?;
    if relations.is_empty() {
        return Ok(SchemaOutline::default());
    }
    let ids = format!(
        "SELECT o.object_id FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         WHERE {scope}"
    );
    // 조회 사이에 새로 생긴 관계의 것은 버린다.
    let name_of = |owner: &str| names.get(owner).cloned();

    let columns: Vec<_> = columns(conn, &ids)
        .await?
        .into_iter()
        .filter_map(|row| Some((name_of(&row.owner)?, column(row, &home))))
        .collect();
    let mut parts = Vec::new();
    let mut unread = Vec::new();
    for (owner, row) in index_rows(conn, &ids).await? {
        let Some(owner) = name_of(&owner) else {
            continue;
        };
        if row.filtered && row.index.filter.is_none() {
            unread.push((owner, row.index.name));
        } else if let Some(part) = index(&row, &home) {
            parts.push((owner, part));
        }
    }
    for (owner, constraint) in constraint_rows(conn, &ids).await? {
        let Some(owner) = name_of(&owner) else {
            continue;
        };
        match constraint {
            Err(name) => unread.push((owner, name)),
            Ok(constraint) => parts.push((
                owner,
                OutlinedPart {
                    kind: match constraint.rule {
                        Rule::Check { .. } => PartKind::Check,
                        Rule::ForeignKey { .. } => PartKind::ForeignKey,
                    },
                    text: home(&constraint.definition()),
                    name: Some(constraint.name),
                },
            )),
        }
    }
    for (owner, name) in unread {
        if let Some(relation) = relations.iter_mut().find(|found| found.name == owner) {
            relation.unread.push(name);
        }
    }
    let mut outline = SchemaOutline::of(relations, columns, parts);
    let collation = text_rows(conn, COLLATION_SQL).await?;
    outline.collation = collation
        .first()
        .and_then(|row| cell(row, 0))
        .map(Into::into);
    Ok(outline)
}

/// 관계의 `object_id`마다 이름, 그리고 관계와 뷰의 글.
async fn relations(
    conn: &mut SqlServerConnection,
    scope: &str,
    home: &impl Fn(&str) -> Box<str>,
) -> Result<(HashMap<Box<str>, Box<str>>, Vec<OutlinedRelation>), QueryError> {
    let sql = format!(
        "SELECT o.object_id, o.name, {COMMENT}, {}, o.type, x.outside \
         FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN sys.sql_modules m ON m.object_id = o.object_id {} \
         CROSS JOIN (SELECT 0) missing (is_external) \
         OUTER APPLY (SELECT is_external AS outside FROM sys.tables t \
                      WHERE t.object_id = o.object_id) x \
         WHERE {scope} ORDER BY o.name COLLATE Latin1_General_100_BIN2",
        module_cells("o.object_id"),
        comment_join("o.object_id", "0"),
    );
    let mut names = HashMap::new();
    let mut relations = Vec::new();
    for row in text_rows(conn, &sql).await? {
        let mut cells = Cells::new(&row);
        let (id, name, comment) = (cells.required(), cells.required(), cells.text());
        let module = Module::read(&mut cells);
        let Some(kind) = relation_kind(&row, cells.next) else {
            continue;
        };
        names.insert(id, name.clone());
        let mut relation = OutlinedRelation::bare(RelationInfo { name, kind });
        relation.comment = comment;
        if kind == RelationKind::View {
            relation.definition = body(&module, home);
            relation.options = (!module.turned_off.is_empty()).then(|| {
                let settings = module.turned_off.iter();
                let settings: Vec<_> = settings.map(|name| format!("SET {name} OFF")).collect();
                settings.join(", ").into()
            });
        }
        relations.push(relation);
    }
    Ok((names, relations))
}

/// 뷰의 글에서 이름까지를 뺀 것. 암호화했거나 볼 권한이 없으면 `None`이다.
///
/// 서버는 만들 때 보낸 글을 그대로 둔다. 만든 도구의 줄바꿈이 달라 다르게 보이지 않게 줄바꿈을 맞춘다.
fn body(module: &Module, home: &impl Fn(&str) -> Box<str>) -> Option<Box<str>> {
    let definition = module.definition.as_ref().ok()?;
    Some(home(&module_body(definition).replace("\r\n", "\n")))
}

fn column(row: ColumnRow, home: &impl Fn(&str) -> Box<str>) -> OutlinedColumn {
    let column = &row.column;
    let mut extra: Vec<String> = Vec::new();
    if let ColumnValue::Identity {
        seed,
        increment,
        skips_replication,
    } = &column.value
    {
        // 거의 모든 번호가 1부터 1씩이다. 다를 때만 적는다.
        if (&**seed, &**increment) != ("1", "1") {
            extra.push(format!("IDENTITY({seed},{increment})"));
        }
        if *skips_replication {
            extra.push("NOT FOR REPLICATION".into());
        }
    }
    if column.sparse {
        extra.push("SPARSE".into());
    }
    if column.row_guid {
        extra.push("ROWGUIDCOL".into());
    }
    if let Some(function) = &column.mask {
        extra.push(format!(
            "MASKED WITH (FUNCTION = {})",
            text_literal(function)
        ));
    }
    // 정의에 쓸 수 없는 성질은 이름으로 적는다(암호화된 열 등).
    extra.extend(row.left_out.iter().map(|&name| name.to_owned()));
    let collation = column.collation.clone();

    let mut detail = column_detail(row);
    detail.meta.type_name = home(&detail.meta.type_name);
    if let Some(
        ColumnSource::Default(text)
        | ColumnSource::Generated {
            expression: text, ..
        },
    ) = &mut detail.source
    {
        *text = home(text);
    }
    OutlinedColumn {
        detail,
        collation,
        extra: (!extra.is_empty()).then(|| extra.join(" ").into()),
    }
}

/// 인덱스 하나. 힙이면 `None`이다.
fn index(row: &IndexRow, home: &impl Fn(&str) -> Box<str>) -> Option<OutlinedPart> {
    let index = &row.index;
    let text = match &*row.kind {
        "0" => return None,
        "1" | "2" | "5" | "6" => index.definition(),
        // XML, 공간, 해시 인덱스 등. 종류와 열만 견준다.
        _ => format!("{} INDEX ({})", row.type_desc, index.key_list()),
    };
    Some(OutlinedPart {
        kind: match index.uniqueness {
            Uniqueness::PrimaryKey => PartKind::PrimaryKey,
            Uniqueness::UniqueConstraint => PartKind::Unique,
            Uniqueness::UniqueIndex | Uniqueness::Plain => PartKind::Index,
        },
        name: Some(index.name.clone()),
        text: home(&text),
    })
}
