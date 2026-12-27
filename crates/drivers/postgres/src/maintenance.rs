//! 유지보수 작업(#177).

use dadb_core::{
    MaintenanceEffect, MaintenanceOption, MaintenanceTarget, MaintenanceTool, ProductVersion,
    RelationKind, RelationTarget, SqlDialect, Text, qualified_name, quote_identifier,
};

const FULL: &str = "FULL";
const ANALYZE: &str = "ANALYZE";
const VERBOSE: &str = "VERBOSE";
const CONCURRENTLY: &str = "CONCURRENTLY";
const RESTART: &str = "RESTART IDENTITY";
const CASCADE: &str = "CASCADE";

const VERBOSE_OPTION: MaintenanceOption = MaintenanceOption {
    word: VERBOSE,
    label: Text::new("한 일을 메시지로 보기", "Report the work as messages"),
    note: None,
};

const VACUUM: MaintenanceTool = MaintenanceTool {
    label: Text::new("빈 공간 정리(VACUUM)", "Reclaim space (VACUUM)"),
    about: Text::new(
        "지우거나 고친 행이 차지하던 자리를 다시 쓸 수 있게 정리합니다. 정리하는 동안에도 읽고 쓸 수 있습니다",
        "Makes the space of deleted and updated rows available again. The table can still be read and written",
    ),
    options: &[
        MaintenanceOption {
            word: ANALYZE,
            label: Text::new("통계도 함께 모으기", "Also collect statistics"),
            note: None,
        },
        MaintenanceOption {
            word: FULL,
            label: Text::new(
                "테이블을 새로 써서 파일 크기 줄이기",
                "Rewrite the table to shrink its file",
            ),
            note: Some(Text::new(
                "끝날 때까지 이 테이블을 읽거나 쓸 수 없습니다. 디스크에 테이블만큼의 빈자리가 더 필요합니다",
                "The table cannot be read or written until it finishes. It needs free disk space for another copy of the table",
            )),
        },
        VERBOSE_OPTION,
    ],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, chosen| {
        let table = stored(target)?;
        Some(match chosen {
            [] => format!("VACUUM {table}"),
            chosen => format!("VACUUM ({}) {table}", chosen.join(", ")),
        })
    },
};

const STATISTICS: MaintenanceTool = MaintenanceTool {
    label: Text::new("통계 모으기(ANALYZE)", "Collect statistics (ANALYZE)"),
    about: Text::new(
        "서버가 실행 계획을 짤 때 쓰는 통계를 새로 모읍니다. 읽고 쓰기를 막지 않습니다",
        "Collects the statistics the server plans queries with. Reads and writes are not blocked",
    ),
    options: &[VERBOSE_OPTION],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, chosen| {
        let table = match target {
            MaintenanceTarget::Relation(relation)
                if relation.kind == RelationKind::ForeignTable =>
            {
                name_of(relation)
            }
            target => stored(target)?,
        };
        Some(match chosen {
            [] => format!("ANALYZE {table}"),
            chosen => format!("ANALYZE ({}) {table}", chosen.join(", ")),
        })
    },
};

const REINDEX_LABEL: Text = Text::new("인덱스 다시 만들기(REINDEX)", "Rebuild indexes (REINDEX)");
const REINDEX_ABOUT: Text = Text::new(
    "인덱스를 새로 만들어 부풀거나 깨진 것을 바로잡습니다. 끝날 때까지 테이블에 쓸 수 없고, 다시 만드는 인덱스를 쓰는 조회도 기다립니다",
    "Rebuilds the indexes to fix bloat or damage. Until it finishes the table cannot be written, and queries that use the index wait",
);

/// 12부터 `CONCURRENTLY`가 있다.
const REINDEX: MaintenanceTool = MaintenanceTool {
    label: REINDEX_LABEL,
    about: REINDEX_ABOUT,
    options: &[MaintenanceOption {
        word: CONCURRENTLY,
        label: Text::new("쓰기를 막지 않고 만들기", "Build without blocking writes"),
        note: Some(Text::new(
            "더 오래 걸립니다. 도중에 실패하거나 취소하면 쓸 수 없는 인덱스가 남을 수 있습니다",
            "It takes longer. If it fails or is cancelled, an unusable index may be left behind",
        )),
    }],
    effect: MaintenanceEffect::KeepsRows,
    sql: reindex,
};

/// 11까지의 서버.
const REINDEX_BLOCKING: MaintenanceTool = MaintenanceTool {
    options: &[],
    ..REINDEX
};

const REFRESH: MaintenanceTool = MaintenanceTool {
    label: Text::new(
        "구체화 뷰 새로고침(REFRESH)",
        "Refresh materialized view (REFRESH)",
    ),
    about: Text::new(
        "뷰의 쿼리를 다시 실행해 저장된 행을 바꿉니다. 끝날 때까지 이 뷰를 읽을 수 없습니다",
        "Runs the view's query again and replaces the stored rows. The view cannot be read until it finishes",
    ),
    options: &[MaintenanceOption {
        word: CONCURRENTLY,
        label: Text::new(
            "읽기를 막지 않고 새로고침",
            "Refresh without blocking reads",
        ),
        note: Some(Text::new(
            "뷰에 고유 인덱스가 있어야 합니다",
            "The view must have a unique index",
        )),
    }],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, chosen| match target {
        MaintenanceTarget::Relation(view) if view.kind == RelationKind::MaterializedView => {
            Some(format!(
                "REFRESH MATERIALIZED VIEW {}{}",
                concurrently(chosen),
                name_of(view)
            ))
        }
        _ => None,
    },
};

const TRUNCATE: MaintenanceTool = MaintenanceTool {
    label: Text::new("모든 행 삭제(TRUNCATE)", "Delete all rows (TRUNCATE)"),
    about: Text::new(
        "테이블의 모든 행을 삭제합니다",
        "Deletes all rows of the table",
    ),
    options: &[
        MaintenanceOption {
            word: RESTART,
            label: Text::new(
                "자동 번호를 처음부터 다시 매기기",
                "Start generated numbers over",
            ),
            note: None,
        },
        MaintenanceOption {
            word: CASCADE,
            label: Text::new(
                "외래 키로 이 테이블을 가리키는 테이블도 비우기",
                "Also empty the tables whose foreign keys point here",
            ),
            note: Some(Text::new(
                "가리키는 테이블의 모든 행도 삭제됩니다",
                "All rows of those tables are deleted too",
            )),
        },
    ],
    effect: MaintenanceEffect::DeletesRows,
    sql: |target, chosen| match target {
        MaintenanceTarget::Relation(table)
            if matches!(
                table.kind,
                RelationKind::Table | RelationKind::PartitionedTable
            ) =>
        {
            Some(
                std::iter::once(format!("TRUNCATE TABLE {}", name_of(table)))
                    .chain(chosen.iter().map(|&word| word.to_owned()))
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        }
        _ => None,
    },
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

/// 이 서버에서 되는 작업.
pub(crate) fn tools(server: Option<ProductVersion>) -> Vec<MaintenanceTool> {
    let reindex = if server.is_some_and(|server| server.major < 12) {
        REINDEX_BLOCKING
    } else {
        REINDEX
    };
    vec![
        VACUUM,
        STATISTICS,
        reindex,
        REFRESH,
        ENABLE_TRIGGER,
        DISABLE_TRIGGER,
        TRUNCATE,
    ]
}

fn name_of(relation: &RelationTarget) -> String {
    qualified_name(&relation.schema, &relation.name, SqlDialect::Postgres)
}

/// 이 DB에 행을 저장하는 관계의 이름.
fn stored(target: &MaintenanceTarget) -> Option<String> {
    match target {
        MaintenanceTarget::Relation(relation) => match relation.kind {
            RelationKind::Table
            | RelationKind::PartitionedTable
            | RelationKind::MaterializedView => Some(name_of(relation)),
            RelationKind::View | RelationKind::ForeignTable => None,
        },
        _ => None,
    }
}

fn concurrently(chosen: &[&str]) -> &'static str {
    if chosen.contains(&CONCURRENTLY) {
        "CONCURRENTLY "
    } else {
        ""
    }
}

fn reindex(target: &MaintenanceTarget, chosen: &[&'static str]) -> Option<String> {
    let concurrently = concurrently(chosen);
    match target {
        MaintenanceTarget::Index { relation, name } => Some(format!(
            "REINDEX INDEX {concurrently}{}",
            qualified_name(&relation.schema, name, SqlDialect::Postgres)
        )),
        target => Some(format!("REINDEX TABLE {concurrently}{}", stored(target)?)),
    }
}

/// 뷰의 `INSTEAD OF` 트리거는 켜고 끄는 문장이 없다.
fn trigger(target: &MaintenanceTarget, switch: &str) -> Option<String> {
    match target {
        MaintenanceTarget::Trigger { relation, name } if relation.kind != RelationKind::View => {
            Some(format!(
                "ALTER TABLE {} {switch} TRIGGER {}",
                name_of(relation),
                quote_identifier(name, SqlDialect::Postgres)
            ))
        }
        _ => None,
    }
}
