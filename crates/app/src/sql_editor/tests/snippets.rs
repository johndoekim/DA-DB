//! SQL 템플릿(#178)을 넣고 채우기. 자리를 따라가는 규칙은 `snippet_fill`의 시험이 본다.

use gpui_kit::TestAppContext;

use super::{Harness, UNDO};

impl Harness {
    /// 고른 글. 고른 곳이 없으면 빈 글이다.
    fn selected(&self, cx: &mut TestAppContext) -> String {
        cx.update(|cx| {
            let editor = self.view.read(cx);
            editor.text(cx)[editor.selection(cx)].to_owned()
        })
    }

    /// 이름을 치고 Enter로 고른다.
    fn insert_snippet(&self, name: &str, cx: &mut TestAppContext) {
        self.type_text(name, cx);
        assert_eq!(self.menu_labels(cx).first().map(String::as_str), Some(name));
        self.keys("enter", cx);
        assert!(!self.menu_open(cx));
    }
}

#[gpui_kit::test]
fn a_snippet_is_filled_with_tab(cx: &mut TestAppContext) {
    let editor = Harness::open(cx);
    editor.focus(cx);
    editor.set("SELECT 1;\n\nSELECT 2;", 10..10, cx);

    editor.insert_snippet("sfw", cx);
    assert_eq!(
        editor.text(cx),
        "SELECT 1;\nSELECT * FROM 테이블\nWHERE 조건;\nSELECT 2;"
    );
    assert_eq!(editor.selected(cx), "테이블");

    editor.type_text("users", cx);
    editor.keys("tab", cx);
    assert_eq!(editor.selected(cx), "조건");
    editor.keys("shift-tab", cx);
    assert_eq!(editor.selected(cx), "users");
    editor.keys("tab", cx);
    editor.type_text("1 = 1", cx);
    editor.keys("tab", cx);

    let filled = "SELECT 1;\nSELECT * FROM users\nWHERE 1 = 1;";
    assert_eq!(editor.text(cx), format!("{filled}\nSELECT 2;"));
    assert_eq!(editor.cursor_offset(cx), filled.len());

    // 다 채운 뒤의 Tab은 들여쓰기다.
    editor.keys("tab", cx);
    assert_ne!(editor.text(cx), format!("{filled}\nSELECT 2;"));
}

/// 채우는 동안에도 메뉴가 뜨고, 메뉴가 열려 있으면 Tab은 후보를 넣는다.
#[gpui_kit::test]
fn completion_works_inside_a_stop(cx: &mut TestAppContext) {
    let editor = Harness::open(cx);
    editor.focus(cx);
    editor.insert_snippet("cw", cx);
    assert_eq!(editor.selected(cx), "조건");

    editor.type_text("exi", cx);
    assert_eq!(
        editor.menu_labels(cx).first().map(String::as_str),
        Some("EXISTS")
    );
    editor.keys("tab", cx);
    let text = "CASE WHEN EXISTS THEN 값 ELSE 다른 값 END";
    assert_eq!(editor.text(cx), text);
    editor.keys("tab", cx);
    assert_eq!(editor.selected(cx), "값");
}

/// 이름이 같은 자리는 떠날 때 함께 바뀌고, 되돌리기 한 번이면 함께 돌아온다.
#[gpui_kit::test]
fn same_names_change_together(cx: &mut TestAppContext) {
    let editor = Harness::open(cx);
    editor.focus(cx);
    editor.set("  ", 2..2, cx);
    editor.insert_snippet("wq", cx);
    let shown = |name: &str, last: &str| {
        format!("  WITH {name} AS (\n      쿼리\n  )\n  SELECT * FROM {last};")
    };
    assert_eq!(editor.text(cx), shown("이름", "이름"));

    editor.type_text("q1", cx);
    editor.keys("tab", cx);
    assert_eq!(editor.text(cx), shown("q1", "q1"));
    assert_eq!(editor.selected(cx), "쿼리");

    editor.keys(UNDO, cx);
    assert_eq!(editor.text(cx), shown("q1", "이름"));
}

/// 고르기 전으로 한 번에 돌아가고, 돌아간 뒤의 Tab은 자리를 찾지 않는다.
#[gpui_kit::test]
fn undo_takes_the_snippet_back(cx: &mut TestAppContext) {
    let editor = Harness::open(cx);
    editor.focus(cx);
    editor.insert_snippet("sf", cx);

    editor.keys(UNDO, cx);
    assert_eq!(editor.text(cx), "sf");
    editor.keys("tab", cx);
    assert_eq!(editor.text(cx).trim(), "sf");
    assert_eq!(editor.selected(cx), "");
}

#[gpui_kit::test]
fn escape_and_other_edits_end_the_filling(cx: &mut TestAppContext) {
    let editor = Harness::open(cx);
    editor.focus(cx);
    editor.insert_snippet("sfw", cx);
    // 메뉴가 열려 있으면 Esc는 메뉴만 닫는다.
    editor.type_text("sel", cx);
    if editor.menu_open(cx) {
        editor.keys("escape", cx);
    }
    editor.keys("tab", cx);
    assert_eq!(editor.selected(cx), "조건");
    editor.keys("escape", cx);
    let text = editor.text(cx);
    editor.keys("tab", cx);
    assert_ne!(editor.text(cx), text, "Esc 뒤의 Tab은 들여쓰기다");

    editor.set("", 0..0, cx);
    editor.insert_snippet("sfw", cx);
    let end = editor.text(cx).len();
    editor.view.update(cx, |view, cx| view.set_cursor(end, cx));
    editor.type_text(" ", cx);
    editor.view.update(cx, |view, cx| view.set_cursor(14, cx));
    editor.keys("tab", cx);
    assert_eq!(editor.selected(cx), "", "다른 곳을 고치면 끝난다");
}

/// 한글을 조합하는 동안 자리는 그대로이고, 확정한 글로 다음 자리로 간다.
#[gpui_kit::test]
fn a_stop_takes_composed_text(cx: &mut TestAppContext) {
    let editor = Harness::open(cx);
    editor.focus(cx);
    editor.insert_snippet("sfw", cx);

    for step in ["ㅈ", "주", "준"] {
        editor.compose(step, cx);
    }
    editor.commit("준", cx);
    for step in ["ㅁ", "무", "문"] {
        editor.compose(step, cx);
    }
    // 조합을 확정하지 않은 채 Tab을 눌러도 글자가 남는다.
    editor.keys("tab", cx);

    assert_eq!(editor.text(cx), "SELECT * FROM 준문\nWHERE 조건;");
    assert_eq!(editor.selected(cx), "조건");
    assert_eq!(editor.marked_range(cx), None);
}
