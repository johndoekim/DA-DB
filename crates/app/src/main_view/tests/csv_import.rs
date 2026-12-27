//! CSV 가져오기(#169): 트리 메뉴, 열 잇기와 미리 보기, 넣기, 실패와 취소, 연결 끊김.

mod saved;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use dadb_core::{
    AccessMode, ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, CommitMode,
    IdentityKind, Nullability, RelationDetails, RelationKind, TransactionStatus,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};
use tempfile::TempDir;

use super::commit::save_with;
use super::tree_gaps::menu_texts;
use super::{
    ConnectionStatus, Fixture, add_marked_connection, child_count, click, connect_item,
    connect_with, disabled, executed, exists, let_settle, menu_named, open_main_view, press,
    query_state, render, run_sql, set_catalog, settle, shown, toggle, tree_node, type_keys,
    wait_shown, wait_tree,
};
use crate::csv_import::SAMPLES;
use crate::fake_driver::{FakeCatalog, FakeState, FakeWrite};
use crate::main_view::MainView;
use crate::query_state::QueryState;

const MENU: &str = "CSV 가져오기…";
const PROBE: &str = "SELECT * FROM public.people WHERE 1 = 0";
const HEAD: &str = "INSERT INTO public.people (id, name, born) VALUES ";

/// 연결된 화면과, 파일을 둘 폴더.
struct Screen {
    handle: AnyWindowHandle,
    view: Entity<MainView>,
    state: Arc<FakeState>,
    files: TempDir,
    _fixture: Fixture,
}

fn column(
    name: &str,
    type_name: &str,
    nullability: Nullability,
    source: Option<ColumnSource>,
) -> ColumnDetail {
    ColumnDetail {
        meta: ColumnMeta {
            name: name.into(),
            type_name: type_name.into(),
            nullability,
            key: ColumnKey::Plain,
            fill: ColumnFill::Client,
        },
        source,
        comment: None,
    }
}

/// `public.people(id integer NOT NULL, name text NOT NULL, born date)`와 뷰 `adults`.
fn people(storage: Option<&str>, id_source: Option<ColumnSource>) -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog.set_relations(
        "public",
        &[
            ("adults", RelationKind::View),
            ("people", RelationKind::Table),
        ],
    );
    catalog.details.insert(
        ("public".into(), "people".into()),
        RelationDetails {
            columns: vec![
                column("id", "integer", Nullability::NotNull, id_source),
                column("name", "text", Nullability::NotNull, None),
                column("born", "date", Nullability::Nullable, None),
            ],
            estimated_rows: None,
            sizes: None,
            storage: storage.map(Into::into),
            comment: None,
        },
    );
    catalog
}

fn open_with(cx: &mut TestAppContext, catalog: FakeCatalog) -> Screen {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, catalog);
    connect_with(cx, handle, &view, &state, "pw");
    expand(cx, handle, &view);
    Screen {
        handle,
        view,
        state,
        files: tempfile::tempdir().unwrap(),
        _fixture: fixture,
    }
}

fn people_table() -> FakeCatalog {
    people(None, None)
}

fn open(cx: &mut TestAppContext) -> Screen {
    open_with(cx, people_table())
}

fn expand(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
    wait_tree(cx, handle, view);
    let public = tree_node(cx, view, &["public"]);
    toggle(cx, handle, public);
    settle(cx, |cx| child_count(cx, view, public) == 2);
    render(cx, handle);
}

impl Screen {
    fn row(&self, cx: &mut TestAppContext, relation: &str) -> ElementId {
        let node = tree_node(cx, &self.view, &["public", relation]);
        ElementId::from(("tree-node", node as usize))
    }

    fn file(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.files.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// `people`의 메뉴에서 `path`를 고른다.
    fn choose(&self, cx: &mut TestAppContext, path: &Path) {
        let people = self.row(cx, "people");
        menu_named(cx, self.handle, people, MENU);
        answer(cx, path);
    }

    /// `bytes`를 담은 파일을 골라 창을 열고, 테이블의 열이 보일 때까지 기다린다.
    fn preview(&self, cx: &mut TestAppContext, bytes: impl AsRef<[u8]>) {
        let path = self.file("people.csv", bytes);
        self.choose(cx, &path);
        settle(cx, |cx| {
            exists(cx, self.handle, ("transfer-column-name", 0usize))
        });
    }

    fn shown(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> Option<String> {
        shown(cx, self.handle, id)
    }

    /// 열마다 이은 칸의 이름.
    fn fields(&self, cx: &mut TestAppContext) -> Vec<String> {
        (0..3usize)
            .map(|ix| {
                cx.update_window(self.handle, |_, window, cx| {
                    window.render_frame(cx);
                    let label = window
                        .find(("transfer-field", ix))
                        .label()
                        .unwrap()
                        .to_owned();
                    label.rsplit_once(": ").unwrap().1.to_owned()
                })
                .unwrap()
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

    /// 열마다 앞줄의 값.
    fn samples(&self, cx: &mut TestAppContext, column: usize) -> Vec<String> {
        (0..SAMPLES)
            .filter_map(|at| self.shown(cx, ("csv-sample", column * SAMPLES + at)))
            .collect()
    }

    fn notes(&self, cx: &mut TestAppContext) -> Vec<String> {
        (0..6usize)
            .map_while(|ix| self.shown(cx, ("transfer-note", ix)))
            .collect()
    }

    fn start(&self, cx: &mut TestAppContext) {
        click(cx, self.handle, "transfer-start");
        cx.run_until_parked();
    }

    /// 끝난 결과의 글.
    fn end(&self, cx: &mut TestAppContext) -> String {
        wait_shown(cx, self.handle, "transfer-end");
        self.shown(cx, "transfer-end").unwrap()
    }

    /// 에디터 연결이 실행한 글.
    fn sent(&self) -> Vec<String> {
        executed(&self.state)
            .into_iter()
            .filter(|sql| sql != PROBE)
            .collect()
    }

    fn is_open(&self, cx: &mut TestAppContext) -> bool {
        exists(cx, self.handle, "csv-place")
    }
}

fn answer(cx: &mut TestAppContext, path: &Path) {
    let path = path.to_owned();
    cx.simulate_path_prompt_response(move |_| Some(vec![path]));
    cx.run_until_parked();
}

/// 짐작한 대로 열을 잇고, 넣은 뒤 행 수를 알린다. 열 순서가 달라도 이름으로 잇는다.
#[gpui_kit::test]
fn file_goes_into_the_table(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(
        cx,
        "name;born;id\r\nkim;2001-02-03;1\r\n\"O'Hara; J\";;2\r\n",
    );

    assert_eq!(
        screen.shown(cx, "csv-place").as_deref(),
        Some("로컬 PG · public.people")
    );
    assert_eq!(
        screen.shown(cx, "csv-file").as_deref(),
        Some("people.csv (48 B)")
    );
    assert_eq!(screen.fields(cx), ["id", "name", "born"]);
    assert_eq!(screen.samples(cx, 0), ["1", "2"]);
    assert_eq!(screen.samples(cx, 1), ["kim", "O'Hara; J"]);
    assert_eq!(screen.samples(cx, 2), ["2001-02-03", "NULL"]);
    assert_eq!(
        screen.notes(cx),
        ["한 행이라도 넣지 못하면 모두 되돌립니다"]
    );
    assert_eq!(screen.sent(), [] as [String; 0]);

    screen.start(cx);
    assert_eq!(screen.end(cx), "2행을 넣었습니다");
    assert_eq!(
        screen.sent(),
        [
            "BEGIN".to_owned(),
            "SAVEPOINT dadb_part".to_owned(),
            format!("{HEAD}(1,'kim','2001-02-03'), (2,'O''Hara; J',NULL)"),
            "RELEASE SAVEPOINT dadb_part".to_owned(),
            "COMMIT".to_owned(),
        ]
    );
    click(cx, screen.handle, "transfer-close");
    settle(cx, |cx| !screen.is_open(cx));
}

/// 연 테이블이 운영 연결이면 창에 표시한다. 읽기 전용 연결과 뷰에서는 가져올 수 없다.
#[gpui_kit::test]
fn only_writable_tables_take_files(cx: &mut TestAppContext) {
    let screen = open(cx);
    let (people, adults) = (screen.row(cx, "people"), screen.row(cx, "adults"));
    assert!(menu_texts(cx, screen.handle, people).contains(&MENU.to_owned()));
    assert!(!menu_texts(cx, screen.handle, adults).contains(&MENU.to_owned()));

    let (handle, view, state, _fx) = open_main_view(cx);
    set_catalog(&state, people_table());
    add_marked_connection(cx, handle, &view, "운영", true, true);
    connect_item(cx, handle, &view, &state, 0);
    expand(cx, handle, &view);
    let people = tree_node(cx, &view, &["public", "people"]) as usize;
    menu_named(cx, handle, ("tree-node", people), MENU);
    assert!(!cx.did_prompt_for_paths());
}

/// 운영 연결임을 창에 보인다.
#[gpui_kit::test]
fn production_is_marked(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, people_table());
    add_marked_connection(cx, handle, &view, "운영 PG", true, false);
    connect_item(cx, handle, &view, &state, 0);
    expand(cx, handle, &view);
    let screen = Screen {
        handle,
        view,
        state,
        files: tempfile::tempdir().unwrap(),
        _fixture: fixture,
    };
    screen.preview(cx, "id,name\n1,a\n");
    assert_eq!(screen.shown(cx, "csv-production").as_deref(), Some("운영"));
}

/// 칸을 바꿔 잇거나 빼면 앞줄의 값과 알림이 따라 바뀐다. 읽지 못하는 값이 있어도 까닭을 보일 뿐 막지 않는다.
#[gpui_kit::test]
fn fields_can_be_matched_by_hand(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(cx, "번호,이름,생일\n1,kim,2001-02-03\n두울,lee,-\n");
    // 이름이 하나도 맞지 않으면 잇지 않고 고르게 한다.
    assert_eq!(screen.fields(cx), ["넣지 않음"; 3]);
    assert_eq!(
        screen.notes(cx)[0],
        "파일에 테이블의 열과 이름이 같은 칸이 없습니다. 열마다 넣을 칸을 고르세요"
    );
    assert!(disabled(cx, screen.handle, "transfer-start"));

    screen.pick_field(cx, 0, 1);
    screen.pick_field(cx, 1, 2);
    screen.pick_field(cx, 2, 3);
    assert_eq!(screen.fields(cx), ["번호", "이름", "생일"]);
    assert_eq!(screen.samples(cx, 0), ["1", "두울"]);

    screen.pick_field(cx, 1, 0);
    assert_eq!(screen.fields(cx), ["번호", "넣지 않음", "생일"]);
    assert_eq!(screen.samples(cx, 1), [] as [String; 0]);
    assert_eq!(
        screen.notes(cx)[0],
        "값이 필요한데 넣을 칸을 고르지 않은 열: name"
    );

    screen.pick_field(cx, 1, 1);
    assert_eq!(screen.fields(cx), ["번호", "번호", "생일"]);
    assert_eq!(screen.samples(cx, 1), ["1", "두울"]);
    assert_eq!(screen.notes(cx).len(), 1);

    screen.start(cx);
    assert!(
        screen.end(cx).starts_with("3번째 줄: "),
        "{}",
        screen.end(cx)
    );
    assert!(screen.end(cx).ends_with("테이블은 그대로입니다"));
    assert_eq!(screen.sent().last().map(String::as_str), Some("ROLLBACK"));
}

/// 머리글이 없는 파일은 첫 줄도 넣고, `첫 줄은 열 이름`을 켜면 그 줄을 뺀다.
#[gpui_kit::test]
fn first_line_can_be_data(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(cx, "1,kim,2001-02-03\n2,lee,2002-03-04\n");
    assert_eq!(screen.fields(cx), ["1번째 칸", "2번째 칸", "3번째 칸"]);
    assert_eq!(screen.samples(cx, 0), ["1", "2"]);

    click(cx, screen.handle, "csv-header");
    assert_eq!(screen.fields(cx), ["넣지 않음"; 3]);
    screen.pick_field(cx, 0, 1);
    assert_eq!(screen.fields(cx)[0], "1");
    assert_eq!(screen.samples(cx, 0), ["2"]);

    click(cx, screen.handle, "csv-header");
    screen.start(cx);
    assert_eq!(screen.end(cx), "2행을 넣었습니다");
    assert_eq!(
        screen.sent()[2],
        format!("{HEAD}(1,'kim','2001-02-03'), (2,'lee','2002-03-04')")
    );
}

/// CP949 파일을 알아보고, 인코딩을 바꾸면 다시 읽는다. NULL로 읽을 내용도 바로 반영한다.
#[gpui_kit::test]
fn reading_choices_change_the_preview(cx: &mut TestAppContext) {
    let screen = open(cx);
    // `id,name` 다음 줄에 `1,가`와 `2,-`.
    screen.preview(cx, b"id,name\n1,\xb0\xa1\n2,-\n");
    assert_eq!(screen.samples(cx, 1), ["가", "-"]);
    assert_eq!(screen.fields(cx), ["id", "name", "넣지 않음"]);

    click(cx, screen.handle, "csv-null");
    type_keys(cx, screen.handle, "-");
    assert_eq!(screen.samples(cx, 1), ["가", "NULL"]);

    // 한글 입력을 확정하는 Enter가 시작하지 않는다.
    press(cx, screen.handle, "enter");
    let_settle(cx);
    assert!(exists(cx, screen.handle, "transfer-start"));
    assert_eq!(screen.sent(), [] as [String; 0]);

    // CP949의 위 항목은 UTF-8이다.
    click(cx, screen.handle, "csv-encoding");
    press(cx, screen.handle, "up");
    press(cx, screen.handle, "enter");
    assert_eq!(screen.samples(cx, 1), ["\u{fffd}\u{fffd}", "NULL"]);
    screen.start(cx);
    assert!(
        screen
            .end(cx)
            .starts_with("2번째 줄: UTF-8 인코딩으로 읽을 수 없는 글자가 있습니다"),
        "{}",
        screen.end(cx)
    );
}

/// 서버가 거절한 행의 줄을 알리고 모두 되돌린다. 파일을 고친 뒤 `다시 설정`으로 이어서 넣는다.
#[gpui_kit::test]
fn refused_line_is_told_and_can_be_fixed(cx: &mut TestAppContext) {
    let screen = open(cx);
    *screen.state.refused_insert.lock().unwrap() =
        Some(("(2,".to_owned(), TransactionStatus::Failed));
    screen.preview(cx, "id,name\n1,a\n2,b\n3,c\n");
    screen.start(cx);
    let end = screen.end(cx);
    assert!(end.starts_with("3번째 줄을 넣지 못했습니다: "), "{end}");
    assert!(
        end.ends_with("넣은 행을 모두 되돌렸습니다. 테이블은 그대로입니다"),
        "{end}"
    );

    screen.file("people.csv", "id,name\n1,a\n4,b\n");
    click(cx, screen.handle, "transfer-again");
    wait_shown(cx, screen.handle, "transfer-start");
    assert_eq!(screen.samples(cx, 0), ["1", "4"]);
    screen.start(cx);
    assert_eq!(screen.end(cx), "2행을 넣었습니다");
}

/// 미리 본 뒤에 바뀐 파일은 넣지 않는다.
#[gpui_kit::test]
fn changed_file_is_not_imported(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(cx, "id,name\n1,a\n");
    screen.file("people.csv", "name,id\nb,2\nc,3\n");
    screen.start(cx);
    let end = screen.end(cx);
    assert!(end.starts_with("미리 본 뒤에 파일이 바뀌었습니다"), "{end}");
    assert!(!screen.sent().iter().any(|sql| sql.starts_with("INSERT")));
}

/// 넣는 동안에는 Esc가 창을 닫지 않고 취소한다. 그동안 그 연결로 실행하지 못한다.
#[gpui_kit::test]
fn escape_cancels_and_waits_for_the_undo(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen
        .state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    screen.preview(cx, "id,name\n1,a\n");
    screen.start(cx);
    settle(cx, |_| {
        screen
            .sent()
            .last()
            .is_some_and(|sql| sql.starts_with("INSERT"))
    });
    assert_eq!(
        screen.shown(cx, "transfer-running").as_deref(),
        Some("0행을 넣었습니다")
    );

    let free = screen.view.update(cx, |view, cx| {
        let tab = view.workspace.read(cx).active_key();
        view.free_to_run(tab, view.lives[0].key, cx)
    });
    assert!(!free);
    assert_eq!(
        shown(cx, screen.handle, "result-notice").as_deref(),
        Some("이 연결에서 CSV를 가져오는 중입니다. 끝난 뒤 다시 하세요")
    );

    press(cx, screen.handle, "escape");
    assert_eq!(
        screen.end(cx),
        "취소했습니다. 넣은 행을 모두 되돌렸습니다. 테이블은 그대로입니다"
    );
    assert_eq!(screen.sent().last().map(String::as_str), Some("ROLLBACK"));
    press(cx, screen.handle, "escape");
    settle(cx, |cx| !screen.is_open(cx));
}

/// 넣는 동안 연결을 끊으면 답을 기다리지 않고 끝난 것을 알린다.
#[gpui_kit::test]
fn lost_connection_ends_the_import(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen
        .state
        .write_results
        .lock()
        .unwrap()
        .push_back(FakeWrite::Wait);
    screen.preview(cx, "id,name\n1,a\n");
    screen.start(cx);
    settle(cx, |_| {
        screen
            .sent()
            .last()
            .is_some_and(|sql| sql.starts_with("INSERT"))
    });
    let key = cx.update(|cx| {
        let view = screen.view.read(cx);
        view.lives[0].key
    });
    let work = cx.update(|cx| screen.view.read(cx).losing_work(key, cx));
    assert!(work.is_some());

    screen.view.update(cx, |view, cx| {
        view.lose_session(key, ConnectionStatus::Disconnected, cx);
    });
    assert_eq!(
        screen.end(cx),
        "연결이 끊겨 넣은 행이 저장됐는지 알 수 없습니다. 다시 연결해 테이블을 확인하세요"
    );

    // 끊긴 연결로는 다시 시작하지 않는다.
    click(cx, screen.handle, "transfer-again");
    wait_shown(cx, screen.handle, "transfer-start");
    screen.start(cx);
    assert_eq!(
        screen.shown(cx, "transfer-problem").as_deref(),
        Some("창을 연 뒤에 연결이 끊겼거나 바뀌었습니다. 창을 닫고 다시 여세요")
    );
}

/// 더 받을 행이 남은 결과는 시작할 때 닫고, 받은 행은 남긴다.
#[gpui_kit::test]
fn open_result_is_closed_first(cx: &mut TestAppContext) {
    let screen = open(cx);
    run_sql(cx, screen.handle, &screen.view, "SELECT fake rows 5000");
    settle(cx, |cx| {
        matches!(
            query_state(cx, &screen.view),
            QueryState::Streaming {
                fetching: false,
                ..
            }
        )
    });
    screen.preview(cx, "id,name\n1,a\n");
    assert!(
        screen
            .notes(cx)
            .contains(&"시작하면 열려 있는 결과를 닫습니다. 받은 행은 남습니다".to_owned())
    );
    screen.start(cx);
    assert_eq!(screen.end(cx), "1행을 넣었습니다");
    assert_eq!(
        shown(cx, screen.handle, "result-notice").as_deref(),
        Some("CSV를 가져오느라 열려 있던 결과를 닫았습니다. 받은 행은 남습니다")
    );
}

/// 에디터에서 `USE`로 DB를 바꿨으면 트리에서 고른 테이블이 아니라 다른 DB의 같은 이름에 넣게 되므로 시작하지 않는다.
#[gpui_kit::test]
fn editor_in_another_database_is_refused(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, people_table());
    *state.databases.lock().unwrap() = ["postgres", "sales"].map(String::from).to_vec();
    connect_with(cx, handle, &view, &state, "pw");
    let current = state.connect_databases.lock().unwrap()[0].clone();
    expand(cx, handle, &view);
    let screen = Screen {
        handle,
        view,
        state,
        files: tempfile::tempdir().unwrap(),
        _fixture: fixture,
    };
    run_sql(cx, handle, &screen.view, "use sales");
    screen.preview(cx, "id,name\n1,a\n");
    screen.start(cx);
    assert_eq!(
        screen.shown(cx, "transfer-problem").as_deref(),
        Some(
            "에디터가 USE로 트리와 다른 데이터베이스를 쓰고 있습니다. 원래 데이터베이스로 돌아온 뒤 시작하세요"
        )
    );
    let inserts = |screen: &Screen| {
        let sent = executed(&screen.state);
        sent.iter().filter(|sql| sql.starts_with(HEAD)).count()
    };
    assert_eq!(inserts(&screen), 0);

    click(cx, handle, "transfer-cancel");
    run_sql(cx, handle, &screen.view, &format!("use {current}"));
    screen.preview(cx, "id,name\n1,a\n");
    screen.start(cx);
    assert_eq!(screen.end(cx), "1행을 넣었습니다");
}

/// 수동 커밋이면 넣은 행이 트랜잭션에 남는다고 알린다.
#[gpui_kit::test]
fn manual_commit_keeps_the_transaction_open(cx: &mut TestAppContext) {
    let (handle, view, state, fixture) = open_main_view(cx);
    set_catalog(&state, people_table());
    save_with(cx, &view, CommitMode::Manual, AccessMode::ReadWrite);
    connect_with(cx, handle, &view, &state, "pw");
    expand(cx, handle, &view);
    let screen = Screen {
        handle,
        view,
        state,
        files: tempfile::tempdir().unwrap(),
        _fixture: fixture,
    };
    screen.preview(cx, "id,name\n1,a\n");
    assert!(
        screen
            .notes(cx)
            .contains(&"넣은 행은 커밋할 때까지 트랜잭션에 남습니다".to_owned())
    );
    screen.start(cx);
    assert_eq!(
        screen.end(cx),
        "1행을 넣었습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다"
    );
    assert!(!screen.sent().contains(&"COMMIT".to_owned()));
}

/// 자동 번호 열을 이으면 파일의 번호를 쓰고, 잇지 않으면 서버가 매긴다.
#[gpui_kit::test]
fn numbers_come_from_the_file_or_the_server(cx: &mut TestAppContext) {
    let always = ColumnSource::Identity(IdentityKind::Always);
    let screen = open_with(cx, people(None, Some(always)));
    screen.preview(cx, "id,name\n7,a\n");
    screen.start(cx);
    assert_eq!(screen.end(cx), "1행을 넣었습니다");
    assert_eq!(
        screen.sent()[2],
        "INSERT INTO public.people (id, name) OVERRIDING SYSTEM VALUE VALUES (7,'a')"
    );
    click(cx, screen.handle, "transfer-close");
    settle(cx, |cx| !screen.is_open(cx));

    screen.preview(cx, "name\nb\n");
    assert_eq!(screen.fields(cx), ["넣지 않음", "name", "넣지 않음"]);
    assert_eq!(screen.notes(cx).len(), 1);
    screen.start(cx);
    assert_eq!(screen.end(cx), "1행을 넣었습니다");
    assert!(
        screen
            .sent()
            .contains(&"INSERT INTO public.people (name) VALUES ('b')".to_owned())
    );
}

/// 빈 파일은 시작할 수 없다. `다른 파일…`로 바꾸면 다시 짐작한다.
#[gpui_kit::test]
fn another_file_is_read_anew(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.preview(cx, "");
    assert_eq!(screen.notes(cx)[0], "파일이 비어 있습니다");
    assert!(disabled(cx, screen.handle, "transfer-start"));

    let other = screen.file("other.tsv", "born\tid\tname\n\t1\ta,b\n");
    click(cx, screen.handle, "csv-pick");
    answer(cx, &other);
    settle(cx, |cx| !disabled(cx, screen.handle, "transfer-start"));
    assert_eq!(screen.fields(cx), ["id", "name", "born"]);
    assert_eq!(screen.samples(cx, 1), ["a,b"]);

    // 열지 못하면 까닭을 보이고 앞의 파일을 남긴다.
    click(cx, screen.handle, "csv-pick");
    answer(cx, &screen.files.path().join("없음.csv"));
    wait_shown(cx, screen.handle, "transfer-problem");
    assert_eq!(
        screen.shown(cx, "csv-file").as_deref(),
        Some("other.tsv (20 B)")
    );
}

/// 열을 읽는 중에 닫으면 조회를 거두고, 읽지 못하면 까닭을 보인다.
#[gpui_kit::test]
fn columns_are_asked_only_while_open(cx: &mut TestAppContext) {
    let screen = open(cx);
    let path = screen.file("people.csv", "id,name\n1,a\n");
    screen
        .state
        .hold_catalog_calls
        .store(true, Ordering::SeqCst);
    screen.choose(cx, &path);
    wait_shown(cx, screen.handle, "transfer-columns-state");
    assert_eq!(
        screen.shown(cx, "transfer-columns-state").as_deref(),
        Some("테이블의 열을 읽는 중입니다…")
    );
    assert!(disabled(cx, screen.handle, "transfer-start"));
    press(cx, screen.handle, "escape");
    settle(cx, |cx| !screen.is_open(cx));
    settle(cx, |_| {
        screen.state.catalog_cancels.load(Ordering::SeqCst) == 1
    });
    screen.state.release_catalog_calls();

    screen
        .state
        .fail_catalog_calls
        .lock()
        .unwrap()
        .push("probe:public.people".into());
    screen.choose(cx, &path);
    settle(cx, |cx| {
        screen
            .shown(cx, "transfer-columns-state")
            .is_some_and(|text| !text.ends_with('…'))
    });
    assert!(disabled(cx, screen.handle, "transfer-start"));
}

/// 읽을 수 없는 파일은 창을 열지 않고 알린다.
#[gpui_kit::test]
fn unreadable_file_is_told(cx: &mut TestAppContext) {
    let screen = open(cx);
    screen.choose(cx, &screen.files.path().join("없음.csv"));
    wait_shown(cx, screen.handle, "csv-unreadable");
    assert!(!screen.is_open(cx));
}
