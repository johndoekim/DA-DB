//! 유지보수 작업(#177).
//!
//! `VACUUM`은 넣지 않는다. 이 엔진에서는 파일을 줄이지 않고, 통계 모으기는 `ANALYZE`와 같다. 지운 자리는 `CHECKPOINT`가 돌려준다.

use dadb_core::{
    MaintenanceEffect, MaintenanceTarget, MaintenanceTool, RelationKind, SqlDialect, Text,
    qualified_name,
};

const CHECKPOINT: MaintenanceTool = MaintenanceTool {
    label: Text::new(
        "변경을 파일에 합치기(CHECKPOINT)",
        "Merge changes into the file (CHECKPOINT)",
    ),
    about: Text::new(
        "따로 적어 둔 변경(.wal 파일)을 DB 파일에 합치고, 지운 행이 차지하던 자리를 다시 쓸 수 있게 합니다. 파일 전체에 합니다",
        "Merges the changes kept in the .wal file into the database file and makes the space of deleted rows available again. It covers the whole file",
    ),
    options: &[],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, _| match target {
        MaintenanceTarget::Schema(_) => Some("CHECKPOINT".into()),
        _ => None,
    },
};

const STATISTICS: MaintenanceTool = MaintenanceTool {
    label: Text::new("통계 모으기(ANALYZE)", "Collect statistics (ANALYZE)"),
    about: Text::new(
        "실행 계획을 짤 때 쓰는 통계를 새로 모읍니다",
        "Collects the statistics used to plan queries",
    ),
    sql: |target, _| Some(format!("ANALYZE {}", table(target)?)),
    ..CHECKPOINT
};

const TRUNCATE: MaintenanceTool = MaintenanceTool {
    label: Text::new("모든 행 삭제(TRUNCATE)", "Delete all rows (TRUNCATE)"),
    about: Text::new(
        "테이블의 모든 행을 삭제합니다",
        "Deletes all rows of the table",
    ),
    effect: MaintenanceEffect::DeletesRows,
    sql: |target, _| Some(format!("TRUNCATE {}", table(target)?)),
    ..CHECKPOINT
};

/// 되는 작업.
pub(crate) const TOOLS: [MaintenanceTool; 3] = [CHECKPOINT, STATISTICS, TRUNCATE];

fn table(target: &MaintenanceTarget) -> Option<String> {
    match target {
        MaintenanceTarget::Relation(table) if table.kind == RelationKind::Table => Some(
            qualified_name(&table.schema, &table.name, SqlDialect::DuckDb),
        ),
        _ => None,
    }
}
