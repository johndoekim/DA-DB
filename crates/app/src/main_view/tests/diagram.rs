//! ER 다이어그램(#173): 메뉴에서 열기, 편집 탭과 오가기, 옮기기·확대·찾기, 테이블 열기, 실패와 끊김, 저장.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use dadb_core::{
    ColumnKey, CommitMode, ConstraintKind, ForeignTarget, GroupParent, Nullability, ObjectDetail,
    ObjectGroup, ObjectInfo, ObjectScope, RelationKind, SqlDialect,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, ElementId, Modifiers, MouseMoveEvent, Pixels, PlatformInput,
    ScrollDelta, ScrollEvent, TestAppContext, TestDispatcher, VisualTestContext, point, px, size,
};

use super::alter::{Screen, expand};
use super::multi::click_tab;
use super::tree_gaps::menu_texts;
use super::{
    add_marked_connection, calls, click, clipboard, connect_item, disabled, editor_text, exists,
    let_settle, menu_named, open_main_view, press, set_catalog, settle, shown, tree_node,
    type_keys, type_sql, wait_gone, wait_shown,
};
use crate::fake_driver::FakeCatalog;

const MENU: &str = "다이어그램 보기";
const CUSTOMERS: usize = 0;
const ITEMS: usize = 1;
const NOTES: usize = 2;
const ORDERS: usize = 3;

/// `orders`는 `customers`를, `items`는 `orders`를 가리킨다. `notes`는 이어지지 않았다.
fn shop() -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog.set_relations(
        "public",
        &[
            ("customers", RelationKind::Table),
            ("items", RelationKind::Table),
            ("notes", RelationKind::Table),
            ("orders", RelationKind::Table),
            ("report", RelationKind::View),
        ],
    );
    catalog.groups.insert(
        GroupParent::Relation(RelationKind::Table),
        &[ObjectGroup::Constraints],
    );
    let id = ("id", "integer", Nullability::NotNull, ColumnKey::Primary);
    let plain = |name| (name, "text", Nullability::Nullable, ColumnKey::Plain);
    catalog.set_columns("public", "customers", &[id, plain("name"), plain("city")]);
    catalog.set_columns("public", "items", &[id, plain("order_id"), plain("title")]);
    catalog.set_columns("public", "notes", &[id, plain("body")]);
    catalog.set_columns("public", "orders", &[id, plain("customer_id")]);
    for (table, column, target) in [
        ("orders", "customer_id", "customers"),
        ("items", "order_id", "orders"),
    ] {
        catalog.set_objects(
            ObjectScope::Relation {
                schema: "public",
                relation: table,
            },
            ObjectGroup::Constraints,
            vec![ObjectInfo {
                name: Some(format!("{table}_fk").into()),
                detail: ObjectDetail::Constraint {
                    kind: ConstraintKind::ForeignKey(ForeignTarget {
                        schema: "public".into(),
                        relation: target.into(),
                        columns: ["id".into()].into(),
                    }),
                    columns: [column.into()].into(),
                },
            }],
        );
    }
    catalog
}

impl Screen {
    fn shop(cx: &mut TestAppContext) -> Self {
        Self::open(cx, SqlDialect::Postgres, CommitMode::Auto, shop())
    }

    /// `public`의 다이어그램을 열고 그림을 기다린다.
    fn diagram(cx: &mut TestAppContext) -> Self {
        let screen = Self::shop(cx);
        screen.open_schema(cx);
        screen.wait_table(cx, ORDERS);
        screen
    }

    fn open_schema(&self, cx: &mut TestAppContext) {
        let public = self.row(cx, &["public"]);
        menu_named(cx, self.handle, public, MENU);
        cx.run_until_parked();
    }

    fn wait_table(&self, cx: &mut TestAppContext, ix: usize) {
        settle(cx, |cx| exists(cx, self.handle, table(ix)));
    }

    fn summary(&self, cx: &mut TestAppContext) -> Option<String> {
        self.shown(cx, "diagram-summary")
    }

    fn percent(&self, cx: &mut TestAppContext) -> Option<String> {
        super::button_label(cx, self.handle, "diagram-percent")
    }

    /// 화면에서 `ix`번째 테이블의 자리.
    fn place(&self, cx: &mut TestAppContext, ix: usize) -> Bounds<Pixels> {
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(table(ix)).bounds()
        })
        .unwrap()
    }

    fn tables(&self, cx: &mut TestAppContext) -> usize {
        (0..10usize)
            .filter(|ix| exists(cx, self.handle, table(*ix)))
            .count()
    }

    /// 보이는 다이어그램의 고른 테이블 이름.
    fn chosen(&self, cx: &mut TestAppContext) -> Option<String> {
        cx.update(|cx| {
            let view = self.view.read(cx).shown_diagram(cx)?;
            view.read(cx).selected_name()
        })
    }

    fn drag(
        &self,
        cx: &mut TestAppContext,
        from: gpui_kit::Point<Pixels>,
        to: gpui_kit::Point<Pixels>,
    ) {
        cx.update_window(self.handle, |_, window, cx| {
            window.drag(from, to, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 그림 가운데에서 휠을 `lines`줄 굴린다.
    fn wheel(&self, cx: &mut TestAppContext, lines: f32, modifiers: Modifiers) {
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            let position = window.find("diagram").bounds().center();
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position,
                    delta: ScrollDelta::Lines(point(0., lines)),
                    modifiers,
                    ..ScrollEvent::default()
                }),
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn title(&self, cx: &mut TestAppContext) -> Option<String> {
        VisualTestContext::from_window(self.handle, cx).window_title()
    }

    fn editor_visible(&self, cx: &mut TestAppContext) -> bool {
        exists(cx, self.handle, "tab-connection")
    }
}

fn table(ix: usize) -> ElementId {
    ("diagram-table", ix).into()
}

/// 스키마의 테이블과 외래 키를 한 번의 조회로 읽어 보인다. 뷰는 넣지 않는다.
#[gpui_kit::test]
fn schema_is_drawn_from_one_query(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    assert_eq!(screen.tables(cx), 4);
    assert_eq!(
        screen.summary(cx).as_deref(),
        Some("테이블 4개 · 외래 키 2개")
    );
    assert_eq!(calls(&screen.state, "map:public"), 1);
    assert_eq!(
        screen.title(cx).as_deref(),
        Some("다이어그램: public - DA-DB")
    );
    assert!(!screen.editor_visible(cx));
    // 외래 키가 가리키는 테이블이 왼쪽이나 오른쪽에 떨어져 있고, 상자는 겹치지 않는다.
    let places: Vec<_> = (0..4).map(|ix| screen.place(cx, ix)).collect();
    for (ix, place) in places.iter().enumerate() {
        for other in &places[ix + 1..] {
            assert!(!place.intersects(other), "{place:?} {other:?}");
        }
    }

    // 뷰에는 다이어그램이 없다.
    let report = screen.row(cx, &["public", "report"]);
    let labels = menu_texts(cx, screen.handle, report);
    assert!(!labels.iter().any(|label| label == MENU), "{labels:?}");
}

/// 테이블에서 열면 바로 이어진 테이블만 보인다. 스키마 전체로 바꿔도 다시 묻지 않는다.
#[gpui_kit::test]
fn table_shows_its_neighbours(cx: &mut TestAppContext) {
    let screen = Screen::shop(cx);
    screen.choose(cx, "customers", MENU);
    settle(cx, |cx| screen.tables(cx) == 2);
    assert_eq!(
        screen.title(cx).as_deref(),
        Some("다이어그램: public.customers - DA-DB")
    );

    click(cx, screen.handle, "diagram-whole");
    settle(cx, |cx| screen.tables(cx) == 4);
    assert!(!exists(cx, screen.handle, "diagram-whole"));

    menu_named(cx, screen.handle, table(ITEMS), "이어진 테이블만 보기");
    settle(cx, |cx| screen.tables(cx) == 2);
    assert_eq!(calls(&screen.state, "map:public"), 1);
}

/// 편집 탭을 고르면 에디터로 돌아가고 다이어그램 탭은 남는다. Ctrl+Tab은 다이어그램까지 돈다.
#[gpui_kit::test]
fn diagram_and_editor_tabs_alternate(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    let moved = screen.place(cx, NOTES);
    screen.drag(
        cx,
        moved.center(),
        moved.center() + point(px(-40.), px(20.)),
    );
    let moved = screen.place(cx, NOTES);

    click_tab(cx, screen.handle, 0);
    assert!(screen.editor_visible(cx));
    assert!(!exists(cx, screen.handle, "diagram"));
    assert_eq!(screen.title(cx).as_deref(), Some("DA-DB"));
    // 포커스도 에디터로 간다.
    type_keys(cx, screen.handle, "SELECT 1");
    assert_eq!(editor_text(cx, &screen.view), "SELECT 1");

    click_tab(cx, screen.handle, 1);
    assert!(!screen.editor_visible(cx));
    // 옮긴 자리가 그대로다.
    assert_eq!(screen.place(cx, NOTES), moved);

    press(cx, screen.handle, "ctrl-tab");
    assert!(screen.editor_visible(cx));
    press(cx, screen.handle, "ctrl-tab");
    assert!(!screen.editor_visible(cx));
    press(cx, screen.handle, "ctrl-shift-tab");
    assert!(screen.editor_visible(cx));
}

/// 새 편집 탭이 앞으로 나오면 다이어그램은 물러난다. 처음 탭으로 돌아와도 에디터가 보인다.
#[gpui_kit::test]
fn new_tab_takes_over(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    press(cx, screen.handle, "ctrl-n");
    assert!(screen.editor_visible(cx));

    click_tab(cx, screen.handle, 0);
    assert!(screen.editor_visible(cx));
    click_tab(cx, screen.handle, 2);
    assert!(!screen.editor_visible(cx));
}

/// 다이어그램을 보는 동안 실행과 저장은 보이지 않는 편집 탭에 닿지 않는다. Ctrl+W는 다이어그램을 닫는다.
#[gpui_kit::test]
fn hidden_editor_does_not_get_commands(cx: &mut TestAppContext) {
    let screen = Screen::shop(cx);
    type_sql(cx, screen.handle, &screen.view, "SELECT 1");
    screen.open_schema(cx);
    screen.wait_table(cx, ORDERS);

    for key in ["ctrl-enter", "alt-x", "ctrl-s"] {
        press(cx, screen.handle, key);
    }
    let_settle(cx);
    assert_eq!(screen.sent(), [] as [String; 0]);
    assert!(!cx.did_prompt_for_new_path());

    press(cx, screen.handle, "ctrl-w");
    assert!(screen.editor_visible(cx));
    assert!(!exists(cx, screen.handle, "diagram-close"));
    assert_eq!(editor_text(cx, &screen.view), "SELECT 1");
}

/// 불러오는 동안 닫으면 서버에 취소를 보낸다.
#[gpui_kit::test]
fn closing_while_loading_cancels(cx: &mut TestAppContext) {
    let screen = Screen::shop(cx);
    let stuck = &screen.state.stuck_catalog_calls;
    stuck.lock().unwrap().push("map:public".into());
    screen.open_schema(cx);
    wait_shown(cx, screen.handle, "diagram-loading");
    settle(cx, |_| calls(&screen.state, "map:public") == 1);

    click(cx, screen.handle, "diagram-close");
    settle(cx, |_| {
        screen.state.catalog_cancels.load(Ordering::SeqCst) == 1
    });
    assert!(screen.editor_visible(cx));
}

/// 읽지 못하면 까닭을 보이고 다시 시도할 수 있다. 그림이 있을 때 새로고침이 실패하면 그림은 남는다.
#[gpui_kit::test]
fn failure_is_told_and_retried(cx: &mut TestAppContext) {
    let screen = Screen::shop(cx);
    let failing = &screen.state.fail_catalog_calls;
    failing.lock().unwrap().push("map:public".into());
    screen.open_schema(cx);
    wait_shown(cx, screen.handle, "diagram-error");
    let text = screen.shown(cx, "diagram-error").unwrap();
    assert!(text.starts_with("구조를 읽지 못했습니다: "), "{text}");

    failing.lock().unwrap().clear();
    click(cx, screen.handle, "diagram-retry");
    screen.wait_table(cx, ORDERS);

    failing.lock().unwrap().push("map:public".into());
    click(cx, screen.handle, "diagram-refresh");
    settle(cx, |cx| {
        screen
            .summary(cx)
            .is_some_and(|text| text.starts_with("구조를 읽지 못했습니다: "))
    });
    assert_eq!(screen.tables(cx), 4);
}

/// 테이블이 없는 스키마는 그렇다고 알린다.
#[gpui_kit::test]
fn empty_schema_is_told(cx: &mut TestAppContext) {
    let mut catalog = FakeCatalog::default();
    catalog.set_relations("public", &[("report", RelationKind::View)]);
    let screen = Screen::open(cx, SqlDialect::Postgres, CommitMode::Auto, catalog);
    screen.open_schema(cx);
    wait_shown(cx, screen.handle, "diagram-empty");
    assert_eq!(
        screen.shown(cx, "diagram-empty").as_deref(),
        Some("이 스키마에는 테이블이 없습니다")
    );
    assert!(disabled(cx, screen.handle, "diagram-save"));
}

/// Ctrl+휠, 단추, 키로 확대하고 줄인다. 맞추기는 처음으로 돌린다.
#[gpui_kit::test]
fn zoom_and_fit(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    let (first, start) = (screen.percent(cx), screen.place(cx, ORDERS));
    assert_eq!(first.as_deref(), Some("100%"));

    let ctrl = cx.update(|cx| Modifiers::secondary_key(cx));
    screen.wheel(cx, -3., ctrl);
    assert_eq!(screen.percent(cx).as_deref(), Some("80%"));
    assert!(screen.place(cx, ORDERS).size.width < start.size.width);
    press(cx, screen.handle, "-");
    assert_eq!(screen.percent(cx).as_deref(), Some("67%"));
    click(cx, screen.handle, "diagram-zoom-in");
    assert_eq!(screen.percent(cx).as_deref(), Some("80%"));
    press(cx, screen.handle, "1");
    assert_eq!(screen.percent(cx).as_deref(), Some("100%"));

    screen.wheel(cx, 2., Modifiers::default());
    press(cx, screen.handle, "left");
    assert_ne!(screen.place(cx, ORDERS), start);
    press(cx, screen.handle, "0");
    assert_eq!(screen.place(cx, ORDERS), start);
}

/// 테이블을 끌면 그것만, 바탕을 끌면 모두 옮긴다. 조금 밀린 것은 옮기지 않는다.
#[gpui_kit::test]
fn dragging_moves_table_or_picture(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    let (orders, items) = (screen.place(cx, ORDERS), screen.place(cx, ITEMS));
    let shift = point(px(30.), px(24.));
    screen.drag(cx, orders.center(), orders.center() + point(px(2.), px(1.)));
    assert_eq!(screen.place(cx, ORDERS), orders);
    screen.drag(cx, orders.center(), orders.center() + shift);
    assert_eq!(screen.place(cx, ORDERS).origin, orders.origin + shift);
    assert_eq!(screen.place(cx, ITEMS), items);
    assert_eq!(screen.chosen(cx).as_deref(), Some("orders"));

    let area = cx
        .update_window(screen.handle, |_, window, _| {
            window.find("diagram").bounds()
        })
        .unwrap();
    let corner = area.origin + point(px(8.), px(8.));
    screen.drag(cx, corner, corner + shift);
    assert_eq!(screen.place(cx, ITEMS).origin, items.origin + shift);
    assert_eq!(
        screen.place(cx, ORDERS).origin,
        orders.origin + shift + shift
    );
    assert_eq!(screen.chosen(cx), None);
}

/// 이름을 치면 그 테이블을 고르고, Enter는 다음 것으로 간다. 끝에서는 처음으로 돌아간다.
#[gpui_kit::test]
fn search_goes_through_tables(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    press(cx, screen.handle, "ctrl-f");
    type_keys(cx, screen.handle, "o");
    // `o`로 시작하는 이름이 먼저다.
    assert_eq!(screen.chosen(cx).as_deref(), Some("orders"));
    assert_eq!(screen.shown(cx, "diagram-found").as_deref(), Some("1/3"));
    press(cx, screen.handle, "enter");
    assert_eq!(screen.chosen(cx).as_deref(), Some("customers"));
    press(cx, screen.handle, "shift-enter");
    press(cx, screen.handle, "shift-enter");
    assert_eq!(screen.chosen(cx).as_deref(), Some("notes"));
    press(cx, screen.handle, "enter");
    assert_eq!(screen.chosen(cx).as_deref(), Some("orders"));

    type_keys(cx, screen.handle, "x");
    assert_eq!(screen.shown(cx, "diagram-found").as_deref(), Some("없음"));
}

/// 보일 열을 바꾸면 상자가 줄어든다. 고른 테이블은 그대로다.
#[gpui_kit::test]
fn columns_can_be_reduced(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    click(cx, screen.handle, table(CUSTOMERS));
    let all = screen.place(cx, CUSTOMERS).size.height;
    let choose = |cx: &mut TestAppContext, item: usize| {
        click(cx, screen.handle, "diagram-columns");
        cx.run_until_parked();
        cx.update_window(screen.handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("popup-menu").click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
        settle(cx, |cx| exists(cx, screen.handle, table(ORDERS)));
    };
    choose(cx, 1);
    let keys = screen.place(cx, CUSTOMERS).size.height;
    choose(cx, 2);
    let names = screen.place(cx, CUSTOMERS).size.height;
    assert!(all > keys && keys > names, "{all:?} {keys:?} {names:?}");
    assert_eq!(screen.chosen(cx).as_deref(), Some("customers"));
    assert_eq!(calls(&screen.state, "map:public"), 1);
}

/// 두 번 누르면 정보를 열고 다이어그램은 그대로 보인다. 데이터 보기는 편집 탭으로 간다.
#[gpui_kit::test]
fn tables_open_from_the_diagram(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    cx.update_window(screen.handle, |_, window, cx| {
        window.render_frame(cx);
        window.double_click(table(ORDERS), cx);
    })
    .unwrap();
    wait_shown(cx, screen.handle, "object-title");
    assert_eq!(
        screen.shown(cx, "object-title").as_deref(),
        Some("테이블 public.orders")
    );
    assert!(!screen.editor_visible(cx));
    // 객체 패널이 자리를 가져가도 도구 줄의 단추가 모두 보인다.
    cx.update_window(screen.handle, |_, window, _| {
        let room = window.find("diagram").bounds();
        for id in ["diagram-fit", "diagram-refresh", "diagram-save"] {
            let button = window.find(id).bounds();
            assert!(button.right() <= room.right(), "{id}: {button:?} {room:?}");
            assert!(button.bottom() <= room.top(), "{id}: {button:?} {room:?}");
        }
    })
    .unwrap();

    menu_named(cx, screen.handle, table(ORDERS), "이름 복사");
    assert_eq!(clipboard(cx).as_deref(), Some("orders"));

    menu_named(cx, screen.handle, table(ORDERS), "데이터 보기");
    settle(cx, |_| {
        screen.sent() == [r#"SELECT * FROM "public"."orders""#]
            || screen.sent() == ["SELECT * FROM public.orders"]
    });
    assert!(screen.editor_visible(cx));
}

/// 연결을 끊어도 그림은 남는다. 새로고침과 테이블 열기는 꺼진다.
#[gpui_kit::test]
fn picture_stays_after_disconnecting(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    click(cx, screen.handle, ("conn-item", 0usize));
    click(cx, screen.handle, "conn-disconnect");
    settle(cx, |cx| disabled(cx, screen.handle, "diagram-refresh"));
    assert_eq!(screen.tables(cx), 4);
    press(cx, screen.handle, "enter");
    assert!(!exists(cx, screen.handle, "object-title"));
}

/// 그림을 SVG 파일로 저장한다. 파일 이름은 스키마 이름이다.
#[gpui_kit::test]
fn picture_is_saved_as_svg(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("public.svg");
    click(cx, screen.handle, "diagram-save");
    assert!(cx.did_prompt_for_new_path());
    let chosen = path.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    settle(cx, |cx| exists(cx, screen.handle, "diagram-saved"));

    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.starts_with("<?xml"), "{svg}");
    for name in ["customers", "items", "notes", "orders", "customer_id"] {
        assert!(svg.contains(&format!(">{name}</text>")), "{name}");
    }

    // 쓰지 못하면 까닭을 알린다.
    click(cx, screen.handle, "diagram-save");
    let missing = folder.path().join("none").join("x.svg");
    cx.simulate_new_path_selection(move |_| Some(missing));
    settle(cx, |cx| {
        shown(cx, screen.handle, "diagram-not-saved")
            .is_some_and(|text| text.starts_with("다이어그램을 저장하지 못했습니다"))
    });
}

/// 운영 연결의 다이어그램에도 운영 표시가 있다. 연결이 없는 편집 탭에서 열어도 그렇다.
#[gpui_kit::test]
fn production_band_follows_the_diagram(cx: &mut TestAppContext) {
    let (handle, view, state, _fx) = open_main_view(cx);
    set_catalog(&state, shop());
    add_marked_connection(cx, handle, &view, "운영", true, true);
    connect_item(cx, handle, &view, &state, 0);
    expand(cx, handle, &view);
    press(cx, handle, "ctrl-n");
    let public = tree_node(cx, &view, &["public"]) as usize;
    menu_named(cx, handle, ("tree-node", public), MENU);
    settle(cx, |cx| exists(cx, handle, table(ORDERS)));
    assert!(exists(cx, handle, "prod-band"));
}

/// 트리에서 이름을 넣으면 에디터가 다시 보인다.
#[gpui_kit::test]
fn inserting_a_name_returns_to_the_editor(cx: &mut TestAppContext) {
    let screen = Screen::diagram(cx);
    screen.choose(cx, "orders", "이름 넣기");
    wait_gone(cx, screen.handle, "diagram");
    assert!(editor_text(cx, &screen.view).contains("orders"));
}

/// 테이블이 `tables`개인 스키마. 테이블마다 열이 여덟이고, 앞의 테이블 하나나 둘을 가리킨다.
fn large(tables: usize) -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    let names: Vec<String> = (0..tables).map(|ix| format!("table_{ix:04}")).collect();
    let relations: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), RelationKind::Table))
        .collect();
    catalog.set_relations("public", &relations);
    catalog.groups.insert(
        GroupParent::Relation(RelationKind::Table),
        &[ObjectGroup::Constraints],
    );
    for (ix, name) in names.iter().enumerate() {
        let texts: Vec<String> = (0..5).map(|no| format!("column_{ix}_{no}")).collect();
        let mut columns = vec![
            ("id", "bigint", Nullability::NotNull, ColumnKey::Primary),
            ("first_id", "bigint", Nullability::NotNull, ColumnKey::Plain),
            (
                "second_id",
                "bigint",
                Nullability::Nullable,
                ColumnKey::Plain,
            ),
        ];
        columns.extend(texts.iter().map(|text| {
            (
                text.as_str(),
                "character varying(200)",
                Nullability::Nullable,
                ColumnKey::Plain,
            )
        }));
        catalog.set_columns("public", name, &columns);
        let link = |column: &str, target: usize| ObjectInfo {
            name: Some(format!("{name}_{column}").into()),
            detail: ObjectDetail::Constraint {
                kind: ConstraintKind::ForeignKey(ForeignTarget {
                    schema: "public".into(),
                    relation: names[target].as_str().into(),
                    columns: ["id".into()].into(),
                }),
                columns: [column.into()].into(),
            },
        };
        let mut links = Vec::new();
        if ix > 0 {
            links.push(link("first_id", ix * 7 % ix.min(40)));
        }
        if ix % 2 == 1 {
            links.push(link("second_id", ix / 3));
        }
        let scope = ObjectScope::Relation {
            schema: "public",
            relation: name,
        };
        catalog.set_objects(scope, ObjectGroup::Constraints, links);
    }
    catalog
}

/// 앱 창 전체를 한 번 그리는 CPU 시간. 글자는 실제 글꼴로 놓고, 화면 카드가 하는 일은 재지 않는다. 화면 읽기용 상자가 함께
/// 들어 있어 평소보다 조금 길다.
/// `cargo test --release -p dadb-app diagram_frame_timing -- --ignored --nocapture`
#[test]
#[ignore = "시간을 잰다"]
fn diagram_frame_timing() {
    for tables in [4, 200, 1_000] {
        let text_system = gpui_kit::platform::current_platform(true).text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        let cx = &mut cx;
        let catalog = if tables == 4 { shop() } else { large(tables) };
        let screen = Screen::open(cx, SqlDialect::Postgres, CommitMode::Auto, catalog);
        VisualTestContext::from_window(screen.handle, cx)
            .simulate_resize(size(px(1920.), px(1080.)));
        screen.open_schema(cx);
        settle(cx, |cx| screen.summary(cx).is_some());

        let none = Modifiers::default();
        println!("테이블 {tables}개, 모두 보기: {}", screen.timed(cx, none));
        while screen.percent(cx).as_deref() != Some("50%") {
            let zoom = if percent(&screen, cx) < 50 {
                "diagram-zoom-in"
            } else {
                "diagram-zoom-out"
            };
            click(cx, screen.handle, zoom);
        }
        println!("  열이 보이는 50%에서 옮기기: {}", screen.timed(cx, none));
        let control = cx.update(|cx| Modifiers::secondary_key(cx));
        println!("  50%와 67%를 오가기: {}", screen.timed(cx, control));
    }
}

fn percent(screen: &Screen, cx: &mut TestAppContext) -> u32 {
    let text = screen.percent(cx).unwrap();
    text.trim_end_matches('%').parse().unwrap()
}

impl Screen {
    /// 그림 위에서 휠을 위아래로 번갈아 굴리며 그리는 시간의 가운데 값과 95번째 백분위 값.
    fn timed(&self, cx: &mut TestAppContext, modifiers: Modifiers) -> String {
        let mut times: Vec<Duration> = (0..200)
            .map(|frame| {
                cx.update_window(self.handle, |_, window, cx| {
                    let position = window.find("diagram").bounds().center();
                    let lines = if frame % 2 == 0 { 1. } else { -1. };
                    let scroll = ScrollEvent {
                        position,
                        delta: ScrollDelta::Lines(point(0., lines)),
                        modifiers,
                        ..ScrollEvent::default()
                    };
                    window.dispatch_event(PlatformInput::Scroll(scroll), cx);
                    let started = Instant::now();
                    window.render_frame(cx);
                    started.elapsed()
                })
                .unwrap()
            })
            .skip(20)
            .collect();
        times.sort_unstable();
        let (middle, late) = (times[times.len() / 2], times[times.len() * 95 / 100]);
        format!("{middle:.1?}, 95%는 {late:.1?} 안")
    }
}
