//! 다른 연결로 복사(#170): 받을 곳 고르기, 열 잇기, 테이블과 결과 옮기기, 시작하지 않는 때, 취소와 연결 끊김.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_config::HistoryResult;
use dadb_core::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, Date, Nullability, RelationDetails,
    RelationKind, Value,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, Pixels, TestAppContext};

use super::add_row::click_menu;
use super::history::wait_history;
use super::multi::{click_tab, saved};
use super::tree_gaps::menu_texts;
use super::{
    ConnectionStatus, Fixture, add_marked_connection, child_count, click, connect_item, disabled,
    executed, exists, menu_named, open_main_view, press, query_state, render, run_sql, set_catalog,
    settle, shown, toggle, tree_node, type_keys, wait_shown, wait_tree,
};
use crate::fake_driver::{FakeCatalog, FakeState, FakeWrite};
use crate::live::LiveKey;
use crate::main_view::MainView;
use crate::query_state::{COPY_TO_LABEL, QueryState};
use crate::test_window::cell_id;

/// 목록과 탭의 차례.
const FROM: usize = 0;
const INTO: usize = 1;
const READ: &str = "SELECT id, name, born FROM public.people";
const HEAD: &str = "INSERT INTO public.people (id, name, born) VALUES ";
/// 아직 고르지 않은 상자의 글.
const NOT_CHOSEN: &str = "고르세요";
const ONLY_NOTE: &str = "한 행이라도 넣지 못하면 모두 되돌립니다";

struct Screen {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    state: Arc<FakeState>,
    fixture: Fixture,
}

/// 고르는 상자 `id`에 보이는 값.
pub(super) fn chosen(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: &'static str,
) -> Option<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).value().map(str::to_owned)
    })
    .unwrap()
}

/// 고르는 상자 `id`를 열고 `name`을 고른다.
pub(super) fn choose(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: &'static str,
    name: &str,
) {
    click(cx, handle, id);
    cx.run_until_parked();
    type_keys(cx, handle, name);
    cx.run_until_parked();
    press(cx, handle, "enter");
    cx.run_until_parked();
    assert_eq!(chosen(cx, handle, id).as_deref(), Some(name));
}

fn details(columns: &[(&str, &str)]) -> RelationDetails {
    RelationDetails {
        columns: columns
            .iter()
            .map(|&(name, type_name)| ColumnDetail {
                meta: ColumnMeta {
                    name: name.into(),
                    type_name: type_name.into(),
                    nullability: Nullability::Nullable,
                    key: ColumnKey::Plain,
                    fill: ColumnFill::Client,
                },
                source: None,
                comment: None,
            })
            .collect(),
        estimated_rows: None,
        sizes: None,
        storage: None,
        comment: None,
    }
}

/// 테이블 `people(id, name, born)`에 두 행, `days(id date, name text)`, 뷰 `adults`. 두 연결이 같은 카탈로그를 본다.
fn catalog() -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog.set_relations(
        "public",
        &[
            ("adults", RelationKind::View),
            ("days", RelationKind::Table),
            ("people", RelationKind::Table),
        ],
    );
    let people = [("id", "integer"), ("name", "text"), ("born", "date")];
    for (relation, columns) in [
        ("adults", &people[..2]),
        ("days", &[("id", "date"), ("name", "text")]),
        ("people", &people),
    ] {
        catalog
            .details
            .insert(("public".into(), relation.into()), details(columns));
    }
    let born = Value::Date(Date::from_ymd(2001, 2, 3).unwrap());
    catalog.rows.insert(
        "public.people".into(),
        vec![
            vec![Value::Int(1), Value::Text("kim".into()), born],
            vec![Value::Int(2), Value::Text("O'Hara".into()), Value::Null],
        ],
    );
    catalog
}

/// 보내는 연결과 `places`를 저마다의 탭에 연결하고, 보내는 연결의 탭과 트리를 연다.
fn open_with(cx: &mut TestAppContext, places: &[(&str, bool, bool)]) -> Screen {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, catalog());
    add_marked_connection(cx, handle, &view, "보내는 PG", false, false);
    for &(name, production, read_only) in places {
        add_marked_connection(cx, handle, &view, name, production, read_only);
    }
    for index in 0..=places.len() {
        // 탭마다 연결 하나. 새 탭은 고른 탭의 연결을 이어받으므로 다시 연결한다.
        if index > 0 {
            press(cx, handle, "ctrl-t");
        }
        let status = connect_item(cx, handle, &view, &state, index);
        assert!(matches!(status, ConnectionStatus::Connected { .. }));
    }
    click_tab(cx, handle, 0);
    wait_tree(cx, handle, &view);
    let public = tree_node(cx, &view, &["public"]);
    toggle(cx, handle, public);
    settle(cx, |cx| child_count(cx, &view, public) == 3);
    render(cx, handle);
    Screen {
        handle,
        view,
        state,
        fixture,
    }
}

fn open(cx: &mut TestAppContext) -> Screen {
    open_with(cx, &[("받는 PG", false, false)])
}

impl Screen {
    fn row(&self, cx: &mut TestAppContext, relation: &str) -> ElementId {
        let node = tree_node(cx, &self.view, &["public", relation]);
        ElementId::from(("tree-node", node as usize))
    }

    /// 트리의 `relation`을 복사할 창을 연다.
    fn copy(&self, cx: &mut TestAppContext, relation: &str) {
        let row = self.row(cx, relation);
        menu_named(cx, self.handle, row, COPY_TO_LABEL.get());
        wait_shown(cx, self.handle, "copy-source");
    }

    /// `people`을 복사할 창을 열고, 저절로 고른 테이블의 열이 보일 때까지 기다린다.
    fn copy_people(&self, cx: &mut TestAppContext) {
        self.copy(cx, "people");
        self.wait_columns(cx);
    }

    fn wait_columns(&self, cx: &mut TestAppContext) {
        settle(cx, |cx| {
            exists(cx, self.handle, ("transfer-column-name", 0usize))
        });
    }

    /// 문장을 실행한 결과를 복사할 창을 연다.
    fn copy_result(&self, cx: &mut TestAppContext, sql: &str) {
        run_sql(cx, self.handle, &self.view, sql);
        settle(cx, |cx| exists(cx, self.handle, cell_id(0, 0)));
        click_menu(cx, self.handle, cell_id(0, 0), COPY_TO_LABEL.get());
        wait_shown(cx, self.handle, "copy-source");
    }

    fn shown(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> Option<String> {
        shown(cx, self.handle, id)
    }

    /// 고르는 상자에 보이는 값.
    fn chosen(&self, cx: &mut TestAppContext, id: &'static str) -> Option<String> {
        chosen(cx, self.handle, id)
    }

    /// 상자 `id`를 열고 `name`을 고른다.
    fn choose(&self, cx: &mut TestAppContext, id: &'static str, name: &str) {
        choose(cx, self.handle, id, name);
    }

    /// 열마다 (이은 열, 보내는 타입, 옮기는 방법).
    fn columns(&self, cx: &mut TestAppContext, count: usize) -> Vec<[String; 3]> {
        (0..count)
            .map(|ix| {
                let field = cx
                    .update_window(self.handle, |_, window, cx| {
                        window.render_frame(cx);
                        let field = window.find(("transfer-field", ix));
                        let label = field.label().unwrap();
                        label.rsplit_once(": ").unwrap().1.to_owned()
                    })
                    .unwrap();
                [
                    field,
                    self.shown(cx, ("copy-type", ix)).unwrap_or_default(),
                    self.shown(cx, ("copy-how", ix)).unwrap_or_default(),
                ]
            })
            .collect()
    }

    /// `column`번째 열에 메뉴의 `item`번째(0은 `넣지 않음`)를 잇는다.
    fn pick_field(&self, cx: &mut TestAppContext, column: usize, item: usize) {
        click(cx, self.handle, ("transfer-field", column));
        cx.run_until_parked();
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("popup-menu").click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// `id`의 왼쪽 끝.
    fn left(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> Pixels {
        let id = id.into();
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds().left()
        })
        .unwrap()
    }

    fn notes(&self, cx: &mut TestAppContext) -> Vec<String> {
        (0..8usize)
            .map_while(|ix| self.shown(cx, ("transfer-note", ix)))
            .collect()
    }

    fn start(&self, cx: &mut TestAppContext) {
        click(cx, self.handle, "transfer-start");
        cx.run_until_parked();
    }

    fn end(&self, cx: &mut TestAppContext) -> String {
        wait_shown(cx, self.handle, "transfer-end");
        self.shown(cx, "transfer-end").unwrap()
    }

    fn problem(&self, cx: &mut TestAppContext) -> Option<String> {
        self.shown(cx, "transfer-problem")
    }

    /// 에디터 연결들이 실행한 글. 열을 묻는 글은 뺀다.
    fn sent(&self) -> Vec<String> {
        executed(&self.state)
            .into_iter()
            .filter(|sql| !sql.ends_with(" WHERE 1 = 0"))
            .collect()
    }

    fn inserts(&self) -> usize {
        let sent = self.sent();
        sent.iter().filter(|sql| sql.starts_with("INSERT")).count()
    }

    fn hold_next_insert(&self) {
        let mut results = self.state.write_results.lock().unwrap();
        results.push_back(FakeWrite::Wait);
    }

    fn wait_insert(&self, cx: &mut TestAppContext) {
        settle(cx, |_| self.inserts() > 0);
    }

    /// 결과를 복사하기 시작해, 앞의 묶음은 넣고 다음 행을 기다리는 데서 멈춘다.
    fn copy_slowly(&self, cx: &mut TestAppContext) {
        self.copy_result(cx, "SELECT fake held rows 9000");
        settle(cx, |cx| !disabled(cx, self.handle, "copy-table"));
        self.choose(cx, "copy-table", "people");
        self.wait_columns(cx);
        self.start(cx);
        self.state.release.notify_one();
        self.wait_insert(cx);
    }

    /// `index`번째 연결로 새 문장을 실행할 수 있는지.
    fn is_free(&self, cx: &mut TestAppContext, index: usize) -> bool {
        let key = saved(cx, &self.view, index);
        self.view.update(cx, |view, cx| {
            let tab = view.workspace.read(cx).active_key();
            view.free_to_run(tab, key, cx)
        })
    }

    fn lose(&self, cx: &mut TestAppContext, index: usize) {
        let key: LiveKey = saved(cx, &self.view, index);
        self.view.update(cx, |view, cx| {
            view.lose_session(key, ConnectionStatus::Disconnected, cx);
        });
    }
}

/// 받을 연결이 하나뿐이고 이름이 같은 테이블이 있으면 저절로 고른다. 두 연결의 실행 기록에 저마다의 문장이 남는다.
#[gpui_kit::test]
fn table_goes_into_the_same_name(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.copy_people(cx);
    assert_eq!(
        screen.shown(cx, "copy-source").as_deref(),
        Some("보내는 PG · public.people")
    );
    for (id, name) in [
        ("copy-connection", "받는 PG"),
        ("copy-schema", "public"),
        ("copy-table", "people"),
    ] {
        assert_eq!(screen.chosen(cx, id).as_deref(), Some(name), "{id}");
    }
    assert_eq!(
        screen.columns(cx, 3),
        [
            ["id", "integer", "그대로"],
            ["name", "text", "그대로"],
            ["born", "date", "그대로"]
        ]
    );
    assert_eq!(screen.notes(cx), [ONLY_NOTE]);
    assert_eq!(screen.sent(), [] as [String; 0]);

    screen.start(cx);
    assert_eq!(screen.end(cx), "2행을 넣었습니다");
    assert_eq!(
        screen.shown(cx, "copy-target").as_deref(),
        Some("받는 PG · public.people")
    );
    let insert = format!("{HEAD}(1,'kim','2001-02-03'), (2,'O''Hara',NULL)");
    let sent = screen.sent();
    assert_eq!(sent.iter().filter(|sql| *sql == READ).count(), 1);
    assert_eq!(sent.iter().filter(|sql| **sql == insert).count(), 1);
    assert_eq!(sent.last().map(String::as_str), Some("COMMIT"));

    let mut entries: Vec<_> = wait_history(cx, screen.fixture.dir.path(), 2)
        .into_iter()
        .map(|entry| (entry.connection, entry.sql, entry.result))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let insert = format!("{}(…)", HEAD.trim_end_matches(' ').to_owned() + " ");
    assert_eq!(
        entries,
        [
            (
                "받는 PG".to_owned(),
                insert,
                HistoryResult::Command { rows: Some(2) }
            ),
            (
                "보내는 PG".to_owned(),
                READ.to_owned(),
                HistoryResult::Rows {
                    rows: 2,
                    more: false
                }
            ),
        ]
    );
    click(cx, screen.handle, "transfer-close");
    settle(cx, |cx| !exists(cx, screen.handle, "copy-source"));
    assert!(screen.is_free(cx, FROM) && screen.is_free(cx, INTO));
}

/// 뷰도 읽을 수 있으므로 복사할 수 있다. 받을 테이블로는 뷰를 고를 수 없어 저절로 고르지 않는다.
#[gpui_kit::test]
fn views_are_read_but_never_written(cx: &mut TestAppContext) {
    let screen = open(cx);
    let public = tree_node(cx, &screen.view, &["public"]) as usize;
    let label = COPY_TO_LABEL.get().to_owned();
    assert!(!menu_texts(cx, screen.handle, ("tree-node", public)).contains(&label));

    screen.copy(cx, "adults");
    settle(cx, |cx| !disabled(cx, screen.handle, "copy-table"));
    assert_eq!(screen.chosen(cx, "copy-schema").as_deref(), Some("public"));
    assert_eq!(screen.chosen(cx, "copy-table").as_deref(), Some(NOT_CHOSEN));
    assert!(disabled(cx, screen.handle, "transfer-start"));

    screen.choose(cx, "copy-table", "people");
    screen.wait_columns(cx);
    assert_eq!(
        screen.columns(cx, 3),
        [
            ["id", "integer", "그대로"],
            ["name", "text", "그대로"],
            ["넣지 않음", "", ""]
        ]
    );
    assert!(!disabled(cx, screen.handle, "transfer-start"));
}

/// 받을 연결이 여럿이면 고르게 하고, 읽기 전용 연결은 고를 수 없다고 알린다. 다른 연결을 고르면 테이블도 다시 읽는다.
#[gpui_kit::test]
fn place_is_chosen_among_writable_connections(cx: &mut TestAppContext) {
    let screen = open_with(
        cx,
        &[
            ("운영 PG", true, false),
            ("개발 PG", false, false),
            ("보고서 PG", false, true),
        ],
    );
    screen.copy(cx, "people");
    assert_eq!(
        screen.chosen(cx, "copy-connection").as_deref(),
        Some(NOT_CHOSEN)
    );
    assert!(disabled(cx, screen.handle, "copy-schema"));
    assert!(disabled(cx, screen.handle, "transfer-start"));
    assert_eq!(
        screen.notes(cx),
        ["읽기 전용이라 고를 수 없는 연결: 보고서 PG"]
    );

    screen.choose(cx, "copy-connection", "개발 PG");
    screen.wait_columns(cx);
    assert!(!exists(cx, screen.handle, "copy-production"));
    screen.choose(cx, "copy-connection", "운영 PG");
    screen.wait_columns(cx);
    assert_eq!(screen.shown(cx, "copy-production").as_deref(), Some("운영"));
    screen.start(cx);
    // 운영 연결은 처음부터 수동 커밋이다.
    assert_eq!(
        screen.end(cx),
        "2행을 넣었습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다"
    );
    assert_eq!(screen.shown(cx, "copy-target-tag").as_deref(), Some("운영"));
}

/// 다른 연결이 없으면 무엇을 해야 하는지 알린다.
#[gpui_kit::test]
fn another_connection_is_needed(cx: &mut TestAppContext) {
    let screen = open_with(cx, &[]);
    screen.copy(cx, "people");
    assert_eq!(
        screen.notes(cx),
        [
            "받을 수 있는 다른 연결이 없습니다. 먼저 다른 데이터베이스에 연결하세요. 같은 연결 안에서는 INSERT … SELECT를 쓰세요"
        ]
    );
    assert!(disabled(cx, screen.handle, "transfer-start"));
}

/// 옮길 수 없는 열은 시작하기 전에 알리고, 그 열을 빼면 시작할 수 있다. 읽는 열도 이은 것만이다.
#[gpui_kit::test]
fn blocked_columns_are_told_before_the_start(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.copy_people(cx);
    screen.choose(cx, "copy-table", "days");
    settle(cx, |cx| {
        !exists(cx, screen.handle, ("transfer-column-name", 2usize))
            && exists(cx, screen.handle, ("transfer-column-name", 1usize))
    });
    let blocked = "옮길 수 없음: 두 타입 사이에 변환 규칙이 없습니다";
    assert_eq!(
        screen.columns(cx, 2),
        [["id", "integer", blocked], ["name", "text", "그대로"]]
    );
    assert!(screen.notes(cx).contains(
        &"옮길 수 없는 열이 있습니다. 다른 열을 고르거나 넣지 않도록 바꾸세요".to_owned()
    ));
    assert!(disabled(cx, screen.handle, "transfer-start"));
    // 행마다 글의 길이가 달라도 칸은 머리글 바로 아래에 있다.
    for row in 0..2usize {
        assert_eq!(
            [
                "transfer-column-name",
                "transfer-field",
                "copy-type",
                "copy-how"
            ]
            .map(|id| screen.left(cx, (id, row))),
            [
                "transfer-heading-name".into(),
                "transfer-heading-field".into(),
                ("transfer-heading", 0usize).into(),
                ("transfer-heading", 1usize).into(),
            ]
            .map(|id: ElementId| screen.left(cx, id)),
        );
    }

    screen.pick_field(cx, 0, 0);
    assert_eq!(screen.notes(cx), [ONLY_NOTE]);
    screen.start(cx);
    assert_eq!(screen.end(cx), "2행을 넣었습니다");
    let sent = screen.sent();
    assert!(sent.contains(&"SELECT name FROM public.people".to_owned()));
    assert!(
        sent.contains(&"INSERT INTO public.days (name) VALUES ('kim'), ('O''Hara')".to_owned())
    );
}

/// 결과를 복사하면 결과를 낸 문장을 다시 실행해 모든 행을 옮긴다. 앱 안에서 정렬했거나 거른 것은 적용하지 않는다.
#[gpui_kit::test]
fn result_is_read_again_from_the_start(cx: &mut TestAppContext) {
    let screen = open(cx);
    let sql = "SELECT fake rows 2500";
    screen.copy_result(cx, sql);
    assert_eq!(
        screen.shown(cx, "copy-source").as_deref(),
        Some("보내는 PG · SELECT fake rows 2500")
    );
    settle(cx, |cx| !disabled(cx, screen.handle, "copy-table"));
    screen.choose(cx, "copy-table", "people");
    screen.wait_columns(cx);
    // 결과의 열 이름은 `id`, `name_ko`, …, `birth_date`다.
    screen.pick_field(cx, 1, 2);
    screen.pick_field(cx, 2, 9);
    assert_eq!(
        screen.columns(cx, 3),
        [
            ["id", "int8", "그대로"],
            ["name_ko", "text", "그대로"],
            ["birth_date", "date", "그대로"]
        ]
    );
    assert_eq!(
        screen.notes(cx),
        [
            "문장을 다시 실행해 모든 행을 복사합니다. 그사이 데이터가 바뀌었으면 화면의 행과 다를 수 있습니다",
            ONLY_NOTE,
            "시작하면 열려 있는 결과를 닫습니다. 받은 행은 남습니다"
        ]
    );
    screen.start(cx);
    assert_eq!(screen.end(cx), "2,500행을 넣었습니다");
    let sent = screen.sent();
    assert_eq!(sent.iter().filter(|other| *other == sql).count(), 2);
    assert_eq!(
        shown(cx, screen.handle, "result-notice").as_deref(),
        Some("다른 연결과 복사하느라 열려 있던 결과를 닫았습니다. 받은 행은 남습니다")
    );
}

/// 앱 안에서 거른 결과면 필터 없이 모든 행이 간다고 알린다.
#[gpui_kit::test]
fn filter_in_the_table_is_not_applied(cx: &mut TestAppContext) {
    let screen = open(cx);
    run_sql(cx, screen.handle, &screen.view, "SELECT fake rows 5");
    settle(cx, |cx| exists(cx, screen.handle, cell_id(2, 0)));
    click_menu(cx, screen.handle, cell_id(2, 0), "이 값으로 필터");
    settle(cx, |cx| !exists(cx, screen.handle, cell_id(2, 0)));
    click_menu(cx, screen.handle, cell_id(0, 0), COPY_TO_LABEL.get());
    wait_shown(cx, screen.handle, "copy-source");
    let ignored = "결과 표에서 건 필터와 정렬, 숨긴 열은 적용하지 않습니다".to_owned();
    assert!(screen.notes(cx).contains(&ignored));

    settle(cx, |cx| !disabled(cx, screen.handle, "copy-table"));
    screen.choose(cx, "copy-table", "people");
    screen.wait_columns(cx);
    screen.start(cx);
    assert_eq!(screen.end(cx), "5행을 넣었습니다");
}

/// 다시 실행했더니 열이 달라졌으면 한 행도 넣지 않는다.
#[gpui_kit::test]
fn changed_columns_are_not_copied(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.copy_result(cx, "SELECT fake rows 3");
    settle(cx, |cx| !disabled(cx, screen.handle, "copy-table"));
    screen.choose(cx, "copy-table", "people");
    screen.wait_columns(cx);
    screen.state.rename_columns.store(true, Ordering::SeqCst);
    screen.start(cx);
    assert_eq!(
        screen.end(cx),
        "창을 연 뒤에 보내는 쪽의 열이 바뀌었습니다. 창을 닫고 다시 여세요. 넣은 행을 모두 되돌렸습니다. 테이블은 그대로입니다"
    );
    assert_eq!(screen.inserts(), 0);
}

/// 복사하는 동안 두 연결 모두 다른 문장을 실행하지 않는다. Esc는 두 연결을 모두 멈추고, 되돌린 뒤 창을 닫을 수 있다.
#[gpui_kit::test]
fn escape_stops_both_connections(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen
        .state
        .stop_streams_on_cancel
        .store(true, Ordering::SeqCst);
    screen.copy_slowly(cx);
    assert!(!screen.is_free(cx, FROM));
    assert!(!screen.is_free(cx, INTO));
    // 창을 닫으려 하면 넣는 연결의 작업을 잃는다고 묻는다.
    let into = saved(cx, &screen.view, INTO);
    let losing = cx.update(|cx| screen.view.read(cx).losing_work(into, cx));
    assert!(losing.is_some());
    assert_eq!(
        shown(cx, screen.handle, "result-notice").as_deref(),
        Some("이 연결에서 다른 연결로 복사하거나 복사받는 중입니다. 끝난 뒤 다시 하세요")
    );

    press(cx, screen.handle, "escape");
    assert_eq!(
        screen.end(cx),
        "취소했습니다. 넣은 행을 모두 되돌렸습니다. 테이블은 그대로입니다"
    );
    assert_eq!(screen.sent().last().map(String::as_str), Some("ROLLBACK"));
    settle(cx, |cx| {
        screen.is_free(cx, FROM) && screen.is_free(cx, INTO)
    });
    press(cx, screen.handle, "escape");
    settle(cx, |cx| !exists(cx, screen.handle, "copy-source"));
}

/// 보내는 연결이 끊기면 받는 쪽이 되돌리고 까닭을 알린다. 앞에서 읽은 행만 남지 않는다.
#[gpui_kit::test]
fn losing_the_source_undoes_the_rows(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.copy_slowly(cx);
    screen.lose(cx, FROM);
    assert_eq!(
        screen.end(cx),
        "보내는 연결이 끊겨 그만뒀습니다. 넣은 행을 모두 되돌렸습니다. 테이블은 그대로입니다"
    );
    assert_eq!(screen.sent().last().map(String::as_str), Some("ROLLBACK"));
    settle(cx, |cx| screen.is_free(cx, INTO));
}

/// 받는 연결이 끊기면 저장됐는지 알 수 없다고 알리고, 보내는 연결은 다시 쓸 수 있다.
#[gpui_kit::test]
fn losing_the_target_frees_the_source(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.hold_next_insert();
    screen.copy_people(cx);
    screen.start(cx);
    screen.wait_insert(cx);
    screen.lose(cx, INTO);
    assert_eq!(
        screen.end(cx),
        "연결이 끊겨 넣은 행이 저장됐는지 알 수 없습니다. 다시 연결해 테이블을 확인하세요"
    );
    settle(cx, |cx| screen.is_free(cx, FROM));

    click(cx, screen.handle, "transfer-again");
    wait_shown(cx, screen.handle, "transfer-start");
    screen.start(cx);
    assert_eq!(
        screen.problem(cx).as_deref(),
        Some("받는 PG: 창을 연 뒤에 연결이 끊겼거나 바뀌었습니다. 창을 닫고 다시 여세요")
    );
}

/// 보내는 연결에 커밋하지 않은 변경이 있으면 시작하지 않는다. 읽다가 실패하면 그 변경을 잃을 수 있다.
#[gpui_kit::test]
fn open_transaction_on_the_source_is_refused(cx: &mut TestAppContext) {
    let screen = open(cx);
    run_sql(cx, screen.handle, &screen.view, "begin");
    screen.copy_people(cx);
    screen.start(cx);
    assert_eq!(
        screen.problem(cx).as_deref(),
        Some("보내는 PG: 커밋하지 않은 트랜잭션이 있습니다. 커밋하거나 롤백한 뒤 시작하세요")
    );
    assert_eq!(screen.inserts(), 0);
}

/// 테이블을 읽지 못하면 까닭을 그 상자 아래에 보인다. 닫으면 기다리던 조회를 거둔다.
#[gpui_kit::test]
fn unread_lists_tell_why(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen
        .state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push("relations:public".into());
    screen.copy(cx, "people");
    settle(cx, |cx| exists(cx, screen.handle, ("copy-table", 1usize)));
    assert!(disabled(cx, screen.handle, "transfer-start"));
    press(cx, screen.handle, "escape");
    settle(cx, |cx| !exists(cx, screen.handle, "copy-source"));

    screen.state.fail_catalog_calls.lock().unwrap().clear();
    screen
        .state
        .hold_catalog_calls
        .store(true, Ordering::SeqCst);
    let cancels = screen.state.catalog_cancels.load(Ordering::SeqCst);
    screen.copy(cx, "people");
    press(cx, screen.handle, "escape");
    settle(cx, |_| {
        screen.state.catalog_cancels.load(Ordering::SeqCst) == cancels + 2
    });
    screen.state.release_catalog_calls();
    assert!(matches!(query_state(cx, &screen.view), QueryState::Idle));
}
