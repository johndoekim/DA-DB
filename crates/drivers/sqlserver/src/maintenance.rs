//! 유지보수 작업(#177).

use dadb_core::{
    MaintenanceEffect, MaintenanceOption, MaintenanceTarget, MaintenanceTool, RelationKind,
    RelationTarget, SqlDialect, Text, qualified_name, quote_identifier,
};

const FULL_SCAN: &str = "FULLSCAN";
const ONLINE: &str = "ONLINE";

const STATISTICS: MaintenanceTool = MaintenanceTool {
    label: Text::new(
        "통계 새로 고치기(UPDATE STATISTICS)",
        "Update statistics (UPDATE STATISTICS)",
    ),
    about: Text::new(
        "서버가 실행 계획을 짤 때 쓰는 통계를 새로 모읍니다",
        "Collects the statistics the server plans queries with",
    ),
    options: &[MaintenanceOption {
        word: FULL_SCAN,
        label: Text::new("모든 행을 읽어 모으기", "Read every row"),
        note: Some(Text::new(
            "정확하지만 큰 테이블은 오래 걸립니다",
            "More accurate, but slow on large tables",
        )),
    }],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, chosen| {
        let scan = if chosen.contains(&FULL_SCAN) {
            " WITH FULLSCAN"
        } else {
            ""
        };
        Some(format!("UPDATE STATISTICS {}{scan}", table(target)?))
    },
};

const REBUILD: MaintenanceTool = MaintenanceTool {
    label: Text::new("인덱스 다시 만들기(REBUILD)", "Rebuild indexes (REBUILD)"),
    about: Text::new(
        "인덱스를 새로 만들어 조각난 것을 바로잡습니다. 끝날 때까지 테이블을 읽거나 쓸 수 없습니다",
        "Rebuilds the indexes to remove fragmentation. The table cannot be read or written until it finishes",
    ),
    options: &[MaintenanceOption {
        word: ONLINE,
        label: Text::new(
            "읽기와 쓰기를 막지 않고 만들기",
            "Build without blocking reads and writes",
        ),
        note: Some(Text::new(
            "Enterprise와 Developer 에디션, Azure SQL에서만 됩니다",
            "Works only on the Enterprise and Developer editions and on Azure SQL",
        )),
    }],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, chosen| {
        let online = if chosen.contains(&ONLINE) {
            " WITH (ONLINE = ON)"
        } else {
            ""
        };
        Some(format!("{} REBUILD{online}", alter_index(target)?))
    },
};

const REORGANIZE: MaintenanceTool = MaintenanceTool {
    label: Text::new("인덱스 정리(REORGANIZE)", "Tidy up indexes (REORGANIZE)"),
    about: Text::new(
        "인덱스의 조각난 페이지를 정리합니다. 읽고 쓰기를 막지 않습니다",
        "Tidies up fragmented index pages. Reads and writes are not blocked",
    ),
    options: &[],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, _| Some(format!("{} REORGANIZE", alter_index(target)?)),
};

const TRUNCATE: MaintenanceTool = MaintenanceTool {
    label: Text::new("모든 행 삭제(TRUNCATE)", "Delete all rows (TRUNCATE)"),
    about: Text::new(
        "테이블의 모든 행을 삭제하고 자동 번호를 처음부터 다시 매깁니다",
        "Deletes all rows of the table and starts IDENTITY over",
    ),
    options: &[],
    effect: MaintenanceEffect::DeletesRows,
    sql: |target, _| Some(format!("TRUNCATE TABLE {}", table(target)?)),
};

const ENABLE_TRIGGER: MaintenanceTool = MaintenanceTool {
    label: Text::new("트리거 켜기", "Enable trigger"),
    about: Text::new(
        "꺼 둔 트리거가 다시 실행되게 합니다",
        "Makes the disabled trigger run again",
    ),
    options: &[],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, _| trigger(target, "ENABLE"),
};

const DISABLE_TRIGGER: MaintenanceTool = MaintenanceTool {
    label: Text::new("트리거 끄기", "Disable trigger"),
    about: Text::new(
        "다시 켤 때까지 트리거가 실행되지 않습니다. 이 서버를 쓰는 모두에게 적용됩니다",
        "The trigger does not run until it is enabled again. This applies to everyone using the server",
    ),
    sql: |target, _| trigger(target, "DISABLE"),
    ..ENABLE_TRIGGER
};

/// 되는 작업.
pub(crate) const TOOLS: [MaintenanceTool; 6] = [
    STATISTICS,
    REBUILD,
    REORGANIZE,
    ENABLE_TRIGGER,
    DISABLE_TRIGGER,
    TRUNCATE,
];

fn name_of(relation: &RelationTarget) -> String {
    qualified_name(&relation.schema, &relation.name, SqlDialect::SqlServer)
}

fn table(target: &MaintenanceTarget) -> Option<String> {
    match target {
        MaintenanceTarget::Relation(relation)
            if matches!(
                relation.kind,
                RelationKind::Table | RelationKind::PartitionedTable
            ) =>
        {
            Some(name_of(relation))
        }
        _ => None,
    }
}

/// `ALTER INDEX … ON …`. 테이블이면 그 테이블의 모든 인덱스다.
fn alter_index(target: &MaintenanceTarget) -> Option<String> {
    match target {
        MaintenanceTarget::Index { relation, name } => Some(format!(
            "ALTER INDEX {} ON {}",
            quote_identifier(name, SqlDialect::SqlServer),
            name_of(relation)
        )),
        target => Some(format!("ALTER INDEX ALL ON {}", table(target)?)),
    }
}

fn trigger(target: &MaintenanceTarget, switch: &str) -> Option<String> {
    match target {
        MaintenanceTarget::Trigger { relation, name } => Some(format!(
            "{switch} TRIGGER {} ON {}",
            qualified_name(&relation.schema, name, SqlDialect::SqlServer),
            name_of(relation)
        )),
        _ => None,
    }
}
