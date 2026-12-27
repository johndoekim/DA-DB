use super::*;
use crate::{
    ColumnFill, ColumnMeta, ForeignTarget, Language, Nullability, RelationKind, TableLink,
    with_language,
};

fn column(name: &str, type_name: &str, key: ColumnKey) -> ColumnMeta {
    ColumnMeta {
        name: name.into(),
        type_name: type_name.into(),
        nullability: Nullability::Nullable,
        key,
        fill: ColumnFill::Client,
    }
}

/// `id`(기본 키)와 `columns`가 있는 테이블.
fn table(name: &str, columns: &[&str]) -> MappedTable {
    let mut all = vec![column("id", "integer", ColumnKey::Primary)];
    all.extend(
        columns
            .iter()
            .map(|name| column(name, "text", ColumnKey::Plain)),
    );
    MappedTable {
        name: name.into(),
        kind: RelationKind::Table,
        columns: all,
    }
}

/// `스키마.테이블.열`에서 `스키마.테이블.열`로 가는 외래 키. 스키마를 적지 않으면 `s`다.
fn link(from: &str, to: &str) -> TableLink {
    let parts = |text: &str| -> [Box<str>; 3] {
        let parts: Vec<&str> = text.split('.').collect();
        match parts[..] {
            [table, column] => ["s".into(), table.into(), column.into()],
            [schema, table, column] => [schema.into(), table.into(), column.into()],
            _ => panic!("{text}"),
        }
    };
    let ([schema, table, column], [to_schema, relation, target]) = (parts(from), parts(to));
    TableLink {
        schema,
        table,
        columns: [column].into(),
        target: ForeignTarget {
            schema: to_schema,
            relation,
            columns: [target].into(),
        },
    }
}

/// 손님 ← 주문 ← 주문 줄 → 상품. `alone`은 이어지지 않았다.
fn shop() -> SchemaMap {
    SchemaMap {
        tables: vec![
            table("alone", &["memo"]),
            table("customers", &["name", "city"]),
            table("lines", &["order_id", "product_id", "amount"]),
            table("orders", &["customer_id", "at"]),
            table("products", &["name"]),
        ],
        links: vec![
            link("lines.order_id", "orders.id"),
            link("lines.product_id", "products.id"),
            link("orders.customer_id", "customers.id"),
        ],
    }
}

fn whole(map: &SchemaMap) -> Diagram {
    Diagram::new(map, "s", &DiagramScope::Schema, ShownColumns::All)
}

fn rect(diagram: &Diagram, name: &str) -> DiagramRect {
    diagram
        .tables
        .iter()
        .find(|table| &*table.name == name)
        .unwrap()
        .rect
}

fn titles(diagram: &Diagram) -> Vec<&str> {
    diagram.tables.iter().map(|table| &*table.title).collect()
}

/// 상자의 줄마다 `표시 이름 타입`.
fn rows(diagram: &Diagram, name: &str) -> Vec<String> {
    diagram
        .tables
        .iter()
        .find(|table| &*table.name == name)
        .unwrap()
        .rows
        .iter()
        .map(|row| format!("{} {} {}", row.key.mark(), row.name, row.type_name))
        .collect()
}

fn assert_apart(diagram: &Diagram) {
    for (at, one) in diagram.tables.iter().enumerate() {
        for other in &diagram.tables[at + 1..] {
            assert!(
                !one.rect.overlaps(&other.rect),
                "{} {:?}와 {} {:?}가 겹친다",
                one.name,
                one.rect,
                other.name,
                other.rect
            );
        }
    }
}

/// 가리키는 테이블이 오른쪽에 있고, 이어지지 않은 테이블은 아래에 있다. 상자는 겹치지 않는다.
#[test]
fn references_go_left() {
    let diagram = whole(&shop());
    let [alone, customers, lines, orders, products] =
        ["alone", "customers", "lines", "orders", "products"].map(|name| rect(&diagram, name));
    assert!(customers.right() < orders.x);
    assert!(orders.right() < lines.x);
    assert!(products.right() < lines.x);
    // `products`를 가리키는 것은 `lines`뿐이라 그 바로 앞에 있다. 같은 단이면 너비가 같다.
    assert_eq!((products.x, products.width), (orders.x, orders.width));
    for linked in [customers, lines, orders, products] {
        assert!(linked.bottom() < alone.y);
    }
    assert_apart(&diagram);
    assert_eq!(diagram, whole(&shop()), "같은 구조면 같은 그림이다");
}

/// 열은 키 표시와 타입을 보인다. 키만 보거나 이름만 볼 수 있다.
#[test]
fn columns_can_be_reduced() {
    let map = shop();
    let shown = |columns| Diagram::new(&map, "s", &DiagramScope::Schema, columns);
    let all = shown(ShownColumns::All);
    assert_eq!(
        rows(&all, "orders"),
        ["PK id integer", "FK customer_id text", " at text"]
    );
    let keys = shown(ShownColumns::Keys);
    assert_eq!(
        rows(&keys, "orders"),
        ["PK id integer", "FK customer_id text"]
    );
    assert_eq!(rows(&keys, "alone"), ["PK id integer"]);
    let names = shown(ShownColumns::NameOnly);
    assert!(names.tables.iter().all(|table| table.rows.is_empty()));
    assert_eq!(names.links.len(), 3);
    assert_eq!(names.links[0].from_row, None);
    assert_apart(&names);
}

/// 테이블 하나를 보면 바로 이어진 테이블만 보인다. 그 사이의 선도 보인다.
#[test]
fn one_table_shows_its_neighbours() {
    let of = |name: &str| {
        let scope = DiagramScope::Table(name.into());
        Diagram::new(&shop(), "s", &scope, ShownColumns::All)
    };
    assert_eq!(titles(&of("orders")), ["customers", "lines", "orders"]);
    assert_eq!(of("orders").links.len(), 2);
    assert_eq!(titles(&of("alone")), ["alone"]);
    assert_eq!(titles(&of("없는 테이블")), [] as [&str; 0]);
    assert_eq!(of("없는 테이블").bounds(), None);
}

/// 다른 스키마의 테이블은 스키마를 붙이고 외래 키에 든 열만 보인다.
#[test]
fn other_schemas_show_linked_columns() {
    let mut map = shop();
    map.links.extend([
        link("orders.at", "t.days.day"),
        link("t.notes.order_id", "orders.id"),
        link("t.notes.line", "lines.id"),
    ]);
    let diagram = whole(&map);
    assert_eq!(
        titles(&diagram),
        [
            "alone",
            "customers",
            "lines",
            "orders",
            "products",
            "t.days",
            "t.notes"
        ]
    );
    assert_eq!(rows(&diagram, "days"), [" day "]);
    assert_eq!(rows(&diagram, "notes"), ["FK order_id ", "FK line "]);
    let outside: Vec<bool> = diagram
        .tables
        .iter()
        .map(|table| table.place == DiagramPlace::Outside)
        .collect();
    assert_eq!(outside, [false, false, false, false, false, true, true]);
    assert_apart(&diagram);
}

/// 서로 가리키거나 자기 자신을 가리켜도 배치가 끝난다.
#[test]
fn cycles_are_placed() {
    let map = SchemaMap {
        tables: ["a", "b", "c", "me"]
            .map(|name| table(name, &["to"]))
            .into(),
        links: vec![
            link("a.to", "b.id"),
            link("b.to", "c.id"),
            link("c.to", "a.id"),
            link("me.to", "me.id"),
        ],
    };
    let diagram = whole(&map);
    assert_apart(&diagram);
    let index = |name: &str| titles(&diagram).iter().position(|title| *title == name);
    let me = index("me").unwrap();
    assert_eq!(diagram.neighbours(me), (vec![me], vec![me]));
    assert_eq!(
        diagram.neighbours(index("a").unwrap()),
        (vec![index("b").unwrap()], vec![index("c").unwrap()])
    );
}

/// 테이블 하나에 200개가 붙어도 한 줄로 길어지지 않는다.
#[test]
fn hubs_do_not_grow_one_way() {
    let mut map = SchemaMap {
        tables: vec![table("hub", &[])],
        links: Vec::new(),
    };
    for number in 0..200 {
        let name = format!("t{number:03}");
        map.links.push(link(&format!("{name}.hub_id"), "hub.id"));
        map.tables.push(table(&name, &["hub_id", "a", "b"]));
    }
    let diagram = whole(&map);
    assert_apart(&diagram);
    let bounds = diagram.bounds().unwrap();
    let ratio = bounds.width / bounds.height;
    assert!((0.5..4.).contains(&ratio), "{bounds:?}");
}

/// 되풀이해도 같은 수를 내는 어림 무작위.
fn numbers(mut seed: u64) -> impl FnMut(usize) -> usize {
    move |below| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(seed >> 33).unwrap() % below
    }
}

fn random_map(seed: u64, tables: usize, links: usize) -> SchemaMap {
    let mut next = numbers(seed);
    let name = |number: usize| format!("t{number:04}");
    SchemaMap {
        tables: (0..tables)
            .map(|number| {
                let columns: Vec<String> = (0..next(30)).map(|at| format!("column_{at}")).collect();
                let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
                table(&name(number), &columns)
            })
            .collect(),
        links: (0..links)
            .map(|_| {
                let (from, to) = (name(next(tables)), name(next(tables)));
                link(&format!("{from}.column_0"), &format!("{to}.id"))
            })
            .collect(),
    }
}

/// 어떤 구조든 상자가 겹치지 않고, 선은 두 상자의 옆면에서 나온다.
#[test]
fn any_structure_is_laid_out() {
    for seed in 0..60 {
        let tables = 1 + usize::try_from(seed).unwrap();
        let diagram = whole(&random_map(seed, tables, tables));
        assert_eq!(diagram.tables.len(), tables);
        assert_eq!(diagram.links.len(), tables);
        assert_apart(&diagram);
        for link in &diagram.links {
            let [start, turn, back, end] = diagram.path(link).points;
            for (point, table) in [(start, link.from), (end, link.to)] {
                let rect = diagram.tables[table].rect;
                let sides = [rect.x, rect.right()];
                assert!(sides.contains(&point.x), "{link:?}");
                assert!(point.y > rect.y && point.y < rect.bottom(), "{link:?}");
            }
            assert_eq!((start.y, end.y, turn.x), (turn.y, back.y, back.x));
        }
    }
}

/// 선은 외래 키의 열과 가리키는 열의 높이에서 나온다. 상자를 옮기면 따라간다.
#[test]
fn lines_follow_columns_and_tables() {
    let mut diagram = whole(&shop());
    let at = |diagram: &Diagram, name: &str, row: usize| {
        let table = diagram.tables.iter().find(|table| &*table.name == name);
        table.unwrap().row_middle(Some(row))
    };
    let link = diagram.links[0];
    let [start, _, _, end] = diagram.path(&link).points;
    // `lines.order_id`는 둘째 줄, `orders.id`는 첫 줄이다.
    assert_eq!(start.y, at(&diagram, "lines", 1));
    assert_eq!(end.y, at(&diagram, "orders", 0));
    assert_eq!(start.x, rect(&diagram, "lines").x);
    assert_eq!(end.x, rect(&diagram, "orders").right());

    // 가리키는 테이블을 왼쪽으로 옮기면 반대쪽 옆면을 쓴다.
    diagram.move_table(link.from, -2_000., 50.);
    let [start, _, _, end] = diagram.path(&link).points;
    assert_eq!(start.x, rect(&diagram, "lines").right());
    assert_eq!(end.x, rect(&diagram, "orders").x);
    assert_eq!(start.y, at(&diagram, "lines", 1));

    let lines = rect(&diagram, "lines");
    let inside = DiagramPoint {
        x: lines.x + 1.,
        y: lines.y + 1.,
    };
    assert_eq!(diagram.table_at(inside), Some(link.from));
    let outside = DiagramPoint {
        x: lines.x - 1.,
        ..inside
    };
    assert_eq!(diagram.table_at(outside), None);
}

/// 열이 아주 많으면 키를 먼저 남기고 나머지는 수로 알린다. 긴 이름과 타입은 상자의 너비에 맞게 줄인다.
#[test]
fn large_tables_are_cut() {
    let names: Vec<String> = (0..300).map(|at| format!("column_{at}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut wide = table("wide", &names);
    wide.columns
        .push(column("last_key", "text", ColumnKey::Plain));
    let long = "아주 긴 한글 이름 ".repeat(20);
    let mut lengthy = table(&long, &[&long]);
    lengthy.columns.push(column(
        "pick",
        &format!("enum({})", "'값',".repeat(100)),
        ColumnKey::Plain,
    ));
    let map = SchemaMap {
        tables: vec![table("a", &[]), wide, lengthy],
        links: vec![link("wide.last_key", "a.id")],
    };
    let diagram = whole(&map);
    let wide = &diagram.tables[1];
    assert_eq!((wide.rows.len(), wide.hidden), (60, 242));
    assert_eq!(&*wide.rows[59].name, "last_key");
    assert_eq!(diagram.links[0].from_row, Some(59));
    // 줄 61개가 모두 들어가고, 한 줄이 더 들어갈 만큼 비지는 않는다.
    let spare = wide.rect.height - DIAGRAM_HEADER_HEIGHT - DIAGRAM_ROW_HEIGHT * 61.;
    assert!((0. ..DIAGRAM_ROW_HEIGHT).contains(&spare), "{spare}");
    let lengthy = &diagram.tables[2];
    assert!(lengthy.title.ends_with('…'));
    for row in &lengthy.rows {
        let used = DIAGRAM_MARK_WIDTH + text_width(&row.name) + text_width(&row.type_name);
        assert!(used + DIAGRAM_PADDING * 2. <= lengthy.rect.width, "{row:?}");
    }
    assert!(lengthy.rows[2].type_name.starts_with("enum('값'"));
    assert!(lengthy.rows[2].type_name.ends_with('…'));
}

/// SVG에는 XML에 쓸 수 있는 글만 들어간다.
#[test]
fn svg_is_well_formed() {
    let colors = SvgColors {
        background: "#ffffff".into(),
        table: "#fafafa".into(),
        header: "#eeeeee".into(),
        border: "#cccccc".into(),
        text: "#111111".into(),
        muted: "#777777".into(),
        link: "#336699".into(),
    };
    let map = SchemaMap {
        tables: vec![table("a<b> & \"c\"\u{1}", &["x\u{0}y", "한글 & <열>"])],
        links: vec![link(
            "a<b> & \"c\"\u{1}.한글 & <열>",
            "a<b> & \"c\"\u{1}.id",
        )],
    };
    let svg = whole(&map).to_svg(&colors);
    assert!(
        svg.contains(">a&lt;b&gt; &amp; &quot;c&quot; </text>"),
        "{svg}"
    );
    assert!(svg.contains(">한글 &amp; &lt;열&gt;</text>"), "{svg}");
    assert!(!svg.contains(['\0', '\u{1}']));
    assert_eq!(svg.matches("<circle").count(), 1);
    assert_eq!(svg.matches("<g").count(), svg.matches("</g>").count());
    let empty = Diagram::default().to_svg(&colors);
    assert!(empty.contains("viewBox=\"-80 -80 160 160\""), "{empty}");
}

#[test]
fn hidden_columns_are_told_in_both_languages() {
    let mut table = whole(&shop()).tables.remove(0);
    table.hidden = 3;
    assert_eq!(table.hidden_text(), "… 외 3개");
    with_language(Language::English, || {
        assert_eq!(table.hidden_text(), "… 3 more");
    });
}

/// 테이블 1,000개의 배치 시간. `cargo test --release -p dadb-core --lib diagram -- --ignored --nocapture`
#[test]
#[ignore = "시간을 잰다"]
fn layout_timing() {
    for (tables, links) in [(200, 300), (1_000, 1_500), (5_000, 7_500)] {
        let map = random_map(7, tables, links);
        let started = std::time::Instant::now();
        let diagram = whole(&map);
        println!(
            "테이블 {tables}, 외래 키 {links}: {:?}, {:?}",
            started.elapsed(),
            diagram.bounds()
        );
    }
}
