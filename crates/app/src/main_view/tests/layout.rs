//! 연결 패널 접기와 화면 배치 파일(#85): 남긴 너비로 시작하기, 접고 펴기, 저장, 쓰면 안 되는 파일. 값 패널·객체 패널의
//! 너비와 접은 폴더(#123), 창의 크기(#147).

use dadb_config::{LAYOUT_FILE, LAYOUT_VERSION};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Pixels, TestAppContext, point, px, size};

use super::folders::{open_seeded, outline};
use super::{
    Fixture, Probes, StoreState, add_connection, click, connect_with, exists, open_with, press,
    render, run_sql, select, settle, store_state, wait_ready,
};
use crate::main_view::{MainView, WINDOW_SAVE_DELAY};
use crate::value_panel::{PanelTab, ValuePanelState};

fn write_layout(fixture: &Fixture, text: &str) {
    std::fs::write(fixture.dir.path().join(LAYOUT_FILE), text).unwrap();
}

fn layout_text(fixture: &Fixture) -> String {
    std::fs::read_to_string(fixture.dir.path().join(LAYOUT_FILE)).unwrap_or_default()
}

fn open(cx: &mut TestAppContext, fixture: &Fixture) -> (AnyWindowHandle, Entity<MainView>) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (handle, view, _) = open_with(cx, fixture, Probes::default());
    render(cx, handle);
    (handle, view)
}

/// 패널 너비 상태의 첫 크기(연결 패널).
fn panel_size(cx: &mut TestAppContext, view: &Entity<MainView>) -> Pixels {
    cx.update(|cx| view.read(cx).panel_split.read(cx).sizes()[0])
}

/// 그려진 연결 패널 목록의 너비.
fn list_width(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Pixels {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find("conn-list").bounds().size.width
    })
    .unwrap()
}

fn panel_shown(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    exists(cx, handle, "conn-new")
}

fn rail_shown(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
    exists(cx, handle, "conn-panel-expand")
}

fn editor_focused(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
) -> bool {
    cx.update_window(handle, |_, window, cx| {
        view.read(cx).editor(cx).read(cx).is_focused(window, cx)
    })
    .unwrap()
}

/// 끌기를 끝낸 것처럼 연결 패널 너비를 바꾼다(끌기 끝과 같은 `Resized` 이벤트를 낸다).
fn resize(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>, width: f32) {
    let state = cx.update(|cx| view.read(cx).panel_split.clone());
    cx.update_window(handle, |_, window, cx| {
        state.update(cx, |state, cx| state.resize_panel(0, px(width), window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 파일이 없으면 처음 너비(300 px)로 시작하고 펼쳐 있다.
#[gpui_kit::test]
fn default_width_without_file(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (handle, view) = open(cx, &fixture);
    assert_eq!(panel_size(cx, &view), px(300.));
    assert!(panel_shown(cx, handle));
    assert!(!rail_shown(cx, handle));
}

/// 남긴 너비로 첫 화면부터 그린다.
#[gpui_kit::test]
fn saved_width_is_used_at_start(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    write_layout(&fixture, "version = 1\n[connection_panel]\nwidth = 420\n");
    let (handle, view) = open(cx, &fixture);
    assert_eq!(panel_size(cx, &view), px(420.));
    assert!(
        list_width(cx, handle) > px(380.),
        "{:?}",
        list_width(cx, handle)
    );
}

/// 범위를 넘는 너비는 범위로 자른다.
#[gpui_kit::test]
fn saved_width_is_clamped(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    write_layout(&fixture, "version = 1\n[connection_panel]\nwidth = 9000\n");
    let (_, view) = open(cx, &fixture);
    assert_eq!(panel_size(cx, &view), px(640.));
}

/// Ctrl+B로 접으면 패널이 사라지고 띠가 남는다. 다시 누르면 이전 너비로 펴진다.
#[gpui_kit::test]
fn ctrl_b_collapses_and_expands(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    write_layout(&fixture, "version = 1\n[connection_panel]\nwidth = 360\n");
    let (handle, view) = open(cx, &fixture);
    let before = list_width(cx, handle);

    press(cx, handle, "ctrl-b");
    assert!(!panel_shown(cx, handle));
    assert!(rail_shown(cx, handle));

    press(cx, handle, "ctrl-b");
    assert!(panel_shown(cx, handle));
    assert!(!rail_shown(cx, handle));
    assert_eq!(list_width(cx, handle), before);
    assert_eq!(panel_size(cx, &view), px(360.));
}

/// 머리글의 접기 단추와 띠의 펴기 단추.
#[gpui_kit::test]
fn header_and_rail_buttons(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (handle, _) = open(cx, &fixture);

    click(cx, handle, "conn-panel-collapse");
    render(cx, handle);
    assert!(!panel_shown(cx, handle));
    click(cx, handle, "conn-panel-expand");
    render(cx, handle);
    assert!(panel_shown(cx, handle));
}

/// 포커스가 패널 안에 있을 때 접으면 에디터로 간다(창의 `on_focus_lost`). 펴도 연결은 그대로다.
#[gpui_kit::test]
fn collapse_moves_focus_to_editor(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (handle, view) = open(cx, &fixture);
    add_connection(cx, handle, &view, "로컬", "pw");
    select(cx, handle, 0);
    assert!(!editor_focused(cx, handle, &view));

    press(cx, handle, "ctrl-b");
    assert!(editor_focused(cx, handle, &view));
    // 에디터에 포커스가 있어 창 단축키를 다시 듣는다.
    press(cx, handle, "ctrl-b");
    assert!(panel_shown(cx, handle));
    assert!(exists(cx, handle, ("conn-item", 0usize)));
}

/// 접힘과 끌어 바꾼 너비를 파일에 남기고, 다시 열면 그대로다.
#[gpui_kit::test]
fn fold_and_width_are_saved(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    {
        let (handle, view) = open(cx, &fixture);
        resize(cx, handle, &view, 450.);
        settle(cx, |_| layout_text(&fixture).contains("width = 450"));
        press(cx, handle, "ctrl-b");
        settle(cx, |_| layout_text(&fixture).contains("collapsed = true"));
        assert!(layout_text(&fixture).contains("width = 450"));
        drop(view);
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
    let (handle, view) = open(cx, &fixture);
    assert!(!panel_shown(cx, handle));
    assert!(rail_shown(cx, handle));
    click(cx, handle, "conn-panel-expand");
    render(cx, handle);
    assert_eq!(panel_size(cx, &view), px(450.));
    settle(cx, |_| layout_text(&fixture).contains("collapsed = false"));
}

/// 시작할 때 쓰면 안 되던 파일은 그 실행에서 쓰지 않는다. 실행 중에 사용자가 고친 파일도 덮지 않는다(최종 검토).
#[gpui_kit::test]
fn broken_layout_at_start_is_not_written_later(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    write_layout(
        &fixture,
        "version = 1
[connection_panel]
width = \"wide\"
",
    );
    let (handle, view) = open(cx, &fixture);
    assert_eq!(panel_size(cx, &view), px(300.));

    let fixed = "version = 1
[connection_panel]
width = 450
";
    write_layout(&fixture, fixed);
    press(cx, handle, "ctrl-b");
    press(cx, handle, "ctrl-b");
    resize(cx, handle, &view, 400.);
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(layout_text(&fixture), fixed);
}

/// 더 새 형식의 파일은 처음 값으로 그리고 덮어쓰지 않는다.
#[gpui_kit::test]
fn newer_layout_file_is_not_overwritten(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let text = format!(
        "version = {}\n[connection_panel]\nwidth = 500\n[window]\nwidth = 900\n",
        LAYOUT_VERSION + 1
    );
    write_layout(&fixture, &text);
    let (handle, view) = open(cx, &fixture);
    assert_eq!(panel_size(cx, &view), px(300.));

    press(cx, handle, "ctrl-b");
    resize(cx, handle, &view, 0.);
    press(cx, handle, "ctrl-b");
    resize(cx, handle, &view, 400.);
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(layout_text(&fixture), text);
}

/// 그려진 `id` 패널의 너비.
fn width_of(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) -> Pixels {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        window.find(id).bounds().size.width
    })
    .unwrap()
}

/// `id` 패널의 왼쪽 경계를 `by`만큼 왼쪽으로 끈다.
fn widen(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str, by: f32) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let bounds = window.find(id).bounds();
        let from = point(bounds.left(), bounds.center().y);
        window.drag(from, point(from.x - px(by), from.y), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// 값 패널의 너비는 닫았다 열어도, 다른 SQL 탭에서도 같고 파일에 남는다.
#[gpui_kit::test]
fn value_panel_width_is_shared_and_saved(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (handle, view, state) = open_with(cx, &fixture, Probes::default());
    connect_with(cx, handle, &view, &state, "pw");
    run_sql(cx, handle, &view, "fake rows 3");
    press(cx, handle, "f7");
    let before = width_of(cx, handle, "value-panel");

    widen(cx, handle, "value-panel", 60.);

    let after = width_of(cx, handle, "value-panel");
    assert!(after > before + px(50.), "{before:?} -> {after:?}");
    press(cx, handle, "f7");
    assert!(!exists(cx, handle, "value-panel"));
    press(cx, handle, "f7");
    assert_eq!(width_of(cx, handle, "value-panel"), after);
    press(cx, handle, "ctrl-t");
    run_sql(cx, handle, &view, "fake rows 2");
    assert_eq!(width_of(cx, handle, "value-panel"), after);
    settle(cx, |_| {
        layout_text(&fixture).contains("[value_panel]\nwidth = 420\nopen = \"value\"")
    });
}

/// 값 패널의 탭 줄은 옆의 표 머리글과 나란하다(#147).
#[gpui_kit::test]
fn value_panel_tabs_line_up_with_the_table_head(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (handle, view, state) = open_with(cx, &fixture, Probes::default());
    connect_with(cx, handle, &view, &state, "pw");
    run_sql(cx, handle, &view, "fake rows 3");
    press(cx, handle, "f7");

    let (tabs, head) = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            (
                window.within("value-panel-tabs").find(0usize).bounds(),
                window.find(("col-header", 0usize)).bounds(),
            )
        })
        .unwrap();
    assert!(
        (tabs.top() - head.top()).abs() <= px(1.),
        "{tabs:?} {head:?}"
    );
    assert!(
        (tabs.bottom() - head.bottom()).abs() <= px(1.),
        "{tabs:?} {head:?}"
    );
}

/// 앞 실행이 열어 둔 값 패널은 그 탭과 너비로 열린 채다. 닫으면 닫힌 것도 남는다.
#[gpui_kit::test]
fn value_panel_starts_as_left(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    write_layout(
        &fixture,
        "version = 2\n[value_panel]\nwidth = 500\nopen = \"record\"\n",
    );
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (handle, view, state) = open_with(cx, &fixture, Probes::default());
    connect_with(cx, handle, &view, &state, "pw");
    assert!(exists(cx, handle, "value-panel"));

    run_sql(cx, handle, &view, "fake rows 3");

    assert_eq!(
        cx.update(|cx| ValuePanelState::open(cx)),
        Some(PanelTab::Record)
    );
    let width = width_of(cx, handle, "value-panel");
    assert!((width - px(500.)).abs() <= px(2.), "{width:?}");
    press(cx, handle, "shift-f7");
    settle(cx, |_| {
        let text = layout_text(&fixture);
        text.contains("width = 500") && !text.contains("open")
    });
}

/// 접은 폴더는 다시 열어도 접힌 채다. 그사이 없어진 폴더는 파일에서도 뺀다.
#[gpui_kit::test]
fn collapsed_folders_are_kept(cx: &mut TestAppContext) {
    let (handle, _view, fixture) = open_seeded(cx);
    click(cx, handle, ("folder-toggle", 1usize));
    settle(cx, |_| {
        layout_text(&fixture).contains("collapsed_folders = [\"11\"]")
    });
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let text = layout_text(&fixture).replace("[\"11\"]", "[\"11\", \"99\"]");
    write_layout(&fixture, &text);

    let (_, view) = open(cx, &fixture);
    wait_ready(cx, &view);

    assert_eq!(
        outline(cx, &view),
        ["▾ 운영", "  ▸ 서울", "  운영 PG", "▾ 개발", "로컬"]
    );
    settle(cx, |_| {
        layout_text(&fixture).contains("collapsed_folders = [\"11\"]")
    });
}

/// 연결 목록을 읽지 못한 실행에서 다른 배치를 남겨도 접은 폴더는 잊지 않는다.
#[gpui_kit::test]
fn unread_list_keeps_collapsed_folders(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    std::fs::write(fixture.dir.path().join("connections.toml"), "version = [").unwrap();
    write_layout(&fixture, "version = 2\ncollapsed_folders = [\"10\"]\n");
    let (handle, view) = open(cx, &fixture);
    settle(cx, |cx| {
        matches!(store_state(cx, &view), StoreState::Unreadable { .. })
    });

    press(cx, handle, "ctrl-b");

    settle(cx, |_| layout_text(&fixture).contains("collapsed = true"));
    assert!(
        layout_text(&fixture).contains("collapsed_folders = [\"10\"]"),
        "{}",
        layout_text(&fixture)
    );
}

/// 창 크기를 바꾸다가 멈추면 남긴다. 바꾸지 않은 창은 남기지 않는다.
#[gpui_kit::test]
fn window_size_is_kept_after_it_settles(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (handle, _) = open(cx, &fixture);
    press(cx, handle, "ctrl-b");
    settle(cx, |_| layout_text(&fixture).contains("collapsed = true"));
    assert!(!layout_text(&fixture).contains("[window]"));

    cx.simulate_window_resize(handle, size(px(1000.), px(650.)));
    cx.simulate_window_resize(handle, size(px(1100.), px(700.)));
    cx.run_until_parked();
    assert!(!layout_text(&fixture).contains("[window]"));

    cx.executor().advance_clock(WINDOW_SAVE_DELAY);
    settle(cx, |_| layout_text(&fixture).contains("[window]"));
    let text = layout_text(&fixture);
    for line in ["width = 1100", "height = 700", "state = \"normal\""] {
        assert!(text.contains(line), "{line}: {text}");
    }
    assert!(text.contains("collapsed = true"), "{text}");
}

/// 크기를 바꾸자마자 창을 닫아도 남는다.
#[gpui_kit::test]
fn window_size_is_kept_when_closed_at_once(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (handle, view) = open(cx, &fixture);
    cx.simulate_window_resize(handle, size(px(1100.), px(700.)));

    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| view.should_close(window, cx))
    })
    .unwrap();

    settle(cx, |_| layout_text(&fixture).contains("width = 1100"));
}
