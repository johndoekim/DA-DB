//! 구조 비교(#174)가 읽는 구조를 실제 DB에서 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.
//!
//! 같은 문장으로 만든 두 스키마의 구조가 같은지, 한쪽의 속성을 하나씩 바꾸면 그 자리만 달라지는지를 본다.

use dadb_core::{
    ColumnSource, Connection, Nullability, OutlinedColumn, OutlinedRelation, SchemaOutline,
};

/// 고치는 문장들과 달라져야 할 줄. 줄의 모양은 [`differences`]와 같다.
pub type Case = (&'static [&'static str], &'static [&'static str]);

/// 스키마 전체를 읽는다. 관계를 하나씩 읽은 것과 같아야 한다.
pub async fn read(conn: &mut dyn Connection, schema: &str) -> SchemaOutline {
    let outline = conn
        .schema_outline(schema, None)
        .await
        .expect("스키마의 구조를 읽어야 한다");
    let names: Vec<_> = outline.relations.iter().map(|found| &found.name).collect();
    let listed = conn
        .relations(schema)
        .await
        .expect("관계 목록을 읽어야 한다");
    let listed: Vec<_> = listed.iter().map(|relation| &relation.name).collect();
    assert_eq!(names, listed, "트리와 같은 관계");
    for relation in &outline.relations {
        let alone = conn
            .schema_outline(schema, Some(&relation.name))
            .await
            .expect("관계 하나의 구조를 읽어야 한다");
        assert_eq!(
            alone.relations,
            std::slice::from_ref(relation),
            "하나만 읽은 {}",
            relation.name
        );
        assert_eq!(alone.collation, outline.collation);
        // 없는 테이블을 읽는 뷰처럼 열을 알 수 없는 관계는 이름과 본문만 있다.
        let expected = match conn.relation_details(schema, &relation.name).await {
            Ok(details) => details.expect("있는 관계다").columns,
            Err(_) => Vec::new(),
        };
        let expected: Vec<_> = expected.iter().map(|column| &column.meta.name).collect();
        let found: Vec<_> = relation
            .columns
            .iter()
            .map(|column| &column.detail.meta.name)
            .collect();
        assert_eq!(found, expected, "{}의 열", relation.name);
    }
    outline
}

/// 없는 스키마와 없는 관계는 비어 있다.
pub async fn nothing_is_empty(conn: &mut dyn Connection, schema: &str) {
    for (schema, relation) in [("없는 스키마", None), (schema, Some("없는 관계"))] {
        let outline = conn
            .schema_outline(schema, relation)
            .await
            .expect("없는 것도 에러가 아니다");
        assert_eq!(outline.relations, [], "{schema} {relation:?}");
    }
}

/// 테이블 1,000개를 만드는 문장. 테이블마다 열 12개, 기본 키, 외래 키, 인덱스 둘이다. `{s}`는 스키마이고,
/// `{home}`과 `{index}`는 테이블과 인덱스의 이름 앞에 쓸 스키마(점까지)다.
pub fn many_tables() -> impl Iterator<Item = String> {
    (0..1_000).flat_map(|n: usize| {
        let columns: Vec<String> = (0..10).map(|c| format!("c{c} varchar(50)")).collect();
        let parent = n.saturating_sub(1);
        [
            format!(
                "CREATE TABLE {{s}}.t{n} (id int NOT NULL PRIMARY KEY, {}, up int, FOREIGN KEY (up) REFERENCES {{home}}t{parent} (id))",
                columns.join(", ")
            ),
            format!("CREATE INDEX {{index}}t{n}_a ON {{home}}t{n} (c0, c1)"),
            format!("CREATE INDEX {{index}}t{n}_b ON {{home}}t{n} (c2)"),
        ]
    })
}

/// [`many_tables`]를 다섯 번 읽은 시간.
#[expect(clippy::print_stdout, reason = "측정용 시험의 출력이다")]
pub async fn time_reading(conn: &mut dyn Connection, schema: &str) {
    for _ in 0..5 {
        let started = std::time::Instant::now();
        let outline = conn
            .schema_outline(schema, None)
            .await
            .expect("스키마의 구조를 읽어야 한다");
        println!(
            "테이블 {}개: {:?}",
            outline.relations.len(),
            started.elapsed()
        );
    }
}

/// 두 구조에서 다른 줄. `base`에만 있는 줄 앞에는 `- `, `other`에만 있는 줄 앞에는 `+ `를 붙인다.
pub fn differences(base: &SchemaOutline, other: &SchemaOutline) -> Vec<String> {
    let (base, other) = (lines(base), lines(other));
    let only = |mark: &'static str, from: &[String], other: &[String]| -> Vec<String> {
        from.iter()
            .filter(|line| !other.contains(line))
            .map(|line| format!("{mark} {line}"))
            .collect()
    };
    let mut found = only("-", &base, &other);
    found.extend(only("+", &other, &base));
    found
}

/// 구조를 글로. 관계, 열, 제약과 인덱스마다 한 줄이다.
pub fn lines(outline: &SchemaOutline) -> Vec<String> {
    outline.relations.iter().flat_map(relation_lines).collect()
}

fn relation_lines(relation: &OutlinedRelation) -> Vec<String> {
    let name = &relation.name;
    let mut head = format!("{name} {:?}", relation.kind);
    for (label, text) in [
        (" ", &relation.options),
        (" # ", &relation.comment),
        (" AS ", &relation.definition),
    ] {
        if let Some(text) = text {
            head = head + label + &text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    let mut found = vec![head];
    found.extend(
        relation
            .columns
            .iter()
            .enumerate()
            .map(|(at, column)| format!("{name}.{} {}", at + 1, column_line(column))),
    );
    found.extend(relation.parts.iter().map(|part| {
        let part_name = part.name.as_deref().unwrap_or("-");
        format!("{name} {:?} {part_name}: {}", part.kind, part.text)
    }));
    found.extend(
        relation
            .unread
            .iter()
            .map(|part| format!("{name} 읽지 못함: {part}")),
    );
    found
}

fn column_line(column: &OutlinedColumn) -> String {
    let detail = &column.detail;
    let mut line = format!("{} {}", detail.meta.name, detail.meta.type_name);
    if detail.meta.nullability == Nullability::NotNull {
        line.push_str(" NOT NULL");
    }
    match &detail.source {
        None => {}
        Some(ColumnSource::Default(value)) => line = line + " DEFAULT " + value,
        Some(ColumnSource::Identity(kind)) => line = format!("{line} {kind:?}"),
        Some(ColumnSource::Generated { expression, stored }) => {
            line = format!(
                "{line} = {expression}{}",
                if *stored { " STORED" } else { "" }
            );
        }
    }
    for (label, text) in [
        (" COLLATE ", &column.collation),
        (" ", &column.extra),
        (" # ", &detail.comment),
    ] {
        if let Some(text) = text {
            line = line + label + text;
        }
    }
    line
}
