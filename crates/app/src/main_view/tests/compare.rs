//! 구조 비교(#174): 메뉴에서 열기, 대상 고르기, 다른 곳 보기, DDL 열기와 복사, 취소와 실패, 연결 끊김, 다른 도구 탭과 함께 쓰기.

use std::sync::atomic::Ordering;

use dadb_core::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, CommitMode, Nullability, OutlinedColumn,
    OutlinedPart, OutlinedRelation, PartKind, RelationInfo, RelationKind, SchemaInfo,
    SchemaOutline, SqlDialect,
};
use gpui_kit::TestAppContext;

use super::alter::Screen;
use super::copy::{choose, chosen};
use super::multi::click_tab;
use super::tree_gaps::menu_texts;
use super::{
    add_marked_connection, calls, click, clipboard, connect_item, disabled, exists, let_settle,
    menu_named, press, set_catalog, settle, shown, wait_gone, wait_shown, wait_tree,
};
use crate::fake_driver::FakeCatalog;
use crate::test_window::cell_id;

const MENU: &str = "구조 비교…";

fn relation(name: &str, kind: RelationKind, columns: &[(&str, &str)]) -> OutlinedRelation {
    let info = RelationInfo {
        name: name.into(),
        kind,
    };
    let mut relation = OutlinedRelation::bare(info);
    relation.columns = columns
        .iter()
        .map(|&(name, type_name)| outlined(name, type_name))
        .collect();
    relation
}

fn outlined(name: &str, type_name: &str) -> OutlinedColumn {
    OutlinedColumn {
        detail: ColumnDetail {
            meta: ColumnMeta {
                name: name.into(),
                type_name: type_name.into(),
                nullability: Nullability::Nullable,
                key: ColumnKey::Plain,
                fill: ColumnFill::Client,
            },
            source: None,
            comment: None,
        },
        collation: None,
        extra: None,
    }
}

fn unique(name: &str) -> OutlinedPart {
    OutlinedPart {
        kind: PartKind::Unique,
        name: Some(name.into()),
        text: "UNIQUE (id)".into(),
    }
}

/// `public`에는 `logs`, `orders`, `users`와 뷰 `active`, `staging`에는 `orders`, `people`, `users`와 `active`가 있다. `orders`는
/// 열과 고유 제약의 이름이, `users`는 고유 제약의 이름만, `active`는 본문이 다르다.
fn catalog() -> FakeCatalog {
    let mut catalog = FakeCatalog {
        schemas: ["broken", "public", "staging"]
            .map(|name| SchemaInfo { name: name.into() })
            .to_vec(),
        ..FakeCatalog::default()
    };
    let table = RelationKind::Table;
    let mut orders = relation("orders", table, &[("id", "int"), ("total", "int")]);
    orders.parts.push(unique("orders_one"));
    let mut users = relation("users", table, &[("id", "int")]);
    users.parts.push(unique("users_one"));
    let mut active = relation("active", RelationKind::View, &[("id", "int")]);
    active.definition = Some("SELECT id\nFROM users\nWHERE active".into());
    let logs = relation("logs", table, &[("id", "int")]);
    let public = vec![active.clone(), logs, orders.clone(), users.clone()];

    active.definition = Some("SELECT id\nFROM users\nWHERE NOT gone".into());
    orders.columns = vec![outlined("id", "int"), outlined("total", "numeric")];
    orders.parts = vec![unique("orders_two")];
    users.parts = vec![unique("users_two")];
    let people = relation("people", table, &[("id", "int")]);
    let staging = vec![active, orders, people, users];

    for (schema, relations) in [("public", public), ("staging", staging)] {
        let names: Vec<(&str, RelationKind)> = relations
            .iter()
            .map(|relation| (&*relation.name, relation.kind))
            .collect();
        catalog.set_relations(schema, &names);
        let outline = SchemaOutline {
            relations: relations.clone(),
            collation: None,
        };
        catalog.outlines.insert(schema.to_owned(), outline);
    }
    catalog
}

impl Screen {
    fn schemas(cx: &mut TestAppContext) -> Self {
        Self::open(cx, SqlDialect::Postgres, CommitMode::Auto, catalog())
    }

    /// `public`의 비교를 연다.
    fn compare(&self, cx: &mut TestAppContext) {
        let public = self.row(cx, &["public"]);
        menu_named(cx, self.handle, public, MENU);
        wait_shown(cx, self.handle, "compare-base");
    }

    /// 목록을 읽고 나면 `name`을 고른다.
    fn pick_target(&self, cx: &mut TestAppContext, id: &'static str, name: &str) {
        settle(cx, |cx| !disabled(cx, self.handle, id));
        choose(cx, self.handle, id, name);
    }

    fn start_compare(&self, cx: &mut TestAppContext) {
        settle(cx, |cx| !disabled(cx, self.handle, "compare-start"));
        click(cx, self.handle, "compare-start");
        cx.run_until_parked();
    }

    /// `public`과 `staging`을 비교한다.
    fn compared(cx: &mut TestAppContext) -> Self {
        let screen = Self::schemas(cx);
        screen.compare(cx);
        screen.pick_target(cx, "compare-schema", "staging");
        screen.start_compare(cx);
        wait_shown(cx, screen.handle, "compare-summary");
        screen
    }

    /// 표의 머리글과 줄. 표가 없으면 비어 있다.
    fn differences(&self, cx: &mut TestAppContext) -> (Vec<String>, Vec<Vec<String>>) {
        cx.update(|cx| {
            let view = self.view.read(cx).shown_compare(cx)?;
            view.read(cx).dump(cx)
        })
        .unwrap_or_default()
    }

    fn hint(&self, cx: &mut TestAppContext) -> Option<String> {
        self.shown(cx, "compare-hint")
    }
}

/// 두 스키마를 저마다 한 번의 조회로 읽어, 한쪽에만 있는 것과 다른 것을 보인다. 이름만 다른 제약은 켜야 보인다.
#[gpui_kit::test]
fn schemas_are_compared(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    screen.compare(cx);
    assert_eq!(
        screen.shown(cx, "compare-base").as_deref(),
        Some("로컬 PG · public")
    );
    // 다른 연결이 없으면 같은 연결이 대상이다. 자기 자신인 스키마는 고르지 않는다.
    settle(cx, |cx| !disabled(cx, screen.handle, "compare-schema"));
    assert_eq!(
        chosen(cx, screen.handle, "compare-place").as_deref(),
        Some("로컬 PG")
    );
    assert!(disabled(cx, screen.handle, "compare-start"));
    assert_eq!(screen.hint(cx).as_deref(), Some("비교할 스키마를 고르세요"));
    assert!(!exists(cx, screen.handle, "compare-relation"));

    screen.pick_target(cx, "compare-schema", "staging");
    assert_eq!(screen.hint(cx), None);
    assert_eq!(calls(&screen.state, "outline:public"), 0);
    screen.start_compare(cx);
    wait_shown(cx, screen.handle, "compare-summary");
    for schema in ["outline:public", "outline:staging"] {
        assert_eq!(calls(&screen.state, schema), 1, "{schema}");
    }
    assert_eq!(
        screen.shown(cx, "compare-summary").as_deref(),
        Some("같음 1 · 다름 2 · 기준에만 1 · 대상에만 1")
    );
    let (head, rows) = screen.differences(cx);
    assert_eq!(
        head,
        [
            "다른 곳",
            "기준: 로컬 PG · public",
            "대상: 로컬 PG · staging"
        ]
    );
    assert_eq!(
        rows,
        [
            ["뷰 active (다른 곳 1개)", "", ""],
            ["정의", "… WHERE active", "… WHERE NOT gone"],
            ["테이블 logs", "있음", "없음"],
            ["테이블 orders (다른 곳 1개)", "", ""],
            ["열 total · 타입", "int", "numeric"],
            ["테이블 people", "없음", "있음"],
        ]
    );

    click(cx, screen.handle, "compare-names");
    cx.run_until_parked();
    let (_, rows) = screen.differences(cx);
    assert_eq!(rows.len(), 9);
    assert_eq!(
        rows[5],
        ["고유 제약 orders_one · 이름", "orders_one", "orders_two"]
    );
    assert_eq!(rows[7], ["테이블 users (다른 곳 1개)", "", ""]);
    assert_eq!(
        screen.shown(cx, "compare-summary").as_deref(),
        Some("같음 0 · 다름 3 · 기준에만 1 · 대상에만 1")
    );
}

/// 고른 줄의 값을 줄이지 않고 보이고, 두 쪽의 DDL을 연다. 결과는 글로 복사한다.
#[gpui_kit::test]
fn differences_are_opened_and_copied(cx: &mut TestAppContext) {
    let screen = Screen::compared(cx);
    let handle = screen.handle;
    // 처음에는 첫 줄이 골라져 있다.
    assert_eq!(
        screen.shown(cx, "compare-detail").as_deref(),
        Some("뷰 active")
    );
    click(cx, handle, cell_id(1, 0));
    assert_eq!(
        screen.shown(cx, "compare-detail").as_deref(),
        Some("뷰 active · 정의")
    );
    assert_eq!(
        screen.shown(cx, "compare-value-target").as_deref(),
        Some("SELECT id\nFROM users\nWHERE NOT gone")
    );
    click(cx, handle, "compare-ddl-target");
    wait_shown(cx, handle, "object-title");
    assert_eq!(
        screen.shown(cx, "object-title").as_deref(),
        Some("뷰 staging.active")
    );

    // 기준에만 있는 테이블은 대상의 DDL이 없다.
    click(cx, handle, cell_id(2, 0));
    assert!(!disabled(cx, handle, "compare-ddl-base"));
    assert!(disabled(cx, handle, "compare-ddl-target"));
    menu_named(cx, handle, cell_id(2, 0), "기준의 DDL 보기");
    settle(cx, |cx| {
        shown(cx, handle, "object-title").as_deref() == Some("테이블 public.logs")
    });
    menu_named(cx, handle, cell_id(5, 0), "이름 복사");
    assert_eq!(clipboard(cx).as_deref(), Some("people"));

    click(cx, handle, "compare-copy");
    let text = clipboard(cx).unwrap();
    assert!(
        text.starts_with("구조 비교\n기준: 로컬 PG · public\n대상: 로컬 PG · staging\n"),
        "{text}"
    );
    assert!(
        text.contains("\norders\n  열 total · 타입\n    기준: int\n    대상: numeric\n"),
        "{text}"
    );
    assert!(!text.contains("orders_one"), "{text}");
}

/// 테이블에서 열면 테이블 하나씩 비교한다. 이름이 달라도 된다. 같은 테이블은 고를 수 없다.
#[gpui_kit::test]
fn two_relations_are_compared(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    let handle = screen.handle;
    screen.choose(cx, "users", MENU);
    wait_shown(cx, handle, "compare-relation");
    // 이름이 같은 스키마는 고르지만, 자기 자신인 테이블은 고르지 않는다.
    settle(cx, |cx| !disabled(cx, handle, "compare-relation"));
    assert_eq!(
        chosen(cx, handle, "compare-schema").as_deref(),
        Some("public")
    );
    screen.pick_target(cx, "compare-relation", "users");
    assert!(disabled(cx, handle, "compare-start"));
    assert_eq!(
        screen.hint(cx).as_deref(),
        Some("기준과 같은 테이블입니다. 다른 테이블을 고르세요")
    );

    screen.pick_target(cx, "compare-relation", "orders");
    screen.start_compare(cx);
    wait_shown(cx, handle, "compare-summary");
    assert_eq!(calls(&screen.state, "outline:public.users"), 1);
    assert_eq!(calls(&screen.state, "outline:public.orders"), 1);
    let (_, rows) = screen.differences(cx);
    assert_eq!(
        rows,
        [
            ["테이블 users (다른 곳 1개)", "", ""],
            ["열 total", "없음", "int"],
        ]
    );

    // 대상을 바꾸면 앞의 결과는 사라진다. 다른 스키마의 같은 이름은 저절로 고른다.
    screen.pick_target(cx, "compare-schema", "staging");
    assert!(!exists(cx, handle, "compare-summary"));
    settle(cx, |cx| {
        !disabled(cx, handle, "compare-relation")
            && chosen(cx, handle, "compare-relation").as_deref() == Some("orders")
    });
    screen.pick_target(cx, "compare-relation", "users");
    screen.start_compare(cx);
    wait_shown(cx, handle, "compare-same");
    assert_eq!(
        screen.shown(cx, "compare-summary").as_deref(),
        Some("같음 1 · 다름 0 · 기준에만 0 · 대상에만 0")
    );
}

/// 다른 연결이 하나면 그것과 이름이 같은 스키마를 저절로 고른다. 비교는 단추를 눌러야 시작한다. 대상이 운영 연결이면 띠를 둔다.
#[gpui_kit::test]
fn other_connection_is_offered(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    let (handle, view) = (screen.handle, &screen.view);
    add_marked_connection(cx, handle, view, "운영 PG", true, false);
    press(cx, handle, "ctrl-t");
    connect_item(cx, handle, view, &screen.state, 1);
    click_tab(cx, handle, 0);
    assert!(!exists(cx, handle, "prod-band"));

    screen.compare(cx);
    settle(cx, |cx| !disabled(cx, handle, "compare-start"));
    for (id, name) in [("compare-place", "운영 PG"), ("compare-schema", "public")] {
        assert_eq!(chosen(cx, handle, id).as_deref(), Some(name), "{id}");
    }
    assert!(exists(cx, handle, "prod-band"));
    assert_eq!(calls(&screen.state, "outline:public"), 0);
    screen.start_compare(cx);
    wait_shown(cx, handle, "compare-same");
    assert_eq!(calls(&screen.state, "outline:public"), 2);

    // 같은 연결로 바꾸면 띠가 없어진다.
    screen.pick_target(cx, "compare-place", "로컬 PG");
    assert!(!exists(cx, handle, "prod-band"));
}

/// 대상이 먼저 답해도 기준과 뒤바뀌지 않는다. 조회 번호는 연결마다 따로 매겨 두 쪽이 같을 수 있다.
#[gpui_kit::test]
fn target_may_answer_first(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    let (handle, view) = (screen.handle, &screen.view);
    add_marked_connection(cx, handle, view, "다른 PG", false, false);
    press(cx, handle, "ctrl-t");
    connect_item(cx, handle, view, &screen.state, 1);
    wait_tree(cx, handle, view);
    screen.compare(cx);
    screen.pick_target(cx, "compare-schema", "staging");
    let held = &screen.state.held_catalog_calls;
    held.lock().unwrap().push("outline:public".into());
    screen.start_compare(cx);
    settle(cx, |_| calls(&screen.state, "outline:staging") == 1);
    let_settle(cx);
    assert!(exists(cx, handle, "compare-reading"));
    screen.state.release_catalog_calls();
    wait_shown(cx, handle, "compare-summary");
    assert_eq!(
        screen.shown(cx, "compare-summary").as_deref(),
        Some("같음 1 · 다름 2 · 기준에만 1 · 대상에만 1")
    );
    let (_, rows) = screen.differences(cx);
    assert!(rows.contains(&["테이블 logs", "있음", "없음"].map(String::from).to_vec()));
}

/// 읽는 동안 취소하거나 탭을 닫으면 조회를 거둔다.
#[gpui_kit::test]
fn reading_is_withdrawn(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    let handle = screen.handle;
    let cancels = || screen.state.catalog_cancels.load(Ordering::SeqCst);
    let stuck = &screen.state.stuck_catalog_calls;
    stuck.lock().unwrap().push("outline:public".into());
    screen.compare(cx);
    screen.pick_target(cx, "compare-schema", "staging");
    screen.start_compare(cx);
    wait_shown(cx, handle, "compare-reading");
    settle(cx, |_| calls(&screen.state, "outline:public") == 1);
    click(cx, handle, "compare-cancel");
    settle(cx, |_| cancels() == 1);
    wait_gone(cx, handle, "compare-reading");
    // 기다리던 다른 쪽은 묻지 않는다.
    assert_eq!(calls(&screen.state, "outline:staging"), 0);

    screen.start_compare(cx);
    settle(cx, |_| calls(&screen.state, "outline:public") == 2);
    click(cx, handle, "compare-close");
    settle(cx, |_| cancels() == 2);
    assert!(!exists(cx, handle, "compare"));
}

/// 읽지 못하면 어느 쪽인지와 까닭을 보인다. 그대로 다시 비교할 수 있다.
#[gpui_kit::test]
fn failure_names_the_side(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    let handle = screen.handle;
    screen.compare(cx);
    screen.pick_target(cx, "compare-schema", "broken");
    screen.start_compare(cx);
    wait_shown(cx, handle, "compare-failed");
    let text = screen.shown(cx, "compare-failed").unwrap();
    assert!(
        text.starts_with("로컬 PG · broken의 구조를 읽지 못했습니다: ")
            && text.contains("permission denied"),
        "{text}"
    );
    screen.pick_target(cx, "compare-schema", "staging");
    assert!(!exists(cx, handle, "compare-failed"));
    screen.start_compare(cx);
    wait_shown(cx, handle, "compare-summary");
}

/// 고른 뒤 삭제된 테이블을 같다거나 모두 다르다고 하지 않는다.
#[gpui_kit::test]
fn missing_relation_is_told(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    screen.choose(cx, "users", MENU);
    screen.pick_target(cx, "compare-relation", "orders");
    let mut left = catalog();
    let public = left.outlines.get_mut("public").unwrap();
    public
        .relations
        .retain(|relation| *relation.name != *"orders");
    set_catalog(&screen.state, left);
    screen.start_compare(cx);
    wait_shown(cx, screen.handle, "compare-failed");
    assert_eq!(
        screen.shown(cx, "compare-failed").as_deref(),
        Some(
            "로컬 PG · public.orders의 구조를 읽지 못했습니다: 이 테이블이나 뷰가 없습니다(삭제됐거나 이름이 \
             바뀌었습니다)"
        )
    );
}

/// 연결을 끊어도 결과는 남는다. 다시 비교하거나 DDL을 열 수는 없다. 다시 연결하면 고르던 대상으로 돌아온다.
#[gpui_kit::test]
fn result_outlives_the_connection(cx: &mut TestAppContext) {
    let screen = Screen::compared(cx);
    let handle = screen.handle;
    let (_, rows) = screen.differences(cx);
    click(cx, handle, ("conn-item", 0usize));
    click(cx, handle, "conn-disconnect");
    settle(cx, |cx| disabled(cx, handle, "compare-start"));
    assert_eq!(
        screen.hint(cx).as_deref(),
        Some("기준 연결이 끊겼습니다. 다시 연결하세요")
    );
    assert_eq!(screen.differences(cx).1, rows);
    assert!(disabled(cx, handle, "compare-ddl-base"));

    connect_item(cx, handle, &screen.view, &screen.state, 0);
    settle(cx, |cx| !disabled(cx, handle, "compare-start"));
    assert_eq!(
        chosen(cx, handle, "compare-schema").as_deref(),
        Some("staging")
    );
    assert_eq!(screen.differences(cx).1, rows);
}

/// 도구마다 탭이 하나다. 다른 기준으로 열면 그 탭에 보이고, 하나를 닫아도 다른 것은 남는다.
#[gpui_kit::test]
fn tools_have_a_tab_each(cx: &mut TestAppContext) {
    let screen = Screen::compared(cx);
    let handle = screen.handle;
    let public = screen.row(cx, &["public"]);
    menu_named(cx, handle, public, "다이어그램 보기");
    wait_shown(cx, handle, "diagram");
    assert!(!exists(cx, handle, "compare"));

    // 편집 탭, 비교, 다이어그램 차례로 돈다.
    press(cx, handle, "ctrl-shift-tab");
    assert!(exists(cx, handle, "compare-summary"));
    press(cx, handle, "ctrl-shift-tab");
    assert!(exists(cx, handle, "tab-connection"));
    press(cx, handle, "ctrl-shift-tab");
    assert!(exists(cx, handle, "diagram"));

    // 앞에 있는 다이어그램은 두고 비교만 닫는다.
    click(cx, handle, "compare-close");
    assert!(exists(cx, handle, "diagram"));
    assert!(!exists(cx, handle, "compare-close"));

    screen.choose(cx, "users", MENU);
    wait_shown(cx, handle, "compare-relation");
    screen.compare(cx);
    assert!(!exists(cx, handle, "compare-relation"));
    press(cx, handle, "ctrl-w");
    assert!(exists(cx, handle, "tab-connection"));
    assert!(exists(cx, handle, "diagram-close"));
}

/// 스키마와 테이블, 뷰의 메뉴에만 있다.
#[gpui_kit::test]
fn menu_is_on_schemas_and_relations(cx: &mut TestAppContext) {
    let screen = Screen::schemas(cx);
    for path in [&["public"][..], &["public", "users"], &["public", "active"]] {
        let row = screen.row(cx, path);
        let labels = menu_texts(cx, screen.handle, row);
        assert!(
            labels.iter().any(|label| label == MENU),
            "{path:?} {labels:?}"
        );
    }
}
