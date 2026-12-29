//! 서버가 적어 둔 정의(`system.tables.create_table_query`)를 나눈다.
//!
//! 인덱스와 제약을 모아 둔 표(`system.data_skipping_indices`, `system.constraints`)는 따로 권한을 받은 사용자만 읽을 수 있고, 옛 서버에는
//! 제약의 표가 없다. 열의 압축 방식과 TTL도 정의에만 온전히 있다. 정의는 서버가 다시 쓴 글이라 모양이 일정하다: 주석이 없고, 키워드는
//! 대문자이며, 열 목록의 열은 늘 백틱으로 시작한다.

use std::ops::Range;

/// 정의에서 열의 타입 뒤에 오는 단어.
const COLUMN_CLAUSES: [&str; 9] = [
    "DEFAULT",
    "MATERIALIZED",
    "ALIAS",
    "EPHEMERAL",
    "COMMENT",
    "CODEC",
    "STATISTICS",
    "TTL",
    "SETTINGS",
];

/// 테이블, 뷰, 딕셔너리의 정의.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Definition<'a> {
    /// 열 목록 안의 항목(열, 인덱스, 제약, 프로젝션). 쓴 순서다.
    items: Vec<&'a str>,
    /// 이름과 열 목록을 뺀 나머지 설정. 주석과 뷰의 본문은 없다.
    options: Vec<&'a str>,
}

/// 열 목록 안의 항목 가운데 이름이 있는 것.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Part<'a> {
    pub(crate) name: Box<str>,
    /// 항목 그대로: `INDEX i (a) TYPE minmax GRANULARITY 1`.
    pub(crate) whole: &'a str,
    /// 이름 뒤의 글: `(a) TYPE minmax GRANULARITY 1`.
    pub(crate) rest: &'a str,
}

impl<'a> Definition<'a> {
    pub(crate) fn parse(create: &'a str) -> Self {
        let mut pieces = Pieces::new(create).peekable();
        // `CREATE OR REPLACE TABLE`, `CREATE MATERIALIZED VIEW`, `CREATE DICTIONARY` 뒤의 이름.
        for piece in pieces.by_ref() {
            if piece.kind == Kind::Word
                && matches!(piece.of(create), "TABLE" | "VIEW" | "DICTIONARY")
            {
                break;
            }
        }
        let mut end = 0;
        while let Some(name) = pieces.next() {
            end = name.span.end;
            match pieces.next_if(|piece| piece.of(create) == ".") {
                Some(dot) => end = dot.span.end,
                None => break,
            }
        }

        let mut found = Self::default();
        let mut from = end;
        let option = |span: Range<usize>, options: &mut Vec<&'a str>| {
            let text = create[span].trim();
            if !text.is_empty() {
                options.push(text);
            }
        };
        while let Some(piece) = pieces.next() {
            match (piece.kind, piece.of(create)) {
                (Kind::Group, group) if found.items.is_empty() && group.starts_with("(`") => {
                    option(from..piece.span.start, &mut found.options);
                    found.items = list(&group[1..group.len() - 1]);
                    from = piece.span.end;
                }
                (Kind::Word, "COMMENT") => {
                    option(from..piece.span.start, &mut found.options);
                    from = pieces.next().map_or(piece.span.end, |text| text.span.end);
                }
                (Kind::Word, "AS") => {
                    option(from..piece.span.start, &mut found.options);
                    return found;
                }
                _ => {}
            }
        }
        option(from..create.len(), &mut found.options);
        found
    }

    /// 설정을 이은 글: `ENGINE = Memory`, `TO db.t`.
    pub(crate) fn options(&self) -> Option<String> {
        (!self.options.is_empty()).then(|| self.options.join(" "))
    }

    pub(crate) fn indexes(&self) -> impl Iterator<Item = Part<'a>> {
        self.parts("INDEX")
    }

    pub(crate) fn constraints(&self) -> impl Iterator<Item = Part<'a>> {
        self.parts("CONSTRAINT")
    }

    pub(crate) fn projections(&self) -> impl Iterator<Item = Part<'a>> {
        self.parts("PROJECTION")
    }

    fn parts(&self, keyword: &'static str) -> impl Iterator<Item = Part<'a>> {
        self.items.iter().filter_map(move |item| {
            let mut pieces = Pieces::new(item);
            let first = pieces.next()?;
            if first.kind != Kind::Word || first.of(item) != keyword {
                return None;
            }
            let name = pieces.next()?;
            Some(Part {
                name: unquoted(name.of(item)),
                whole: item,
                rest: item[name.span.end..].trim_start(),
            })
        })
    }

    /// 열 `name`에서 타입, 기본값, 주석을 뺀 설정: `CODEC(ZSTD(3)) TTL d + toIntervalDay(1)`.
    pub(crate) fn column_extra(&self, name: &str) -> Option<String> {
        let item = self.items.iter().find(|item| {
            let first = Pieces::new(item).next();
            first.is_some_and(|piece| {
                piece.kind == Kind::Quoted && *unquoted(piece.of(item)) == *name
            })
        })?;
        let starts: Vec<Range<usize>> = Pieces::new(item)
            .filter(|piece| piece.kind == Kind::Word && COLUMN_CLAUSES.contains(&piece.of(item)))
            .map(|piece| piece.span)
            .collect();
        let ends = starts.iter().skip(1).map(|next| next.start);
        let extra: Vec<&str> = starts
            .iter()
            .zip(ends.chain([item.len()]))
            .filter(|(word, _)| {
                matches!(
                    &item[(*word).clone()],
                    "CODEC" | "STATISTICS" | "TTL" | "SETTINGS"
                )
            })
            .map(|(word, end)| item[word.start..end].trim_end())
            .collect();
        (!extra.is_empty()).then(|| extra.join(" "))
    }
}

/// 인덱스의 식들. `rest`는 인덱스 이름 뒤의 글이다. 열 하나면 따옴표를 뺀 이름이고 아니면 서버가 적은 식 그대로다.
pub(crate) fn index_columns(rest: &str) -> Box<[Box<str>]> {
    let end = Pieces::new(rest)
        .find(|piece| piece.kind == Kind::Word && piece.of(rest) == "TYPE")
        .map_or(rest.len(), |word| word.span.start);
    columns(rest[..end].trim())
}

/// 키나 인덱스의 식 `text`를 하나씩 나눈다. 전체를 감싼 괄호는 벗긴다.
pub(crate) fn columns(text: &str) -> Box<[Box<str>]> {
    let mut pieces = Pieces::new(text);
    let inside = match (pieces.next(), pieces.next()) {
        (Some(only), None) if only.kind == Kind::Group && text.starts_with('(') => {
            &text[1..text.len() - 1]
        }
        _ => text,
    };
    list(inside)
        .into_iter()
        .map(|item| {
            let mut pieces = Pieces::new(item);
            match (pieces.next(), pieces.next()) {
                (Some(only), None) if only.kind == Kind::Quoted && item.starts_with('`') => {
                    unquoted(item)
                }
                _ => item.into(),
            }
        })
        .collect()
}

/// 맨 바깥의 쉼표로 나눈다.
fn list(text: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut from = 0;
    for piece in Pieces::new(text) {
        if piece.of(text) == "," {
            items.push(text[from..piece.span.start].trim());
            from = piece.span.end;
        }
    }
    items.push(text[from..].trim());
    items.retain(|item| !item.is_empty());
    items
}

/// 이름의 백틱을 벗긴다. 서버는 이름 안의 백틱과 역슬래시 앞에 역슬래시를 붙이고, 제어 문자는 `\n`처럼 쓴다.
fn unquoted(name: &str) -> Box<str> {
    let Some(inside) = name
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
    else {
        return name.into();
    };
    let mut out = String::with_capacity(inside.len());
    let mut chars = inside.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some('0') => '\0',
                Some('b') => '\u{8}',
                Some('f') => '\u{c}',
                Some(other) => other,
                None => '\\',
            },
            other => other,
        });
    }
    out.into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 따옴표 없는 단어와 수.
    Word,
    /// 따옴표로 감싼 이름이나 글자.
    Quoted,
    /// 괄호로 감싼 것 전체.
    Group,
    /// 그 밖의 글자 하나.
    Mark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    kind: Kind,
    span: Range<usize>,
}

impl Piece {
    fn of<'a>(&self, text: &'a str) -> &'a str {
        &text[self.span.clone()]
    }
}

/// 글의 맨 바깥 조각. 괄호 안은 한 조각이다.
struct Pieces<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Pieces<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }
}

impl Iterator for Pieces<'_> {
    type Item = Piece;

    fn next(&mut self) -> Option<Piece> {
        let rest = &self.text[self.at..];
        let start = self.at + (rest.len() - rest.trim_start().len());
        let bytes = self.text.as_bytes();
        let first = self.text[start..].chars().next()?;
        let (kind, end) = match first {
            '\'' | '"' | '`' => (Kind::Quoted, quoted_end(bytes, start)),
            '(' | '[' | '{' => (Kind::Group, group_end(bytes, start)),
            c if is_word(c) => {
                let word = &self.text[start..];
                let len = word.find(|c| !is_word(c)).unwrap_or(word.len());
                (Kind::Word, start + len)
            }
            other => (Kind::Mark, start + other.len_utf8()),
        };
        self.at = end;
        Some(Piece {
            kind,
            span: start..end,
        })
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `start`에서 연 따옴표가 닫힌 뒤의 자리. 겹쳐 쓴 따옴표는 이어진 두 조각이 되어도 가르는 자리가 같다.
fn quoted_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while let Some(&byte) = bytes.get(at) {
        at += match byte {
            b'\\' => 2,
            byte if byte == bytes[start] => return at + 1,
            _ => 1,
        };
    }
    bytes.len()
}

/// `start`에서 연 괄호가 닫힌 뒤의 자리.
fn group_end(bytes: &[u8], start: usize) -> usize {
    let (mut at, mut depth) = (start, 0);
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\'' | b'"' | b'`' => {
                at = quoted_end(bytes, at);
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        at += 1;
        if depth == 0 {
            return at;
        }
    }
    bytes.len()
}

#[cfg(test)]
mod tests {
    use super::{Definition, columns, index_columns};

    /// 서버(25.8, 26.12)가 적은 글 그대로다.
    const TABLE: &str = r"CREATE TABLE cat1.t (`id` UInt32, `이름 a` LowCardinality(Nullable(String)) DEFAULT 'x,(' COMMENT 'co\'mment', `price` Decimal(10, 2) CODEC(ZSTD(3)), `v` UInt8 DEFAULT toUInt8(id) TTL d + toIntervalDay(1) SETTINGS (min_compress_block_size = 10), `d` Date, INDEX ix (id, lower(`이름 a`)) TYPE bloom_filter(0.01) GRANULARITY 2, INDEX `m m` price TYPE minmax GRANULARITY 1, CONSTRAINT positive CHECK (price > 0) AND (id != 5), CONSTRAINT `as s` ASSUME id < 100, PROJECTION pr (SELECT id, sum(price) GROUP BY id)) ENGINE = MergeTree PARTITION BY toYYYYMM(d) PRIMARY KEY id ORDER BY (id, d) COMMENT 'AS (note)'";

    #[test]
    fn parts_of_a_table_are_named() {
        let table = Definition::parse(TABLE);
        let indexes: Vec<_> = table
            .indexes()
            .map(|part| (part.name.to_string(), part.rest))
            .collect();
        assert_eq!(
            indexes,
            [
                (
                    "ix".to_owned(),
                    "(id, lower(`이름 a`)) TYPE bloom_filter(0.01) GRANULARITY 2"
                ),
                ("m m".to_owned(), "price TYPE minmax GRANULARITY 1"),
            ]
        );
        let constraints: Vec<_> = table
            .constraints()
            .map(|part| (part.name.to_string(), part.whole))
            .collect();
        assert_eq!(
            constraints,
            [
                (
                    "positive".to_owned(),
                    "CONSTRAINT positive CHECK (price > 0) AND (id != 5)"
                ),
                ("as s".to_owned(), "CONSTRAINT `as s` ASSUME id < 100"),
            ]
        );
        let projections: Vec<_> = table.projections().map(|part| part.rest).collect();
        assert_eq!(projections, ["(SELECT id, sum(price) GROUP BY id)"]);
        assert_eq!(
            table.options().as_deref(),
            Some("ENGINE = MergeTree PARTITION BY toYYYYMM(d) PRIMARY KEY id ORDER BY (id, d)")
        );
    }

    #[test]
    fn column_settings_leave_out_what_the_catalog_has() {
        let table = Definition::parse(TABLE);
        assert_eq!(table.column_extra("id"), None);
        assert_eq!(table.column_extra("이름 a"), None);
        assert_eq!(
            table.column_extra("price").as_deref(),
            Some("CODEC(ZSTD(3))")
        );
        assert_eq!(
            table.column_extra("v").as_deref(),
            Some("TTL d + toIntervalDay(1) SETTINGS (min_compress_block_size = 10)")
        );
        assert_eq!(table.column_extra("없다"), None);
    }

    /// 뷰의 본문과 주석은 설정이 아니다. 주석의 자리는 서버마다 다르다.
    #[test]
    fn views_keep_only_their_settings() {
        let options = |sql: &str| Definition::parse(sql).options();
        assert_eq!(
            options("CREATE VIEW a.v (`id` UInt32) AS SELECT (`x`) FROM t"),
            None
        );
        assert_eq!(
            options("CREATE VIEW a.v AS SELECT * FROM t WHERE id = {x:UInt32}"),
            None
        );
        assert_eq!(
            options("CREATE VIEW a.v (`a` UInt8) COMMENT 'view AS note' AS SELECT 1 AS a"),
            None
        );
        assert_eq!(
            options("CREATE VIEW a.v (`n` UInt8) DEFINER = dev SQL SECURITY DEFINER AS WITH x AS (SELECT 1 AS n) SELECT n FROM x").as_deref(),
            Some("DEFINER = dev SQL SECURITY DEFINER")
        );
        assert_eq!(
            options("CREATE MATERIALIZED VIEW a.m TO a.`t t` (`a` UInt32) AS SELECT 1 AS a")
                .as_deref(),
            Some("TO a.`t t`")
        );
        assert_eq!(
            options("CREATE MATERIALIZED VIEW a.m REFRESH EVERY 1 HOUR (`a` UInt8) ENGINE = Memory AS SELECT 1 AS a").as_deref(),
            Some("REFRESH EVERY 1 HOUR ENGINE = Memory")
        );
        assert_eq!(
            options("CREATE DICTIONARY a.d (`id` UInt64) PRIMARY KEY id SOURCE(NULL()) LAYOUT(FLAT()) COMMENT 'note'").as_deref(),
            Some("PRIMARY KEY id SOURCE(NULL()) LAYOUT(FLAT())")
        );
        // 권한이 모자라면 빈 글이 온다.
        assert_eq!(Definition::parse(""), Definition::default());
    }

    #[test]
    fn index_terms_are_names_or_expressions() {
        let list = |text: &str| -> Vec<String> {
            index_columns(text)
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(
            list("(id, lower(`이름 a`), `이름 a`) TYPE bloom_filter(0.01) GRANULARITY 2"),
            ["id", "lower(`이름 a`)", "이름 a"]
        );
        assert_eq!(list("price TYPE minmax"), ["price"]);
        assert_eq!(list("(a + b) TYPE minmax"), ["a + b"]);
        assert_eq!(list("(a + b) * c TYPE minmax"), ["(a + b) * c"]);
        assert_eq!(list(r"`a\`b\\` TYPE minmax"), [r"a`b\"]);
        assert_eq!(columns("").len(), 0);
        assert_eq!(columns("id, d").len(), 2);
    }
}
