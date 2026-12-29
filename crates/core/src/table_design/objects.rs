//! 객체 하나의 이름을 바꾸거나 지우는 문장.

use super::mysql::drop_constraint;
use super::sqlserver;
use super::write::ident;
use super::{DesignFeature, supports};
use crate::catalog::{IndexKey, ObjectDetail, ObjectInfo, ObjectScope, RelationKind, RoutineKind};
use crate::ident::qualified_name;
use crate::sql_check::SqlDialect;

/// 지울 객체.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget<'a> {
    /// 테이블이나 뷰.
    Relation {
        /// 스키마.
        schema: &'a str,
        /// 이름.
        name: &'a str,
        /// 종류.
        kind: RelationKind,
    },
    /// 스키마나 관계 안의 객체.
    Object {
        /// 객체가 있는 자리.
        scope: ObjectScope<'a>,
        /// 이름과 종류.
        object: &'a ObjectInfo,
    },
}

/// `target`을 지울 수 있는지. 이름이 없거나 테이블 정의의 일부면 지우는 문장이 없다.
#[must_use]
pub fn can_drop(target: DropTarget<'_>, dialect: SqlDialect) -> bool {
    drop_sql(target, dialect, false).is_some()
}

/// `target`을 지우는 문장. `cascade`이면 딸린 객체까지 지운다([`DesignFeature::Cascade`]인 DB만). 지우는 문장이 없으면
/// `None`이다.
#[must_use]
pub fn drop_sql(target: DropTarget<'_>, dialect: SqlDialect, cascade: bool) -> Option<String> {
    let mut sql = match target {
        DropTarget::Relation { schema, name, kind } => format!(
            "DROP {} {}",
            relation_word(kind, dialect),
            qualified_name(schema, name, dialect)
        ),
        DropTarget::Object { scope, object } => drop_object(scope, object, dialect)?,
    };
    if cascade && supports(dialect, DesignFeature::Cascade) {
        sql.push_str(" CASCADE");
    }
    Some(sql)
}

fn relation_word(kind: RelationKind, dialect: SqlDialect) -> &'static str {
    match kind {
        // 다른 곳의 값을 읽어 오는 딕셔너리를 외부 테이블로 보인다. `DROP TABLE`로는 지울 수 없다.
        RelationKind::ForeignTable if dialect == SqlDialect::ClickHouse => "DICTIONARY",
        RelationKind::MaterializedView if dialect == SqlDialect::ClickHouse => "VIEW",
        RelationKind::Table | RelationKind::PartitionedTable => "TABLE",
        RelationKind::View => "VIEW",
        RelationKind::MaterializedView => "MATERIALIZED VIEW",
        RelationKind::ForeignTable if dialect == SqlDialect::SqlServer => "EXTERNAL TABLE",
        RelationKind::ForeignTable => "FOREIGN TABLE",
    }
}

fn drop_object(scope: ObjectScope<'_>, object: &ObjectInfo, dialect: SqlDialect) -> Option<String> {
    let name = object.name.as_deref()?;
    let schema = match scope {
        ObjectScope::Schema(schema) | ObjectScope::Relation { schema, .. } => schema,
    };
    let table = match scope {
        ObjectScope::Relation { schema, relation } => {
            Some(qualified_name(schema, relation, dialect))
        }
        ObjectScope::Schema(_) => None,
    };
    let full_name = qualified_name(schema, name, dialect);
    Some(match &object.detail {
        ObjectDetail::Routine { kind, arguments } => {
            let word = match kind {
                RoutineKind::Procedure => "PROCEDURE",
                RoutineKind::Aggregate => "AGGREGATE",
                RoutineKind::Function | RoutineKind::Window => "FUNCTION",
            };
            if dialect == SqlDialect::Postgres {
                // 인자가 없는 집계 함수는 `AGGREGATE 이름(*)`으로 써야 하지만 `ROUTINE`은 모두 같은 꼴로 받는다.
                format!("DROP ROUTINE {full_name}({arguments})")
            } else if dialect == SqlDialect::ClickHouse {
                // 함수는 데이터베이스에 들지 않는다.
                format!("DROP {word} {}", ident(name, dialect))
            } else {
                format!("DROP {word} {full_name}")
            }
        }
        ObjectDetail::Sequence => format!("DROP SEQUENCE {full_name}"),
        ObjectDetail::Index { key, .. } => {
            let table = table?;
            match (dialect, key) {
                (SqlDialect::MySql, IndexKey::Primary) => {
                    format!("ALTER TABLE {table} DROP PRIMARY KEY")
                }
                (SqlDialect::Postgres | SqlDialect::SqlServer, IndexKey::Primary) => {
                    format!(
                        "ALTER TABLE {table} DROP CONSTRAINT {}",
                        ident(name, dialect)
                    )
                }
                (SqlDialect::Sqlite, _) if name.starts_with("sqlite_autoindex_") => return None,
                // ClickHouse의 기본 키는 테이블의 정렬 순서이고, DuckDB는 제약을 지우지 못한다.
                (SqlDialect::ClickHouse | SqlDialect::DuckDb, IndexKey::Primary) => return None,
                (SqlDialect::ClickHouse, _) => {
                    format!("ALTER TABLE {table} DROP INDEX {}", ident(name, dialect))
                }
                (SqlDialect::MySql | SqlDialect::SqlServer, _) => {
                    format!("DROP INDEX {} ON {table}", ident(name, dialect))
                }
                (SqlDialect::Postgres | SqlDialect::Sqlite | SqlDialect::DuckDb, _) => {
                    format!("DROP INDEX {full_name}")
                }
            }
        }
        ObjectDetail::Constraint { .. } => {
            let table = table?;
            match dialect {
                SqlDialect::MySql => format!("ALTER TABLE {table} {}", drop_constraint(object)?),
                SqlDialect::Postgres | SqlDialect::SqlServer | SqlDialect::ClickHouse => format!(
                    "ALTER TABLE {table} DROP CONSTRAINT {}",
                    ident(name, dialect)
                ),
                // 제약은 테이블 정의의 일부다.
                SqlDialect::Sqlite | SqlDialect::DuckDb => return None,
            }
        }
        ObjectDetail::Trigger { .. } => match dialect {
            SqlDialect::Postgres | SqlDialect::DuckDb => {
                format!("DROP TRIGGER {} ON {}", ident(name, dialect), table?)
            }
            SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::SqlServer => {
                format!("DROP TRIGGER {full_name}")
            }
            SqlDialect::ClickHouse => return None,
        },
    })
}

/// 관계의 이름을 `new`로 바꾸는 문장. 바꾸는 문장이 없으면 `None`이다.
///
/// SQL Server의 뷰는 바꾸지 않는다. 서버가 저장한 정의에 옛 이름이 남아 서버의 문서가 지우고 다시 만들라고 한다. `SQLite`에는 뷰의
/// 이름을 바꾸는 문장이 없다.
#[must_use]
pub fn rename_relation_sql(
    (schema, name): (&str, &str),
    kind: RelationKind,
    new: &str,
    dialect: SqlDialect,
) -> Option<String> {
    let old = qualified_name(schema, name, dialect);
    let new_name = ident(new, dialect);
    let is_table = matches!(kind, RelationKind::Table | RelationKind::PartitionedTable);
    match dialect {
        SqlDialect::Postgres | SqlDialect::DuckDb => Some(format!(
            "ALTER {} {old} RENAME TO {new_name}",
            relation_word(kind, dialect)
        )),
        // ClickHouse에서는 뷰와 딕셔너리도 이 문장이 바꾼다.
        SqlDialect::MySql | SqlDialect::ClickHouse => Some(format!(
            "RENAME TABLE {old} TO {}",
            qualified_name(schema, new.trim(), dialect)
        )),
        SqlDialect::Sqlite => is_table.then(|| format!("ALTER TABLE {old} RENAME TO {new_name}")),
        SqlDialect::SqlServer => is_table.then(|| sqlserver::rename(&old, new.trim(), None)),
    }
}
