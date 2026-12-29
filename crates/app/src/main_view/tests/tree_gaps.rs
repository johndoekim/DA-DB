//! P1 남은 일 24-11: 트리 테스트 빈틈 넷. 다시 연결하는 순간 나가 있던 트리 조회, 트리 연결을 맺는 중 다시
//! 연결, 연결 행과 트리 노드 메뉴의 문구, 넣기의 한 번 되돌리기.

use std::sync::atomic::Ordering;

use dadb_config::PasswordStorage;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext};

use super::folders::pick_submenu;
use super::{
    calls, catalog, connect_with, connected, editor_text, exists, expand_public, let_settle,
    loaded_schemas, menu_named, move_cursor, open_main_view, press, save_profile, settle, toggle,
    tree_node, type_sql, wait_tree,
};
use crate::catalog_model::CatalogStatus;
use crate::catalog_tree::{LoadState, NodeId, Parent};

/// 메뉴에서 항목을 나누는 줄을 [`menu_texts`]가 나타내는 글.
pub(super) const LINE: &str = "─";

/// 행 `id`를 오른쪽 클릭해 연 메뉴의 항목 이름. 읽은 뒤 Esc로 닫는다. 나누는 줄도 한 자리를 차지하므로
/// 자리 번호로 항목을 누를 수 있다.
///
/// 꺼진 항목인지는 읽지 않는다. GPUI Kit의 메뉴 항목은 꺼져 있어도 접근성 정보에 꺼짐을 싣지 않는다.
/// 꺼진 항목은 누른 뒤의 결과로 확인한다.
pub(super) fn menu_texts(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let items = open_menu(cx, handle, id);
    press(cx, handle, "escape");
    items
}

/// [`menu_texts`]와 같고 메뉴를 열어 둔다.
pub(super) fn open_menu(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let scope = window.within("popup-menu");
        let mut texts = (0usize..40)
            .map(|ix| {
                let item = scope.try_find(ix);
                // 나누는 줄은 이름이 없다.
                item.as_ref()
                    .and_then(|item| item.label())
                    .filter(|label| !label.is_empty())
                    .unwrap_or(LINE)
                    .to_owned()
            })
            .collect::<Vec<_>>();
        // 마지막 항목 뒤에는 아무것도 없다.
        let last = texts.iter().rposition(|text| text != LINE);
        texts.truncate(last.map_or(0, |last| last + 1));
        texts
    })
    .unwrap()
}

/// 다시 연결하는 순간 옛 트리 연결에 나가 있던 조회는 취소되고, 옛 모델과 함께 버려진다. 새 트리는 그 조회를
/// 기다리지 않는다.
#[gpui_kit::test]
fn reconnect_cancels_outstanding_tree_load(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = connected(cx);
    wait_tree(cx, handle, &view);
    let old = catalog(cx, &view).unwrap().downgrade();
    let public = tree_node(cx, &view, &["public"]);
    state.hold_catalog_calls.store(true, Ordering::SeqCst);
    toggle(cx, handle, public);
    settle(cx, |_| calls(&state, "relations:public") == 1);

    connect_with(cx, handle, &view, &state, "pw");
    state.release_catalog_calls();
    settle(cx, |cx| loaded_schemas(cx, &view).is_some());
    settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);
    let_settle(cx);

    assert!(old.upgrade().is_none(), "옛 모델은 버려져야 한다");
    let model = catalog(cx, &view).unwrap();
    let public = tree_node(cx, &view, &["public"]);
    cx.update(|cx| {
        let model = model.read(cx);
        assert_eq!(model.status(), CatalogStatus::Open);
        assert_eq!(
            *model.tree().state(Parent::Node(NodeId(public))),
            LoadState::NotLoaded,
            "새 트리는 public을 원한 적이 없다"
        );
    });
    assert_eq!(calls(&state, "relations:public"), 1);
}

/// 트리 연결을 맺는 중에 다시 연결하면 앞 트리 연결은 결과를 쓰지 않는다. 앞 연결이 늦게 맺어져도 스키마
/// 목록은 새 트리 연결만 부른다.
#[gpui_kit::test]
fn reconnect_while_tree_connects_drops_the_first(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    state.hold_catalog_connect.store(true, Ordering::SeqCst);
    connect_with(cx, handle, &view, &state, "pw");
    let old = catalog(cx, &view).unwrap().downgrade();
    assert!(exists(cx, handle, ("tree-loading", 0usize)));

    state.hold_catalog_connect.store(false, Ordering::SeqCst);
    connect_with(cx, handle, &view, &state, "pw");
    settle(cx, |cx| loaded_schemas(cx, &view).is_some());
    state.connect_release.notify_one();
    let_settle(cx);

    assert!(old.upgrade().is_none(), "옛 모델은 버려져야 한다");
    assert_eq!(calls(&state, "schemas"), 1);
    assert_eq!(calls(&state, "search_path"), 1);
}

/// 연결 행 메뉴: 열린 연결은 끊기와 새로고침이 더 있다. 트리 노드 메뉴는 종류마다 다르다.
#[gpui_kit::test]
fn menus_show_their_items(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
    expand_public(cx, handle, &view);
    let orders = tree_node(cx, &view, &["public", "orders"]);
    let public = tree_node(cx, &view, &["public"]);

    assert_eq!(
        menu_texts(cx, handle, ("conn-item", 0usize)),
        [
            "다시 연결",
            "편집",
            "복제",
            "삭제",
            "끊기",
            "서버에서 찾기…",
            "세션과 락",
            "새로고침"
        ]
    );
    assert_eq!(
        menu_texts(cx, handle, ("conn-item", 1usize)),
        ["연결", "편집", "복제", "삭제"]
    );
    assert_eq!(
        menu_texts(cx, handle, ("tree-node", public as usize)),
        [
            "이름 복사",
            "다이어그램 보기",
            "구조 비교…",
            "데이터 찾기…",
            "테이블 만들기…",
            "새로고침"
        ]
    );
    assert_eq!(
        menu_texts(cx, handle, ("tree-node", orders as usize)),
        [
            "데이터 보기",
            "이름 복사",
            "이름 넣기",
            "SQL 넣기",
            LINE,
            "정보 보기",
            "DDL 보기",
            "다이어그램 보기",
            "구조 비교…",
            "데이터 찾기…",
            LINE,
            "CSV 가져오기…",
            "다른 연결로 복사…",
            LINE,
            "구조 바꾸기…",
            "이름 바꾸기…",
            "삭제…",
            LINE,
            "새로고침"
        ]
    );
}

/// 트리에서 넣은 이름과 `SELECT`는 한 번 되돌리기로 사라진다. 앞서 친 글은 남는다.
#[gpui_kit::test]
fn one_undo_removes_an_insert(cx: &mut TestAppContext) {
    let (handle, view, _, _fx) = connected(cx);
    expand_public(cx, handle, &view);
    let orders = tree_node(cx, &view, &["public", "orders"]);
    type_sql(cx, handle, &view, "SELECT * FROM ");
    let_settle(cx);

    menu_named(cx, handle, ("tree-node", orders as usize), "이름 넣기");
    settle(cx, |cx| {
        editor_text(cx, &view) == "SELECT * FROM public.orders"
    });
    press(cx, handle, "ctrl-z");
    assert_eq!(editor_text(cx, &view), "SELECT * FROM ");

    type_sql(cx, handle, &view, "SELECT 1");
    let_settle(cx);
    move_cursor(cx, handle, &view, 0, 0);
    pick_submenu(
        cx,
        handle,
        ("tree-node", orders as usize),
        "SQL 넣기",
        "SELECT",
    );
    settle(cx, |cx| {
        editor_text(cx, &view) == "SELECT 1;\nSELECT * FROM public.orders LIMIT 200;"
    });
    press(cx, handle, "ctrl-z");
    assert_eq!(editor_text(cx, &view), "SELECT 1");
}
