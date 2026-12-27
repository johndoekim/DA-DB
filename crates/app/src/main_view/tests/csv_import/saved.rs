//! 저장한 CSV 가져오기(#179): 고른 것을 작업으로 저장하고, 실행하면 같은 파일을 다시 읽어 같은 선택으로 창을 연다.

use std::path::{Path, PathBuf};

use dadb_config::{ImportTask, SavedField, TaskJob};
use dadb_core::{CsvSeparator, EmptyFields, FileEncoding, FirstLine};
use gpui_kit::TestAppContext;

use super::{Screen, answer, open, people_table};
use crate::main_view::tests::tasks::{has_dialog, open_list, put_job};
use crate::main_view::tests::{
    add_marked_connection, click, connect_item, exists, open_main_view, set_catalog, settle, shown,
    type_keys, wait_gone, wait_shown,
};

const LOST: &str = "저장한 작업과 파일이나 테이블이 달라 칸을 고르지 못한 열: ";

/// 창에서 고른 것을 작업으로 저장하고 창을 닫는다.
fn save(cx: &mut TestAppContext, screen: &Screen) {
    click(cx, screen.handle, "transfer-save-task");
    wait_shown(cx, screen.handle, "task-form-save");
    click(cx, screen.handle, "task-form-save");
    wait_gone(cx, screen.handle, "task-form-save");
    close(cx, screen);
}

fn close(cx: &mut TestAppContext, screen: &Screen) {
    click(cx, screen.handle, "transfer-cancel");
    settle(cx, |cx| !screen.is_open(cx));
}

fn run(cx: &mut TestAppContext, screen: &Screen) {
    open_list(cx, screen.handle);
    click(cx, screen.handle, ("task-run", 0usize));
}

/// 작업을 실행하고 창에 열이나 열을 읽지 못한 까닭이 보일 때까지 기다린다.
fn run_to_dialog(cx: &mut TestAppContext, screen: &Screen) {
    run(cx, screen);
    settle(cx, |cx| {
        exists(cx, screen.handle, ("transfer-column-name", 0usize))
            || screen
                .shown(cx, "transfer-columns-state")
                .is_some_and(|text| !text.starts_with("테이블의 열을 읽는 중"))
    });
}

fn import(file: PathBuf) -> TaskJob {
    TaskJob::ImportCsv(ImportTask {
        file,
        schema: "public".into(),
        relation: "people".into(),
        encoding: FileEncoding::Utf8,
        separator: CsvSeparator::Comma,
        first_line: FirstLine::Header,
        empty: EmptyFields::NullUnlessQuoted,
        null_text: String::new(),
        fields: vec![SavedField {
            column: "id".into(),
            field: 0,
            header: Some("id".into()),
        }],
    })
}

/// 저장한 선택으로 창이 열리고, 시작해야 넣는다. 파일의 칸 순서가 바뀌었어도 머리글이 같은 칸을 넣는다.
#[gpui_kit::test]
fn a_saved_import_opens_with_the_same_choices(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(cx, "번호,이름,메모\n1,kim,x\n2,-,y\n");
    click(cx, screen.handle, "csv-null");
    type_keys(cx, screen.handle, "-");
    screen.pick_field(cx, 0, 1);
    screen.pick_field(cx, 1, 2);
    save(cx, &screen);

    screen.file("people.csv", "메모,이름,번호\nx,lee,3\ny,-,4\n");
    run_to_dialog(cx, &screen);
    assert!(!cx.did_prompt_for_paths(), "파일을 다시 묻지 않는다");
    assert_eq!(
        screen.shown(cx, "csv-place").as_deref(),
        Some("로컬 PG · public.people")
    );
    assert_eq!(screen.fields(cx), ["번호", "이름", "넣지 않음"]);
    assert_eq!(screen.samples(cx, 0), ["3", "4"]);
    assert_eq!(screen.samples(cx, 1), ["lee", "NULL"]);
    assert_eq!(
        screen.notes(cx),
        ["한 행이라도 넣지 못하면 모두 되돌립니다"]
    );
    assert_eq!(screen.sent(), [""; 0], "창을 열기만 했다");

    screen.start(cx);
    assert_eq!(screen.end(cx), "2행을 넣었습니다");
    assert_eq!(
        screen.sent()[2],
        "INSERT INTO public.people (id, name) VALUES (3,'lee'), (4,NULL)"
    );
}

/// 없어진 칸은 다른 칸으로 대신하지 않고 알린다. 파일을 새로 고르면 이름으로 다시 잇는다.
#[gpui_kit::test]
fn a_missing_field_is_told(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(cx, "id,name,born\n1,kim,2001-02-03\n");
    save(cx, &screen);

    screen.file("people.csv", "id,name,birthday\n1,kim,2001-02-03\n");
    run_to_dialog(cx, &screen);
    assert_eq!(screen.fields(cx), ["id", "name", "넣지 않음"]);
    assert_eq!(screen.notes(cx)[0], format!("{LOST}born"));

    let other = screen.file("other.csv", "born,id,name\n2001-02-03,1,kim\n");
    click(cx, screen.handle, "csv-pick");
    answer(cx, &other);
    settle(cx, |cx| screen.fields(cx) == ["id", "name", "born"]);
    assert_eq!(
        screen.notes(cx),
        ["한 행이라도 넣지 못하면 모두 되돌립니다"]
    );
}

/// 파일이 없으면 창을 열지 않고 어느 파일인지 알린다. 테이블이 없으면 창에 알리고 시작하지 못하게 한다.
#[gpui_kit::test]
fn a_missing_file_or_table_is_told(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(cx, "id,name\n1,kim\n");
    save(cx, &screen);

    let path = screen.files.path().join("people.csv");
    std::fs::remove_file(&path).unwrap();
    run(cx, &screen);
    wait_shown(cx, screen.handle, "csv-unreadable");
    let told = screen.shown(cx, "csv-unreadable").unwrap();
    assert!(told.starts_with("파일을 읽지 못했습니다"), "{told}");
    assert!(told.ends_with(&path.display().to_string()), "{told}");
    assert!(!has_dialog(cx, screen.handle));

    screen.file("people.csv", "id,name\n1,kim\n");
    let mut catalog = people_table();
    catalog.details.clear();
    set_catalog(&screen.state, catalog);
    run_to_dialog(cx, &screen);
    assert_eq!(
        screen.shown(cx, "transfer-columns-state").as_deref(),
        Some("테이블을 찾지 못했습니다. 트리를 새로고침하세요")
    );
    assert_eq!(
        screen.notes(cx),
        ["한 행이라도 넣지 못하면 모두 되돌립니다"]
    );
    assert!(super::disabled(cx, screen.handle, "transfer-start"));
    assert!(super::disabled(cx, screen.handle, "transfer-save-task"));
}

/// 읽기 전용 연결에서는 파일을 읽지도 않고 알린다.
#[gpui_kit::test]
fn a_read_only_connection_takes_no_saved_import(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, people_table());
    add_marked_connection(cx, handle, &view, "운영", true, true);
    connect_item(cx, handle, &view, &state, 0);
    put_job(cx, &view, &fixture, import(Path::new("없음.csv").into()));

    open_list(cx, handle);
    click(cx, handle, ("task-run", 0usize));
    wait_shown(cx, handle, "csv-unreadable");
    assert_eq!(
        shown(cx, handle, "csv-unreadable").as_deref(),
        Some("읽기 전용 연결이라 행을 넣을 수 없습니다")
    );
    assert!(!has_dialog(cx, handle));
}
