//! 유지보수 작업(#177). 스키마는 DB 파일 하나다.

use dadb_core::{
    MaintenanceEffect, MaintenanceTarget, MaintenanceTool, RelationKind, SqlDialect, Text,
    qualified_name, quote_identifier,
};

const VACUUM: MaintenanceTool = MaintenanceTool {
    label: Text::new("파일 크기 줄이기(VACUUM)", "Shrink the file (VACUUM)"),
    about: Text::new(
        "DB 파일을 새로 써서 지운 데이터가 차지하던 자리를 없앱니다. 끝날 때까지 다른 프로그램이 이 파일에 쓸 수 없고, 디스크에 파일만큼의 빈자리가 더 필요합니다",
        "Rewrites the database file without the space of deleted data. Other programs cannot write to it until it finishes, and it needs free disk space for another copy",
    ),
    options: &[],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, _| Some(format!("VACUUM {}", file(target)?)),
};

const CHECK: MaintenanceTool = MaintenanceTool {
    label: Text::new(
        "깨진 곳 검사(integrity_check)",
        "Check for damage (integrity_check)",
    ),
    about: Text::new(
        "DB 파일에 깨진 곳이 있는지 검사합니다. 깨진 곳이 없으면 결과에 ok가 나옵니다. 고치지는 않습니다",
        "Checks the database file for damage. The result is ok if there is none. Nothing is repaired",
    ),
    sql: |target, _| Some(format!("PRAGMA {}.integrity_check", file(target)?)),
    ..VACUUM
};

const STATISTICS: MaintenanceTool = MaintenanceTool {
    label: Text::new("통계 모으기(ANALYZE)", "Collect statistics (ANALYZE)"),
    about: Text::new(
        "실행 계획을 짤 때 쓰는 통계를 새로 모읍니다",
        "Collects the statistics used to plan queries",
    ),
    sql: |target, _| Some(format!("ANALYZE {}", table(target)?)),
    ..VACUUM
};

const REINDEX: MaintenanceTool = MaintenanceTool {
    label: Text::new("인덱스 다시 만들기(REINDEX)", "Rebuild indexes (REINDEX)"),
    about: Text::new(
        "인덱스를 지우고 새로 만듭니다. 정렬 규칙의 정의가 바뀌었을 때 씁니다",
        "Deletes the indexes and builds them again. Use it when a collation has changed",
    ),
    sql: |target, _| {
        let name = match target {
            MaintenanceTarget::Index { relation, name } => {
                qualified_name(&relation.schema, name, SqlDialect::Sqlite)
            }
            target => table(target)?,
        };
        Some(format!("REINDEX {name}"))
    },
    ..VACUUM
};

const DELETE_ALL: MaintenanceTool = MaintenanceTool {
    label: Text::new("모든 행 삭제(DELETE)", "Delete all rows (DELETE)"),
    about: Text::new(
        "테이블의 모든 행을 삭제합니다",
        "Deletes all rows of the table",
    ),
    effect: MaintenanceEffect::DeletesRows,
    sql: |target, _| Some(format!("DELETE FROM {}", table(target)?)),
    ..VACUUM
};

/// 되는 작업.
pub(crate) const TOOLS: [MaintenanceTool; 5] = [VACUUM, CHECK, STATISTICS, REINDEX, DELETE_ALL];

fn file(target: &MaintenanceTarget) -> Option<String> {
    match target {
        MaintenanceTarget::Schema(schema) => {
            Some(quote_identifier(schema, SqlDialect::Sqlite).into_owned())
        }
        _ => None,
    }
}

fn table(target: &MaintenanceTarget) -> Option<String> {
    match target {
        MaintenanceTarget::Relation(table) if table.kind == RelationKind::Table => Some(
            qualified_name(&table.schema, &table.name, SqlDialect::Sqlite),
        ),
        _ => None,
    }
}
