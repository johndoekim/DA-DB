//! 유지보수 작업(#177). `MySQL`과 `MariaDB`가 같다. 통계 모으기, 정리, 검사는 한 일을 결과 행으로 알린다.

use dadb_core::{
    MaintenanceEffect, MaintenanceTarget, MaintenanceTool, RelationKind, SqlDialect, Text,
    qualified_name,
};

const STATISTICS: MaintenanceTool = MaintenanceTool {
    label: Text::new("통계 모으기(ANALYZE)", "Collect statistics (ANALYZE)"),
    about: Text::new(
        "서버가 실행 계획을 짤 때 쓰는 통계를 새로 모읍니다",
        "Collects the statistics the server plans queries with",
    ),
    options: &[],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, _| on_table(target, "ANALYZE TABLE"),
};

const OPTIMIZE: MaintenanceTool = MaintenanceTool {
    label: Text::new("빈 공간 정리(OPTIMIZE)", "Reclaim space (OPTIMIZE)"),
    about: Text::new(
        "테이블을 새로 써서 지운 행이 차지하던 자리를 돌려받습니다. 큰 테이블은 오래 걸리고, 디스크에 테이블만큼의 빈자리가 더 필요합니다",
        "Rewrites the table to give back the space of deleted rows. Large tables take long and need free disk space for another copy",
    ),
    sql: |target, _| on_table(target, "OPTIMIZE TABLE"),
    ..STATISTICS
};

const CHECK: MaintenanceTool = MaintenanceTool {
    label: Text::new("깨진 곳 검사(CHECK)", "Check for damage (CHECK)"),
    about: Text::new(
        "테이블과 인덱스에 깨진 곳이 있는지 검사합니다. 고치지는 않습니다",
        "Checks the table and its indexes for damage. Nothing is repaired",
    ),
    sql: |target, _| on_table(target, "CHECK TABLE"),
    ..STATISTICS
};

const TRUNCATE: MaintenanceTool = MaintenanceTool {
    label: Text::new("모든 행 삭제(TRUNCATE)", "Delete all rows (TRUNCATE)"),
    about: Text::new(
        "테이블의 모든 행을 삭제하고 자동 번호를 처음부터 다시 매깁니다",
        "Deletes all rows of the table and starts AUTO_INCREMENT over",
    ),
    effect: MaintenanceEffect::DeletesRows,
    sql: |target, _| on_table(target, "TRUNCATE TABLE"),
    ..STATISTICS
};

/// 되는 작업.
pub(crate) const TOOLS: [MaintenanceTool; 4] = [STATISTICS, OPTIMIZE, CHECK, TRUNCATE];

fn on_table(target: &MaintenanceTarget, verb: &str) -> Option<String> {
    match target {
        MaintenanceTarget::Relation(table)
            if matches!(
                table.kind,
                RelationKind::Table | RelationKind::PartitionedTable
            ) =>
        {
            Some(format!(
                "{verb} {}",
                qualified_name(&table.schema, &table.name, SqlDialect::MySql)
            ))
        }
        _ => None,
    }
}
