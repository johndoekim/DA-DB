//! 테이블 만들기와 구조 바꾸기(#172): 열과 키를 고르는 화면, SQL 확인, 문제 알림, 할 수 없는 칸, 그사이 바뀐 구조, Esc.

use dadb_core::{
    AccessMode, ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, CommitMode,
    ConstraintKind, GroupParent, IndexKey, Nullability, ObjectDetail, ObjectGroup, ObjectInfo,
    ObjectScope, RelationDetails, RelationKind, SqlDialect,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, TestAppContext};

use super::alter::Screen;
use super::commit::save_with;
use super::tree_gaps::menu_texts;
use super::{
    calls, click, connect_with, disabled, editor_text, exists, let_settle, menu_named,
    open_main_view, press, set_catalog, settle, shown, tree_node, type_keys, wait_gone, wait_shown,
};
use crate::fake_driver::{FakeCatalog, FakeWrite, fake_server_error};

const CREATE: &str = "테이블 만들기…";
const CHANGE: &str = "구조 바꾸기…";

fn column(name: &str, type_name: &str, key: ColumnKey) -> ColumnDetail {
    ColumnDetail {
        meta: ColumnMeta {
            name: name.into(),
            type_name: type_name.into(),
            nullability: match key {
                ColumnKey::Primary => Nullability::NotNull,
                ColumnKey::Plain => Nullability::Nullable,
            },
            key,
            fill: ColumnFill::Client,
        },
        source: None,
        comment: None,
    }
}

/// `people(id 기본 키, name, born)`. 고유 제약 `once(name)`과 인덱스 `by_born(born)`이 있다.
fn people(columns: Vec<ColumnDetail>) -> FakeCatalog {
    let mut catalog = FakeCatalog::default();
    catalog.set_relations("public", &[("people", RelationKind::Table)]);
    catalog.groups.insert(
        GroupParent::Relation(RelationKind::Table),
        &[ObjectGroup::Constraints, ObjectGroup::Indexes],
    );
    let scope = ObjectScope::Relation {
        schema: "public",
        relation: "people",
    };
    let constraint = |name: &str, kind, column: &str| ObjectInfo {
        name: Some(name.into()),
        detail: ObjectDetail::Constraint {
            kind,
            columns: [column.into()].into(),
        },
    };
    catalog.set_objects(
        scope,
        ObjectGroup::Constraints,
        vec![
            constraint("people_pkey", ConstraintKind::PrimaryKey, "id"),
            constraint("once", ConstraintKind::Unique, "name"),
        ],
    );
    catalog.set_objects(
        scope,
        ObjectGroup::Indexes,
        vec![ObjectInfo {
            name: Some("by_born".into()),
            detail: ObjectDetail::Index {
                key: IndexKey::Plain,
                columns: ["born".into()].into(),
            },
        }],
    );
    catalog.details.insert(
        ("public".into(), "people".into()),
        RelationDetails {
            columns,
            estimated_rows: None,
            sizes: None,
            storage: None,
            comment: None,
        },
    );
    catalog.columns.insert(
        ("public".into(), "people".into()),
        vec![column("id", "integer", ColumnKey::Primary).meta],
    );
    catalog
}

fn columns() -> Vec<ColumnDetail> {
    let mut name = column("name", "text", ColumnKey::Plain);
    name.source = Some(ColumnSource::Default("'x'".into()));
    vec![
        column("id", "integer", ColumnKey::Primary),
        name,
        column("born", "date", ColumnKey::Plain),
    ]
}

impl Screen {
    fn design(cx: &mut TestAppContext, dialect: SqlDialect) -> Self {
        Self::open(cx, dialect, CommitMode::Auto, people(columns()))
    }

    /// `public`에 테이블을 만드는 창을 연다.
    fn create(&self, cx: &mut TestAppContext) {
        let public = self.row(cx, &["public"]);
        menu_named(cx, self.handle, public, CREATE);
        wait_shown(cx, self.handle, "alter-place");
    }

    /// `people`의 구조를 바꾸는 창을 열고 읽을 때까지 기다린다.
    fn change(&self, cx: &mut TestAppContext) {
        self.choose(cx, "people", CHANGE);
        settle(cx, |cx| exists(cx, self.handle, "design-column-name"));
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        click(cx, self.handle, id);
        cx.run_until_parked();
    }

    /// 칸의 글을 `text`로 바꾼다.
    fn fill(&self, cx: &mut TestAppContext, id: &'static str, text: &str) {
        self.click(cx, id);
        press(cx, self.handle, "ctrl-a");
        press(cx, self.handle, "backspace");
        type_keys(cx, self.handle, text);
    }

    fn next(&self, cx: &mut TestAppContext) {
        self.click(cx, "design-next");
    }

    /// `ix`번째 탭으로 옮긴다.
    fn tab(&self, cx: &mut TestAppContext, ix: usize) {
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("design-tab-bar").click(ix, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 열린 메뉴의 `item`번째를 고른다.
    fn pick(&self, cx: &mut TestAppContext, button: impl Into<ElementId>, item: usize) {
        self.click(cx, button);
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("popup-menu").click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// `ix`번째 열의 이름, 타입, 속성, 표시.
    fn column(&self, cx: &mut TestAppContext, ix: usize) -> [String; 4] {
        std::array::from_fn(|at| {
            self.shown(cx, ("design-column-row", ix * 4 + at))
                .unwrap_or_default()
        })
    }
}

/// 이름과 열을 쓰고 확인한 문장으로 만든다. 끝나면 트리를 새로 읽는다.
#[gpui_kit::test]
fn table_is_made(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.create(cx);
    assert_eq!(
        screen.shown(cx, "alter-place").as_deref(),
        Some("로컬 PG · public")
    );
    // 이름 칸에 포커스가 있다.
    type_keys(cx, screen.handle, "Orders");
    screen.fill(cx, "design-column-name", "id");
    screen.pick(cx, "design-types", 0);
    screen.click(cx, "design-primary");
    screen.click(cx, "design-auto");
    screen.click(cx, "design-add-column");
    // 더하면 이름 칸으로 간다.
    type_keys(cx, screen.handle, "total");
    screen.fill(cx, "design-column-type", "numeric(10, 2)");
    screen.click(cx, "design-nullable");
    screen.fill(cx, "design-column-default", "0");
    screen.fill(cx, "design-column-comment", "합계");
    assert_eq!(
        screen.column(cx, 1),
        ["total", "numeric(10, 2)", "NOT NULL · 기본값 0", ""]
    );
    screen.next(cx);
    assert_eq!(
        screen.notes(cx),
        ["한 트랜잭션으로 실행하고 커밋합니다. 한 문장이라도 실패하면 모두 되돌립니다"]
    );
    assert_eq!(screen.sent(), [] as [String; 0]);
    // 실행은 단추로만 한다.
    press(cx, screen.handle, "enter");
    let_settle(cx);
    assert_eq!(screen.sent(), [] as [String; 0]);

    screen.run(cx);
    assert_eq!(screen.done(cx), "테이블을 만들었습니다: public.Orders");
    assert_eq!(
        screen.sent(),
        [
            "BEGIN",
            "CREATE TABLE public.\"Orders\" (\n    \
             id integer GENERATED BY DEFAULT AS IDENTITY NOT NULL,\n    \
             total numeric(10, 2) DEFAULT 0 NOT NULL,\n    \
             PRIMARY KEY (id)\n)",
            "COMMENT ON COLUMN public.\"Orders\".total IS '합계'",
            "COMMIT"
        ]
    );
    let_settle(cx);
    assert_eq!(calls(&screen.state, "relations:public"), 2);
}

/// 열을 고치고, 지우고, 더한다. 잃는 것을 알리고 확인한 문장만 실행한다.
#[gpui_kit::test]
fn structure_is_changed(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.change(cx);
    assert_eq!(
        screen.shown(cx, "alter-place").as_deref(),
        Some("로컬 PG · public.people")
    );
    assert_eq!(screen.column(cx, 0), ["id", "integer", "기본 키", ""]);
    // 바꾼 것이 없으면 넘어가지 않는다.
    screen.next(cx);
    assert_eq!(screen.problem(cx), "바꾼 내용이 없습니다");

    screen.click(cx, ("design-column", 1usize));
    screen.fill(cx, "design-column-name", "full name");
    screen.fill(cx, "design-column-type", "varchar(50)");
    assert_eq!(
        screen.column(cx, 1),
        ["full name", "varchar(50)", "기본값 'x'", "변경됨"]
    );
    screen.click(cx, ("design-column", 2usize));
    screen.click(cx, "design-remove-column");
    assert_eq!(
        screen
            .shown(cx, ("design-removed-column", 2usize))
            .as_deref(),
        Some("born · 삭제할 열")
    );
    screen.click(cx, "design-add-column");
    type_keys(cx, screen.handle, "age");
    screen.fill(cx, "design-column-type", "int");
    assert_eq!(screen.column(cx, 2), ["age", "int", "", "새 열"]);

    screen.next(cx);
    assert_eq!(
        screen.notes(cx),
        [
            "삭제하는 열: born. 그 열의 값도 모두 사라집니다",
            "타입을 바꾸는 열: full name. 변환할 수 없는 값이 있으면 실패합니다. 행이 많으면 오래 걸리고, \
             그동안 테이블이 잠길 수 있습니다",
            "함수와 프로시저에 적힌 이름은 바뀌지 않습니다",
            "한 트랜잭션으로 실행하고 커밋합니다. 한 문장이라도 실패하면 모두 되돌립니다"
        ]
    );
    screen.run(cx);
    assert_eq!(screen.done(cx), "테이블의 구조를 바꿨습니다: public.people");
    let sent = screen.sent();
    assert_eq!(sent.first().map(String::as_str), Some("BEGIN"));
    assert_eq!(sent.last().map(String::as_str), Some("COMMIT"));
    let sql = sent[1..sent.len() - 1].join(";\n");
    for part in [
        "DROP COLUMN born",
        "RENAME COLUMN name TO \"full name\"",
        "ALTER COLUMN \"full name\" TYPE varchar(50)",
        "ADD COLUMN age int",
    ] {
        assert!(sql.contains(part), "{part}: {sql}");
    }
}

/// 지우기로 한 열은 되살릴 수 있다. 그러면 바꾼 것이 없다.
#[gpui_kit::test]
fn removed_column_can_be_kept(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.change(cx);
    screen.click(cx, ("design-column", 1usize));
    screen.click(cx, "design-remove-column");
    assert_eq!(screen.column(cx, 1)[0], "born");
    screen.click(cx, ("design-restore-column", 1usize));
    assert_eq!(screen.column(cx, 1), ["name", "text", "기본값 'x'", ""]);
    screen.next(cx);
    assert_eq!(screen.problem(cx), "바꾼 내용이 없습니다");
}

/// 문장을 만들 수 없으면 이유를 알리고 고칠 열을 고른다. 고치기 시작하면 알림을 지운다.
#[gpui_kit::test]
fn problems_are_explained(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.create(cx);
    screen.next(cx);
    assert_eq!(screen.problem(cx), "테이블 이름을 입력하세요");
    screen.fill(cx, "design-name", "t");
    assert!(!exists(cx, screen.handle, "transfer-problem"));
    screen.next(cx);
    assert_eq!(screen.problem(cx), "1번째 열의 이름을 입력하세요");

    screen.fill(cx, "design-column-name", "a");
    screen.fill(cx, "design-column-type", "int");
    screen.click(cx, "design-add-column");
    type_keys(cx, screen.handle, "b");
    screen.click(cx, ("design-column", 0usize));
    // 문제는 다른 탭에서도 알리고, 그 열을 고른다.
    screen.tab(cx, 1);
    screen.next(cx);
    assert_eq!(screen.problem(cx), "열의 타입을 입력하세요: b");
    screen.fill(cx, "design-column-type", "int; DROP TABLE t");
    screen.next(cx);
    assert_eq!(screen.problem(cx), "b 열의 타입: 세미콜론을 쓸 수 없습니다");
    screen.fill(cx, "design-column-type", "text");

    // 제약의 문제면 제약 탭으로 간다.
    screen.tab(cx, 1);
    screen.click(cx, "design-add-check");
    screen.tab(cx, 0);
    screen.next(cx);
    assert_eq!(screen.problem(cx), "검사 제약의 조건을 입력하세요");
    screen.fill(cx, "design-key-condition", "a > 0");
    screen.next(cx);
    screen.run(cx);
    screen.done(cx);
    assert_eq!(
        screen.sent()[1],
        "CREATE TABLE public.t (\n    a int,\n    b text,\n    CHECK (a > 0)\n)"
    );
}

/// 고유 제약과 인덱스는 고른 순서대로 열을 넣는다. 이미 있는 것은 지울 수 있고, 기본 키는 열에서 바꾼다.
#[gpui_kit::test]
fn constraints_and_indexes_are_changed(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.change(cx);
    screen.tab(cx, 1);
    assert!(!exists(
        cx,
        screen.handle,
        ("design-drop-constraint", 0usize)
    ));
    // 설명의 길이가 달라도 삭제 단추는 한 줄로 선다.
    let right = [("design-drop-constraint", 1usize), ("design-drop-index", 0)].map(|id| {
        cx.update_window(screen.handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds().right()
        })
        .unwrap()
    });
    assert_eq!(right[0], right[1]);
    screen.click(cx, ("design-drop-constraint", 1usize));
    screen.click(cx, ("design-drop-index", 0usize));
    let rows = [
        ("design-constraint", 0usize),
        ("design-constraint", 1),
        ("design-index", 0),
    ];
    assert_eq!(
        rows.map(|id| screen.shown(cx, id).unwrap_or_default()),
        ["people_pkey", "once · 삭제할 항목", "by_born · 삭제할 항목"]
    );

    screen.click(cx, "design-add-index");
    screen.click(cx, ("design-key-column", 2usize));
    screen.click(cx, ("design-key-column", 1usize));
    screen.click(cx, "design-index-unique");
    assert_eq!(
        screen.shown(cx, ("design-key-row", 0usize)).as_deref(),
        Some("idx_people_born_name")
    );
    assert_eq!(
        screen.shown(cx, ("design-key-detail", 0usize)).as_deref(),
        Some("고유 인덱스 (born, name)")
    );
    // 있던 행과 새 행의 칸은 한 줄로 선다.
    let details = [
        ("design-constraint-detail", 1usize),
        ("design-index-detail", 0),
        ("design-key-detail", 0),
    ];
    assert_eq!(
        screen.shown(cx, details[1]).as_deref(),
        Some("인덱스 (born)")
    );
    let left = details.map(|id| {
        cx.update_window(screen.handle, |_, window, _| {
            window.find(id).bounds().left()
        })
        .unwrap()
    });
    assert_eq!(left, [left[0]; 3]);
    // 잘못 더한 것은 뺀다.
    screen.click(cx, "design-add-unique");
    screen.click(cx, "design-remove-key");

    screen.next(cx);
    assert_eq!(screen.notes(cx)[0], "삭제하는 제약과 인덱스: once, by_born");
    screen.run(cx);
    screen.done(cx);
    let sent = screen.sent();
    let sql = sent[1..sent.len() - 1].join(";\n");
    for part in [
        "DROP INDEX public.by_born",
        "DROP CONSTRAINT once",
        "CREATE UNIQUE INDEX idx_people_born_name ON public.people (born, name)",
    ] {
        assert!(sql.contains(part), "{part}: {sql}");
    }
}

/// 외래 키는 같은 스키마에서 시작하고, 테이블을 고르면 그 기본 키를 가리킨다. 이 테이블의 열만 고르면 된다.
#[gpui_kit::test]
fn foreign_key_points_to_a_table(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.create(cx);
    type_keys(cx, screen.handle, "pets");
    screen.fill(cx, "design-column-name", "owner");
    screen.fill(cx, "design-column-type", "int");
    screen.tab(cx, 1);
    screen.click(cx, "design-add-foreign");
    settle(cx, |cx| {
        !disabled(cx, screen.handle, "design-foreign-table")
    });
    screen.next(cx);
    assert_eq!(
        screen.problem(cx),
        "외래 키마다 이 테이블의 열과, 가리킬 테이블과 열을 고르세요"
    );
    screen.click(cx, "design-foreign-table");
    type_keys(cx, screen.handle, "people");
    press(cx, screen.handle, "enter");
    settle(cx, |cx| {
        exists(cx, screen.handle, ("design-pair-to", 0usize))
    });
    screen.pick(cx, ("design-pair-from", 0usize), 0);
    screen.next(cx);
    screen.run(cx);
    screen.done(cx);
    assert_eq!(
        screen.sent()[1],
        "CREATE TABLE public.pets (\n    \
         owner int,\n    \
         FOREIGN KEY (owner) REFERENCES public.people (id)\n)"
    );
}

/// `SQLite`는 이미 있는 열의 정의와 제약을 바꿀 수 없다. 그 칸은 꺼 두고 이유를 보인다.
#[gpui_kit::test]
fn parts_that_cannot_change_are_off(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Sqlite);
    screen.change(cx);
    screen.click(cx, ("design-column", 1usize));
    // 꺼진 칸에는 쳐도 들어가지 않는다.
    for id in ["design-column-type", "design-column-default"] {
        screen.fill(cx, id, "zzz");
    }
    assert_eq!(screen.column(cx, 1), ["name", "text", "기본값 'x'", ""]);
    for id in ["design-nullable", "design-primary", "design-auto"] {
        assert!(disabled(cx, screen.handle, id), "{id}");
    }
    assert!(!exists(cx, screen.handle, "design-column-comment"));
    let notes: Vec<_> = (0..2usize)
        .filter_map(|ix| screen.shown(cx, ("design-column-note", ix)))
        .collect();
    assert_eq!(
        notes,
        [
            "이 데이터베이스에서는 이미 있는 열의 타입, NULL, 기본값을 바꿀 수 없습니다",
            "이 데이터베이스에서는 이미 있는 테이블의 기본 키를 바꿀 수 없습니다"
        ]
    );
    // 새 열은 고를 수 있다.
    screen.click(cx, "design-add-column");
    screen.fill(cx, "design-column-type", "int");
    assert_eq!(screen.column(cx, 3)[1], "int");

    screen.tab(cx, 1);
    assert!(exists(cx, screen.handle, "design-keys-locked"));
    for id in [
        "design-add-unique",
        "design-add-foreign",
        "design-add-check",
    ] {
        assert!(disabled(cx, screen.handle, id), "{id}");
    }
    assert!(!disabled(cx, screen.handle, "design-add-index"));
}

/// 창을 연 뒤 다른 곳에서 구조가 바뀌었으면 아무 문장도 실행하지 않는다.
#[gpui_kit::test]
fn structure_changed_meanwhile_is_not_overwritten(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.change(cx);
    screen.fill(cx, "design-column-name", "key");
    screen.next(cx);
    let mut now = columns();
    now.push(column("late", "text", ColumnKey::Plain));
    set_catalog(&screen.state, people(now));
    screen.run(cx);
    assert_eq!(
        screen.problem(cx),
        "창을 연 뒤 테이블의 구조가 바뀌어 실행하지 않았습니다. 창을 닫고 다시 여세요"
    );
    let ran = screen.sent().into_iter().any(|sql| sql.contains("ALTER"));
    assert!(!ran, "{:?}", screen.sent());
}

/// Esc는 확인 화면에서는 앞 화면으로 돌아가고, 고친 것이 있으면 닫지 않는다. 고친 것은 남는다.
#[gpui_kit::test]
fn escape_keeps_the_changes(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    screen.change(cx);
    screen.fill(cx, "design-column-name", "key");
    screen.next(cx);
    assert!(exists(cx, screen.handle, "alter-run"));
    press(cx, screen.handle, "escape");
    assert_eq!(screen.column(cx, 0)[0], "key");
    press(cx, screen.handle, "escape");
    assert_eq!(
        screen.problem(cx),
        "바꾼 내용이 있습니다. 버리려면 취소를 누르세요"
    );
    screen.click(cx, "alter-cancel");
    wait_gone(cx, screen.handle, "alter-place");

    screen.change(cx);
    press(cx, screen.handle, "escape");
    wait_gone(cx, screen.handle, "alter-place");
    assert_eq!(screen.sent(), [] as [String; 0]);
}

/// 실패하면 창에 남아 고쳐서 다시 실행할 수 있다. SQL은 실행하지 않고 새 탭에 열 수도 있다.
#[gpui_kit::test]
fn refused_change_can_be_corrected(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::Postgres);
    let refusal = fake_server_error("22P02", "invalid input syntax for type integer");
    let results = &screen.state.write_results;
    results.lock().unwrap().push_back(FakeWrite::Fail(refusal));
    screen.change(cx);
    screen.click(cx, ("design-column", 1usize));
    screen.fill(cx, "design-column-type", "int");
    screen.next(cx);
    screen.run(cx);
    let problem = screen.problem(cx);
    assert!(problem.contains("invalid input syntax"), "{problem}");
    screen.click(cx, "design-back");
    screen.fill(cx, "design-column-conversion", "length(name)");
    screen.next(cx);
    screen.click(cx, "alter-open-sql");
    wait_gone(cx, screen.handle, "alter-place");
    let sql = editor_text(cx, &screen.view);
    assert!(sql.contains("USING length(name)"), "{sql}");
}

/// 구조를 읽지 못하면 이유를 보이고 넘어가지 않는다.
#[gpui_kit::test]
fn unread_structure_cannot_be_changed(cx: &mut TestAppContext) {
    let mut catalog = people(columns());
    catalog.details.clear();
    let screen = Screen::open(cx, SqlDialect::Postgres, CommitMode::Auto, catalog);
    screen.choose(cx, "people", CHANGE);
    settle(cx, |cx| {
        screen.shown(cx, "design-state").as_deref()
            == Some("테이블을 찾지 못했습니다. 트리를 새로고침하세요")
    });
    assert!(disabled(cx, screen.handle, "design-next"));
}

/// 메뉴에 항목이 있고, 읽기 전용 연결에서는 꺼져 있다.
#[gpui_kit::test]
fn menus_offer_design(cx: &mut TestAppContext) {
    let (handle, view, state, _fixture) = open_main_view(cx);
    set_catalog(&state, people(columns()));
    save_with(cx, &view, CommitMode::Auto, AccessMode::ReadOnly);
    connect_with(cx, handle, &view, &state, "pw");
    super::alter::expand(cx, handle, &view);
    for (path, item) in [
        (&["public"] as &[_], CREATE),
        (&["public", "people"], CHANGE),
    ] {
        let node = tree_node(cx, &view, path) as usize;
        let texts = menu_texts(cx, handle, ElementId::from(("tree-node", node)));
        assert!(texts.iter().any(|text| text == item), "{texts:?}");
        menu_named(cx, handle, ("tree-node", node), item);
        let_settle(cx);
        assert_eq!(shown(cx, handle, "alter-place"), None);
        press(cx, handle, "escape");
    }
}

/// 되돌릴 수 없는 DB에서 뒤 문장이 실패하면 앞의 몇 문장이 남았는지 알리고 트리를 새로 읽는다.
#[gpui_kit::test]
fn applied_statements_are_told(cx: &mut TestAppContext) {
    let screen = Screen::design(cx, SqlDialect::MySql);
    let refusal = fake_server_error("42S01", "Table 'guests' already exists");
    screen
        .state
        .write_results
        .lock()
        .unwrap()
        .extend([FakeWrite::Rows(Some(0)), FakeWrite::Fail(refusal)]);
    screen.change(cx);
    screen.fill(cx, "design-name", "guests");
    screen.click(cx, ("design-column", 2usize));
    screen.click(cx, "design-remove-column");
    screen.next(cx);
    assert_eq!(
        screen.notes(cx).last().map(String::as_str),
        Some(
            "문장마다 바로 저장되고 되돌릴 수 없습니다. 중간에 실패하면 앞의 문장은 실행된 채로 남습니다"
        )
    );
    screen.run(cx);
    let problem = screen.problem(cx);
    assert!(
        problem.starts_with("2번째 문장을 실행하지 못했습니다"),
        "{problem}"
    );
    assert!(
        problem
            .ends_with("앞의 문장 1개는 이미 실행되어 되돌릴 수 없습니다. 창을 닫고 다시 여세요"),
        "{problem}"
    );
    settle(cx, |_| calls(&screen.state, "relations:public") == 2);
}
