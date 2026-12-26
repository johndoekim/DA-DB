//! 객체 패널(Task #69): 메뉴와 Alt+Enter로 열기, 관계 종류에 맞는 탭, DDL 복사와 새 탭, 다른 객체를 열면 앞
//! 요청의 결과를 버림, 닫으면 요청을 거둠, 연결을 끊은 뒤, 이름 범위를 따르는 넣기, 연결 패널 너비, 읽기 전용
//! 에디터.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use dadb_core::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, ConstraintKind, Ddl, DdlGap,
    DdlTarget, IdentityKind, NameScope, Nullability, ObjectDetail, ObjectGroup, ObjectInfo,
    ObjectScope, RelationDetails, RelationKind, RelationSizes,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, Focusable as _, Pixels,
    TestAppContext, point, px,
};

use super::tree_gaps::menu_texts;
use super::tree_objects::object_catalog;
use super::{
    Fixture, calls, child_count, click, clipboard, connect_with, editor_focused, editor_text,
    exists, let_settle, menu_item, menu_named, open_main_view, press, render, set_catalog, settle,
    shown, toggle, tree_node, wait_row, wait_tree,
};
use crate::catalog_tree::{NodeId, Parent};
use crate::fake_driver::{FakeCatalog, FakeState};
use crate::live::LiveKey;
use crate::main_view::MainView;
use crate::object_panel::{DDL_SHOWN_BYTES, ObjectPanel, ObjectTab};

const USERS_DDL: &str = "CREATE TABLE public.users (\n    id bigint GENERATED ALWAYS AS IDENTITY,\n    email text NOT NULL\n);";
const ORDERS_DDL: &str = "CREATE TABLE public.orders ();";
const PKEY_DDL: &str = "CREATE UNIQUE INDEX users_pkey ON public.users USING btree (id);";

fn relation(name: &str) -> DdlTarget<'_> {
    DdlTarget::Relation {
        schema: "public",
        name,
        kind: RelationKind::Table,
    }
}

/// 트리 객체 테스트의 카탈로그(스키마에 함수, 테이블에 제약·인덱스 폴더)에 DDL과 `users`의 정보를 더한 것.
fn panel_catalog() -> FakeCatalog {
    let mut catalog = object_catalog();
    catalog.set_ddl(relation("users"), Ddl::Text(USERS_DDL.into()));
    catalog.set_ddl(relation("orders"), Ddl::Text(ORDERS_DDL.into()));
    catalog.set_ddl(
        DdlTarget::Object {
            scope: ObjectScope::Relation {
                schema: "public",
                relation: "users",
            },
            group: ObjectGroup::Indexes,
            name: "users_pkey",
            arguments: None,
        },
        Ddl::Text(PKEY_DDL.into()),
    );
    catalog.set_ddl(
        DdlTarget::Object {
            scope: ObjectScope::Relation {
                schema: "public",
                relation: "users",
            },
            group: ObjectGroup::Constraints,
            name: "",
            arguments: None,
        },
        Ddl::Unavailable(DdlGap::PartOfTable),
    );
    let column = |name: &str, key, source, comment: Option<&str>| ColumnDetail {
        meta: ColumnMeta {
            name: name.into(),
            type_name: "int8".into(),
            nullability: Nullability::NotNull,
            key,
            fill: ColumnFill::Client,
        },
        source,
        comment: comment.map(Into::into),
    };
    catalog.details.insert(
        ("public".into(), "users".into()),
        RelationDetails {
            columns: vec![
                column(
                    "id",
                    ColumnKey::Primary,
                    Some(ColumnSource::Identity(IdentityKind::Always)),
                    Some("번호"),
                ),
                column("score", ColumnKey::Plain, None, None),
            ],
            estimated_rows: Some(1234),
            sizes: Some(RelationSizes {
                table: 64 << 10,
                indexes: 32 << 10,
                total: 96 << 10,
            }),
            storage: Some("heap".into()),
            comment: Some("사용자".into()),
        },
    );
    catalog
}

/// `catalog`로 연결하고 `public`을 펼친 상태와 관계 `users`의 번호.
fn opened_with(
    cx: &mut TestAppContext,
    catalog: FakeCatalog,
) -> (
    AnyWindowHandle,
    Entity<MainView>,
    Arc<FakeState>,
    Fixture,
    u32,
) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, catalog);
    connect_with(cx, handle, &view, &state, "pw");
    wait_tree(cx, handle, &view);
    let public = tree_node(cx, &view, &["public"]);
    toggle(cx, handle, public);
    // 함수 폴더와 관계 셋
    settle(cx, |cx| child_count(cx, &view, public) == 4);
    render(cx, handle);
    let users = tree_node(cx, &view, &["public", "users"]);
    wait_row(cx, handle, users);
    (handle, view, state, fixture, users)
}

fn opened(
    cx: &mut TestAppContext,
) -> (
    AnyWindowHandle,
    Entity<MainView>,
    Arc<FakeState>,
    Fixture,
    u32,
) {
    opened_with(cx, panel_catalog())
}

fn panel(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<Entity<ObjectPanel>> {
    cx.update(|cx| {
        view.read(cx)
            .object_panel
            .as_ref()
            .map(|(panel, _)| panel.clone())
    })
}

/// 패널 에디터의 글. 패널이나 에디터가 없으면 `None`.
fn panel_text(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<String> {
    let panel = panel(cx, view)?;
    cx.update(|cx| panel.read(cx).editor_text(cx))
}

/// 패널 에디터에 `text`가 보일 때까지 기다린다.
fn wait_panel_text(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    text: &str,
) {
    settle(cx, |cx| {
        render(cx, handle);
        panel_text(cx, view).as_deref() == Some(text)
    });
}

fn panel_tab(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<ObjectTab> {
    let panel = panel(cx, view)?;
    cx.update(|cx| panel.read(cx).tab())
}

fn click_tab(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("object-tabs").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 패널 탭 줄의 탭 이름. 탭 줄이 없으면 비어 있다.
fn tab_texts(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Vec<String> {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("object-tab-bar").is_none() {
            return Vec::new();
        }
        let scope = window.within("object-tabs");
        (0usize..)
            .map_while(|ix| scope.try_find(ix))
            .map(|tab| tab.label().unwrap_or_default().to_owned())
            .collect()
    })
    .unwrap()
}

/// 노드 `parent`의 `at`번째 자식.
fn child_at(cx: &mut TestAppContext, view: &Entity<MainView>, parent: u32, at: usize) -> u32 {
    let model = super::catalog(cx, view).unwrap();
    cx.update(|cx| model.read(cx).tree().children(Parent::Node(NodeId(parent)))[at].0)
}

/// 관계 `users`를 펼치고 인덱스 폴더를 펼쳐 `users_pkey`의 번호를 돌려준다.
fn users_pkey(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    users: u32,
) -> u32 {
    toggle(cx, handle, users);
    // 열 셋과 제약·인덱스 폴더
    settle(cx, |cx| child_count(cx, view, users) == 5);
    render(cx, handle);
    let indexes = child_at(cx, view, users, 4);
    toggle(cx, handle, indexes);
    settle(cx, |cx| child_count(cx, view, indexes) == 1);
    render(cx, handle);
    let pkey = child_at(cx, view, indexes, 0);
    wait_row(cx, handle, pkey);
    pkey
}

fn width(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) -> Pixels {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds().size.width
    })
    .unwrap()
}

fn active_connection(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<LiveKey> {
    cx.update(|cx| view.read(cx).workspace.read(cx).active_connection())
}

fn tab_count(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
    cx.update(|cx| view.read(cx).workspace.read(cx).tab_count())
}

/// `정보 보기`는 관계 정보를 `열` 탭으로 연다. 탭은 그 관계 종류의 묶음을 따른다. DDL은 그 탭을 볼 때 불러온다.
#[gpui_kit::test]
fn info_opens_columns_and_group_tabs(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    assert!(!exists(cx, handle, "object-panel"), "처음에는 패널이 없다");

    menu_named(cx, handle, ("tree-node", users as usize), "정보 보기");
    settle(cx, |cx| exists(cx, handle, "object-summary"));

    assert_eq!(
        shown(cx, handle, "object-title").as_deref(),
        Some("테이블 public.users")
    );
    assert_eq!(tab_texts(cx, handle), ["열", "제약", "인덱스", "DDL"]);
    assert_eq!(panel_tab(cx, &view), Some(ObjectTab::Columns));
    assert_eq!(
        shown(cx, handle, "object-summary").as_deref(),
        Some("행 약 1,234 · 크기 96.0 KiB (테이블 64.0 KiB, 인덱스 32.0 KiB) · heap")
    );
    assert_eq!(
        shown(cx, handle, "object-comment").as_deref(),
        Some("사용자")
    );
    assert_eq!(
        shown(cx, handle, ("object-column-detail", 0usize)).as_deref(),
        Some("int8 · PK · 자동 번호 (ALWAYS) · -- 번호")
    );
    assert_eq!(calls(&state, "details:public.users"), 1);
    assert_eq!(calls(&state, "objects:public.users:Constraints"), 1);
    assert_eq!(calls(&state, "objects:public.users:Indexes"), 1);
    assert_eq!(
        calls(&state, "ddl:public.users"),
        0,
        "DDL 탭을 보기 전에는 묻지 않는다"
    );

    // 묶음 탭은 같은 요청으로 읽어 둔 객체를 보인다.
    click_tab(cx, handle, 2);
    assert_eq!(
        shown(cx, handle, ("object-object-name", 0usize)).as_deref(),
        Some("users_pkey")
    );
    assert_eq!(calls(&state, "details:public.users"), 1);

    click_tab(cx, handle, 3);
    wait_panel_text(cx, handle, &view, USERS_DDL);
    assert_eq!(calls(&state, "ddl:public.users"), 1);
    assert!(exists(cx, handle, "object-ddl-notice"));

    // 뷰는 묶음이 없어 열과 DDL뿐이다.
    let view_node = tree_node(cx, &view, &["public", "active_users"]);
    menu_named(cx, handle, ("tree-node", view_node as usize), "정보 보기");
    settle(cx, |cx| exists(cx, handle, "object-missing"));
    assert_eq!(tab_texts(cx, handle), ["열", "DDL"]);
    assert_eq!(
        shown(cx, handle, "object-title").as_deref(),
        Some("뷰 public.active_users")
    );
}

/// Alt+Enter는 고른 객체를 `DDL` 탭으로 연다. 객체는 탭 줄이 없고, 머리 줄에 자리를 보인다.
#[gpui_kit::test]
fn alt_enter_opens_object_ddl(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    let pkey = users_pkey(cx, handle, &view, users);

    // 스키마는 열지 않는다.
    let public = tree_node(cx, &view, &["public"]);
    click(cx, handle, ("tree-node", public as usize));
    press(cx, handle, "alt-enter");
    let_settle(cx);
    assert!(panel(cx, &view).is_none());
    let inspected = state
        .catalog_calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call.starts_with("ddl:") || call.starts_with("details:"))
        .count();
    assert_eq!(inspected, 0);

    click(cx, handle, ("tree-node", pkey as usize));
    press(cx, handle, "alt-enter");
    wait_panel_text(cx, handle, &view, PKEY_DDL);

    assert_eq!(panel_tab(cx, &view), Some(ObjectTab::Ddl));
    assert_eq!(tab_texts(cx, handle), Vec::<String>::new());
    assert_eq!(
        shown(cx, handle, "object-title").as_deref(),
        Some("인덱스 users_pkey")
    );
    assert_eq!(
        shown(cx, handle, "object-subtitle").as_deref(),
        Some("public.users")
    );

    // 관계에서 Alt+Enter는 `열` 탭이다.
    click(cx, handle, ("tree-node", users as usize));
    press(cx, handle, "alt-enter");
    settle(cx, |cx| exists(cx, handle, "object-summary"));
    assert_eq!(panel_tab(cx, &view), Some(ObjectTab::Columns));
}

/// 이름 없는 제약은 DDL 보기로 열면 테이블 정의의 일부라고 알린다.
#[gpui_kit::test]
fn unnamed_constraint_is_part_of_table(cx: &mut TestAppContext) {
    let (handle, view, _, _fx, users) = opened(cx);
    toggle(cx, handle, users);
    settle(cx, |cx| child_count(cx, &view, users) == 5);
    render(cx, handle);
    let constraints = child_at(cx, &view, users, 3);
    toggle(cx, handle, constraints);
    settle(cx, |cx| child_count(cx, &view, constraints) == 1);
    render(cx, handle);
    let primary = child_at(cx, &view, constraints, 0);
    wait_row(cx, handle, primary);

    // 메뉴: 이름 복사(꺼짐), DDL 보기
    menu_item(cx, handle, ("tree-node", primary as usize), 1);
    settle(cx, |cx| exists(cx, handle, "object-gap"));

    assert_eq!(
        shown(cx, handle, "object-gap").as_deref(),
        Some("테이블 정의의 일부입니다. 테이블의 DDL에서 확인하세요")
    );
    assert_eq!(
        shown(cx, handle, "object-title").as_deref(),
        Some("제약 기본 키 (id)")
    );
    assert!(
        !exists(cx, handle, "object-copy"),
        "보일 DDL이 없으면 복사가 없다"
    );
}

/// 복사는 DDL 전체를 클립보드에, 새 탭에 열기는 그 객체의 연결을 쓰는 새 탭에 넣는다. 실행하지 않는다.
#[gpui_kit::test]
fn copy_and_open_in_new_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    let live = active_connection(cx, &view);
    assert!(live.is_some());
    type_into_editor(cx, handle, &view, "SELECT 1;");
    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    wait_panel_text(cx, handle, &view, USERS_DDL);

    click(cx, handle, "object-copy");
    assert_eq!(clipboard(cx).as_deref(), Some(USERS_DDL));

    let before = tab_count(cx, &view);
    click(cx, handle, "object-open-tab");
    settle(cx, |cx| tab_count(cx, &view) == before + 1);

    assert_eq!(editor_text(cx, &view), USERS_DDL);
    assert_eq!(active_connection(cx, &view), live);
    assert!(
        editor_focused(cx, handle, &view),
        "새 탭의 에디터로 포커스가 간다"
    );
    let_settle(cx);
    assert_eq!(
        *state.executed.lock().unwrap(),
        Vec::<String>::new(),
        "새 탭에 열기는 실행하지 않는다"
    );
    // 처음 탭의 글은 그대로다.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("editor-tabs").click(0usize, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(editor_text(cx, &view), "SELECT 1;");
}

fn type_into_editor(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    text: &str,
) {
    cx.update_window(handle, |_, window, cx| {
        let editor = view.read(cx).editor(cx).clone();
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        window.input(text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 패널 한도(`DDL_SHOWN_BYTES`)를 넘는 DDL은 패널에 앞부분만 넣고 알린다. 복사와 새 탭은 전체다.
#[gpui_kit::test]
fn long_ddl_is_cut_in_panel_only(cx: &mut TestAppContext) {
    let line = format!("    c{} text,\n", "x".repeat(60));
    let long = format!(
        "CREATE TABLE public.orders (\n{});",
        line.repeat(DDL_SHOWN_BYTES / line.len() + 100)
    );
    let mut catalog = panel_catalog();
    catalog.set_ddl(relation("orders"), Ddl::Text(long.clone()));
    let (handle, view, _, _fx, _) = opened_with(cx, catalog);
    let orders = tree_node(cx, &view, &["public", "orders"]);

    menu_named(cx, handle, ("tree-node", orders as usize), "DDL 보기");
    settle(cx, |cx| exists(cx, handle, "object-ddl-cut"));

    let shown_text = panel_text(cx, &view).unwrap();
    assert!(shown_text.len() <= DDL_SHOWN_BYTES, "{}", shown_text.len());
    assert!(long.starts_with(&shown_text));
    click(cx, handle, "object-copy");
    assert_eq!(clipboard(cx).map(|text| text.len()), Some(long.len()));
    click(cx, handle, "object-open-tab");
    settle(cx, |cx| editor_text(cx, &view).len() == long.len());
}

/// 다른 객체를 열면 앞 요청을 거둔다(실행 중이면 취소한다). 늦게 온 앞 결과는 패널에 붙지 않는다.
#[gpui_kit::test]
fn opening_another_object_drops_late_result(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    let orders = tree_node(cx, &view, &["public", "orders"]);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);

    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    settle(cx, |_| calls(&state, "ddl:public.users") == 1);
    assert!(exists(cx, handle, "object-loading"));
    menu_named(cx, handle, ("tree-node", orders as usize), "DDL 보기");
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);
    // 가짜 조회는 취소에도 답한다. 앞 결과가 뒤 결과보다 한참 먼저 오게 해, 그 사이 패널을 본다.
    *state.catalog_delay.lock().unwrap() = Duration::from_millis(200);
    state.release_catalog_calls();

    settle(cx, |cx| {
        render(cx, handle);
        let text = panel_text(cx, &view);
        assert_ne!(text.as_deref(), Some(USERS_DDL), "늦게 온 앞 결과가 붙었다");
        text.as_deref() == Some(ORDERS_DDL)
    });
    assert_eq!(calls(&state, "ddl:public.orders"), 1);
    let_settle(cx);
    assert_eq!(panel_text(cx, &view).as_deref(), Some(ORDERS_DDL));
    assert_eq!(
        shown(cx, handle, "object-title").as_deref(),
        Some("테이블 public.orders")
    );
}

/// 닫으면 패널을 버리고 나가 있던 요청을 거둔다(실행 중이면 취소한다).
#[gpui_kit::test]
fn closing_withdraws_running_request(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    *state.catalog_delay.lock().unwrap() = Duration::MAX;

    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    settle(cx, |_| calls(&state, "ddl:public.users") == 1);
    click(cx, handle, "object-close");
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);

    assert!(panel(cx, &view).is_none());
    assert!(!exists(cx, handle, "object-panel"));
    // 트리는 계속 쓴다.
    *state.catalog_delay.lock().unwrap() = Duration::ZERO;
    toggle(cx, handle, users);
    settle(cx, |cx| child_count(cx, &view, users) == 5);
}

/// 연결을 끊어도 읽어 둔 글은 남는다. 새로고침은 되지 않고, 새 탭은 연결이 없다.
#[gpui_kit::test]
fn disconnect_keeps_text_without_refresh(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    wait_panel_text(cx, handle, &view, USERS_DDL);
    let panel = panel(cx, &view).unwrap();
    assert!(cx.update(|cx| panel.read(cx).refreshable()));

    click(cx, handle, ("conn-item", 0usize));
    click(cx, handle, "conn-disconnect");
    settle(cx, |cx| super::catalog(cx, &view).is_none());
    render(cx, handle);

    assert!(!cx.update(|cx| panel.read(cx).refreshable()));
    assert_eq!(panel_text(cx, &view).as_deref(), Some(USERS_DDL));
    click(cx, handle, "object-refresh");
    let_settle(cx);
    assert_eq!(calls(&state, "ddl:public.users"), 1);
    assert_eq!(panel_text(cx, &view).as_deref(), Some(USERS_DDL));

    click(cx, handle, "object-open-tab");
    settle(cx, |cx| editor_text(cx, &view) == USERS_DDL);
    assert_eq!(active_connection(cx, &view), None);

    // 다시 연결해도 패널은 옛 연결의 것이라 새로고침되지 않는다. 트리에서 다시 열면 된다.
    connect_with(cx, handle, &view, &state, "pw");
    wait_tree(cx, handle, &view);
    render(cx, handle);
    assert!(!cx.update(|cx| panel.read(cx).refreshable()));
    assert_eq!(panel_text(cx, &view).as_deref(), Some(USERS_DDL));
}

/// 새로고침은 보이는 탭을 다시 불러온다.
#[gpui_kit::test]
fn refresh_reloads_shown_tab(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    wait_panel_text(cx, handle, &view, USERS_DDL);

    click(cx, handle, "object-refresh");
    settle(cx, |_| calls(&state, "ddl:public.users") == 2);
    wait_panel_text(cx, handle, &view, USERS_DDL);
    assert_eq!(
        calls(&state, "details:public.users"),
        0,
        "보지 않은 탭은 부르지 않는다"
    );
}

/// 이름 넣기·복사는 그 DB의 이름 범위를 따른다. 스키마 안의 이름인 인덱스(PostgreSQL)는 `스키마.이름`이다.
#[gpui_kit::test]
fn object_names_follow_name_scope(cx: &mut TestAppContext) {
    let mut catalog = panel_catalog();
    catalog
        .name_scopes
        .insert(ObjectGroup::Indexes, NameScope::Schema);
    let (handle, view, _, _fx, users) = opened_with(cx, catalog);
    let pkey = users_pkey(cx, handle, &view, users);

    assert_eq!(
        menu_texts(cx, handle, ("tree-node", pkey as usize)),
        ["이름 복사", "DDL 보기", "삭제…"]
    );
    click(cx, handle, ("tree-node", pkey as usize));
    press(cx, handle, "enter");
    settle(cx, |cx| editor_text(cx, &view) == "public.users_pkey");
    menu_item(cx, handle, ("tree-node", pkey as usize), 0);
    assert_eq!(clipboard(cx).as_deref(), Some("public.users_pkey"));
}

/// 패널을 여닫아도 연결 패널 너비는 그대로다. 패널은 처음 너비로 열린다.
#[gpui_kit::test]
fn panel_keeps_connection_panel_width(cx: &mut TestAppContext) {
    let (handle, view, _, _fx, users) = opened(cx);
    let before = width(cx, handle, "conn-list");

    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    wait_panel_text(cx, handle, &view, USERS_DDL);
    assert_eq!(width(cx, handle, "conn-list"), before);
    let panel = width(cx, handle, "object-panel");
    assert!(
        (panel - gpui_kit::px(420.)).abs() < gpui_kit::px(2.),
        "{panel:?}"
    );

    click(cx, handle, "object-close");
    render(cx, handle);
    assert_eq!(width(cx, handle, "conn-list"), before);
    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    wait_panel_text(cx, handle, &view, USERS_DDL);
    assert_eq!(width(cx, handle, "conn-list"), before);
}

/// 패널 에디터는 읽기 전용이다. 한글 조합과 입력, 지우기로 글이 바뀌지 않는다.
#[gpui_kit::test]
fn typing_in_panel_editor_changes_nothing(cx: &mut TestAppContext) {
    let (handle, view, _, _fx, users) = opened(cx);
    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    wait_panel_text(cx, handle, &view, USERS_DDL);
    let panel = panel(cx, &view).unwrap();
    let editor = cx.update(|cx| panel.read(cx).editor().cloned().expect("DDL을 보인다"));

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        editor.read(cx).focus_handle(cx).focus(window, cx);
        window.render_frame(cx);
        editor.update(cx, |state, cx| {
            state.replace_and_mark_text_in_range(None, "ㅎ", None, window, cx);
            state.replace_and_mark_text_in_range(None, "한", None, window, cx);
            state.replace_text_in_range(None, "한글", window, cx);
        });
        window.input("xyz", cx);
        window.press("backspace", cx);
        window.press("enter", cx);
    })
    .unwrap();
    let_settle(cx);

    assert_eq!(panel_text(cx, &view).as_deref(), Some(USERS_DDL));
}

/// 함수는 인자 표기와 함께 연다. 같은 이름으로 겹쳐 정의한 함수를 가른다. 없는 DDL은 사라졌다고 알린다.
#[gpui_kit::test]
fn function_opens_with_its_arguments(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, _) = opened(cx);
    let public = tree_node(cx, &view, &["public"]);
    let functions = child_at(cx, &view, public, 0);
    toggle(cx, handle, functions);
    settle(cx, |cx| child_count(cx, &view, functions) == 1);
    render(cx, handle);
    let add_one = child_at(cx, &view, functions, 0);
    wait_row(cx, handle, add_one);

    // 객체 메뉴: 이름 복사, DDL 보기
    menu_item(cx, handle, ("tree-node", add_one as usize), 1);
    settle(cx, |cx| exists(cx, handle, "object-missing"));

    assert_eq!(calls(&state, "ddl:public:Functions:add_one(n integer)"), 1);
    assert_eq!(
        shown(cx, handle, "object-title").as_deref(),
        Some("함수 add_one(n integer)")
    );
    assert_eq!(
        shown(cx, handle, "object-subtitle").as_deref(),
        Some("public")
    );
    assert_eq!(
        shown(cx, handle, "object-missing").as_deref(),
        Some("이 객체가 없습니다(삭제됐거나 이름이 바뀌었습니다)")
    );
}

/// 패널 요청이 연결 끊김으로 실패하면 그 에러를 보이고, 트리도 끊긴 것으로 둔다. 새로고침은 꺼진다.
#[gpui_kit::test]
fn lost_connection_fails_request_and_tree(cx: &mut TestAppContext) {
    let (handle, view, state, _fx, users) = opened(cx);
    state.lose_catalog.store(true, Ordering::SeqCst);

    menu_named(cx, handle, ("tree-node", users as usize), "DDL 보기");
    settle(cx, |cx| exists(cx, handle, "object-error"));

    let error = shown(cx, handle, "object-error").unwrap();
    assert!(error.contains("연결이 끊겼습니다"), "{error}");
    settle(cx, |cx| exists(cx, handle, "tree-status"));
    let status = shown(cx, handle, "tree-status").unwrap();
    assert!(status.starts_with("트리 연결이 끊겼습니다: "), "{status}");
    let panel = panel(cx, &view).unwrap();
    assert!(!cx.update(|cx| panel.read(cx).refreshable()));

    // 끊긴 뒤 다른 탭을 열면 보내지 않고 끊긴 원인을 보인다.
    let orders = tree_node(cx, &view, &["public", "orders"]);
    menu_named(cx, handle, ("tree-node", orders as usize), "정보 보기");
    settle(cx, |cx| exists(cx, handle, "object-error"));
    assert_eq!(calls(&state, "details:public.orders"), 0);
}

/// 묶음 탭에서 이름 없는 객체는 설명을 이름 자리에 두고 줄 너비를 다 쓴다(실제 앱 확인에서 긴 외래 키 설명이
/// 이름 너비에서 잘렸다).
#[gpui_kit::test]
fn unnamed_object_row_uses_full_width(cx: &mut TestAppContext) {
    let mut catalog = panel_catalog();
    catalog.set_objects(
        ObjectScope::Relation {
            schema: "public",
            relation: "users",
        },
        ObjectGroup::Constraints,
        vec![ObjectInfo {
            name: None,
            detail: ObjectDetail::Constraint {
                kind: ConstraintKind::Unique,
                columns: Box::new([
                    "first_long_column_name".into(),
                    "second_long_column_name".into(),
                ]),
            },
        }],
    );
    let (handle, _view, _, _fx, users) = opened_with(cx, catalog);
    menu_named(cx, handle, ("tree-node", users as usize), "정보 보기");
    settle(cx, |cx| exists(cx, handle, "object-summary"));

    click_tab(cx, handle, 1);
    let name = ("object-object-name", 0usize);
    settle(cx, |cx| exists(cx, handle, name));
    assert_eq!(
        shown(cx, handle, name).as_deref(),
        Some("고유 (first_long_column_name, second_long_column_name)")
    );
    let width = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(name).bounds().size.width
        })
        .unwrap();
    assert!(width > gpui_kit::px(300.), "{width:?}");
    assert!(!exists(cx, handle, ("object-object-detail", 0usize)));
}

/// 객체 패널의 너비는 닫았다 열어도 그대로이고 화면 배치 파일에 남는다(#123).
#[gpui_kit::test]
fn panel_width_is_kept(cx: &mut TestAppContext) {
    let (handle, _view, _state, fixture, users) = opened(cx);
    menu_named(cx, handle, ("tree-node", users as usize), "정보 보기");
    settle(cx, |cx| exists(cx, handle, "object-summary"));
    render(cx, handle);
    let before = width(cx, handle, "object-panel");

    cx.update_window(handle, |_, window, cx| {
        let bounds = window.find("object-panel").bounds();
        let from = point(bounds.left(), bounds.center().y);
        window.drag(from, point(from.x + px(50.), from.y), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();

    let after = width(cx, handle, "object-panel");
    assert!(after < before - px(40.), "{before:?} -> {after:?}");
    click(cx, handle, "object-close");
    assert!(!exists(cx, handle, "object-panel"));
    menu_named(cx, handle, ("tree-node", users as usize), "정보 보기");
    settle(cx, |cx| exists(cx, handle, "object-summary"));
    render(cx, handle);
    let again = width(cx, handle, "object-panel");
    assert!((again - after).abs() <= px(1.), "{after:?} -> {again:?}");
    let file = fixture.dir.path().join(dadb_config::LAYOUT_FILE);
    settle(cx, |_| {
        std::fs::read_to_string(&file)
            .unwrap_or_default()
            .contains("[object_panel]\nwidth = ")
    });
}
