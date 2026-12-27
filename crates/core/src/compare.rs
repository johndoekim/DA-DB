//! 두 스키마나 두 관계의 구조를 견준다(#174). I/O가 없는 순수 함수다.
//!
//! 짝은 이름으로 짓는다. 똑같은 이름이 없으면 대소문자만 다른 것과 짝짓고 이름이 다르다고 적는다(MySQL 서버는 설정에 따라 이름을
//! 소문자로 바꿔 저장한다). 제약과 인덱스는 이름이 달라도 정의가 같으면 짝이다. 서버가 지은 이름은 서버마다 다르다.
//!
//! 값은 언어 설정과 상관없는 SQL 표기로 담는다. 화면의 언어를 바꿔도 다시 견줄 필요가 없다.

use std::collections::{HashMap, HashSet};

use crate::{
    ColumnSource, IdentityKind, Nullability, OutlinedColumn, OutlinedPart, OutlinedRelation,
    PartKind, RelationInfo, RelationKind, SchemaOutline, SqlDialect,
};

mod text;

/// 두 스키마의 다른 곳.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaDiff {
    /// 한쪽에만 있거나 양쪽이 다른 관계. 이름순이다.
    pub relations: Vec<RelationDiff>,
    /// 다른 곳이 없는 관계의 수.
    pub same: usize,
    /// 정렬 규칙을 적지 않은 열이 따르는 기본값이 다르면 그 둘.
    pub collations: Option<[Box<str>; 2]>,
}

/// 관계 하나의 다른 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationDiff {
    /// 기준과 비교 대상에서의 이름과 종류. 없는 쪽은 `None`이다.
    pub sides: [Option<RelationInfo>; 2],
    /// 다른 곳. 한쪽에만 있는 관계는 비어 있다.
    pub changes: Vec<Change>,
}

/// 다른 곳 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// 다른 것이 있는 자리.
    pub place: DiffPlace,
    /// 그 자리의 무엇이 다른지.
    pub aspect: Aspect,
    /// 기준과 비교 대상의 값. 없으면 `None`이다.
    pub values: [Option<Box<str>>; 2],
}

/// 다른 것이 있는 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffPlace {
    /// 관계 자신.
    Relation,
    /// 열. 두 쪽의 이름이 다르면 기준의 것이다.
    Column(Box<str>),
    /// 제약이나 인덱스. 이름이 없으면 `None`이고, 두 쪽이 다르면 기준의 것이다.
    Part(PartKind, Option<Box<str>>),
}

/// 다른 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Aspect {
    /// 있고 없음, 또는 정의 전체.
    Definition,
    /// 이름.
    Name,
    /// 테이블인지 뷰인지.
    Kind,
    /// 관계 전체에 건 설정.
    Options,
    /// 주석.
    Comment,
    /// 열의 타입.
    Type,
    /// NULL을 받는지.
    Null,
    /// 값을 넣지 않았을 때 어디서 오는지.
    Source,
    /// 정렬 규칙.
    Collation,
    /// 열의 그 밖의 속성.
    Extra,
    /// 열의 순서. 값은 양쪽에 다 있는 열의 이름이다.
    Order,
    /// 정의를 읽지 못해 견주지 못했다. 값은 읽지 못한 것의 이름이고, 뷰의 본문이면 빈 글이다.
    Unread,
}

impl Change {
    /// 제약이나 인덱스의 이름만 다른지. 서버가 이름을 지으면 늘 다르므로 화면은 처음에 숨긴다.
    #[must_use]
    pub fn is_part_name(&self) -> bool {
        self.aspect == Aspect::Name && matches!(self.place, DiffPlace::Part(..))
    }
}

/// 관계가 어느 쪽에 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// 양쪽에 있다.
    Both,
    /// 기준에만 있다.
    OnlyBase,
    /// 비교 대상에만 있다.
    OnlyOther,
}

impl RelationDiff {
    /// 어느 쪽에 있는지.
    #[must_use]
    pub fn presence(&self) -> Presence {
        match &self.sides {
            [Some(_), None] => Presence::OnlyBase,
            [None, Some(_)] => Presence::OnlyOther,
            _ => Presence::Both,
        }
    }

    /// 보일 이름과 종류. 기준의 것이고 없으면 비교 대상의 것이다.
    #[must_use]
    pub fn shown(&self) -> Option<&RelationInfo> {
        let [base, other] = &self.sides;
        base.as_ref().or(other.as_ref())
    }

    /// 보일 이름.
    #[must_use]
    pub fn name(&self) -> &str {
        self.shown().map_or("", |relation| &relation.name)
    }
}

/// 제약과 인덱스의 이름만 다른 것을 다른 것으로 볼지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartNames {
    /// 다른 것으로 본다.
    Shown,
    /// 같은 것으로 본다.
    Hidden,
}

/// 관계의 수.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffCounts {
    /// 양쪽이 같은 것.
    pub same: usize,
    /// 양쪽에 있지만 다른 것.
    pub changed: usize,
    /// 기준에만 있는 것.
    pub only_base: usize,
    /// 비교 대상에만 있는 것.
    pub only_other: usize,
}

impl SchemaDiff {
    /// 보일 관계와 그 안의 다른 곳.
    pub fn shown(&self, names: PartNames) -> impl Iterator<Item = (&RelationDiff, Vec<&Change>)> {
        self.relations.iter().filter_map(move |relation| {
            let changes: Vec<&Change> = relation
                .changes
                .iter()
                .filter(|change| names == PartNames::Shown || !change.is_part_name())
                .collect();
            let is_same = relation.presence() == Presence::Both && changes.is_empty();
            (!is_same).then_some((relation, changes))
        })
    }

    /// 관계의 수.
    #[must_use]
    pub fn counts(&self, names: PartNames) -> DiffCounts {
        let mut counts = DiffCounts {
            same: self.same + self.relations.len(),
            ..DiffCounts::default()
        };
        for (relation, _) in self.shown(names) {
            counts.same -= 1;
            *match relation.presence() {
                Presence::Both => &mut counts.changed,
                Presence::OnlyBase => &mut counts.only_base,
                Presence::OnlyOther => &mut counts.only_other,
            } += 1;
        }
        counts
    }
}

/// 두 스키마를 견준다. `base`가 기준이다.
#[must_use]
pub fn compare(base: &SchemaOutline, other: &SchemaOutline, dialect: SqlDialect) -> SchemaDiff {
    let pairs = pair_by_name(&base.relations, &other.relations, |relation| &relation.name);
    let mut diff = SchemaDiff::default();
    for pair in pairs {
        let found = match pair {
            (Some(base), Some(other)) => {
                let mut found = compare_relations(base, other, dialect);
                if base.name != other.name {
                    let names = [Some(base.name.clone()), Some(other.name.clone())];
                    found
                        .changes
                        .insert(0, change(DiffPlace::Relation, Aspect::Name, names));
                }
                if found.changes.is_empty() {
                    diff.same += 1;
                    continue;
                }
                found
            }
            (base, other) => RelationDiff {
                sides: [base, other].map(|side| side.map(info)),
                changes: Vec::new(),
            },
        };
        diff.relations.push(found);
    }
    diff.relations.sort_by(|a, b| a.name().cmp(b.name()));
    diff.collations = collations(base, other);
    diff
}

/// 관계가 하나씩 담긴 두 구조를 견준다. 고른 두 관계라 이름이 다른 것은 말하지 않는다. 관계가 없는 쪽이 있으면 `None`이다.
#[must_use]
pub fn compare_one(
    base: &SchemaOutline,
    other: &SchemaOutline,
    dialect: SqlDialect,
) -> Option<SchemaDiff> {
    let found = compare_relations(base.relations.first()?, other.relations.first()?, dialect);
    let same = usize::from(found.changes.is_empty());
    Some(SchemaDiff {
        relations: if same == 0 { vec![found] } else { Vec::new() },
        same,
        collations: collations(base, other),
    })
}

fn collations(base: &SchemaOutline, other: &SchemaOutline) -> Option<[Box<str>; 2]> {
    match (&base.collation, &other.collation) {
        (Some(base), Some(other)) if base != other => Some([base.clone(), other.clone()]),
        _ => None,
    }
}

fn info(relation: &OutlinedRelation) -> RelationInfo {
    RelationInfo {
        name: relation.name.clone(),
        kind: relation.kind,
    }
}

/// 두 관계를 견준다. 이름은 견주지 않는다.
#[must_use]
pub fn compare_relations(
    base: &OutlinedRelation,
    other: &OutlinedRelation,
    dialect: SqlDialect,
) -> RelationDiff {
    let mut changes = Changes::default();
    changes.differ(
        &DiffPlace::Relation,
        Aspect::Kind,
        [base.kind, other.kind].map(|kind| Some(text::kind_word(kind).into())),
    );
    for (aspect, values) in [
        (Aspect::Options, [&base.options, &other.options]),
        (Aspect::Comment, [&base.comment, &other.comment]),
    ] {
        changes.differ(&DiffPlace::Relation, aspect, values.map(Clone::clone));
    }
    // 본문이 없는 뷰는 읽을 권한이 없는 것이다.
    let sealed = [base, other].map(|side| is_view(side.kind) && side.definition.is_none());
    if sealed == [false, false] {
        let bodies = [&base.definition, &other.definition].map(Clone::clone);
        changes.differ(&DiffPlace::Relation, Aspect::Definition, bodies);
    } else {
        let marks = sealed.map(|sealed| sealed.then(Box::default));
        changes.push(DiffPlace::Relation, Aspect::Unread, marks);
    }
    compare_columns(&base.columns, &other.columns, dialect, &mut changes);
    compare_parts(&base.parts, &other.parts, &mut changes);
    if !(base.unread.is_empty() && other.unread.is_empty()) {
        let names = [base, other].map(|side| {
            let names: Vec<&str> = side.unread.iter().map(|name| &**name).collect();
            (!names.is_empty()).then(|| names.join(", ").into())
        });
        changes.push(DiffPlace::Relation, Aspect::Unread, names);
    }
    RelationDiff {
        sides: [base, other].map(|side| Some(info(side))),
        changes: changes.0,
    }
}

fn is_view(kind: RelationKind) -> bool {
    matches!(kind, RelationKind::View | RelationKind::MaterializedView)
}

fn change(place: DiffPlace, aspect: Aspect, values: [Option<Box<str>>; 2]) -> Change {
    Change {
        place,
        aspect,
        values,
    }
}

#[derive(Default)]
struct Changes(Vec<Change>);

impl Changes {
    fn push(&mut self, place: DiffPlace, aspect: Aspect, values: [Option<Box<str>>; 2]) {
        self.0.push(change(place, aspect, values));
    }

    /// 두 값이 다르면 담는다.
    fn differ(&mut self, place: &DiffPlace, aspect: Aspect, values: [Option<Box<str>>; 2]) {
        if values[0] != values[1] {
            self.push(place.clone(), aspect, values);
        }
    }
}

/// 이름으로 지은 짝. 똑같은 이름이 먼저이고, 남은 것은 대소문자만 다른 것끼리다. `base`의 순서로 오고 `other`에만 있는 것이 뒤에 온다.
fn pair_by_name<'a, T>(
    base: &'a [T],
    other: &'a [T],
    name: impl Fn(&T) -> &str,
) -> Vec<(Option<&'a T>, Option<&'a T>)> {
    let exact: HashMap<&str, usize> = other
        .iter()
        .enumerate()
        .map(|(at, item)| (name(item), at))
        .collect();
    let mut partners: Vec<Option<usize>> = base
        .iter()
        .map(|item| exact.get(name(item)).copied())
        .collect();
    let mut taken: HashSet<usize> = partners.iter().flatten().copied().collect();
    if taken.len() < base.len() && taken.len() < other.len() {
        let mut folded: HashMap<String, usize> = HashMap::new();
        for (at, item) in other.iter().enumerate() {
            if !taken.contains(&at) {
                folded.entry(name(item).to_lowercase()).or_insert(at);
            }
        }
        for (partner, item) in partners.iter_mut().zip(base) {
            if partner.is_none() {
                *partner = folded.remove(&name(item).to_lowercase());
                taken.extend(*partner);
            }
        }
    }
    let left = other
        .iter()
        .enumerate()
        .filter(|(at, _)| !taken.contains(at))
        .map(|(_, item)| (None, Some(item)));
    base.iter()
        .zip(&partners)
        .map(|(item, partner)| (Some(item), partner.map(|at| &other[at])))
        .chain(left)
        .collect()
}

fn compare_columns(
    base: &[OutlinedColumn],
    other: &[OutlinedColumn],
    dialect: SqlDialect,
    changes: &mut Changes,
) {
    fn name(column: &OutlinedColumn) -> &str {
        &column.detail.meta.name
    }
    let pairs = pair_by_name(base, other, name);
    for pair in &pairs {
        let (Some(base), Some(other)) = *pair else {
            let sides: [Option<&OutlinedColumn>; 2] = [pair.0, pair.1];
            if let Some(only) = pair.0.or(pair.1) {
                changes.push(
                    DiffPlace::Column(name(only).into()),
                    Aspect::Definition,
                    sides.map(|side| side.map(|column| text::column(column, dialect).into())),
                );
            }
            continue;
        };
        let place = DiffPlace::Column(name(base).into());
        let sides = [base, other];
        for (aspect, values) in [
            (Aspect::Name, sides.map(|side| Some(name(side).into()))),
            (
                Aspect::Type,
                sides.map(|side| Some(side.detail.meta.type_name.clone())),
            ),
            (
                Aspect::Null,
                sides.map(|side| Some(text::null_word(side).into())),
            ),
            (
                Aspect::Source,
                sides.map(|side| {
                    let source = side.detail.source.as_ref()?;
                    Some(text::source(source, dialect).into())
                }),
            ),
            (Aspect::Collation, sides.map(|side| side.collation.clone())),
            (Aspect::Extra, sides.map(|side| side.extra.clone())),
            (
                Aspect::Comment,
                sides.map(|side| side.detail.comment.clone()),
            ),
        ] {
            changes.differ(&place, aspect, values);
        }
    }
    // 양쪽에 다 있는 열의 차례만 본다. 한쪽에만 있는 열이 어디에 있는지는 순서의 차이가 아니다.
    let both: Vec<(&str, &str)> = pairs
        .iter()
        .filter_map(|(base, other)| Some((name((*base)?), name((*other)?))))
        .collect();
    let place_in_other: HashMap<&str, usize> = other
        .iter()
        .enumerate()
        .map(|(at, column)| (name(column), at))
        .collect();
    let mut reordered = both.clone();
    reordered.sort_by_key(|(_, other)| place_in_other.get(other));
    if both != reordered {
        let list = |names: Vec<&str>| -> Option<Box<str>> { Some(names.join(", ").into()) };
        changes.push(
            DiffPlace::Relation,
            Aspect::Order,
            [
                list(both.iter().map(|(base, _)| *base).collect()),
                list(reordered.iter().map(|(_, other)| *other).collect()),
            ],
        );
    }
}

/// 제약과 인덱스의 짝을 짓는다. 앞의 방법으로 짝지은 것은 뒤의 방법에서 뺀다.
///
/// 1. 이름과 정의가 같은 것. 다른 곳이 없다.
/// 2. 이름이 같은 것. 정의가 다르다.
/// 3. 정의가 같은 것. 이름만 다르다.
/// 4. 하나뿐인 기본 키끼리, 같은 열의 외래 키끼리. 이름도 정의도 다르다.
///
/// 남은 것은 한쪽에만 있다.
fn compare_parts(base: &[OutlinedPart], other: &[OutlinedPart], changes: &mut Changes) {
    type Same = fn(&OutlinedPart, &OutlinedPart) -> bool;
    const WAYS: [Same; 4] = [
        |a, b| a == b,
        |a, b| a.kind == b.kind && a.name.is_some() && a.name == b.name,
        |a, b| a.kind == b.kind && a.text == b.text,
        |a, b| a.kind == b.kind && own_columns(a).is_some_and(|own| own_columns(b) == Some(own)),
    ];
    let mut partners: Vec<Option<usize>> = vec![None; base.len()];
    let mut taken = vec![false; other.len()];
    for same in WAYS {
        for (partner, part) in partners.iter_mut().zip(base) {
            if partner.is_some() {
                continue;
            }
            let found = other
                .iter()
                .enumerate()
                .position(|(at, candidate)| !taken[at] && same(part, candidate));
            if let Some(at) = found {
                taken[at] = true;
                *partner = Some(at);
            }
        }
    }
    let left = other.iter().zip(&taken).filter(|(_, taken)| !**taken);
    let pairs = base
        .iter()
        .zip(&partners)
        .map(|(part, partner)| (Some(part), partner.map(|at| &other[at])))
        .chain(left.map(|(part, _)| (None, Some(part))));
    let mut found: Vec<(PartKind, Change)> = Vec::new();
    for (base, other) in pairs {
        let Some(shown) = base.or(other) else {
            continue;
        };
        let sides = [base, other];
        let texts = sides.map(|side| side.map(|part| part.text.clone()));
        let names = sides.map(|side| side.and_then(|part| part.name.clone()));
        let place = DiffPlace::Part(shown.kind, shown.name.clone());
        let renamed = base.is_some() && other.is_some() && names[0] != names[1];
        if texts[0] != texts[1] {
            found.push((shown.kind, change(place.clone(), Aspect::Definition, texts)));
        }
        if renamed {
            found.push((shown.kind, change(place, Aspect::Name, names)));
        }
    }
    // 종류끼리 모은다. 그 안에서는 기준의 순서다.
    found.sort_by_key(|(kind, _)| *kind);
    changes
        .0
        .extend(found.into_iter().map(|(_, change)| change));
}

/// 이름과 정의가 모두 달라도 같은 것을 고친 것으로 볼 열쇠. 기본 키는 관계에 하나뿐이고, 외래 키는 자기 열이 같으면 짝이다.
fn own_columns(part: &OutlinedPart) -> Option<&str> {
    match part.kind {
        PartKind::PrimaryKey => Some(""),
        PartKind::ForeignKey => Some(part.text.split_once(" REFERENCES ")?.0),
        PartKind::Unique | PartKind::Check | PartKind::Exclusion | PartKind::Index => None,
    }
}

#[cfg(test)]
mod tests;
