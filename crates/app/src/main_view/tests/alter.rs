//! 객체의 이름 바꾸기와 삭제(#172): 트리 메뉴, 실행할 SQL, 확인, 되돌리기와 취소, 읽기 전용, 수동 커밋, 트랜잭션이 없는 DB.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{
    AccessMode, CommitMode, GroupParent, IndexKey, ObjectDetail, ObjectGroup, ObjectInfo,
    ObjectScope, QueryError, RelationKind, SqlDialect,
};
use gpui_kit::{AnyWindowHandle, ElementId, Entity, TestAppContext};

use super::commit::save_with;
use super::tree_gaps::menu_texts;
use super::{
    Fixture, add_marked_connection, calls, child_count, click, connect_item, connect_with,
    disabled, editor_text, executed, exists, let_settle, menu_named, open_main_view, press, render,
    run_sql, set_catalog, settle, shown, toggle, tree_node, type_keys, wait_gone, wait_shown,
    wait_tree,
};
use crate::fake_driver::{FakeCatalog, FakeState, FakeWrite, fake_server_error};
use crate::main_view::MainView;

const DROP: &str = "삭제…";
const RENAME: &str = "이름 바꾸기…";

/// 연결하고 `public`을 펼친 화면.
pub(super) struct Screen {
    pub handle: AnyWindowHandle,
    pub view: Entity<MainView>,
    pub state: Arc<FakeState>,
    _fixture: Fixture,
}

/// 테이블 `people`(인덱스 `people_name`)과 뷰 `adults`.
fn people() -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog.set_relations(
        "public",
        &[
            ("adults", RelationKind::View),
            ("people", RelationKind::Table),
        ],
    );
    catalog.groups.insert(
        GroupParent::Relation(RelationKind::Table),
        &[ObjectGroup::Indexes],
    );
    catalog.set_objects(
        ObjectScope::Relation {
            schema: "public",
            relation: "people",
        },
        ObjectGroup::Indexes,
        vec![ObjectInfo {
            name: Some("people_name".into()),
            detail: ObjectDetail::Index {
                key: IndexKey::Plain,
                columns: ["name".into()].into(),
            },
        }],
    );
    catalog
}

impl Screen {
    /// `dialect` 서버에 `commit` 방식으로 연결한다.
    pub fn open(
        cx: &mut TestAppContext,
        dialect: SqlDialect,
        commit: CommitMode,
        catalog: FakeCatalog,
    ) -> Self {
        let (handle, view, state, fixture) = open_main_view(cx);
        state.dialect.set(dialect).expect("처음 정한다");
        set_catalog(&state, catalog);
        save_with(cx, &view, commit, AccessMode::ReadWrite);
        connect_with(cx, handle, &view, &state, "pw");
        expand(cx, handle, &view);
        Self {
            handle,
            view,
            state,
            _fixture: fixture,
        }
    }

    fn people(cx: &mut TestAppContext) -> Self {
        Self::open(cx, SqlDialect::Postgres, CommitMode::Auto, people())
    }

    pub fn row(&self, cx: &mut TestAppContext, path: &[&str]) -> ElementId {
        let node = tree_node(cx, &self.view, path);
        ElementId::from(("tree-node", node as usize))
    }

    /// `relation`의 메뉴에서 `item`을 고른다.
    pub fn choose(&self, cx: &mut TestAppContext, relation: &str, item: &str) {
        let row = self.row(cx, &["public", relation]);
        menu_named(cx, self.handle, row, item);
        cx.run_until_parked();
    }

    pub fn shown(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> Option<String> {
        shown(cx, self.handle, id)
    }

    fn sql(&self, cx: &mut TestAppContext) -> Option<String> {
        self.shown(cx, "alter-sql")
    }

    pub fn notes(&self, cx: &mut TestAppContext) -> Vec<String> {
        (0..6usize)
            .map_while(|ix| self.shown(cx, ("transfer-note", ix)))
            .collect()
    }

    pub fn run(&self, cx: &mut TestAppContext) {
        click(cx, self.handle, "alter-run");
        cx.run_until_parked();
    }

    /// 끝난 뒤의 알림. 창은 닫혀 있다.
    pub fn done(&self, cx: &mut TestAppContext) -> String {
        wait_shown(cx, self.handle, "alter-done");
        wait_gone(cx, self.handle, "alter-place");
        self.shown(cx, "alter-done").unwrap()
    }

    /// 창에 남은 까닭.
    pub fn problem(&self, cx: &mut TestAppContext) -> String {
        wait_shown(cx, self.handle, "transfer-problem");
        self.shown(cx, "transfer-problem").unwrap()
    }

    pub fn sent(&self) -> Vec<String> {
        executed(&self.state)
    }
}

pub(super) fn expand(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    wait_tree(cx, handle, view);
    let public = tree_node(cx, view, &["public"]);
    toggle(cx, handle, public);
    settle(cx, |cx| child_count(cx, view, public) > 0);
    render(cx, handle);
}

/// 실행할 문장을 보이고, 단추를 눌러야 지운다. Enter로는 지우지 않는다. 지우면 트리를 새로 읽는다.
#[gpui_kit::test]
fn table_is_dropped_after_confirming(cx: &mut TestAppContext) {
    let screen = Screen::people(cx);
    screen.choose(cx, "people", DROP);
    assert_eq!(
        screen.shown(cx, "alter-place").as_deref(),
        Some("로컬 PG · 테이블 public.people")
    );
    assert_eq!(screen.sql(cx).as_deref(), Some("DROP TABLE public.people;"));
    assert_eq!(
        screen.notes(cx),
        [
            "테이블에 든 행도 모두 삭제됩니다",
            "실행하면 바로 커밋합니다"
        ]
    );
    press(cx, screen.handle, "enter");
    let_settle(cx);
    assert_eq!(screen.sent(), [] as [String; 0]);

    click(cx, screen.handle, "alter-cascade");
    assert_eq!(
        screen.sql(cx).as_deref(),
        Some("DROP TABLE public.people CASCADE;")
    );

    let mut left = FakeCatalog::default();
    left.set_relations("public", &[("adults", RelationKind::View)]);
    set_catalog(&screen.state, left);
    screen.run(cx);
    assert_eq!(screen.done(cx), "삭제했습니다: 테이블 public.people");
    assert_eq!(
        screen.sent(),
        ["BEGIN", "DROP TABLE public.people CASCADE", "COMMIT"]
    );
    let public = tree_node(cx, &screen.view, &["public"]);
    settle(cx, |cx| child_count(cx, &screen.view, public) == 1);
}

/// 새 이름을 쓰면 문장이 따라 바뀐다. 비었거나 그대로면 실행할 수 없다. 이름 칸의 Enter로도 실행되지 않는다.
#[gpui_kit::test]
fn relation_is_renamed(cx: &mut TestAppContext) {
    let screen = Screen::people(cx);
    screen.choose(cx, "adults", RENAME);
    wait_shown(cx, screen.handle, "alter-place");
    assert!(disabled(cx, screen.handle, "alter-run"));
    assert_eq!(screen.sql(cx), None);

    // 이름 칸에 포커스가 있다.
    press(cx, screen.handle, "ctrl-a");
    press(cx, screen.handle, "backspace");
    assert!(disabled(cx, screen.handle, "alter-run"));
    type_keys(cx, screen.handle, "Grown");
    assert_eq!(
        screen.sql(cx).as_deref(),
        Some("ALTER VIEW public.adults RENAME TO \"Grown\";")
    );
    press(cx, screen.handle, "enter");
    let_settle(cx);
    assert_eq!(screen.sent(), [] as [String; 0]);

    screen.run(cx);
    assert_eq!(
        screen.done(cx),
        "이름을 바꿨습니다: 뷰 public.adults → Grown"
    );
    assert_eq!(
        screen.sent()[1],
        "ALTER VIEW public.adults RENAME TO \"Grown\""
    );
}

/// 서버가 거절하면 되돌리고 창에 까닭이 남는다. 고쳐서 다시 실행할 수 있다.
#[gpui_kit::test]
fn refused_change_is_undone_and_explained(cx: &mut TestAppContext) {
    let screen = Screen::people(cx);
    screen
        .state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(fake_server_error(
            "2BP01",
            "cannot drop table people because other objects depend on it",
        )));
    screen.choose(cx, "people", DROP);
    screen.run(cx);
    let problem = screen.problem(cx);
    assert!(problem.contains("other objects depend on it"), "{problem}");
    assert!(
        problem.ends_with("모두 되돌려 바뀐 것은 없습니다"),
        "{problem}"
    );
    assert_eq!(screen.sent().last().map(String::as_str), Some("ROLLBACK"));
    assert_eq!(calls(&screen.state, "relations:public"), 1);

    click(cx, screen.handle, "alter-cascade");
    assert!(!exists(cx, screen.handle, "transfer-problem"));
    screen.run(cx);
    screen.done(cx);
    assert_eq!(screen.sent().last().map(String::as_str), Some("COMMIT"));
}

/// 잠금을 기다리는 동안 취소하면 되돌리고 창이 남는다. 그동안 그 연결은 다른 실행을 받지 않는다.
#[gpui_kit::test]
fn running_change_can_be_cancelled(cx: &mut TestAppContext) {
    let screen = Screen::people(cx);
    screen
        .state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    screen.choose(cx, "people", DROP);
    screen.run(cx);
    wait_shown(cx, screen.handle, "alter-running");
    settle(cx, |_| {
        screen.sent().last().map(String::as_str) == Some("DROP TABLE public.people")
    });
    // Esc는 창을 닫지 않고 취소한다.
    press(cx, screen.handle, "escape");
    assert_eq!(
        screen.problem(cx),
        "취소했습니다. 모두 되돌려 바뀐 것은 없습니다"
    );
    assert_eq!(screen.sent().last().map(String::as_str), Some("ROLLBACK"));
    press(cx, screen.handle, "escape");
    wait_gone(cx, screen.handle, "alter-place");
}

/// 실행하는 중에 연결이 끊기면 바뀌었는지 모른다고 알린다.
#[gpui_kit::test]
fn lost_connection_is_told(cx: &mut TestAppContext) {
    let screen = Screen::people(cx);
    screen
        .state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Fail(QueryError::ConnectionLost("gone".into())));
    screen.choose(cx, "people", DROP);
    screen.run(cx);
    let problem = screen.problem(cx);
    assert!(problem.starts_with("연결이 끊겼습니다"), "{problem}");
    // 연결이 없어 다시 실행할 수 없다.
    screen.run(cx);
    assert_eq!(
        screen.problem(cx),
        "창을 연 뒤에 연결이 끊겼거나 바뀌었습니다. 창을 닫고 다시 여세요"
    );
}

/// 수동 커밋이면 트랜잭션에 남기고 알린다. 트리는 커밋한 뒤에 새로 읽는다.
#[gpui_kit::test]
fn manual_commit_keeps_the_change_open(cx: &mut TestAppContext) {
    let screen = Screen::open(cx, SqlDialect::Postgres, CommitMode::Manual, people());
    screen.choose(cx, "people", DROP);
    assert_eq!(
        screen.notes(cx).last().map(String::as_str),
        Some("바꾼 구조는 커밋하거나 롤백할 때까지 트랜잭션에 남습니다")
    );
    screen.run(cx);
    assert_eq!(
        screen.done(cx),
        "삭제했습니다: 테이블 public.people. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다"
    );
    let_settle(cx);
    assert_eq!(calls(&screen.state, "relations:public"), 1);

    click(cx, screen.handle, "tx-commit");
    settle(cx, |_| calls(&screen.state, "relations:public") == 2);
}

/// 구조를 바꾸면 열린 트랜잭션이 커밋되는 DB에서는 그 트랜잭션을 끝내기 전에는 시작하지 않는다.
#[gpui_kit::test]
fn open_transaction_blocks_databases_without_undo(cx: &mut TestAppContext) {
    let screen = Screen::open(cx, SqlDialect::MySql, CommitMode::Auto, people());
    run_sql(cx, screen.handle, &screen.view, "begin");
    screen.choose(cx, "people", DROP);
    assert_eq!(
        screen.notes(cx).last().map(String::as_str),
        Some("실행하면 바로 저장되고 되돌릴 수 없습니다")
    );
    assert!(!exists(cx, screen.handle, "alter-cascade"));
    screen.run(cx);
    let problem = screen.problem(cx);
    assert!(
        problem.starts_with("커밋하지 않은 트랜잭션이 있습니다"),
        "{problem}"
    );
    press(cx, screen.handle, "escape");
    run_sql(cx, screen.handle, &screen.view, "rollback");
    let before = screen.sent().len();

    screen.choose(cx, "people", DROP);
    screen.run(cx);
    screen.done(cx);
    let sent = screen.sent().split_off(before);
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(sent[0].starts_with("SET @dadb_sql_mode"), "{sent:?}");
    assert_eq!(sent[1], "DROP TABLE public.people");
    assert_eq!(sent[2], "SET SESSION sql_mode = @dadb_sql_mode");
}

/// 인덱스처럼 테이블 아래의 객체도 지운다. `SQLite`의 뷰는 이름을 바꿀 수 없어 항목이 없다.
#[gpui_kit::test]
fn menus_offer_what_the_database_can_do(cx: &mut TestAppContext) {
    let screen = Screen::people(cx);
    let table = tree_node(cx, &screen.view, &["public", "people"]);
    toggle(cx, screen.handle, table);
    settle(cx, |cx| child_count(cx, &screen.view, table) > 0);
    let folder = screen.row(cx, &["public", "people", ""]);
    let ElementId::NamedInteger(_, folder) = folder else {
        panic!("행의 id다");
    };
    toggle(cx, screen.handle, u32::try_from(folder).unwrap());
    settle(cx, |_| {
        calls(&screen.state, "objects:public.people:Indexes") > 0
    });
    let_settle(cx);
    let index = screen.row(cx, &["public", "people", "", "people_name"]);
    assert_eq!(
        menu_texts(cx, screen.handle, index.clone()),
        ["이름 복사", "DDL 보기", "삭제…"]
    );
    menu_named(cx, screen.handle, index, DROP);
    assert_eq!(
        screen.shown(cx, "alter-place").as_deref(),
        Some("로컬 PG · 인덱스 people_name · public.people")
    );
    assert_eq!(
        screen.sql(cx).as_deref(),
        Some("DROP INDEX public.people_name;")
    );

    let lite = Screen::open(cx, SqlDialect::Sqlite, CommitMode::Auto, people());
    let (view, table) = (
        lite.row(cx, &["public", "adults"]),
        lite.row(cx, &["public", "people"]),
    );
    let has = |texts: Vec<String>| [RENAME, DROP].map(|item| texts.iter().any(|text| text == item));
    assert_eq!(has(menu_texts(cx, lite.handle, view)), [false, true]);
    assert_eq!(has(menu_texts(cx, lite.handle, table)), [true, true]);
}

/// 읽기 전용 연결에서는 항목이 꺼져 있다. 운영 연결이면 창에 표시한다.
#[gpui_kit::test]
fn read_only_and_production_connections(cx: &mut TestAppContext) {
    for read_only in [true, false] {
        let (handle, view, state, _fx) = open_main_view(cx);
        set_catalog(&state, people());
        add_marked_connection(cx, handle, &view, "운영", true, read_only);
        connect_item(cx, handle, &view, &state, 0);
        expand(cx, handle, &view);
        let people = tree_node(cx, &view, &["public", "people"]) as usize;
        menu_named(cx, handle, ("tree-node", people), DROP);
        let_settle(cx);
        assert_eq!(exists(cx, handle, "alter-place"), !read_only);
        assert_eq!(
            shown(cx, handle, "alter-tag").as_deref(),
            (!read_only).then_some("운영")
        );
    }
}

/// 실행하지 않고 SQL을 그 연결의 새 탭에 연다.
#[gpui_kit::test]
fn sql_opens_in_a_new_tab(cx: &mut TestAppContext) {
    let screen = Screen::people(cx);
    screen.choose(cx, "people", DROP);
    click(cx, screen.handle, "alter-open-sql");
    wait_gone(cx, screen.handle, "alter-place");
    assert_eq!(editor_text(cx, &screen.view), "DROP TABLE public.people;");
    assert_eq!(screen.sent(), [] as [String; 0]);
    assert_eq!(screen.state.cancels.load(Ordering::SeqCst), 0);
}
