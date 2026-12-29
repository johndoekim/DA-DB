//! 트랜잭션이 없고 테이블을 SQL로만 만드는 DB(ClickHouse, #185): 쓸 수 없는 단추와 메뉴를 보이지 않는다.

use dadb_core::{AccessMode, CommitMode, RelationKind, SqlDialect};
use gpui_kit::{AppContext as _, TestAppContext};

use super::alter::Screen;
use super::tree_gaps::menu_texts;
use super::{exists, fill, open_form, open_main_view, run_sql, settle, wait_ready};
use crate::connection_dialog::FormField;
use crate::connection_panel::{MENU_CHANGE_TABLE, MENU_CREATE_TABLE};
use crate::fake_driver::FakeCatalog;

fn events() -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog.set_relations("public", &[("events", RelationKind::Table)]);
    catalog
}

#[gpui_kit::test]
fn commit_buttons_are_hidden(cx: &mut TestAppContext) {
    for (dialect, shown) in [
        (SqlDialect::Postgres, true),
        (SqlDialect::ClickHouse, false),
    ] {
        let screen = Screen::open(cx, dialect, CommitMode::Auto, events());
        for id in ["commit-mode", "tx-commit", "tx-rollback"] {
            let expected = shown && id == "commit-mode";
            assert_eq!(exists(cx, screen.handle, id), expected, "{dialect:?} {id}");
        }
        // 단추가 없어도 실행은 그대로다.
        run_sql(cx, screen.handle, &screen.view, "select fake rows 3");
        settle(cx, |_| !screen.state.executed.lock().unwrap().is_empty());
    }
}

#[gpui_kit::test]
fn tables_are_not_designed_on_screen(cx: &mut TestAppContext) {
    let designs = [MENU_CREATE_TABLE, MENU_CHANGE_TABLE].map(|text| text.get().to_owned());
    for (dialect, expected) in [(SqlDialect::Postgres, 1), (SqlDialect::ClickHouse, 0)] {
        let screen = Screen::open(cx, dialect, CommitMode::Auto, events());
        for path in [&["public"][..], &["public", "events"]] {
            let row = screen.row(cx, path);
            let menu = menu_texts(cx, screen.handle, row);
            let shown = menu.iter().filter(|text| designs.contains(text)).count();
            assert_eq!(shown, expected, "{dialect:?} {path:?}: {menu:?}");
            // 이름 바꾸기와 삭제는 된다.
            let table = path.len() == 2;
            assert_eq!(menu.iter().any(|text| text == "삭제…"), table, "{menu:?}");
        }
    }
}

/// 칸이 없으므로 운영 DB를 켜도 수동 커밋으로 저장하지 않는다.
#[gpui_kit::test]
fn form_has_no_manual_commit(cx: &mut TestAppContext) {
    for (dialect, takes) in [
        (SqlDialect::Postgres, true),
        (SqlDialect::ClickHouse, false),
    ] {
        let (handle, view, state, _fx) = open_main_view(cx);
        state.dialect.set(dialect).expect("처음 정한다");
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        fill(cx, handle, &form, &[(FormField::Name, "운영")]);
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| {
                form.set_production(true, window, cx);
                form.set_read_only(false, window, cx);
            });
        })
        .unwrap();
        for id in ["conn-form-manual-commit", "conn-form-manual-commit-help"] {
            assert_eq!(exists(cx, handle, id), takes, "{dialect:?} {id}");
        }
        let input = cx.update(|cx| form.read(cx).input(cx));
        let commit = if takes {
            CommitMode::Manual
        } else {
            CommitMode::Auto
        };
        assert_eq!(
            (input.commit, input.access),
            (commit, AccessMode::ReadWrite)
        );
    }
}
