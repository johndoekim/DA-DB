//! 유지보수 메뉴(#177): 객체마다의 항목, 창의 설명과 SQL, 확인한 뒤의 실행, 시작할 수 없는 때.

use dadb_core::{
    CommitMode, GroupParent, IndexKey, MaintenanceEffect, MaintenanceOption, MaintenanceTarget,
    MaintenanceTool, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, RelationKind, SqlDialect,
    Text, TriggerEvent, TriggerTiming, Value,
};
use gpui_kit::{AnyWindowHandle, ElementId, TestAppContext};

use super::alter::{Screen, expand};
use super::folders::{click_named, open_submenu, pick_submenu};
use super::tree_gaps::menu_texts;
use super::{
    add_marked_connection, child_count, click, connect_item, editor_text, executed, exists,
    let_settle, open_main_view, press, query_state, run_sql, set_catalog, settle, shown, toggle,
    tree_node, type_sql, wait_gone, wait_shown,
};
use crate::fake_driver::{FakeCatalog, FakeWrite};
use crate::query_state::QueryState;

const MENU: &str = "유지보수";
const SWEEP: &str = "빈 공간 정리(VACUUM)";
const SWEEP_ITEM: &str = "빈 공간 정리(VACUUM)…";
const EMPTY_ITEM: &str = "모든 행 삭제(TRUNCATE)…";

fn table(target: &MaintenanceTarget) -> Option<&str> {
    match target {
        MaintenanceTarget::Relation(table) if table.kind == RelationKind::Table => {
            Some(&table.name)
        }
        _ => None,
    }
}

const SWEEP_TOOL: MaintenanceTool = MaintenanceTool {
    label: Text::new(SWEEP, "Reclaim space (VACUUM)"),
    about: Text::new("빈 공간을 정리합니다", "Reclaims space"),
    options: &[
        MaintenanceOption {
            word: "ANALYZE",
            label: Text::new("통계도 모으기", "Also collect statistics"),
            note: None,
        },
        MaintenanceOption {
            word: "FULL",
            label: Text::new("파일 크기 줄이기", "Shrink the file"),
            note: Some(Text::new("테이블을 읽을 수 없습니다", "Blocks reads")),
        },
    ],
    effect: MaintenanceEffect::KeepsRows,
    sql: |target, chosen| {
        let table = table(target)?;
        Some(match chosen {
            [] => format!("VACUUM {table}"),
            chosen => format!("VACUUM ({}) {table}", chosen.join(", ")),
        })
    },
};

const EMPTY_TOOL: MaintenanceTool = MaintenanceTool {
    label: Text::new("모든 행 삭제(TRUNCATE)", "Delete all rows (TRUNCATE)"),
    about: Text::new("모든 행을 삭제합니다", "Deletes all rows"),
    options: &[],
    effect: MaintenanceEffect::DeletesRows,
    sql: |target, _| Some(format!("TRUNCATE TABLE {}", table(target)?)),
};

const REINDEX_TOOL: MaintenanceTool = MaintenanceTool {
    label: Text::new("인덱스 다시 만들기", "Rebuild index"),
    sql: |target, _| match target {
        MaintenanceTarget::Index { relation, name } => Some(format!(
            "REINDEX {}.{}.{name}",
            relation.schema, relation.name
        )),
        _ => None,
    },
    options: &[],
    ..SWEEP_TOOL
};

/// 뷰의 트리거에는 없다.
const TRIGGER_TOOL: MaintenanceTool = MaintenanceTool {
    label: Text::new("트리거 끄기", "Disable trigger"),
    sql: |target, _| match target {
        MaintenanceTarget::Trigger { relation, name } if relation.kind == RelationKind::Table => {
            Some(format!("DISABLE {name}"))
        }
        _ => None,
    },
    options: &[],
    ..SWEEP_TOOL
};

const FILE_TOOL: MaintenanceTool = MaintenanceTool {
    label: Text::new("파일 검사", "Check the file"),
    sql: |target, _| match target {
        MaintenanceTarget::Schema(schema) => Some(format!("CHECK {schema}")),
        _ => None,
    },
    options: &[],
    ..SWEEP_TOOL
};

/// 인덱스와 트리거가 있는 테이블 `people`, 트리거가 있는 뷰 `adults`.
fn people() -> FakeCatalog {
    let mut catalog = FakeCatalog {
        maintenance: vec![
            SWEEP_TOOL,
            REINDEX_TOOL,
            TRIGGER_TOOL,
            FILE_TOOL,
            EMPTY_TOOL,
        ],
        ..FakeCatalog::default()
    };
    catalog.set_relations(
        "public",
        &[
            ("adults", RelationKind::View),
            ("people", RelationKind::Table),
        ],
    );
    let groups = &[ObjectGroup::Indexes, ObjectGroup::Triggers];
    for kind in [RelationKind::Table, RelationKind::View] {
        catalog.groups.insert(GroupParent::Relation(kind), groups);
    }
    for relation in ["people", "adults"] {
        let scope = ObjectScope::Relation {
            schema: "public",
            relation,
        };
        let index = ObjectDetail::Index {
            key: IndexKey::Plain,
            columns: ["name".into()].into(),
        };
        let trigger = ObjectDetail::Trigger {
            timing: TriggerTiming::Before,
            events: [TriggerEvent::Insert].into(),
        };
        for (group, name, detail) in [
            (ObjectGroup::Indexes, "by_name", index),
            (ObjectGroup::Triggers, "touch", trigger),
        ] {
            let object = ObjectInfo {
                name: Some(name.into()),
                detail,
            };
            catalog.set_objects(scope, group, vec![object]);
        }
    }
    catalog
}

impl Screen {
    fn maintained(cx: &mut TestAppContext, commit: CommitMode) -> Self {
        Self::open(cx, SqlDialect::Postgres, commit, people())
    }

    /// `relation`의 `유지보수`에서 `item`을 골라 창을 연다.
    fn maintain(&self, cx: &mut TestAppContext, item: &str) {
        let row = self.row(cx, &["public", "people"]);
        pick_submenu(cx, self.handle, row, MENU, item);
        cx.run_until_parked();
        wait_shown(cx, self.handle, "maintenance-place");
    }

    /// 묶음 폴더 `folder`를 펼치고 그 안의 첫 객체의 행을 준다.
    fn first_object(&self, cx: &mut TestAppContext, relation: &str, folder: usize) -> ElementId {
        let table = tree_node(cx, &self.view, &["public", relation]);
        if child_count(cx, &self.view, table) == 0 {
            toggle(cx, self.handle, table);
            settle(cx, |cx| child_count(cx, &self.view, table) > 0);
        }
        let last = child_count(cx, &self.view, table) - 2;
        let folder = super::tree_objects::child_at(cx, &self.view, table, last + folder);
        toggle(cx, self.handle, folder);
        settle(cx, |cx| child_count(cx, &self.view, folder) > 0);
        let object = super::tree_objects::child_at(cx, &self.view, folder, 0);
        ElementId::from(("tree-node", object as usize))
    }

    fn maintenance_sql(&self, cx: &mut TestAppContext) -> String {
        self.shown(cx, "maintenance-sql").unwrap()
    }

    fn start(&self, cx: &mut TestAppContext) {
        click(cx, self.handle, "maintenance-run");
        cx.run_until_parked();
    }

    fn tabs(&self, cx: &mut TestAppContext) -> usize {
        cx.update(|cx| {
            let workspace = self.view.read(cx).workspace.read(cx);
            workspace.tab_views().len()
        })
    }
}

fn offers_maintenance(cx: &mut TestAppContext, handle: AnyWindowHandle, row: ElementId) -> bool {
    let has = menu_texts(cx, handle, row).iter().any(|item| item == MENU);
    press(cx, handle, "escape");
    has
}

/// 드라이버가 할 수 있다고 한 작업만 그 객체의 메뉴에 나온다.
#[gpui_kit::test]
fn menus_offer_the_tools_that_apply(cx: &mut TestAppContext) {
    let screen = Screen::maintained(cx, CommitMode::Auto);
    let (schema, table, view) = (
        screen.row(cx, &["public"]),
        screen.row(cx, &["public", "people"]),
        screen.row(cx, &["public", "adults"]),
    );
    let index = screen.first_object(cx, "people", 0);
    let trigger = screen.first_object(cx, "people", 1);
    for (row, items) in [
        (schema, &["파일 검사…"][..]),
        (table, &[SWEEP_ITEM, EMPTY_ITEM]),
        (index.clone(), &["인덱스 다시 만들기…"]),
        (trigger, &["트리거 끄기…"]),
    ] {
        assert_eq!(open_submenu(cx, screen.handle, row, MENU), items);
        press(cx, screen.handle, "escape");
        press(cx, screen.handle, "escape");
    }
    assert!(!offers_maintenance(cx, screen.handle, view));
    let view_trigger = screen.first_object(cx, "adults", 1);
    assert!(!offers_maintenance(cx, screen.handle, view_trigger));

    pick_submenu(cx, screen.handle, index, MENU, "인덱스 다시 만들기…");
    wait_shown(cx, screen.handle, "maintenance-place");
    assert_eq!(
        screen.shown(cx, "maintenance-place").as_deref(),
        Some("로컬 PG · 인덱스 by_name · public.people")
    );
    assert_eq!(screen.maintenance_sql(cx), "REINDEX public.people.by_name;");
}

/// 고른 것이 SQL과 알림에 바로 나온다. 실행하면 쓰던 탭을 두고 새 탭에서 한 번 실행하고, 결과를 그 탭에 보인다.
#[gpui_kit::test]
fn choices_change_the_statement_that_runs(cx: &mut TestAppContext) {
    let screen = Screen::maintained(cx, CommitMode::Auto);
    type_sql(cx, screen.handle, &screen.view, "SELECT 1");
    screen.maintain(cx, SWEEP_ITEM);
    assert_eq!(
        screen.shown(cx, "maintenance-place").as_deref(),
        Some("로컬 PG · 테이블 public.people")
    );
    assert_eq!(screen.maintenance_sql(cx), "VACUUM people;");
    assert_eq!(screen.notes(cx), ["빈 공간을 정리합니다"]);

    // 켠 순서와 상관없이 작업에 적힌 순서다.
    click(cx, screen.handle, ("maintenance-option", 1usize));
    click(cx, screen.handle, ("maintenance-option", 0usize));
    assert_eq!(screen.maintenance_sql(cx), "VACUUM (ANALYZE, FULL) people;");
    assert_eq!(
        screen.notes(cx),
        ["빈 공간을 정리합니다", "테이블을 읽을 수 없습니다"]
    );
    click(cx, screen.handle, ("maintenance-option", 0usize));
    assert_eq!(screen.maintenance_sql(cx), "VACUUM (FULL) people;");
    assert_eq!(screen.sent(), [] as [String; 0]);

    let rows = vec![vec![Value::Text("ok".into())]];
    let mut writes = screen.state.write_results.lock().unwrap();
    writes.push_back(FakeWrite::Returned(rows));
    drop(writes);
    screen.start(cx);
    wait_gone(cx, screen.handle, "maintenance-place");
    settle(cx, |_| !screen.sent().is_empty());
    let_settle(cx);
    assert_eq!(screen.sent(), ["VACUUM (FULL) people"]);
    assert_eq!(screen.tabs(cx), 2);
    assert_eq!(editor_text(cx, &screen.view), "VACUUM (FULL) people;");
}

/// Enter로는 실행하지 않는다. 창에서 확인한 행 삭제는 다시 묻지 않고, 탭에 남은 문장을 다시 실행하면 묻는다.
#[gpui_kit::test]
fn deleting_rows_is_confirmed_once(cx: &mut TestAppContext) {
    let screen = Screen::maintained(cx, CommitMode::Auto);
    screen.maintain(cx, EMPTY_ITEM);
    assert_eq!(
        screen.notes(cx),
        [
            "모든 행을 삭제합니다",
            "실행하면 바로 저장되고 되돌릴 수 없습니다"
        ]
    );
    press(cx, screen.handle, "enter");
    let_settle(cx);
    assert!(exists(cx, screen.handle, "maintenance-place"));
    click(cx, screen.handle, "maintenance-cancel");
    wait_gone(cx, screen.handle, "maintenance-place");
    assert_eq!(screen.sent(), [] as [String; 0]);
    assert_eq!(screen.tabs(cx), 1);

    screen.maintain(cx, EMPTY_ITEM);
    screen.start(cx);
    settle(cx, |_| screen.sent().len() == 1);
    settle(cx, |cx| {
        matches!(
            query_state(cx, &screen.view),
            QueryState::CommandDone { .. }
        )
    });
    assert_eq!(screen.sent(), ["TRUNCATE TABLE people"]);

    press(cx, screen.handle, "ctrl-enter");
    let_settle(cx);
    assert!(exists(cx, screen.handle, "risk-run"));
    assert_eq!(screen.sent().len(), 1);
}

/// 트랜잭션이 열려 있으면 시작하지 않고 이유를 알린다. 끝내면 된다.
#[gpui_kit::test]
fn open_transaction_blocks_the_start(cx: &mut TestAppContext) {
    let screen = Screen::maintained(cx, CommitMode::Auto);
    run_sql(cx, screen.handle, &screen.view, "begin");
    let before = screen.sent();
    screen.maintain(cx, SWEEP_ITEM);
    screen.start(cx);
    assert_eq!(
        screen.problem(cx),
        "커밋하지 않은 트랜잭션이 있습니다. 커밋하거나 롤백한 뒤 다시 하세요"
    );
    assert_eq!(screen.sent(), before);
    press(cx, screen.handle, "escape");
    wait_gone(cx, screen.handle, "maintenance-place");

    run_sql(cx, screen.handle, &screen.view, "rollback");
    screen.maintain(cx, SWEEP_ITEM);
    screen.start(cx);
    settle(cx, |_| {
        screen.sent().last().map(String::as_str) == Some("VACUUM people")
    });
}

/// 수동 커밋이면 트랜잭션에 남는 문장인지 알린다. `VACUUM`은 트랜잭션 밖에서 돈다.
#[gpui_kit::test]
fn manual_commit_is_told(cx: &mut TestAppContext) {
    let screen = Screen::maintained(cx, CommitMode::Manual);
    screen.maintain(cx, EMPTY_ITEM);
    assert_eq!(
        screen.notes(cx),
        [
            "모든 행을 삭제합니다",
            "커밋하거나 롤백할 때까지 트랜잭션에 남습니다"
        ]
    );
    click(cx, screen.handle, "maintenance-cancel");
    wait_gone(cx, screen.handle, "maintenance-place");
    screen.maintain(cx, SWEEP_ITEM);
    assert_eq!(screen.notes(cx), ["빈 공간을 정리합니다"]);
    screen.start(cx);
    settle(cx, |_| !screen.sent().is_empty());
    let_settle(cx);
    assert_eq!(screen.sent(), ["VACUUM people"]);
}

/// 읽기 전용 연결에서는 항목이 꺼져 있다. 운영 연결이면 창에 표시한다.
#[gpui_kit::test]
fn read_only_and_production(cx: &mut TestAppContext) {
    for read_only in [true, false] {
        let (handle, view, state, _fx) = open_main_view(cx);
        set_catalog(&state, people());
        add_marked_connection(cx, handle, &view, "운영", true, read_only);
        connect_item(cx, handle, &view, &state, 0);
        expand(cx, handle, &view);
        let people = tree_node(cx, &view, &["public", "people"]) as usize;
        let items = open_submenu(cx, handle, ("tree-node", people), MENU);
        assert_eq!(items, [SWEEP_ITEM, EMPTY_ITEM]);
        click_named(cx, handle, &items, SWEEP_ITEM);
        let_settle(cx);
        assert_eq!(exists(cx, handle, "maintenance-place"), !read_only);
        assert_eq!(
            shown(cx, handle, "maintenance-tag").as_deref(),
            (!read_only).then_some("운영")
        );
        assert_eq!(executed(&state), [] as [String; 0]);
    }
}
