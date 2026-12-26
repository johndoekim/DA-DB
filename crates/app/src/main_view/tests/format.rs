//! SQL 정리(#162)가 탭 연결의 방언과 설정의 키워드 대소문자를 따른다. 정리하는 모양은 core `format`의 시험이, 되돌리기와
//! 알림은 `sql_editor`의 시험이 본다.

use dadb_core::SqlDialect;
use gpui_kit::TestAppContext;

use super::{ConnectionStatus, connect_with, edit_sql, editor_text, open_main_view, press, shown};
use crate::sql_editor::FORMAT_KEY;

/// 백틱은 `MySQL`에서만 이름을 감싼다. 연결하기 전에는 어느 쪽인지 몰라 그대로 두고, 연결하면 정리한다.
#[gpui_kit::test]
fn format_follows_the_connection_dialect(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    let sql = "select `a from b` from t";
    edit_sql(cx, handle, &view, sql, 0);

    press(cx, handle, FORMAT_KEY);
    assert_eq!(editor_text(cx, &view), sql);
    assert!(shown(cx, handle, "format-skipped").is_some());

    state
        .dialect
        .set(SqlDialect::MySql)
        .expect("방언을 한 번 정한다");
    let status = connect_with(cx, handle, &view, &state, "pw");
    assert!(
        matches!(status, ConnectionStatus::Connected { .. }),
        "{status:?}"
    );
    edit_sql(cx, handle, &view, sql, 0);
    press(cx, handle, FORMAT_KEY);
    assert_eq!(editor_text(cx, &view), "select `a from b`\nfrom t");
}

/// 키워드 대소문자를 정해 두었으면 예약어도 그렇게 바꾼다. 이름은 그대로다.
#[gpui_kit::test]
fn format_follows_the_keyword_case_setting(cx: &mut TestAppContext) {
    for (case, formatted) in [
        ("auto", "select Id\nFrom Users"),
        ("upper", "SELECT Id\nFROM Users"),
        ("lower", "select Id\nfrom Users"),
    ] {
        let settings = format!("version = 1\n\n[completion]\nkeyword_case = \"{case}\"\n");
        let (handle, view, _fx) = super::settings::open_with_settings(cx, &settings);
        edit_sql(cx, handle, &view, "select Id From Users", 0);

        press(cx, handle, FORMAT_KEY);

        assert_eq!(editor_text(cx, &view), formatted, "{case}");
    }
}
