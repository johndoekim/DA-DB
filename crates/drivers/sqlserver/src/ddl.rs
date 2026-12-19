//! DDL과 관계 정보(#77).
//!
//! 서버는 테이블의 DDL을 주지 않아 카탈로그로 짓는다([`script`](crate::script)). 뷰, 함수, 프로시저, 트리거는 서버가 저장한 글
//! (`sys.sql_modules`)이다. 이름을 바꾼 뒤에도 옛 이름이 남아 있어 지금 이름으로 고친다([`rename_module`]).
//!
//! - 테이블에 넣는 것: 열(타입, DB와 다른 정렬, 계산 열, `IDENTITY`, `SPARSE`, `ROWGUIDCOL`, 가림 함수, 기본값), 키, 검사와
//!   외래 키, 행·열 저장 인덱스와 그 설정, 압축, 트리거, 주석(`MS_Description`)
//! - 글 앞에 주석으로만 알리는 것: 시스템 버전 관리, 메모리 최적화, 원장, 그래프, 파티션, 파일 테이블, 암호화된 열,
//!   XML·공간·벡터 인덱스 등. 이 글로 다시 만들면 달라지는 것들이다.
//! - 정의를 볼 권한(`VIEW DEFINITION`)이 없는 로그인에게 서버는 기본값, 계산 식, 검사 조건, 인덱스 조건을 NULL로 준다. 이것도 글 앞에
//!   알린다. 모르고 다시 만들면 다른 테이블이 된다.
//! - 넣지 않는 것: 소유자, 권한, 파일 그룹, 통계, 전문 검색 인덱스, 다른 확장 속성, 트리거 순서

use dadb_core::{
    ColumnDetail, ColumnKey, ColumnMeta, ColumnSource, Ddl, DdlGap, DdlTarget, IdentityKind,
    Nullability, ObjectGroup, ObjectScope, QueryError, RelationDetails, RelationSizes, SqlDialect,
    rename_module,
};

use crate::catalog::{
    TextRow, by_name, cell, flag, name_literal, object_filter, text_rows, type_cells, type_joins,
    type_text,
};
use crate::connection::SqlServerConnection;
use crate::script::{
    Cache, Column, ColumnValue, Constraint, DefaultValue, Index, IndexShape, KeyColumn, Rule,
    Sequence, Table, Uniqueness, describe, ident, index_statements, left_out_note, qualified,
};

/// 칸을 차례로 읽는다. 조회의 칸 차례와 읽는 차례가 같아야 한다.
struct Cells<'r> {
    row: &'r TextRow,
    next: usize,
}

impl<'r> Cells<'r> {
    fn new(row: &'r TextRow) -> Self {
        Self { row, next: 0 }
    }

    fn text(&mut self) -> Option<Box<str>> {
        self.next += 1;
        cell(self.row, self.next - 1).map(Into::into)
    }

    /// 늘 있는 칸.
    fn required(&mut self) -> Box<str> {
        self.text().unwrap_or_default()
    }

    fn flag(&mut self) -> bool {
        self.next += 1;
        flag(self.row, self.next - 1)
    }

    fn number(&mut self) -> Option<u64> {
        self.text().and_then(|text| text.parse().ok())
    }

    /// [`type_cells`]의 여섯 칸.
    fn type_text(&mut self) -> String {
        self.next += 6;
        type_text(self.row, self.next - 6)
    }
}

/// 찾은 DDL.
enum Found {
    Statements(Vec<String>),
    Missing,
    Gap(DdlGap),
}

pub(crate) async fn ddl(
    conn: &mut SqlServerConnection,
    target: DdlTarget<'_>,
) -> Result<Ddl, QueryError> {
    use ObjectGroup::{Constraints, Functions, Indexes, Procedures, Sequences, Triggers};
    let found = match target {
        DdlTarget::Relation { schema, name, .. } => relation_ddl(conn, schema, name).await?,
        DdlTarget::Object {
            scope: ObjectScope::Schema(schema),
            group,
            name,
            ..
        } => match group {
            Functions | Procedures => module_ddl(conn, schema, name, None).await?,
            Sequences => sequence_ddl(conn, schema, name).await?,
            Constraints | Indexes | Triggers => Found::Missing,
        },
        DdlTarget::Object {
            scope: ObjectScope::Relation { schema, relation },
            group,
            name,
            ..
        } => match group {
            Triggers => module_ddl(conn, schema, name, Some(relation)).await?,
            Indexes => index_ddl(conn, schema, relation, name).await?,
            Constraints => constraint_ddl(conn, schema, relation, name).await?,
            Functions | Procedures | Sequences => Found::Missing,
        },
    };
    Ok(match found {
        Found::Statements(statements) => Ddl::from_statements(SqlDialect::SqlServer, statements),
        Found::Missing => Ddl::Missing,
        Found::Gap(gap) => Ddl::Unavailable(gap),
    })
}

/// 서버가 저장한 글 하나.
struct Module {
    definition: Result<Box<str>, DdlGap>,
    /// 꺼진 채 만든 세션 설정.
    turned_off: Vec<&'static str>,
}

/// [`Module::read`]가 읽는 칸. `id`는 객체 번호를 주는 식이고, `m`은 그 객체의 `sys.sql_modules`다.
fn module_cells(id: &str) -> String {
    format!(
        "CASE WHEN m.object_id IS NULL THEN 0 ELSE 1 END, m.definition, \
         OBJECTPROPERTY({id}, 'IsEncrypted'), m.uses_ansi_nulls, m.uses_quoted_identifier"
    )
}

impl Module {
    fn read(cells: &mut Cells<'_>) -> Self {
        let (is_sql, definition, encrypted) = (cells.flag(), cells.text(), cells.flag());
        let gap = if !is_sql {
            // CLR 객체에는 T-SQL 글이 없다.
            DdlGap::Unsupported
        } else if encrypted {
            DdlGap::Encrypted
        } else {
            DdlGap::NoPrivilege
        };
        Self {
            definition: definition.ok_or(gap),
            turned_off: ["ANSI_NULLS", "QUOTED_IDENTIFIER"]
                .into_iter()
                .filter(|_| !cells.flag())
                .collect(),
        }
    }

    /// 다시 만드는 문장들. 서버는 만들 때의 `ANSI_NULLS`와 `QUOTED_IDENTIFIER`를 객체마다 기억하므로, 꺼진 채 만든 객체는 그
    /// 설정으로 만든 뒤 되돌린다. `parent`는 트리거가 걸린 관계다.
    fn statements(
        &self,
        schema: &str,
        name: &str,
        parent: Option<&str>,
    ) -> Result<Vec<String>, DdlGap> {
        let definition = self.definition.as_ref().map_err(|gap| *gap)?;
        let set = |value: &'static str| {
            self.turned_off
                .iter()
                .map(move |setting| format!("SET {setting} {value}"))
        };
        Ok(set("OFF")
            .chain([rename_module(definition, schema, name, parent).into_owned()])
            .chain(set("ON"))
            .collect())
    }
}

/// 뷰, 함수, 프로시저, 트리거. `parent`는 트리거가 걸린 관계다.
async fn module_ddl(
    conn: &mut SqlServerConnection,
    schema: &str,
    name: &str,
    parent: Option<&str>,
) -> Result<Found, QueryError> {
    let placed = match parent {
        Some(parent) => format!(
            "o.type IN ('TR', 'TA') AND p.name = {}",
            name_literal(parent)
        ),
        None => "o.type NOT IN ('TR', 'TA')".to_owned(),
    };
    let sql = format!(
        "SELECT {} FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN sys.objects p ON p.object_id = o.parent_object_id \
         LEFT JOIN sys.sql_modules m ON m.object_id = o.object_id \
         WHERE {} AND {placed}",
        module_cells("o.object_id"),
        object_filter(schema, name)
    );
    let rows = text_rows(conn, &sql).await?;
    Ok(match rows.first() {
        None => Found::Missing,
        Some(row) => match Module::read(&mut Cells::new(row)).statements(schema, name, parent) {
            Ok(statements) => Found::Statements(statements),
            Err(gap) => Found::Gap(gap),
        },
    })
}

/// 주석 글. [`comment_join`]과 함께 쓴다.
const COMMENT: &str = "CONVERT(nvarchar(4000), ep.value)";

/// 객체(`minor` 0)나 열(`minor`가 열 번호)의 주석을 잇는 글.
fn comment_join(major: &str, minor: &str) -> String {
    format!(
        "LEFT JOIN sys.extended_properties ep ON ep.class = 1 AND ep.major_id = {major} \
         AND ep.minor_id = {minor} AND ep.name = N'MS_Description'"
    )
}

/// 관계 하나.
struct Relation {
    /// `object_id`
    id: Box<str>,
    is_view: bool,
    /// `스키마.이름`
    name: String,
    comment: Option<Box<str>>,
}

async fn relation(
    conn: &mut SqlServerConnection,
    schema: &str,
    name: &str,
) -> Result<Option<Relation>, QueryError> {
    let sql = format!(
        "SELECT o.object_id, CASE o.type WHEN 'V' THEN 1 ELSE 0 END, {COMMENT} \
         FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id {} \
         WHERE {} AND o.type IN ('U', 'V', 'ET')",
        comment_join("o.object_id", "0"),
        object_filter(schema, name)
    );
    Ok(text_rows(conn, &sql).await?.first().map(|row| {
        let mut cells = Cells::new(row);
        Relation {
            id: cells.required(),
            is_view: cells.flag(),
            name: qualified(schema, name),
            comment: cells.text(),
        }
    }))
}

async fn relation_ddl(
    conn: &mut SqlServerConnection,
    schema: &str,
    name: &str,
) -> Result<Found, QueryError> {
    let Some(relation) = relation(conn, schema, name).await? else {
        return Ok(Found::Missing);
    };
    let columns = columns(conn, &relation.id).await?;
    let path = [
        ("SCHEMA", schema),
        (if relation.is_view { "VIEW" } else { "TABLE" }, name),
    ];
    let comments: Vec<String> = relation
        .comment
        .iter()
        .map(|text| describe(text, &path))
        .chain(columns.iter().filter_map(|row| {
            let column = ("COLUMN", &*row.column.name);
            Some(describe(
                row.comment.as_deref()?,
                &[path[0], path[1], column],
            ))
        }))
        .collect();
    let mut statements = if relation.is_view {
        match module_ddl(conn, schema, name, None).await? {
            Found::Statements(mut statements) => {
                let indexes = indexes(conn, &relation.id).await?;
                // 뷰 글 앞에 적으면 서버가 그 주석까지 뷰의 글로 저장한다.
                if !indexes.left_out.is_empty() {
                    statements.push(left_out_note(&indexes.left_out).trim_end().to_owned());
                }
                statements.extend(index_statements(&indexes.listed, &relation.name));
                statements
            }
            other => return Ok(other),
        }
    } else {
        match table(conn, &relation, columns).await? {
            Some(table) => table.statements(),
            None => return Ok(Found::Gap(DdlGap::Unsupported)),
        }
    };
    statements.extend(triggers(conn, &relation, schema, name).await?);
    statements.extend(comments);
    Ok(Found::Statements(statements))
}

/// 테이블을 만드는 데 필요한 것. 외부 테이블이면 `None`이다.
async fn table(
    conn: &mut SqlServerConnection,
    relation: &Relation,
    columns: Vec<ColumnRow>,
) -> Result<Option<Table>, QueryError> {
    let Some(mut left_out) = unusual_properties(conn, &relation.id).await? else {
        return Ok(None);
    };
    let indexes = indexes(conn, &relation.id).await?;
    let constraints = constraints(conn, &relation.id).await?;
    left_out.extend(columns.iter().filter_map(|row| {
        row.left_out
            .as_ref()
            .map(|what| format!("{what} {}", ident(&row.column.name)))
    }));
    left_out.extend(indexes.left_out);
    left_out.extend(
        constraints
            .hidden
            .iter()
            .map(|name| format!("볼 권한이 없는 제약 {}", ident(name))),
    );
    Ok(Some(Table {
        name: relation.name.clone(),
        columns: columns.into_iter().map(|row| row.column).collect(),
        indexes: indexes.listed,
        constraints: constraints.listed,
        options: indexes.heap_options,
        left_out,
    }))
}

/// 테이블의 성질 가운데 글에 넣지 않는 것의 이름. 외부 테이블이면 `None`이다.
///
/// 새 서버에만 있는 칸은 옛 서버에서 0으로 읽힌다: 안쪽 표에 그 칸이 없으면 서버는 바깥(`missing`)의 같은 이름을 쓴다.
async fn unusual_properties(
    conn: &mut SqlServerConnection,
    id: &str,
) -> Result<Option<Vec<String>>, QueryError> {
    const PROPERTIES: [(&str, &str); 6] = [
        ("temporal_type", "시스템 버전 관리"),
        ("is_memory_optimized", "메모리 최적화"),
        ("is_filetable", "파일 테이블"),
        ("is_node", "그래프 노드"),
        ("is_edge", "그래프 간선"),
        ("ledger_type", "원장"),
    ];
    let names = PROPERTIES.map(|(name, _)| name).join(", ");
    let sql = format!(
        "SELECT x.* FROM (SELECT 0, {}) missing (is_external, {names}) \
         CROSS APPLY (SELECT is_external AS p, {} FROM sys.tables t WHERE t.object_id = {id}) x",
        PROPERTIES.map(|_| "0").join(", "),
        PROPERTIES
            .map(|(name, _)| format!("{name} AS p_{name}"))
            .join(", "),
    );
    let rows = text_rows(conn, &sql).await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let is_set = |index: usize| cell(row, index).is_some_and(|value| value != "0");
    if is_set(0) {
        return Ok(None);
    }
    Ok(Some(
        PROPERTIES
            .iter()
            .enumerate()
            .filter(|(index, _)| is_set(index + 1))
            .map(|(_, (_, label))| (*label).to_owned())
            .collect(),
    ))
}

/// 열 하나: 글에 넣을 것과 관계 정보에만 쓰는 것.
struct ColumnRow {
    column: Column,
    primary: bool,
    comment: Option<Box<str>>,
    /// 글에 넣지 않는 성질.
    left_out: Option<Box<str>>,
}

async fn columns(conn: &mut SqlServerConnection, id: &str) -> Result<Vec<ColumnRow>, QueryError> {
    let sql = format!(
        "SELECT x.masked, c.name, {}, xs.name, xc.name, c.is_xml_document, c.is_nullable, \
                CASE WHEN EXISTS (SELECT 1 FROM sys.indexes i JOIN sys.index_columns ic \
                       ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
                     WHERE i.object_id = c.object_id AND i.is_primary_key = 1 \
                       AND ic.column_id = c.column_id AND ic.key_ordinal > 0) THEN 1 ELSE 0 END, \
                CASE WHEN c.collation_name <> d.collation_name AND t.is_user_defined = 0 \
                     THEN c.collation_name END, \
                c.is_sparse, c.is_rowguidcol, \
                CONVERT(nvarchar(40), i.seed_value), CONVERT(nvarchar(40), i.increment_value), \
                i.is_not_for_replication, cc.definition, cc.is_persisted, \
                CASE df.is_system_named WHEN 0 THEN df.name END, df.definition, {COMMENT}, \
                CASE WHEN x.encrypted <> 0 THEN N'암호화된 열' \
                     WHEN x.generated <> 0 THEN N'서버가 채우는 열' \
                     WHEN c.is_filestream = 1 THEN N'FILESTREAM 열' \
                     WHEN c.is_column_set = 1 THEN N'열 집합' \
                     WHEN c.rule_object_id <> 0 \
                       OR (c.default_object_id <> 0 AND df.object_id IS NULL) \
                     THEN N'따로 만들어 붙인 기본값이나 규칙' \
                     WHEN c.is_computed = 1 AND cc.definition IS NULL THEN N'볼 권한이 없는 계산 식' \
                     WHEN df.object_id IS NOT NULL AND df.definition IS NULL \
                     THEN N'볼 권한이 없는 기본값' END \
         FROM sys.columns c {} {} \
         LEFT JOIN sys.identity_columns i ON i.object_id = c.object_id AND i.column_id = c.column_id \
         LEFT JOIN sys.computed_columns cc ON cc.object_id = c.object_id AND cc.column_id = c.column_id \
         LEFT JOIN sys.default_constraints df ON df.object_id = c.default_object_id \
         LEFT JOIN (sys.xml_schema_collections xc JOIN sys.schemas xs ON xs.schema_id = xc.schema_id) \
           ON xc.xml_collection_id = c.xml_collection_id AND c.xml_collection_id > 0 \
         CROSS JOIN (SELECT collation_name FROM sys.databases WHERE database_id = DB_ID()) d \
         CROSS JOIN (SELECT 0, 0, 0) missing (is_masked, encryption_type, generated_always_type) \
         CROSS APPLY (SELECT is_masked AS masked, encryption_type AS encrypted, \
                             generated_always_type AS generated FROM sys.columns y \
                      WHERE y.object_id = c.object_id AND y.column_id = c.column_id) x \
         WHERE c.object_id = {id} ORDER BY c.column_id",
        type_cells("c"),
        type_joins("c"),
        comment_join("c.object_id", "c.column_id"),
    );
    let rows = text_rows(conn, &sql).await?;
    let mut columns: Vec<ColumnRow> = rows.iter().map(column_row).collect();
    // 가림 함수의 표는 2016부터 있다. 가린 열이 있을 때만 읽는다.
    if rows.iter().any(|row| flag(row, 0)) {
        let sql =
            format!("SELECT name, masking_function FROM sys.masked_columns WHERE object_id = {id}");
        for mask in text_rows(conn, &sql).await? {
            let mut cells = Cells::new(&mask);
            let (name, function) = (cells.required(), cells.text());
            if let Some(row) = columns.iter_mut().find(|row| row.column.name == name) {
                // 서버는 이 글만 따옴표를 겹쳐 쓴 채로 저장한다.
                row.column.mask = function.map(|text| text.replace("''", "'").into());
            }
        }
    }
    Ok(columns)
}

/// [`columns`]의 줄 하나.
fn column_row(row: &TextRow) -> ColumnRow {
    let mut cells = Cells { row, next: 1 };
    let name = cells.required();
    let mut type_text = cells.type_text();
    let collection = cells.text().zip(cells.text());
    let document = if cells.flag() { "DOCUMENT " } else { "" };
    if let Some((schema, collection)) = collection {
        type_text = format!("xml({document}{})", qualified(&schema, &collection));
    }
    let (nullable, primary) = (cells.flag(), cells.flag());
    let collation = cells.text();
    let (sparse, row_guid) = (cells.flag(), cells.flag());
    let identity = cells.text().zip(cells.text());
    let skips_replication = cells.flag();
    let (expression, persisted) = (cells.text(), cells.flag());
    let (default_name, default) = (cells.text(), cells.text());
    let value = match (expression, identity) {
        (Some(expression), _) => ColumnValue::Computed {
            expression,
            persisted,
        },
        (None, Some((seed, increment))) => ColumnValue::Identity {
            seed,
            increment,
            skips_replication,
        },
        (None, None) => ColumnValue::Plain,
    };
    ColumnRow {
        column: Column {
            name,
            type_text,
            collation,
            value,
            sparse,
            row_guid,
            nullable,
            mask: None,
            default: default.map(|definition| DefaultValue {
                name: default_name,
                definition,
            }),
        },
        primary,
        comment: cells.text(),
        left_out: cells.text(),
    }
}

fn column_detail(row: ColumnRow) -> ColumnDetail {
    let Column {
        name,
        type_text,
        value,
        nullable,
        default,
        ..
    } = row.column;
    ColumnDetail {
        meta: ColumnMeta {
            name,
            type_name: type_text.into(),
            nullability: if nullable {
                Nullability::Nullable
            } else {
                Nullability::NotNull
            },
            key: if row.primary {
                ColumnKey::Primary
            } else {
                ColumnKey::Plain
            },
        },
        source: match value {
            ColumnValue::Computed {
                expression,
                persisted,
            } => Some(ColumnSource::Generated {
                expression,
                stored: persisted,
            }),
            ColumnValue::Identity { .. } => {
                Some(ColumnSource::Identity(IdentityKind::AutoIncrement))
            }
            ColumnValue::Plain => default.map(|default| ColumnSource::Default(default.definition)),
        },
        comment: row.comment,
    }
}

/// 관계의 인덱스와 힙(클러스터 인덱스가 없는 테이블)의 설정.
#[derive(Default)]
struct Indexes {
    /// 기본 키, 고유 제약, 나머지 순서이고 그 안에서는 이름순이다.
    listed: Vec<Index>,
    heap_options: Vec<String>,
    /// 글로 지을 수 없는 인덱스의 이름과 까닭.
    gaps: Vec<(Box<str>, DdlGap)>,
    /// 기본이 아닌 곳에 두는 인덱스의 이름과 그곳. 글에 넣지 않는다.
    placed: Vec<(Box<str>, String)>,
    left_out: Vec<String>,
}

impl Indexes {
    /// 인덱스나 키 하나를 따로 만드는 문장들. 글에 넣지 않는 것이 있으면 앞에 적는다.
    fn single(&self, name: &str, mut statements: Vec<String>) -> Found {
        let left_out: Vec<String> = self
            .placed
            .iter()
            .filter(|(known, _)| **known == *name)
            .map(|(_, place)| place.clone())
            .collect();
        if let Some(first) = statements.first_mut() {
            first.insert_str(0, &left_out_note(&left_out));
        }
        Found::Statements(statements)
    }
}

async fn indexes(conn: &mut SqlServerConnection, id: &str) -> Result<Indexes, QueryError> {
    let sql = format!(
        "SELECT i.name, c.name, ic.is_descending_key, ic.is_included_column, \
                i.type, i.type_desc, i.is_primary_key, i.is_unique_constraint, i.is_unique, \
                COALESCE(k.is_system_named, 0), i.is_disabled, i.filter_definition, i.has_filter, \
                CASE WHEN ds.type = 'PS' THEN N'파티션 구성표' \
                     WHEN ds.type = 'FG' AND ds.is_default = 0 THEN N'파일 그룹' END, ds.name, \
                i.is_padded, i.fill_factor, i.ignore_dup_key, i.allow_row_locks, \
                i.allow_page_locks, x.sequential, \
                (SELECT MAX(p.data_compression_desc) FROM sys.partitions p \
                 WHERE p.object_id = i.object_id AND p.index_id = i.index_id) \
         FROM sys.indexes i \
         LEFT JOIN sys.key_constraints k ON k.parent_object_id = i.object_id \
          AND k.unique_index_id = i.index_id \
         LEFT JOIN sys.data_spaces ds ON ds.data_space_id = i.data_space_id \
         LEFT JOIN (sys.index_columns ic JOIN sys.columns c \
                    ON c.object_id = ic.object_id AND c.column_id = ic.column_id) \
           ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
          AND (ic.key_ordinal > 0 OR ic.is_included_column = 1) \
         CROSS JOIN (SELECT 0) missing (optimize_for_sequential_key) \
         CROSS APPLY (SELECT optimize_for_sequential_key AS sequential FROM sys.indexes y \
                      WHERE y.object_id = i.object_id AND y.index_id = i.index_id) x \
         WHERE i.object_id = {id} AND i.is_hypothetical = 0 \
         ORDER BY i.is_primary_key DESC, i.is_unique_constraint DESC, i.name, \
                  ic.is_included_column, ic.key_ordinal, ic.index_column_id"
    );
    let rows = text_rows(conn, &sql).await?;
    let mut found = Indexes::default();
    for members in rows.chunk_by(|a, b| cell(a, 0) == cell(b, 0)) {
        let IndexRow {
            index,
            filtered,
            kind,
            type_desc,
            place,
        } = index_row(members);
        if let Some(place) = place {
            if !found.left_out.contains(&place) {
                found.left_out.push(place.clone());
            }
            found.placed.push((index.name.clone(), place));
        }
        match &*kind {
            // 힙. 이름이 없다.
            "0" => found.heap_options = index.options,
            "1" | "2" | "5" | "6" if filtered && index.filter.is_none() => {
                found
                    .left_out
                    .push(format!("볼 권한이 없는 인덱스 {}", ident(&index.name)));
                found.gaps.push((index.name, DdlGap::NoPrivilege));
            }
            "1" | "2" | "5" | "6" => found.listed.push(index),
            _ => {
                found
                    .left_out
                    .push(format!("{type_desc} 인덱스 {}", ident(&index.name)));
                found.gaps.push((index.name, DdlGap::Unsupported));
            }
        }
    }
    Ok(found)
}

struct IndexRow {
    index: Index,
    /// 일부 행만 담는지. 그 조건을 볼 권한이 없으면 `index.filter`가 비어 있다.
    filtered: bool,
    /// `sys.indexes.type`
    kind: Box<str>,
    type_desc: Box<str>,
    /// 파티션 구성표나 기본이 아닌 파일 그룹에 두면 그 이름.
    place: Option<String>,
}

/// 인덱스 하나의 줄들. 열 세 칸만 줄마다 다르다.
fn index_row(members: &[TextRow]) -> IndexRow {
    let mut cells = Cells {
        row: &members[0],
        next: 4,
    };
    let (kind, type_desc) = (cells.required(), cells.required());
    let columnstore = matches!(&*kind, "5" | "6");
    let uniqueness = match (cells.flag(), cells.flag(), cells.flag()) {
        (true, _, _) => Uniqueness::PrimaryKey,
        (_, true, _) => Uniqueness::UniqueConstraint,
        (_, _, true) => Uniqueness::UniqueIndex,
        _ => Uniqueness::Plain,
    };
    let (server_named, disabled) = (cells.flag(), cells.flag());
    let (filter, filtered) = (cells.text(), cells.flag());
    let (place, place_name) = (cells.text(), cells.required());
    let options = index_options(&mut cells, matches!(&*kind, "1" | "2"));
    let (mut keys, mut included) = (Vec::new(), Vec::new());
    for row in members {
        let mut cells = Cells { row, next: 1 };
        let Some(name) = cells.text() else {
            continue;
        };
        let (descending, is_included) = (cells.flag(), cells.flag());
        // 열 저장 인덱스의 열은 모두 포함 열로 적혀 있다.
        if is_included && !columnstore {
            included.push(name);
        } else {
            keys.push(KeyColumn { name, descending });
        }
    }
    IndexRow {
        index: Index {
            name: cell(&members[0], 0).unwrap_or_default().into(),
            server_named,
            uniqueness,
            shape: if columnstore {
                IndexShape::Columnstore
            } else {
                IndexShape::Rows
            },
            clustered: matches!(&*kind, "1" | "5"),
            disabled,
            keys,
            included,
            filter,
            options,
        },
        filtered,
        kind,
        type_desc,
        place: place.map(|kind| format!("{kind} {}", ident(&place_name))),
    }
}

/// 기본과 다른 설정. 잠금과 중복 처리는 행을 담는 인덱스(`rows`)에만 쓸 수 있다.
fn index_options(cells: &mut Cells<'_>, rows: bool) -> Vec<String> {
    let padded = cells.flag();
    let fill_factor = cells.number().unwrap_or_default();
    let ignores_duplicates = cells.flag();
    let (row_locks, page_locks) = (cells.flag(), cells.flag());
    let sequential = cells.flag();
    let compression = cells
        .text()
        .filter(|kind| !matches!(&**kind, "NONE" | "COLUMNSTORE"));
    [
        (padded, "PAD_INDEX = ON".to_owned()),
        (fill_factor != 0, format!("FILLFACTOR = {fill_factor}")),
        (ignores_duplicates, "IGNORE_DUP_KEY = ON".to_owned()),
        (!row_locks, "ALLOW_ROW_LOCKS = OFF".to_owned()),
        (!page_locks, "ALLOW_PAGE_LOCKS = OFF".to_owned()),
        (sequential, "OPTIMIZE_FOR_SEQUENTIAL_KEY = ON".to_owned()),
    ]
    .into_iter()
    .filter(|(differs, _)| rows && *differs)
    .map(|(_, option)| option)
    .chain(compression.map(|kind| format!("DATA_COMPRESSION = {kind}")))
    .collect()
}

/// 관계의 검사 제약과 외래 키. 그 안에서는 이름순이다.
struct Constraints {
    listed: Vec<Constraint>,
    /// 조건이나 대상 테이블을 볼 권한이 없는 제약의 이름.
    hidden: Vec<Box<str>>,
}

async fn constraints(conn: &mut SqlServerConnection, id: &str) -> Result<Constraints, QueryError> {
    let checks = format!(
        "SELECT name, is_system_named, is_disabled, is_not_for_replication, definition \
         FROM sys.check_constraints WHERE parent_object_id = {id} ORDER BY name"
    );
    let foreign = format!(
        "SELECT f.name, f.is_system_named, f.is_disabled, f.is_not_for_replication, \
                rs.name, r.name, f.delete_referential_action_desc, f.update_referential_action_desc, \
                c.name, rc.name \
         FROM sys.foreign_keys f \
         JOIN sys.foreign_key_columns fc ON fc.constraint_object_id = f.object_id \
         JOIN sys.columns c ON c.object_id = fc.parent_object_id AND c.column_id = fc.parent_column_id \
         LEFT JOIN sys.objects r ON r.object_id = f.referenced_object_id \
         LEFT JOIN sys.schemas rs ON rs.schema_id = r.schema_id \
         LEFT JOIN sys.columns rc ON rc.object_id = fc.referenced_object_id \
          AND rc.column_id = fc.referenced_column_id \
         WHERE f.parent_object_id = {id} ORDER BY f.name, fc.constraint_column_id"
    );
    let mut found = Constraints {
        listed: Vec::new(),
        hidden: Vec::new(),
    };
    for (sql, read) in [
        (
            checks,
            check_rule as fn(&mut Cells<'_>, &[TextRow]) -> Option<Rule>,
        ),
        (foreign, foreign_rule),
    ] {
        for (name, members) in by_name(&text_rows(conn, &sql).await?) {
            let mut cells = Cells {
                row: &members[0],
                next: 1,
            };
            let (server_named, disabled) = (cells.flag(), cells.flag());
            let skips_replication = cells.flag();
            match read(&mut cells, members) {
                Some(rule) => found.listed.push(Constraint {
                    name: name.into(),
                    server_named,
                    disabled,
                    rule,
                    skips_replication,
                }),
                None => found.hidden.push(name.into()),
            }
        }
    }
    Ok(found)
}

fn check_rule(cells: &mut Cells<'_>, _: &[TextRow]) -> Option<Rule> {
    let definition = cells.text()?;
    Some(Rule::Check { definition })
}

fn foreign_rule(cells: &mut Cells<'_>, members: &[TextRow]) -> Option<Rule> {
    let target = cells.text().zip(cells.text());
    // `SET_NULL` 같은 글이다.
    let mut action = || {
        cells
            .text()
            .map(|text| text.replace('_', " "))
            .filter(|text| text != "NO ACTION")
    };
    let (on_delete, on_update) = (action(), action());
    let names = |index: usize| -> Vec<Box<str>> {
        members
            .iter()
            .filter_map(|row| cell(row, index))
            .map(Into::into)
            .collect()
    };
    let (schema, relation) = target?;
    Some(Rule::ForeignKey {
        columns: names(8),
        target: qualified(&schema, &relation),
        target_columns: names(9),
        on_delete,
        on_update,
    })
}

/// 관계에 걸린 트리거를 만드는 문장들. 글을 볼 수 없는 트리거는 까닭과 이름을 주석으로 적는다.
async fn triggers(
    conn: &mut SqlServerConnection,
    relation: &Relation,
    schema: &str,
    relation_name: &str,
) -> Result<Vec<String>, QueryError> {
    let sql = format!(
        "SELECT tr.name, tr.is_disabled, {} FROM sys.triggers tr \
         LEFT JOIN sys.sql_modules m ON m.object_id = tr.object_id \
         WHERE tr.parent_id = {} AND tr.is_ms_shipped = 0 ORDER BY tr.name",
        module_cells("tr.object_id"),
        relation.id
    );
    let mut statements = Vec::new();
    for row in text_rows(conn, &sql).await? {
        let mut cells = Cells::new(&row);
        let (name, disabled) = (cells.required(), cells.flag());
        match Module::read(&mut cells).statements(schema, &name, Some(relation_name)) {
            Ok(module) => {
                statements.extend(module);
                if disabled {
                    statements.push(format!(
                        "DISABLE TRIGGER {} ON {}",
                        qualified(schema, &name),
                        relation.name
                    ));
                }
            }
            Err(gap) => {
                let why = match gap {
                    DdlGap::Encrypted => "암호화된 트리거",
                    DdlGap::NoPrivilege => "볼 권한이 없는 트리거",
                    DdlGap::Unsupported | DdlGap::PartOfTable => "CLR 트리거",
                };
                let note = left_out_note(&[format!("{why} {}", ident(&name))]);
                statements.push(note.trim_end().to_owned());
            }
        }
    }
    Ok(statements)
}

async fn index_ddl(
    conn: &mut SqlServerConnection,
    schema: &str,
    relation_name: &str,
    name: &str,
) -> Result<Found, QueryError> {
    let Some(relation) = relation(conn, schema, relation_name).await? else {
        return Ok(Found::Missing);
    };
    let mut found = indexes(conn, &relation.id).await?;
    if let Some((_, gap)) = found.gaps.iter().find(|(known, _)| **known == *name) {
        return Ok(Found::Gap(*gap));
    }
    found.listed.retain(|index| *index.name == *name);
    let statements = match found.listed.first() {
        None => return Ok(Found::Missing),
        Some(key) if key.is_constraint() => vec![key.statement(&relation.name)],
        Some(_) => index_statements(&found.listed, &relation.name),
    };
    Ok(found.single(name, statements))
}

async fn constraint_ddl(
    conn: &mut SqlServerConnection,
    schema: &str,
    relation_name: &str,
    name: &str,
) -> Result<Found, QueryError> {
    let Some(relation) = relation(conn, schema, relation_name).await? else {
        return Ok(Found::Missing);
    };
    let keys = indexes(conn, &relation.id).await?;
    if let Some(key) = keys
        .listed
        .iter()
        .find(|index| index.is_constraint() && *index.name == *name)
    {
        return Ok(keys.single(name, vec![key.statement(&relation.name)]));
    }
    let constraints = constraints(conn, &relation.id).await?;
    if constraints.hidden.iter().any(|hidden| **hidden == *name) {
        return Ok(Found::Gap(DdlGap::NoPrivilege));
    }
    Ok(constraints
        .listed
        .iter()
        .find(|constraint| *constraint.name == *name)
        .map_or(Found::Missing, |constraint| {
            Found::Statements(constraint.statements(&relation.name))
        }))
}

async fn sequence_ddl(
    conn: &mut SqlServerConnection,
    schema: &str,
    name: &str,
) -> Result<Found, QueryError> {
    // `sys.sequences`에는 길이 칸이 없다. 시퀀스가 쓰는 타입은 길이를 적지 않는다.
    let sql = format!(
        "SELECT t.name, t.is_user_defined, ts.name, 0, o.precision, o.scale, \
                CONVERT(nvarchar(40), o.start_value), CONVERT(nvarchar(40), o.increment), \
                CONVERT(nvarchar(40), o.minimum_value), CONVERT(nvarchar(40), o.maximum_value), \
                o.is_cycling, o.is_cached, o.cache_size \
         FROM sys.sequences o JOIN sys.schemas s ON s.schema_id = o.schema_id {} WHERE {}",
        type_joins("o"),
        object_filter(schema, name)
    );
    let rows = text_rows(conn, &sql).await?;
    Ok(rows.first().map_or(Found::Missing, |row| {
        let mut cells = Cells::new(row);
        let sequence = Sequence {
            type_text: cells.type_text(),
            start: cells.required(),
            increment: cells.required(),
            minimum: cells.required(),
            maximum: cells.required(),
            cycles: cells.flag(),
            cache: match (cells.flag(), cells.text()) {
                (false, _) => Cache::Off,
                (true, None) => Cache::ServerSize,
                (true, Some(size)) => Cache::Size(size),
            },
        };
        Found::Statements(vec![sequence.statement(&qualified(schema, name))])
    }))
}

/// 관계 정보. 행 수와 크기는 서버가 세어 두는 값이다. 뷰에는 인덱싱된 뷰에만 있다.
pub(crate) async fn relation_details(
    conn: &mut SqlServerConnection,
    schema: &str,
    name: &str,
) -> Result<Option<RelationDetails>, QueryError> {
    let Some(relation) = relation(conn, schema, name).await? else {
        return Ok(None);
    };
    let id = &relation.id;
    // `container_id`가 가리키는 것은 종류마다 다르다(LOB는 파티션, 나머지는 힙이나 B-트리).
    let bytes = |which: &str| {
        format!(
            "(SELECT SUM(a.total_pages) * 8192 FROM sys.partitions p JOIN sys.allocation_units a \
             ON a.container_id = CASE a.type WHEN 2 THEN p.partition_id ELSE p.hobt_id END \
             WHERE p.object_id = {id} AND p.index_id {which})"
        )
    };
    let sql = format!(
        "SELECT (SELECT i.type_desc FROM sys.indexes i WHERE i.object_id = {id} AND i.index_id < 2), \
                (SELECT SUM(p.rows) FROM sys.partitions p WHERE p.object_id = {id} AND p.index_id < 2), \
                {}, {}",
        bytes("< 2"),
        bytes("> 1")
    );
    let rows = text_rows(conn, &sql).await?;
    let mut storage = None;
    let mut estimated_rows = None;
    let mut sizes = None;
    if let Some(row) = rows.first() {
        let mut cells = Cells::new(row);
        storage = cells.text();
        estimated_rows = cells.number();
        sizes = cells.number().map(|table| {
            let indexes = cells.number().unwrap_or_default();
            RelationSizes {
                table,
                indexes,
                total: table.saturating_add(indexes),
            }
        });
    }
    let columns = columns(conn, id)
        .await?
        .into_iter()
        .map(column_detail)
        .collect();
    Ok(Some(RelationDetails {
        columns,
        estimated_rows,
        sizes,
        storage,
        comment: relation.comment,
    }))
}
