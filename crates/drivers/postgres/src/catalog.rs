//! 스키마 트리가 쓰는 카탈로그 조회. 시스템 카탈로그(`pg_namespace`, `pg_class`, `pg_attribute`,
//! `pg_index`, `pg_proc`, `pg_constraint`, `pg_trigger`)를 직접 읽는다.
//!
//! `information_schema`는 쓰지 않는다. 권한이 있는 객체만 보여 주고, 뷰가 무거워 큰 카탈로그에서 느리고,
//! 구체화 뷰가 없다. 이름은 SQL에 붙이지 않고 매개변수로 넘긴다.
//!
//! 조회는 이름 없는 문장으로 한 번 왕복한다(`query_typed`). 이름 있는 준비 문장은 pgbouncer transaction 모드에서
//! 준비 문장을 따라가지 않는 설정(`max_prepared_statements = 0`, 1.21 앞)이면 다음 트랜잭션이 다른 서버 연결로
//! 가서 깨진다(#68).

use dadb_core::{
    BoxError, ColumnFill, ColumnInfo, ColumnKey, ColumnMeta, ColumnOrigin, ConstraintKind,
    DatabaseInfo, ForeignTarget, FoundKind, FoundName, GroupParent, IndexKey, NameQuery, NameScope,
    Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, OriginName, QueryError,
    ReferencingKey, RelationInfo, RelationKind, RoutineKind, SchemaInfo, SchemaMap, TableLink,
    TriggerEvent, TriggerTiming, rank_names, tr_format,
};
use tokio_postgres::Client;
use tokio_postgres::types::{ToSql, Type};

use crate::cancel::PgCancelHandle;
use crate::error::query_error;

/// 스키마 목록. 시스템 스키마와 세션마다 생기는 임시 스키마를 뺀다. `name` 타입은 C 정렬이라 바이트
/// 순서다.
const SCHEMAS_SQL: &str = "SELECT nspname::text FROM pg_catalog.pg_namespace \
     WHERE nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast') \
       AND nspname !~ '^pg_temp_' AND nspname !~ '^pg_toast_temp_' \
     ORDER BY nspname";

/// 스키마 안의 관계. 파티션(`relispartition`, PostgreSQL 10+)은 부모만 보인다.
const RELATIONS_SQL: &str = "SELECT c.relname::text, c.relkind \
     FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
     ORDER BY c.relname";

/// 관계의 열. 정의 순서이고, 지운 열과 시스템 열(`attnum <= 0`)은 뺀다. 타입은 psql `\d`와 같은 표기다.
///
/// 기본 키 열은 제약의 열(`conkey`)로 본다. 인덱스의 열(`indkey`)에는 `INCLUDE` 열도 들어, 키가 아닌 열까지 기본 키로
/// 보였다(#70 최종 검토).
///
/// 마지막 칸은 서버가 값을 정하는 열인지다(#157). 생성 열(`attgenerated`)은 12부터라, 옛 서버에서도 트리가 열리게 열 이름을
/// 바로 쓰지 않고 행을 JSON으로 바꿔 읽는다.
const COLUMNS_SQL: &str = "SELECT a.attname::text, pg_catalog.format_type(a.atttypid, a.atttypmod), \
            a.attnotnull, \
            EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k \
                    WHERE k.conrelid = c.oid AND k.contype = 'p' AND a.attnum = ANY (k.conkey)), \
            a.attidentity <> '' \
              OR COALESCE(pg_catalog.to_jsonb(a) ->> 'attgenerated', '') <> '' \
     FROM pg_catalog.pg_attribute a \
     JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped \
     ORDER BY a.attnum";

/// 번호 출처의 이름(#70). `$1`·`$2`는 테이블 OID와 열 번호 배열이고, `ord`는 그 차례(1부터)다. 시스템 열(음수 번호)과
/// 지운 열은 찾지 않는다.
///
/// 상속 자식이 있는 테이블(`relkind = 'r'`, `relhassubclass`)도 찾지 않는다. 그 테이블을 읽으면 자식 행도 나오고, 부모의
/// 키는 자식 행을 가리지 못해 `UPDATE`·`DELETE`가 자식의 같은 키 행까지 바꾼다(#70 최종 검토). 선언적 파티션의 부모
/// (`relkind = 'p'`)는 키가 파티션 전체에 걸려 찾는다. `relhassubclass`는 자식을 지워도 `VACUUM` 전까지 남을 수 있다.
const COLUMN_ORIGINS_SQL: &str = "SELECT s.ord, n.nspname::text, c.relname::text, a.attname::text \
     FROM unnest($1::pg_catalog.oid[], $2::pg_catalog.int2[]) WITH ORDINALITY AS s(rel, num, ord) \
     JOIN pg_catalog.pg_class c ON c.oid = s.rel \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     JOIN pg_catalog.pg_attribute a ON a.attrelid = s.rel AND a.attnum = s.num \
     WHERE s.num > 0 AND NOT a.attisdropped AND NOT (c.relkind = 'r' AND c.relhassubclass)";

pub(crate) async fn schemas(
    client: &Client,
    cancel: &PgCancelHandle,
) -> Result<Vec<SchemaInfo>, QueryError> {
    let rows = query(client, cancel, SCHEMAS_SQL, &[]).await?;
    rows.iter()
        .map(|row| {
            Ok(SchemaInfo {
                name: row.try_get::<_, String>(0).map_err(unexpected)?.into(),
            })
        })
        .collect()
}

/// 들어갈 수 있는 다른 DB. 템플릿, 연결을 받지 않는 DB, `DROP DATABASE`가 중간에 끊겨 못 쓰게 된 DB(`datconnlimit = -2`)는
/// 뺀다.
const DATABASES_SQL: &str = "SELECT datname::text FROM pg_catalog.pg_database \
     WHERE datallowconn AND NOT datistemplate AND datconnlimit <> -2 \
       AND datname <> pg_catalog.current_database() \
       AND pg_catalog.has_database_privilege(oid, 'CONNECT') \
     ORDER BY datname";

pub(crate) async fn databases(
    client: &Client,
    cancel: &PgCancelHandle,
) -> Result<Vec<DatabaseInfo>, QueryError> {
    let rows = query(client, cancel, DATABASES_SQL, &[]).await?;
    rows.iter()
        .map(|row| {
            Ok(DatabaseInfo {
                name: row.try_get::<_, String>(0).map_err(unexpected)?.into(),
            })
        })
        .collect()
}

/// 서버가 이름을 찾는 스키마. `current_schemas(false)`는 `$user`를 풀고 없는 스키마와 암묵적 `pg_catalog`를
/// 뺀다. 배열 순서가 찾는 순서라 `WITH ORDINALITY`로 순서를 지킨다.
const SEARCH_PATH_SQL: &str = "SELECT s::text \
     FROM unnest(pg_catalog.current_schemas(false)) WITH ORDINALITY AS t(s, n) \
     ORDER BY n";

pub(crate) async fn search_path(
    client: &Client,
    cancel: &PgCancelHandle,
) -> Result<Vec<SchemaInfo>, QueryError> {
    let rows = query(client, cancel, SEARCH_PATH_SQL, &[]).await?;
    rows.iter()
        .map(|row| {
            Ok(SchemaInfo {
                name: row.try_get::<_, String>(0).map_err(unexpected)?.into(),
            })
        })
        .collect()
}

pub(crate) async fn relations(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
) -> Result<Vec<RelationInfo>, QueryError> {
    let rows = query(client, cancel, RELATIONS_SQL, &[(&schema, Type::TEXT)]).await?;
    rows.iter()
        .map(|row| {
            let name: String = row.try_get(0).map_err(unexpected)?;
            let kind: i8 = row.try_get(1).map_err(unexpected)?;
            Ok(RelationInfo {
                name: name.into(),
                kind: relation_kind(kind)?,
            })
        })
        .collect()
}

pub(crate) async fn columns(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    relation: &str,
) -> Result<Vec<ColumnMeta>, QueryError> {
    let rows = query(
        client,
        cancel,
        COLUMNS_SQL,
        &[(&schema, Type::TEXT), (&relation, Type::TEXT)],
    )
    .await?;
    rows.iter().map(|row| column_meta(row, 0)).collect()
}

/// `row`의 `first`번째 칸부터 놓인 열 정보: 이름, 타입, NOT NULL, 기본 키, 서버가 값을 정하는지.
fn column_meta(row: &tokio_postgres::Row, first: usize) -> Result<ColumnMeta, QueryError> {
    let not_null: bool = row.try_get(first + 2).map_err(unexpected)?;
    let primary: bool = row.try_get(first + 3).map_err(unexpected)?;
    let server: bool = row.try_get(first + 4).map_err(unexpected)?;
    Ok(ColumnMeta {
        name: text(row, first)?.into(),
        type_name: text(row, first + 1)?.into(),
        nullability: if not_null {
            Nullability::NotNull
        } else {
            Nullability::Nullable
        },
        key: if primary {
            ColumnKey::Primary
        } else {
            ColumnKey::Plain
        },
        fill: ColumnFill::from_server(server),
    })
}

/// 스키마의 모든 테이블의 열(#173). 앞 칸은 테이블의 이름이고 나머지는 [`COLUMNS_SQL`]과 같다.
const MAP_COLUMNS_SQL: &str = "SELECT c.relname::text, a.attname::text, \
            pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull, \
            EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k \
                    WHERE k.conrelid = c.oid AND k.contype = 'p' AND a.attnum = ANY (k.conkey)), \
            a.attidentity <> '' \
              OR COALESCE(pg_catalog.to_jsonb(a) ->> 'attgenerated', '') <> '' \
     FROM pg_catalog.pg_attribute a \
     JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'f') AND NOT c.relispartition \
       AND a.attnum > 0 AND NOT a.attisdropped \
     ORDER BY c.oid, a.attnum";

/// 한쪽이 그 스키마에 있는 외래 키(#173). 파티션의 외래 키는 부모의 것 하나로 본다([`CONSTRAINTS_SQL`]의 `conparentid`).
/// 파티션에만 건 것은 그 파티션이 그림에 없어 뺀다.
const MAP_LINKS_SQL: &str = "SELECT n.nspname::text, c.relname::text, \
            ARRAY(SELECT a.attname::text \
                  FROM unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord) \
                  JOIN pg_catalog.pg_attribute a \
                    ON a.attrelid = con.conrelid AND a.attnum = k.attnum \
                  ORDER BY k.ord), \
            fn.nspname::text, fc.relname::text, \
            ARRAY(SELECT a.attname::text \
                  FROM unnest(con.confkey) WITH ORDINALITY AS k(attnum, ord) \
                  JOIN pg_catalog.pg_attribute a \
                    ON a.attrelid = con.confrelid AND a.attnum = k.attnum \
                  ORDER BY k.ord) \
     FROM pg_catalog.pg_constraint con \
     JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     JOIN pg_catalog.pg_class fc ON fc.oid = con.confrelid \
     JOIN pg_catalog.pg_namespace fn ON fn.oid = fc.relnamespace \
     WHERE (n.nspname = $1 OR fn.nspname = $1) AND con.contype = 'f' AND con.conparentid = 0 \
       AND NOT c.relispartition AND NOT fc.relispartition \
     ORDER BY n.nspname, c.relname, con.conname";

pub(crate) async fn schema_map(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
) -> Result<SchemaMap, QueryError> {
    let relations = relations(client, cancel, schema).await?;
    let schema: [(&(dyn ToSql + Sync), Type); 1] = [(&schema, Type::TEXT)];
    let columns = query(client, cancel, MAP_COLUMNS_SQL, &schema)
        .await?
        .iter()
        .map(|row| Ok((text(row, 0)?.into(), column_meta(row, 1)?)))
        .collect::<Result<Vec<_>, QueryError>>()?;
    let links = query(client, cancel, MAP_LINKS_SQL, &schema)
        .await?
        .iter()
        .map(|row| {
            Ok(TableLink {
                schema: text(row, 0)?.into(),
                table: text(row, 1)?.into(),
                columns: texts(row, 2)?,
                target: ForeignTarget {
                    schema: text(row, 3)?.into(),
                    relation: text(row, 4)?.into(),
                    columns: texts(row, 5)?,
                },
            })
        })
        .collect::<Result<_, QueryError>>()?;
    Ok(SchemaMap::of(relations, columns, links))
}

/// 결과 열마다 출처의 이름(#70). 번호 출처만 카탈로그를 한 번 조회해 찾고, 번호 출처가 없으면 조회하지 않는다.
pub(crate) async fn column_origins(
    client: &Client,
    cancel: &PgCancelHandle,
    columns: &[ColumnInfo],
) -> Result<Vec<Option<OriginName>>, QueryError> {
    let mut names: Vec<Option<OriginName>> = columns
        .iter()
        .map(|column| column.origin.as_ref().and_then(ColumnOrigin::name).cloned())
        .collect();
    let (wanted, (relations, numbers)): (Vec<usize>, (Vec<u32>, Vec<i16>)) = columns
        .iter()
        .enumerate()
        .filter_map(|(index, column)| match column.origin {
            Some(ColumnOrigin::Numbered { relation, column }) => Some((index, (relation, column))),
            _ => None,
        })
        .unzip();
    if wanted.is_empty() {
        return Ok(names);
    }
    let rows = query(
        client,
        cancel,
        COLUMN_ORIGINS_SQL,
        &[(&relations, Type::OID_ARRAY), (&numbers, Type::INT2_ARRAY)],
    )
    .await?;
    for row in &rows {
        let ord: i64 = row.try_get(0).map_err(unexpected)?;
        let index = usize::try_from(ord - 1)
            .ok()
            .and_then(|at| wanted.get(at))
            .ok_or_else(|| {
                unexpected(tr_format!(
                    "출처 순서가 범위를 벗어났습니다: {ord}",
                    "The source order is out of range: {ord}"
                ))
            })?;
        let text = |at: usize| row.try_get::<_, String>(at).map_err(unexpected);
        names[*index] = Some(OriginName::new(text(1)?, text(2)?, text(3)?));
    }
    Ok(names)
}

/// 묶음마다 이름의 범위(#69 수행계획서 3.5절). 인덱스는 테이블과 같은 이름 공간(`pg_class`)이라 스키마 안에서
/// 하나다. 제약과 트리거는 테이블마다 따로다.
pub(crate) fn name_scope(group: ObjectGroup) -> NameScope {
    match group {
        ObjectGroup::Functions
        | ObjectGroup::Procedures
        | ObjectGroup::Sequences
        | ObjectGroup::Indexes => NameScope::Schema,
        ObjectGroup::Constraints | ObjectGroup::Triggers => NameScope::Relation,
    }
}

/// 부모마다 트리에 보일 묶음(#68 수행계획서 3.2절).
pub(crate) fn object_groups(parent: GroupParent) -> &'static [ObjectGroup] {
    match parent {
        GroupParent::Schema => &[
            ObjectGroup::Functions,
            ObjectGroup::Procedures,
            ObjectGroup::Sequences,
        ],
        GroupParent::Relation(RelationKind::Table | RelationKind::PartitionedTable) => &[
            ObjectGroup::Constraints,
            ObjectGroup::Indexes,
            ObjectGroup::Triggers,
        ],
        GroupParent::Relation(RelationKind::View) => &[ObjectGroup::Triggers],
        GroupParent::Relation(RelationKind::MaterializedView) => &[ObjectGroup::Indexes],
        GroupParent::Relation(RelationKind::ForeignTable) => {
            &[ObjectGroup::Constraints, ObjectGroup::Triggers]
        }
    }
}

/// 스키마 안의 함수(`prokind` `f` 보통, `a` 집계, `w` 윈도)나 프로시저(`p`). `$2`가 참이면 프로시저다.
/// `prokind`는 PostgreSQL 11+다. 인자는 겹쳐 정의한 함수를 가르는 표기(`pg_get_function_identity_arguments`)이고,
/// 같은 이름 안에서도 바이트 순이 되게 `"C"` 정렬로 견준다.
const ROUTINES_SQL: &str = "SELECT p.proname::text, p.prokind, \
            pg_catalog.pg_get_function_identity_arguments(p.oid) \
     FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
     WHERE n.nspname = $1 AND (p.prokind = 'p') = $2 \
     ORDER BY p.proname, pg_catalog.pg_get_function_identity_arguments(p.oid) COLLATE \"C\"";

/// 이름에 `$1`이 든 관계, 함수, 열(#168). 앞 칸은 종류(0, 1, 2)다. 스키마의 조건은 [`SCHEMAS_SQL`]과, 관계의 조건은
/// [`RELATIONS_SQL`]과 같다. 타입과 인자의 글은 `$2`개로 줄인 뒤에 만든다.
const NAMES_SQL: &str = "SELECT f.class, f.schema, f.name, f.kind, f.relation, \
            CASE f.class WHEN 1 THEN pg_catalog.pg_get_function_identity_arguments(f.id) \
                         WHEN 2 THEN pg_catalog.format_type(f.id, f.mod) END \
     FROM (SELECT u.* FROM ( \
            SELECT 0 AS class, n.nspname::text AS schema, c.relname::text AS name, \
                   c.relkind AS kind, NULL::text AS relation, 0::pg_catalog.oid AS id, 0 AS mod \
            FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
            WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
            UNION ALL \
            SELECT 1, n.nspname::text, p.proname::text, p.prokind, NULL, p.oid, 0 \
            FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
            UNION ALL \
            SELECT 2, n.nspname::text, a.attname::text, c.relkind, c.relname::text, a.atttypid, \
                   a.atttypmod \
            FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
            WHERE a.attnum > 0 AND NOT a.attisdropped \
              AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
          ) u \
          WHERE u.schema NOT IN ('pg_catalog', 'information_schema', 'pg_toast') \
            AND u.schema !~ '^pg_temp_' AND u.schema !~ '^pg_toast_temp_' \
            AND strpos(lower(u.name), lower($1)) > 0 \
          ORDER BY CASE WHEN lower(u.name) = lower($1) THEN 0 \
                        WHEN strpos(lower(u.name), lower($1)) = 1 THEN 1 ELSE 2 END, \
                   u.class, u.name, u.schema, u.relation \
          LIMIT $2) f";

/// 스키마 안의 시퀀스.
const SEQUENCES_SQL: &str = "SELECT c.relname::text \
     FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relkind = 'S' \
     ORDER BY c.relname";

/// 관계의 제약. NOT NULL 제약(`n`, PostgreSQL 18+)은 열에 보이므로 빼고, 제약 트리거(`t`)는 트리거에
/// 보이므로 뺀다. 열은 제약에 적은 순서이고, 외래 키는 대상 관계와 대상 열도 같은 순서로 가져온다.
/// 부모 제약이 있는 제약(`conparentid`)은 뺀다. 파티션 테이블을 가리키는 외래 키에 서버가 대상 파티션마다 더
/// 만드는 자식 제약이다(psql `\d`와 같다, 11+). 파티션의 제약도 부모의 것이지만 파티션은 트리에 보이지 않는다.
const CONSTRAINTS_SQL: &str = "SELECT con.conname::text, con.contype, \
            ARRAY(SELECT a.attname::text \
                  FROM unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord) \
                  JOIN pg_catalog.pg_attribute a \
                    ON a.attrelid = con.conrelid AND a.attnum = k.attnum \
                  ORDER BY k.ord), \
            fn.nspname::text, fc.relname::text, \
            ARRAY(SELECT a.attname::text \
                  FROM unnest(con.confkey) WITH ORDINALITY AS k(attnum, ord) \
                  JOIN pg_catalog.pg_attribute a \
                    ON a.attrelid = con.confrelid AND a.attnum = k.attnum \
                  ORDER BY k.ord) \
     FROM pg_catalog.pg_constraint con \
     JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     LEFT JOIN pg_catalog.pg_class fc ON fc.oid = con.confrelid \
     LEFT JOIN pg_catalog.pg_namespace fn ON fn.oid = fc.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND con.contype IN ('p', 'u', 'f', 'c', 'x') \
       AND con.conparentid = 0 \
     ORDER BY con.conname";

/// 관계를 참조하는 외래 키(#158). 파티션의 외래 키는 부모의 것 하나로 본다([`CONSTRAINTS_SQL`]의 `conparentid`).
const REFERENCING_SQL: &str = "SELECT n.nspname::text, c.relname::text, \
            ARRAY(SELECT a.attname::text \
                  FROM unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord) \
                  JOIN pg_catalog.pg_attribute a \
                    ON a.attrelid = con.conrelid AND a.attnum = k.attnum \
                  ORDER BY k.ord), \
            ARRAY(SELECT a.attname::text \
                  FROM unnest(con.confkey) WITH ORDINALITY AS k(attnum, ord) \
                  JOIN pg_catalog.pg_attribute a \
                    ON a.attrelid = con.confrelid AND a.attnum = k.attnum \
                  ORDER BY k.ord) \
     FROM pg_catalog.pg_constraint con \
     JOIN pg_catalog.pg_class fc ON fc.oid = con.confrelid \
     JOIN pg_catalog.pg_namespace fn ON fn.oid = fc.relnamespace \
     JOIN pg_catalog.pg_class c ON c.oid = con.conrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE fn.nspname = $1 AND fc.relname = $2 AND con.contype = 'f' AND con.conparentid = 0 \
     ORDER BY n.nspname, c.relname, con.conname";

/// 관계의 인덱스. 열은 키 열(`indnkeyatts`, `INCLUDE` 열은 뺀다)이고, 식 인덱스는 그 자리에 식 글자가 온다.
/// 열은 따옴표 없는 원래 이름(`attname`)이다. `pg_get_indexdef`는 열 이름에도 따옴표를 붙여 식에만 쓴다
/// (`indkey`의 그 자리가 0).
const INDEXES_SQL: &str = "SELECT ic.relname::text, i.indisprimary, i.indisunique, \
            ARRAY(SELECT CASE WHEN i.indkey[k - 1] <> 0 \
                              THEN (SELECT a.attname::text FROM pg_catalog.pg_attribute a \
                                    WHERE a.attrelid = i.indrelid AND a.attnum = i.indkey[k - 1]) \
                              ELSE pg_catalog.pg_get_indexdef(i.indexrelid, k, true) END \
                  FROM generate_series(1, i.indnkeyatts) AS k ORDER BY k) \
     FROM pg_catalog.pg_index i \
     JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid \
     JOIN pg_catalog.pg_class c ON c.oid = i.indrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 \
     ORDER BY ic.relname";

/// 관계의 트리거. 외래 키 등이 만든 내부 트리거(`tgisinternal`)는 뺀다.
const TRIGGERS_SQL: &str = "SELECT t.tgname::text, t.tgtype \
     FROM pg_catalog.pg_trigger t \
     JOIN pg_catalog.pg_class c ON c.oid = t.tgrelid \
     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND NOT t.tgisinternal \
     ORDER BY t.tgname";

pub(crate) async fn objects(
    client: &Client,
    cancel: &PgCancelHandle,
    scope: ObjectScope<'_>,
    group: ObjectGroup,
) -> Result<Vec<ObjectInfo>, QueryError> {
    match (scope, group) {
        (ObjectScope::Schema(schema), ObjectGroup::Functions | ObjectGroup::Procedures) => {
            let procedures = group == ObjectGroup::Procedures;
            let params: [(&(dyn ToSql + Sync), Type); 2] =
                [(&schema, Type::TEXT), (&procedures, Type::BOOL)];
            let rows = query(client, cancel, ROUTINES_SQL, &params).await?;
            rows.iter().map(routine).collect()
        }
        (ObjectScope::Schema(schema), ObjectGroup::Sequences) => {
            let rows = query(client, cancel, SEQUENCES_SQL, &[(&schema, Type::TEXT)]).await?;
            rows.iter()
                .map(|row| {
                    Ok(ObjectInfo {
                        name: Some(text(row, 0)?.into()),
                        detail: ObjectDetail::Sequence,
                    })
                })
                .collect()
        }
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Constraints) => {
            let rows = query(
                client,
                cancel,
                CONSTRAINTS_SQL,
                &relation_params(&schema, &relation),
            )
            .await?;
            rows.iter().map(constraint).collect()
        }
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Indexes) => {
            let rows = query(
                client,
                cancel,
                INDEXES_SQL,
                &relation_params(&schema, &relation),
            )
            .await?;
            rows.iter().map(index).collect()
        }
        (ObjectScope::Relation { schema, relation }, ObjectGroup::Triggers) => {
            let rows = query(
                client,
                cancel,
                TRIGGERS_SQL,
                &relation_params(&schema, &relation),
            )
            .await?;
            rows.iter()
                .map(|row| {
                    let (timing, events) = trigger_shape(row.try_get(1).map_err(unexpected)?);
                    Ok(ObjectInfo {
                        name: Some(text(row, 0)?.into()),
                        detail: ObjectDetail::Trigger { timing, events },
                    })
                })
                .collect()
        }
        // 자리에 없는 묶음(스키마의 인덱스 등)은 빈 목록이다.
        _ => Ok(Vec::new()),
    }
}

fn routine(row: &tokio_postgres::Row) -> Result<ObjectInfo, QueryError> {
    Ok(ObjectInfo {
        name: Some(text(row, 0)?.into()),
        detail: ObjectDetail::Routine {
            kind: routine_kind(row.try_get(1).map_err(unexpected)?)?,
            arguments: text(row, 2)?.into(),
        },
    })
}

pub(crate) async fn find_names(
    client: &Client,
    cancel: &PgCancelHandle,
    names: NameQuery<'_>,
) -> Result<Vec<FoundName>, QueryError> {
    let limit = i64::try_from(names.limit).unwrap_or(i64::MAX);
    let params: [(&(dyn ToSql + Sync), Type); 2] =
        [(&names.text, Type::TEXT), (&limit, Type::INT8)];
    let rows = query(client, cancel, NAMES_SQL, &params).await?;
    let mut found = rows
        .iter()
        .map(found_name)
        .collect::<Result<Vec<_>, QueryError>>()?;
    rank_names(&mut found, names);
    Ok(found)
}

/// [`NAMES_SQL`]의 한 줄.
fn found_name(row: &tokio_postgres::Row) -> Result<FoundName, QueryError> {
    let class: i32 = row.try_get(0).map_err(unexpected)?;
    let code: i8 = row.try_get(3).map_err(unexpected)?;
    let kind = match class {
        0 => FoundKind::Relation(relation_kind(code)?),
        1 => FoundKind::Routine {
            kind: routine_kind(code)?,
            arguments: Some(text(row, 5)?.into()),
        },
        _ => FoundKind::Column {
            relation: text(row, 4)?.into(),
            relation_kind: relation_kind(code)?,
            type_name: text(row, 5)?.into(),
        },
    };
    Ok(FoundName {
        schema: text(row, 1)?.into(),
        name: text(row, 2)?.into(),
        kind,
    })
}

pub(crate) async fn referencing_keys(
    client: &Client,
    cancel: &PgCancelHandle,
    schema: &str,
    relation: &str,
) -> Result<Vec<ReferencingKey>, QueryError> {
    query(
        client,
        cancel,
        REFERENCING_SQL,
        &relation_params(&schema, &relation),
    )
    .await?
    .iter()
    .map(|row| {
        Ok(ReferencingKey {
            schema: text(row, 0)?.into(),
            relation: text(row, 1)?.into(),
            columns: texts(row, 2)?,
            targets: texts(row, 3)?,
        })
    })
    .collect()
}

fn constraint(row: &tokio_postgres::Row) -> Result<ObjectInfo, QueryError> {
    let code: i8 = row.try_get(1).map_err(unexpected)?;
    let kind = match u8::try_from(code).map(char::from) {
        Ok('p') => ConstraintKind::PrimaryKey,
        Ok('u') => ConstraintKind::Unique,
        Ok('f') => ConstraintKind::ForeignKey(ForeignTarget {
            schema: text(row, 3)?.into(),
            relation: text(row, 4)?.into(),
            columns: texts(row, 5)?,
        }),
        Ok('c') => ConstraintKind::Check,
        Ok('x') => ConstraintKind::Exclusion,
        _ => {
            return Err(unexpected(tr_format!(
                "모르는 제약 종류(contype): {code}",
                "Unknown constraint type (contype): {code}"
            )));
        }
    };
    Ok(ObjectInfo {
        name: Some(text(row, 0)?.into()),
        detail: ObjectDetail::Constraint {
            kind,
            columns: texts(row, 2)?,
        },
    })
}

fn index(row: &tokio_postgres::Row) -> Result<ObjectInfo, QueryError> {
    let primary: bool = row.try_get(1).map_err(unexpected)?;
    let unique: bool = row.try_get(2).map_err(unexpected)?;
    let key = if primary {
        IndexKey::Primary
    } else if unique {
        IndexKey::Unique
    } else {
        IndexKey::Plain
    };
    Ok(ObjectInfo {
        name: Some(text(row, 0)?.into()),
        detail: ObjectDetail::Index {
            key,
            columns: texts(row, 3)?,
        },
    })
}

fn text(row: &tokio_postgres::Row, index: usize) -> Result<String, QueryError> {
    row.try_get(index).map_err(unexpected)
}

fn texts(row: &tokio_postgres::Row, index: usize) -> Result<Box<[Box<str>]>, QueryError> {
    let items: Vec<String> = row.try_get(index).map_err(unexpected)?;
    Ok(items.into_iter().map(String::into_boxed_str).collect())
}

/// `pg_proc.prokind`(`"char"`)를 함수 종류로 바꾼다.
fn routine_kind(kind: i8) -> Result<RoutineKind, QueryError> {
    match u8::try_from(kind).map(char::from) {
        Ok('f') => Ok(RoutineKind::Function),
        Ok('a') => Ok(RoutineKind::Aggregate),
        Ok('w') => Ok(RoutineKind::Window),
        Ok('p') => Ok(RoutineKind::Procedure),
        _ => Err(unexpected(tr_format!(
            "모르는 함수 종류(prokind): {kind}",
            "Unknown function type (prokind): {kind}"
        ))),
    }
}

/// `pg_trigger.tgtype`의 비트(서버 `pg_trigger.h`의 `TRIGGER_TYPE_*`).
const TRIGGER_BEFORE: i16 = 1 << 1;
const TRIGGER_INSERT: i16 = 1 << 2;
const TRIGGER_DELETE: i16 = 1 << 3;
const TRIGGER_UPDATE: i16 = 1 << 4;
const TRIGGER_TRUNCATE: i16 = 1 << 5;
const TRIGGER_INSTEAD: i16 = 1 << 6;

/// `tgtype`을 때와 사건으로 나눈다. 사건은 `INSERT`, `UPDATE`, `DELETE`, `TRUNCATE` 순이다.
fn trigger_shape(tgtype: i16) -> (TriggerTiming, Box<[TriggerEvent]>) {
    let timing = if tgtype & TRIGGER_INSTEAD != 0 {
        TriggerTiming::InsteadOf
    } else if tgtype & TRIGGER_BEFORE != 0 {
        TriggerTiming::Before
    } else {
        TriggerTiming::After
    };
    let events = [
        (TRIGGER_INSERT, TriggerEvent::Insert),
        (TRIGGER_UPDATE, TriggerEvent::Update),
        (TRIGGER_DELETE, TriggerEvent::Delete),
        (TRIGGER_TRUNCATE, TriggerEvent::Truncate),
    ]
    .into_iter()
    .filter(|(bit, _)| tgtype & bit != 0)
    .map(|(_, event)| event)
    .collect();
    (timing, events)
}

/// 관계 하나를 가리키는 매개변수(`$1` 스키마, `$2` 관계).
fn relation_params<'a>(
    schema: &'a &'a str,
    relation: &'a &'a str,
) -> [(&'a (dyn ToSql + Sync), Type); 2] {
    [(schema, Type::TEXT), (relation, Type::TEXT)]
}

/// 이름 없는 문장으로 한 번 왕복한다(모듈 설명). 매개변수 타입을 함께 넘긴다.
pub(crate) async fn query(
    client: &Client,
    cancel: &PgCancelHandle,
    sql: &str,
    params: &[(&(dyn ToSql + Sync), Type)],
) -> Result<Vec<tokio_postgres::Row>, QueryError> {
    client
        .query_typed(sql, params)
        .await
        .map_err(|err| query_error(err, cancel))
}

/// `pg_class.relkind`(`"char"`)를 관계 종류로 바꾼다.
pub(crate) fn relation_kind(kind: i8) -> Result<RelationKind, QueryError> {
    match u8::try_from(kind).map(char::from) {
        Ok('r') => Ok(RelationKind::Table),
        Ok('p') => Ok(RelationKind::PartitionedTable),
        Ok('v') => Ok(RelationKind::View),
        Ok('m') => Ok(RelationKind::MaterializedView),
        Ok('f') => Ok(RelationKind::ForeignTable),
        _ => Err(unexpected(tr_format!(
            "모르는 관계 종류(relkind): {kind}",
            "Unknown relation type (relkind): {kind}"
        ))),
    }
}

pub(crate) fn unexpected(err: impl Into<BoxError>) -> QueryError {
    QueryError::Unexpected(err.into())
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        GroupParent, NameScope, ObjectGroup, QueryError, RelationKind, RoutineKind, TriggerEvent,
        TriggerTiming,
    };

    use super::{name_scope, object_groups, relation_kind, routine_kind, trigger_shape};

    /// #69 수행계획서 3.5절의 PostgreSQL 줄.
    #[test]
    fn name_scopes_follow_postgres_namespaces() {
        use ObjectGroup::{Constraints, Functions, Indexes, Procedures, Sequences, Triggers};
        for group in [Functions, Procedures, Sequences, Indexes] {
            assert_eq!(name_scope(group), NameScope::Schema, "{group:?}");
        }
        for group in [Constraints, Triggers] {
            assert_eq!(name_scope(group), NameScope::Relation, "{group:?}");
        }
    }

    /// #68 수행계획서 3.2절의 PostgreSQL 줄.
    #[test]
    fn object_groups_follow_relation_kind() {
        use ObjectGroup::{Constraints, Functions, Indexes, Procedures, Sequences, Triggers};
        let cases: [(GroupParent, &[ObjectGroup]); 6] = [
            (GroupParent::Schema, &[Functions, Procedures, Sequences]),
            (
                GroupParent::Relation(RelationKind::Table),
                &[Constraints, Indexes, Triggers],
            ),
            (
                GroupParent::Relation(RelationKind::PartitionedTable),
                &[Constraints, Indexes, Triggers],
            ),
            (GroupParent::Relation(RelationKind::View), &[Triggers]),
            (
                GroupParent::Relation(RelationKind::MaterializedView),
                &[Indexes],
            ),
            (
                GroupParent::Relation(RelationKind::ForeignTable),
                &[Constraints, Triggers],
            ),
        ];
        for (parent, groups) in cases {
            assert_eq!(object_groups(parent), groups, "{parent:?}");
        }
    }

    #[test]
    fn routine_kinds_map_from_prokind() {
        let cases = [
            (b'f', RoutineKind::Function),
            (b'a', RoutineKind::Aggregate),
            (b'w', RoutineKind::Window),
            (b'p', RoutineKind::Procedure),
        ];
        for (code, kind) in cases {
            assert_eq!(routine_kind(i8::try_from(code).unwrap()).unwrap(), kind);
        }
        assert!(matches!(
            routine_kind(i8::try_from(b'x').unwrap()),
            Err(QueryError::Unexpected(_))
        ));
    }

    /// 서버가 `CREATE TRIGGER`로 남기는 값: 행 단위 1, BEFORE 2, INSERT 4, DELETE 8, UPDATE 16,
    /// TRUNCATE 32, INSTEAD 64.
    #[test]
    fn trigger_type_bits() {
        // BEFORE INSERT OR UPDATE FOR EACH ROW
        assert_eq!(
            trigger_shape(1 | 2 | 4 | 16),
            (
                TriggerTiming::Before,
                [TriggerEvent::Insert, TriggerEvent::Update].into()
            )
        );
        // AFTER DELETE OR TRUNCATE FOR EACH STATEMENT
        assert_eq!(
            trigger_shape(8 | 32),
            (
                TriggerTiming::After,
                [TriggerEvent::Delete, TriggerEvent::Truncate].into()
            )
        );
        // INSTEAD OF UPDATE OR DELETE OR INSERT FOR EACH ROW: 사건은 정한 순서다.
        assert_eq!(
            trigger_shape(1 | 64 | 16 | 8 | 4),
            (
                TriggerTiming::InsteadOf,
                [
                    TriggerEvent::Insert,
                    TriggerEvent::Update,
                    TriggerEvent::Delete
                ]
                .into()
            )
        );
    }

    #[test]
    fn relation_kinds_map_from_relkind() {
        let cases = [
            (b'r', RelationKind::Table),
            (b'p', RelationKind::PartitionedTable),
            (b'v', RelationKind::View),
            (b'm', RelationKind::MaterializedView),
            (b'f', RelationKind::ForeignTable),
        ];
        for (code, kind) in cases {
            assert_eq!(relation_kind(i8::try_from(code).unwrap()).unwrap(), kind);
        }
        assert!(matches!(
            relation_kind(i8::try_from(b'S').unwrap()),
            Err(QueryError::Unexpected(_))
        ));
    }
}
