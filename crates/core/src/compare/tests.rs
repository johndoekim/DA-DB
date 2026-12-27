use super::{
    Aspect, Change, DiffCounts, DiffPlace, PartNames, Presence, RelationDiff, compare, compare_one,
    compare_relations,
};
use crate::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, Language, Nullability,
    OutlinedColumn, OutlinedPart, OutlinedRelation, PartKind, RelationInfo, RelationKind,
    SchemaOutline, SqlDialect, with_language,
};

const PG: SqlDialect = SqlDialect::Postgres;

fn column(name: &str, type_name: &str) -> OutlinedColumn {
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

fn part(kind: PartKind, name: &str, text: &str) -> OutlinedPart {
    OutlinedPart {
        kind,
        name: (!name.is_empty()).then(|| name.into()),
        text: text.into(),
    }
}

fn table(name: &str, columns: &[&str], parts: &[OutlinedPart]) -> OutlinedRelation {
    let mut table = OutlinedRelation::bare(RelationInfo {
        name: name.into(),
        kind: RelationKind::Table,
    });
    table.columns = columns.iter().map(|name| column(name, "int")).collect();
    table.parts = parts.to_vec();
    table
}

fn view(name: &str, body: Option<&str>) -> OutlinedRelation {
    let mut view = table(name, &["a"], &[]);
    view.kind = RelationKind::View;
    view.definition = body.map(Into::into);
    view
}

fn outline(relations: &[OutlinedRelation]) -> SchemaOutline {
    SchemaOutline {
        relations: relations.to_vec(),
        collation: None,
    }
}

/// 다른 곳마다 `이름: 기준 → 대상`.
fn told(changes: &[Change]) -> Vec<String> {
    changes
        .iter()
        .map(|change| {
            let [base, other] = change.shown_values();
            format!("{}: {base} → {other}", change.label())
        })
        .collect()
}

fn between(base: &OutlinedRelation, other: &OutlinedRelation) -> Vec<String> {
    told(&compare_relations(base, other, PG).changes)
}

#[test]
fn relations_are_paired_by_name() {
    let base = outline(&[
        table("Orders", &["a"], &[]),
        table("Users", &["a"], &[]),
        table("gone", &["a"], &[]),
        table("logs", &["a"], &[]),
        table("orders", &["b"], &[]),
    ]);
    let other = outline(&[
        table("fresh", &["a"], &[]),
        table("logs", &["b"], &[]),
        table("orders", &["b"], &[]),
        table("users", &["a"], &[]),
    ]);
    let diff = compare(&base, &other, PG);
    let found: Vec<_> = diff
        .relations
        .iter()
        .map(|relation| {
            (
                relation.name(),
                relation.presence(),
                told(&relation.changes),
            )
        })
        .collect();
    let none = Vec::new;
    assert_eq!(
        found,
        [
            // 똑같은 이름(`orders`)이 먼저 짝이 되어 남는다.
            ("Orders", Presence::OnlyBase, none()),
            (
                "Users",
                Presence::Both,
                vec!["이름: Users → users".to_owned()]
            ),
            ("fresh", Presence::OnlyOther, none()),
            ("gone", Presence::OnlyBase, none()),
            (
                "logs",
                Presence::Both,
                vec!["열 a: int → 없음".to_owned(), "열 b: 없음 → int".to_owned()]
            ),
        ]
    );
    assert_eq!(
        diff.counts(PartNames::Hidden),
        DiffCounts {
            same: 1,
            changed: 2,
            only_base: 2,
            only_other: 1
        }
    );
}

#[test]
fn each_column_attribute_is_told_apart() {
    let base = table("t", &["a", "b"], &[]);
    let mut other = base.clone();
    let changed = &mut other.columns[0];
    changed.detail.meta.name = "A".into();
    changed.detail.meta.type_name = "text".into();
    changed.detail.meta.nullability = Nullability::NotNull;
    changed.detail.source = Some(ColumnSource::Default("'x'".into()));
    changed.detail.comment = Some("설명".into());
    changed.collation = Some("C".into());
    changed.extra = Some("INVISIBLE".into());
    assert_eq!(
        between(&base, &other),
        [
            "열 a · 이름: a → A",
            "열 a · 타입: int → text",
            "열 a · NULL 허용: NULL → NOT NULL",
            "열 a · 기본값: 없음 → DEFAULT 'x'",
            "열 a · 정렬 규칙: 없음 → C",
            "열 a · 그 밖의 속성: 없음 → INVISIBLE",
            "열 a · 주석: 없음 → 설명",
        ]
    );
    other.columns.remove(1);
    other.columns[0] = base.columns[0].clone();
    let mut whole = column("c", "text");
    whole.detail.meta.nullability = Nullability::NotNull;
    whole.detail.comment = Some("it's".into());
    whole.detail.source = Some(ColumnSource::Generated {
        expression: "a + 1".into(),
        stored: true,
    });
    other.columns.push(whole);
    assert_eq!(
        between(&base, &other),
        [
            "열 b: int → 없음",
            "열 c: 없음 → text NOT NULL AS (a + 1) STORED COMMENT 'it''s'",
        ]
    );
}

#[test]
fn order_is_told_only_for_shared_columns() {
    let of = |columns: &[&str]| table("t", columns, &[]);
    // 사이에 낀 새 열은 순서의 차이가 아니다.
    assert_eq!(
        between(&of(&["a", "b", "c"]), &of(&["a", "x", "b", "c"])),
        ["열 x: 없음 → int"]
    );
    assert_eq!(
        between(&of(&["a", "b", "c"]), &of(&["c", "a", "B"])),
        ["열 b · 이름: b → B", "열 순서: a, b, c → c, a, B",]
    );
}

#[test]
fn parts_are_paired_by_name_then_definition() {
    use PartKind::{Check, ForeignKey, Index, PrimaryKey, Unique};
    let of = |parts: &[OutlinedPart]| table("t", &["a"], parts);
    // 이름이 같으면 정의가 다르다고, 정의가 같으면 이름이 다르다고 한다.
    let base = of(&[
        part(Unique, "one", "UNIQUE (a)"),
        part(Index, "x", "INDEX (a)"),
        part(Index, "y", "INDEX (b)"),
    ]);
    let other = of(&[
        part(Unique, "two", "UNIQUE (a)"),
        part(Index, "x", "INDEX (b)"),
        part(Index, "z", "INDEX (a)"),
    ]);
    assert_eq!(
        between(&base, &other),
        [
            "고유 제약 one · 이름: one → two",
            "인덱스 x: INDEX (a) → INDEX (b)",
            "인덱스 y: INDEX (b) → 없음",
            "인덱스 z: 없음 → INDEX (a)",
        ]
    );
    // 정의가 같은 인덱스가 여럿이면 하나씩 짝짓고 남는 것을 말한다.
    let twice = of(&[part(Index, "x", "INDEX (a)"), part(Index, "y", "INDEX (a)")]);
    let once = of(&[part(Index, "y", "INDEX (a)")]);
    assert_eq!(between(&twice, &once), ["인덱스 x: INDEX (a) → 없음"]);
    // 서버가 지은 이름이 다르고 정의도 다른 기본 키와 외래 키는 고친 것으로 본다.
    let base = of(&[
        part(PrimaryKey, "PK__1", "PRIMARY KEY (a)"),
        part(ForeignKey, "", "FOREIGN KEY (a) REFERENCES u(id)"),
        part(Check, "", "CHECK (a > 0)"),
    ]);
    let other = of(&[
        part(PrimaryKey, "PK__2", "PRIMARY KEY (a, b)"),
        part(
            ForeignKey,
            "",
            "FOREIGN KEY (a) REFERENCES u(id) ON DELETE CASCADE",
        ),
        part(ForeignKey, "", "FOREIGN KEY (b) REFERENCES u(id)"),
        part(Check, "", "CHECK (a > 0)"),
    ]);
    assert_eq!(
        between(&base, &other),
        [
            "기본 키 PK__1: PRIMARY KEY (a) → PRIMARY KEY (a, b)",
            "기본 키 PK__1 · 이름: PK__1 → PK__2",
            "외래 키: FOREIGN KEY (a) REFERENCES u(id) → FOREIGN KEY (a) REFERENCES u(id) ON DELETE CASCADE",
            "외래 키: 없음 → FOREIGN KEY (b) REFERENCES u(id)",
        ]
    );
}

#[test]
fn only_different_names_can_be_hidden() {
    let one = part(PartKind::Unique, "one", "UNIQUE (a)");
    let two = part(PartKind::Unique, "two", "UNIQUE (a)");
    let base = outline(&[
        table("both", &["a", "b"], std::slice::from_ref(&one)),
        table("names", &["a"], &[one]),
    ]);
    let other = outline(&[
        table("both", &["a"], std::slice::from_ref(&two)),
        table("names", &["a"], &[two]),
    ]);
    let diff = compare(&base, &other, PG);
    let shown = |names| {
        diff.shown(names)
            .map(|(relation, changes)| (relation.name(), changes.len()))
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(PartNames::Shown), [("both", 2), ("names", 1)]);
    assert_eq!(shown(PartNames::Hidden), [("both", 1)]);
    assert_eq!(
        diff.summary(PartNames::Shown),
        "같음 0 · 다름 2 · 기준에만 0 · 대상에만 0"
    );
    assert_eq!(
        diff.summary(PartNames::Hidden),
        "같음 1 · 다름 1 · 기준에만 0 · 대상에만 0"
    );
}

#[test]
fn unread_definitions_are_not_the_same() {
    let sealed = view("v", None);
    let open = view("v", Some("SELECT 1"));
    let unread = "비교하지 못함: 뷰의 본문을 볼 권한이 없음 → ";
    assert_eq!(between(&sealed, &open), [format!("{unread}읽음")]);
    assert_eq!(
        between(&sealed, &sealed),
        [format!("{unread}뷰의 본문을 볼 권한이 없음")]
    );
    let mut hidden = table("t", &["a"], &[]);
    hidden.unread = vec!["positive".into(), "some".into()];
    assert_eq!(
        between(&table("t", &["a"], &[]), &hidden),
        ["비교하지 못함: 읽음 → 정의를 볼 권한이 없음: positive, some"]
    );
}

#[test]
fn relation_attributes_are_told() {
    let base = table("t", &["a"], &[]);
    let mut other = view("t", Some("SELECT 1 AS a"));
    other.options = Some("WITH (security_barrier=true)".into());
    other.comment = Some("설명".into());
    assert_eq!(
        between(&base, &other),
        [
            "종류: TABLE → VIEW",
            "설정: 없음 → WITH (security_barrier=true)",
            "주석: 없음 → 설명",
            "정의: 없음 → SELECT 1 AS a",
        ]
    );
}

/// 이름이 다른 두 관계를 골라 견준다.
#[test]
fn chosen_relations_need_not_share_a_name() {
    let one = |relation| outline(&[relation]);
    let users = one(table("users", &["a"], &[]));
    let people = one(table("people", &["a", "b"], &[]));
    let diff = compare_one(&users, &people, PG).unwrap();
    let [found] = &diff.relations[..] else {
        panic!("{diff:?}");
    };
    assert_eq!(told(&found.changes), ["열 b: 없음 → int"]);
    assert_eq!(diff.same, 0);
    let copy = one(table("copy", &["a"], &[]));
    assert_eq!(
        compare_one(&users, &copy, PG)
            .unwrap()
            .counts(PartNames::Shown),
        DiffCounts {
            same: 1,
            ..DiffCounts::default()
        }
    );
    assert_eq!(compare_one(&users, &outline(&[]), PG), None);
}

/// 목록의 한 줄에는 처음으로 다른 곳이 보인다.
#[test]
fn preview_starts_where_the_texts_part() {
    let preview = |base: &str, other: &str| {
        let changes = compare_relations(&view("v", Some(base)), &view("v", Some(other)), PG);
        changes.changes[0].previews()
    };
    assert_eq!(preview("SELECT 1", "SELECT 2"), ["SELECT 1", "SELECT 2"]);
    assert_eq!(
        preview("SELECT a,\n  b\nFROM t\nWHERE a", "SELECT a,\n  c\nFROM t"),
        ["… b …", "… c …"]
    );
    assert_eq!(preview("SELECT a\nFROM t", "SELECT a"), ["… FROM t", "…"]);
    let long = format!("select {} from ", "`컬럼`,".repeat(30));
    let [base, other] = preview(&format!("{long}one"), &format!("{long}two"));
    assert!(
        base.starts_with("… ") && base.ends_with("from one"),
        "{base}"
    );
    assert!(other.ends_with("from two"), "{other}");
    assert!(base.chars().count() < 40, "{base}");
}

#[test]
#[ignore = "시간을 잰다"]
fn comparison_timing() {
    let columns: Vec<String> = (0..20).map(|n| format!("column_{n}")).collect();
    let names: Vec<&str> = columns.iter().map(String::as_str).collect();
    let schema = |changed: usize| {
        let relations: Vec<_> = (0..5_000)
            .map(|n| {
                let indexes: Vec<_> = (0..5)
                    .map(|i| {
                        part(
                            PartKind::Index,
                            &format!("ix_{n}_{i}"),
                            &format!("INDEX (c{i})"),
                        )
                    })
                    .collect();
                let mut relation = table(&format!("table_{n:05}"), &names, &indexes);
                if n % changed == 0 {
                    relation.columns[3].detail.meta.type_name = "text".into();
                    relation.columns.swap(7, 8);
                }
                relation
            })
            .collect();
        outline(&relations)
    };
    let (base, other) = (schema(usize::MAX), schema(1));
    let started = std::time::Instant::now();
    let diff = compare(&base, &other, PG);
    println!(
        "테이블 5,000개: {:?}, 다름 {}",
        started.elapsed(),
        diff.relations.len()
    );
}

#[test]
fn report_can_be_pasted() {
    let mut base = outline(&[
        table("gone", &["a"], &[]),
        table("same", &["a"], &[]),
        view("v", Some("SELECT 1\nFROM t")),
    ]);
    let mut other = outline(&[
        table("fresh", &["a"], &[]),
        table("same", &["a"], &[]),
        view("v", Some("SELECT 2")),
    ]);
    base.collation = Some("ko_KR".into());
    other.collation = Some("C".into());
    let diff = compare(&base, &other, PG);
    let report = || diff.report(["개발 · public", "운영 · public"], PartNames::Hidden);
    assert_eq!(
        report(),
        "구조 비교\n기준: 개발 · public\n대상: 운영 · public\n\
         같음 1 · 다름 1 · 기준에만 1 · 대상에만 1\n\
         기본 정렬 규칙: ko_KR / C\n\
         \nfresh: 대상에만 있음\n\
         \ngone: 기준에만 있음\n\
         \nv\n  정의\n    기준: SELECT 1\n      FROM t\n    대상: SELECT 2\n"
    );
    assert!(
        with_language(Language::English, report).contains(
            "\nv\n  Definition\n    Base: SELECT 1\n      FROM t\n    Target: SELECT 2\n"
        )
    );
}

/// 되풀이해도 같은 수를 내는 난수.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % limit
    }

    fn pick<'a>(&mut self, words: &[&'a str]) -> &'a str {
        let count = u64::try_from(words.len()).unwrap();
        words[usize::try_from(self.below(count)).unwrap()]
    }

    fn schema(&mut self) -> SchemaOutline {
        const NAMES: [&str; 8] = ["a", "A", "b", "B", "c", "d", "가", "나"];
        const KINDS: [PartKind; 3] = [PartKind::PrimaryKey, PartKind::ForeignKey, PartKind::Index];
        const TEXTS: [&str; 4] = [
            "(a) REFERENCES t",
            "(a) REFERENCES u",
            "(b) REFERENCES t",
            "(b)",
        ];
        let relations = NAMES
            .into_iter()
            .filter_map(|name| {
                if self.below(4) == 0 {
                    return None;
                }
                let mut relation = table(name, &[], &[]);
                for _ in 0..self.below(5) {
                    let name = self.pick(&NAMES);
                    if relation
                        .columns
                        .iter()
                        .all(|c| &*c.detail.meta.name != name)
                    {
                        let of = self.pick(&["int", "text"]);
                        relation.columns.push(column(name, of));
                    }
                }
                for _ in 0..self.below(5) {
                    let kind = KINDS[usize::try_from(self.below(3)).unwrap()];
                    let name = self.pick(&["", "x", "y"]);
                    relation.parts.push(part(kind, name, self.pick(&TEXTS)));
                }
                Some(relation)
            })
            .collect::<Vec<_>>();
        outline(&relations)
    }
}

/// 어떤 구조든 자기 자신과는 같고, 방향을 바꾸면 같은 차이가 거꾸로 나온다.
#[test]
fn comparison_is_reflexive_and_symmetric() {
    let mut numbers = Numbers(174);
    for _ in 0..500 {
        let (one, two) = (numbers.schema(), numbers.schema());
        let same = compare(&one, &one, PG);
        assert_eq!(same.relations, [] as [RelationDiff; 0], "{one:#?}");
        assert_eq!(same.same, one.relations.len());

        let (there, back) = (compare(&one, &two, PG), compare(&two, &one, PG));
        let (names, turned) = (PartNames::Shown, PartNames::Shown);
        let (there_counts, back_counts) = (there.counts(names), back.counts(turned));
        assert_eq!(
            (there_counts.same, there_counts.changed),
            (back_counts.same, back_counts.changed)
        );
        assert_eq!(there_counts.only_base, back_counts.only_other);
        for relation in &there.relations {
            let [base, other] = &relation.sides;
            let turned = back
                .relations
                .iter()
                .find(|found| found.sides == [other.clone(), base.clone()])
                .expect("거꾸로 견줘도 같은 관계가 다르다");
            // 열은 다른 것마다 자리와 값이 그대로 뒤집힌다.
            let columns = |diff: &RelationDiff, back: bool| {
                let mut found: Vec<String> = diff
                    .changes
                    .iter()
                    .filter(|change| matches!(change.place, DiffPlace::Column(_)))
                    .filter(|change| change.aspect != Aspect::Name)
                    .map(|change| {
                        let [base, other] = &change.values;
                        let (base, other) = if back { (other, base) } else { (base, other) };
                        format!("{:?} {base:?} {other:?}", change.aspect)
                    })
                    .collect();
                found.sort_unstable();
                found
            };
            assert_eq!(columns(relation, false), columns(turned, true));
        }
    }
}

/// 짝을 어떻게 짓든 제약과 인덱스를 잃지 않는다: 양쪽의 것이 저마다 한 번씩 쓰인다.
#[test]
fn every_part_is_accounted_for() {
    let mut numbers = Numbers(7);
    for _ in 0..500 {
        let (one, two) = (numbers.schema(), numbers.schema());
        for (base, other) in one.relations.iter().zip(&two.relations) {
            let changes = compare_relations(base, other, PG).changes;
            let (mut in_base, mut in_other) = (0, 0);
            for change in &changes {
                if matches!(change.place, DiffPlace::Part(..))
                    && change.aspect == Aspect::Definition
                {
                    in_base += usize::from(change.values[0].is_some());
                    in_other += usize::from(change.values[1].is_some());
                }
            }
            let paired = base.parts.len() - in_base;
            assert_eq!(other.parts.len() - in_other, paired, "{base:#?} {other:#?}");
        }
    }
}
