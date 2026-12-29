//! 구조 비교(#174)에 쓸 스키마의 구조. 테이블과 뷰의 열, 제약, 인덱스, 뷰의 본문이다.
//!
//! 드라이버가 [`Connection::schema_outline`](crate::Connection::schema_outline)으로 준다. 두 스키마의 것을 견주므로 이름과 글에
//! 자기 스키마를 적지 않는다([`without_home`]). 그러지 않으면 `public`과 `staging`의 같은 테이블이 다르게 보인다.
//!
//! 담지 않는 것은 비교에서도 빠진다: 함수, 프로시저, 시퀀스, 트리거, 권한, 소유자, 놓인 자리(테이블스페이스, 파일 그룹), 파티션 하나하나.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::{
    ColumnDetail, ForeignTarget, RelationInfo, RelationKind, SqlDialect, quote_identifier,
};

/// 스키마 하나나 관계 하나의 구조.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaOutline {
    /// 테이블과 뷰. [`Connection::relations`](crate::Connection::relations)의 순서다.
    pub relations: Vec<OutlinedRelation>,
    /// 정렬 규칙을 적지 않은 열([`OutlinedColumn::collation`]이 `None`)이 따르는 기본값. 열마다 정렬 규칙을 알려 주는 DB와 기본값이 없는
    /// DB는 `None`이다.
    pub collation: Option<Box<str>>,
}

/// 테이블이나 뷰 하나의 구조.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlinedRelation {
    /// 이름.
    pub name: Box<str>,
    /// 종류.
    pub kind: RelationKind,
    /// 주석. 없으면 `None`이다.
    pub comment: Option<Box<str>>,
    /// 테이블이나 뷰 전체에 건 설정을 SQL로 쓴 것(예: `ENGINE = MyISAM`, `UNLOGGED`, `PARTITION BY RANGE (a)`, `STRICT`). 없으면
    /// `None`이다.
    pub options: Option<Box<str>>,
    /// 뷰의 본문. 테이블이거나 읽을 권한이 없으면 `None`이다.
    pub definition: Option<Box<str>>,
    /// 열. 정의 순서다.
    pub columns: Vec<OutlinedColumn>,
    /// 제약과 인덱스. 종류, 이름, 글의 순서다.
    pub parts: Vec<OutlinedPart>,
    /// 있는 것은 알지만 정의를 읽을 권한이 없는 제약과 인덱스의 이름. 같은지 알 수 없다.
    pub unread: Vec<Box<str>>,
}

/// 열 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlinedColumn {
    /// 이름, 타입, NULL, 값이 오는 곳, 주석.
    pub detail: ColumnDetail,
    /// 정렬 규칙(collation). 서버가 타입의 기본값과 같다고 알려 주거나 글자 열이 아니면 `None`이다.
    pub collation: Option<Box<str>>,
    /// 그 밖의 속성을 SQL로 쓴 것(예: `ON UPDATE CURRENT_TIMESTAMP`, `SPARSE`). 없으면 `None`이다.
    pub extra: Option<Box<str>>,
}

/// 제약이나 인덱스 하나.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct OutlinedPart {
    /// 종류.
    pub kind: PartKind,
    /// 이름. 서버가 이름을 알려 주지 않으면(SQLite의 제약) `None`이다.
    pub name: Option<Box<str>>,
    /// 이름을 뺀 정의(예: `FOREIGN KEY (a) REFERENCES t(id) ON DELETE CASCADE`). 자기 스키마는 적지 않는다.
    pub text: Box<str>,
}

/// 제약과 인덱스의 종류. 화면에 보이는 순서다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartKind {
    /// 기본 키.
    PrimaryKey,
    /// 고유 제약.
    Unique,
    /// 외래 키.
    ForeignKey,
    /// 검사 제약.
    Check,
    /// 배제 제약(PostgreSQL).
    Exclusion,
    /// 인덱스. 제약이 만든 것은 그 제약에 들어 있어 따로 담지 않는다.
    Index,
}

impl SchemaOutline {
    /// `relations`의 관계마다 `columns`와 `parts`에서 그 관계의 것을 나누어 담는다. 앞의 값이 관계의 이름이다. 관계 안의 열
    /// 순서만 맞으면 관계끼리는 섞여 있어도 된다. `relations`에 없는 이름의 것은 버린다.
    #[must_use]
    pub fn of(
        relations: impl IntoIterator<Item = OutlinedRelation>,
        columns: impl IntoIterator<Item = (Box<str>, OutlinedColumn)>,
        parts: impl IntoIterator<Item = (Box<str>, OutlinedPart)>,
    ) -> Self {
        let (mut columns, mut parts) = (by_relation(columns), by_relation(parts));
        let relations = relations
            .into_iter()
            .map(|mut relation| {
                relation.columns = columns.remove(&relation.name).unwrap_or_default();
                relation.parts = parts.remove(&relation.name).unwrap_or_default();
                relation.parts.sort_unstable();
                relation
            })
            .collect();
        Self {
            relations,
            collation: None,
        }
    }
}

impl OutlinedRelation {
    /// 열, 제약, 인덱스가 아직 없는 관계.
    #[must_use]
    pub fn bare(info: RelationInfo) -> Self {
        Self {
            name: info.name,
            kind: info.kind,
            comment: None,
            options: None,
            definition: None,
            columns: Vec::new(),
            parts: Vec::new(),
            unread: Vec::new(),
        }
    }
}

fn by_relation<T>(found: impl IntoIterator<Item = (Box<str>, T)>) -> HashMap<Box<str>, Vec<T>> {
    let mut grouped: HashMap<Box<str>, Vec<T>> = HashMap::new();
    for (relation, item) in found {
        grouped.entry(relation).or_default().push(item);
    }
    grouped
}

/// 기본 키나 고유 제약의 정의: `PRIMARY KEY (a, b)`. `terms`는 이미 SQL로 쓴 열이나 식이다.
#[must_use]
pub fn key_text(keyword: &str, terms: &[Box<str>]) -> Box<str> {
    format!("{keyword} ({})", terms.join(", ")).into()
}

/// 외래 키의 정의: `FOREIGN KEY (a) REFERENCES t(id) ON DELETE CASCADE`. `rules`는 `ON DELETE`와 `ON UPDATE`이고 기본인
/// `NO ACTION`은 적지 않는다. 대상이 자기 스키마(`home`)에 있으면 테이블 이름만 쓴다.
#[must_use]
pub fn foreign_key_text(
    columns: &[Box<str>],
    target: &ForeignTarget,
    rules: [&str; 2],
    home: &str,
    dialect: SqlDialect,
) -> Box<str> {
    let list = |names: &[Box<str>]| {
        names
            .iter()
            .map(|name| quote_identifier(name, dialect))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let relation = quote_identifier(&target.relation, dialect);
    let mut text = format!("FOREIGN KEY ({}) REFERENCES ", list(columns));
    if &*target.schema != home {
        text.push_str(&quote_identifier(&target.schema, dialect));
        text.push('.');
    }
    text.push_str(&relation);
    // 없는 테이블을 가리켜(SQLite) 열을 모르면 적지 않는다.
    if !target.columns.is_empty() {
        text.push('(');
        text.push_str(&list(&target.columns));
        text.push(')');
    }
    for (rule, action) in ["DELETE", "UPDATE"].into_iter().zip(rules) {
        if !action.is_empty() && !action.eq_ignore_ascii_case("NO ACTION") {
            text.push_str(" ON ");
            text.push_str(rule);
            text.push(' ');
            text.push_str(action);
        }
    }
    text.into()
}

/// 서버가 돌려준 글에서 자기 스키마(`home`)의 한정을 뺀다: `staging.orders` → `orders`.
///
/// 이름의 끝부분이 같은 것(`old_staging.orders`)과 이름이 뒤따르지 않는 것(`'see staging.'`)은 그대로 둔다. 글 안의 문자열은 가리지
/// 않는다. 시퀀스의 기본값(`nextval('staging.id_seq'::regclass)`)이 문자열이기 때문이다.
#[must_use]
pub fn without_home<'a>(text: &'a str, home: &str, dialect: SqlDialect) -> Cow<'a, str> {
    let quoted = |open: char, close: char| {
        let doubled = format!("{close}{close}");
        format!("{open}{}{close}.", home.replace(close, &doubled))
    };
    let mut forms = match dialect {
        SqlDialect::Postgres | SqlDialect::Sqlite | SqlDialect::DuckDb => vec![quoted('"', '"')],
        SqlDialect::MySql | SqlDialect::ClickHouse => vec![quoted('`', '`')],
        SqlDialect::SqlServer => vec![quoted('[', ']'), quoted('"', '"')],
    };
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '#' | '@');
    if !home.is_empty() && home.chars().all(plain) {
        forms.push(format!("{home}."));
    }
    // 문자열 안에서는 작은따옴표를 겹쳐 쓴다. PostgreSQL은 역슬래시도 겹친다.
    for form in forms.clone() {
        let doubled = form.replace('\'', "''");
        let escaped = doubled.replace('\\', r"\\");
        for literal in [doubled, escaped] {
            if !forms.contains(&literal) {
                forms.push(literal);
            }
        }
    }
    // 사용자가 쓴 글을 그대로 돌려주는 SQL Server에서는 대소문자가 다를 수 있다.
    let starts = |rest: &str, form: &str| match dialect {
        SqlDialect::SqlServer => rest
            .get(..form.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(form)),
        _ => rest.starts_with(form),
    };
    let begins_name = |c: char| plain(c) || matches!(c, '"' | '`' | '[');

    let mut kept = String::new();
    let (mut at, mut copied) = (0, 0);
    let mut before: Option<char> = None;
    while let Some(c) = text[at..].chars().next() {
        let boundary = before.is_none_or(|b| !begins_name(b) && !matches!(b, '.' | ']'));
        let end = forms
            .iter()
            .filter(|_| boundary)
            .find(|form| starts(&text[at..], form))
            .map(|form| at + form.len())
            .filter(|end| text[*end..].chars().next().is_some_and(begins_name));
        if let Some(end) = end {
            kept.push_str(&text[copied..at]);
            (at, copied) = (end, end);
            before = Some('.');
        } else {
            at += c.len_utf8();
            before = Some(c);
        }
    }
    if copied == 0 {
        Cow::Borrowed(text)
    } else {
        kept.push_str(&text[copied..]);
        Cow::Owned(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::{foreign_key_text, without_home};
    use crate::{ForeignTarget, SqlDialect};

    #[test]
    fn own_schema_is_removed() {
        let pg = |text, home| without_home(text, home, SqlDialect::Postgres).into_owned();
        assert_eq!(pg("staging.orders", "staging"), "orders");
        assert_eq!(
            pg("nextval('staging.id_seq'::regclass)", "staging"),
            "nextval('id_seq'::regclass)"
        );
        assert_eq!(
            pg(
                "SELECT o.id FROM (staging.orders o JOIN staging.lines l ON true)",
                "staging"
            ),
            "SELECT o.id FROM (orders o JOIN lines l ON true)"
        );
        assert_eq!(
            pg(r#""App ""1"""."Orders"(id)"#, r#"App "1""#),
            r#""Orders"(id)"#
        );
        // 문자열 안에서는 따옴표가 겹친다.
        assert_eq!(
            pg(
                r#"nextval('"It''s ""C""".id_seq'::regclass) + "It's ""C""".f()"#,
                r#"It's "C""#
            ),
            "nextval('id_seq'::regclass) + f()"
        );
        assert_eq!(
            pg(r#"nextval(E'"a\\b".id_seq'::regclass)"#, r"a\b"),
            "nextval(E'id_seq'::regclass)"
        );
        // 스키마와 이름이 같은 테이블: 스키마만 뺀다.
        assert_eq!(pg("orders.orders.id", "orders"), "orders.id");
        assert_eq!(pg("한글.표", "한글"), "표");
        assert_eq!(
            without_home(
                "select `a`.`t`.`x` AS `x` from `a`.`t`",
                "a",
                SqlDialect::MySql
            ),
            "select `t`.`x` AS `x` from `t`"
        );
        assert_eq!(
            without_home(
                "SELECT * FROM [DBO].[t] JOIN dbo.u ON 1=1",
                "dbo",
                SqlDialect::SqlServer
            ),
            "SELECT * FROM [t] JOIN u ON 1=1"
        );
    }

    #[test]
    fn other_names_are_kept() {
        for (text, home) in [
            ("old_staging.orders", "staging"),
            ("'see staging. '", "staging"),
            ("'see staging.'", "staging"),
            ("a.staging.b", "staging"),
            (r#""x staging".b"#, "staging"),
            ("Staging.orders", "staging"),
            ("staging", "staging"),
            ("", ""),
        ] {
            assert_eq!(without_home(text, home, SqlDialect::Postgres), text);
        }
    }

    #[test]
    fn foreign_key_names_its_target() {
        let target = |schema: &str, columns: &[&str]| ForeignTarget {
            schema: schema.into(),
            relation: "Users".into(),
            columns: columns.iter().map(|name| (*name).into()).collect(),
        };
        let text = |target: &ForeignTarget, rules| {
            let columns = ["a".into(), "b c".into()];
            foreign_key_text(&columns, target, rules, "app", SqlDialect::Postgres).into_string()
        };
        assert_eq!(
            text(&target("app", &["x", "y"]), ["CASCADE", "NO ACTION"]),
            r#"FOREIGN KEY (a, "b c") REFERENCES "Users"(x, y) ON DELETE CASCADE"#
        );
        assert_eq!(
            text(&target("other", &[]), ["NO ACTION", "SET NULL"]),
            r#"FOREIGN KEY (a, "b c") REFERENCES other."Users" ON UPDATE SET NULL"#
        );
    }
}
