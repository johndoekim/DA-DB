//! 서버의 타입. 결과의 머리에는 글(`Array(Nullable(String))`)로, `Dynamic` 값 앞에는 이진 부호로 온다.
//!
//! 값에는 길이가 없어 타입 하나를 잘못 읽으면 그 뒤가 모두 어긋난다. 그래서 모르는 타입은 짐작하지 않고 거절한다.

use dadb_core::ColumnKind;

use crate::decode::{Cursor, Stop};

/// 겹쳐 쓴 타입의 최대 깊이. 서버가 보낸 이름으로 스택을 다 쓰지 않게 한다.
const MAX_DEPTH: usize = 64;

/// 값을 읽는 법.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Type {
    /// 값이 없다. `NULL` 글자의 타입(`Nullable(Nothing)`)에 있다.
    Nothing,
    Bool,
    /// 부호 있는 정수. 바이트 수(1~32)다.
    Int(u8),
    /// 부호 없는 정수. 바이트 수(1~32)다.
    UInt(u8),
    Float32,
    Float64,
    BFloat16,
    Decimal {
        bytes: u8,
        scale: u8,
    },
    String,
    FixedString(usize),
    Date,
    Date32,
    DateTime,
    /// 소수 초의 자릿수(0~9).
    DateTime64(u8),
    Time,
    Time64(u8),
    Uuid,
    Ipv4,
    Ipv6,
    Enum {
        bytes: u8,
        labels: Box<[(i16, Box<str>)]>,
    },
    Json,
    Nullable(Box<Type>),
    Array(Box<Type>),
    Map(Box<(Type, Type)>),
    Tuple(Box<[Type]>),
    /// 값마다 이 가운데 하나의 타입이다.
    Variant(Box<[Type]>),
    /// 값마다 타입이 앞에 붙어 온다.
    Dynamic,
}

/// 읽을 수 없는 타입.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unreadable;

/// `JSON`이 어떻게 오는지. 설정을 바꿀 수 없는 사용자에게는 글로 오지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JsonForm {
    Text,
    Binary,
}

impl Type {
    /// 타입의 이름을 읽는다.
    pub(crate) fn parse(name: &str, json: JsonForm) -> Result<Self, Unreadable> {
        let mut names = Names {
            rest: name.trim(),
            json,
        };
        let found = names.whole(MAX_DEPTH)?;
        names.rest.is_empty().then_some(found).ok_or(Unreadable)
    }

    /// 열의 값이 주로 오는 모양.
    pub(crate) fn kind(&self) -> ColumnKind {
        match self {
            Self::Bool => ColumnKind::Bool,
            Self::Int(bytes) | Self::UInt(bytes) if *bytes <= 8 => ColumnKind::Int,
            Self::Int(_) | Self::UInt(_) | Self::Decimal { .. } => ColumnKind::Decimal,
            Self::Float32 | Self::Float64 | Self::BFloat16 => ColumnKind::Float,
            Self::Nothing | Self::String | Self::FixedString(_) | Self::Enum { .. } => {
                ColumnKind::Text
            }
            Self::Date | Self::Date32 => ColumnKind::Date,
            // 시각 하나를 가리킨다. 시간대는 서버가 글로 쓸 때만 쓴다.
            Self::DateTime | Self::DateTime64(_) => ColumnKind::TimestampTz,
            Self::Time | Self::Time64(_) => ColumnKind::Time,
            Self::Uuid => ColumnKind::Uuid,
            Self::Ipv4 | Self::Ipv6 => ColumnKind::Inet,
            Self::Json => ColumnKind::Json,
            Self::Nullable(inner) => inner.kind(),
            Self::Array(_) => ColumnKind::Array,
            Self::Map(_) | Self::Tuple(_) | Self::Variant(_) | Self::Dynamic => {
                ColumnKind::Composite
            }
        }
    }

    /// 값이 바이트를 차지하지 않는다.
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Nothing => true,
            Self::Tuple(fields) => fields.iter().all(Self::is_empty),
            _ => false,
        }
    }

    fn point() -> Self {
        Self::Tuple(Box::new([Self::Float64, Self::Float64]))
    }

    fn array(inner: Self) -> Self {
        Self::Array(Box::new(inner))
    }

    /// 매개변수가 없는 타입.
    fn plain(name: &str, json: JsonForm) -> Option<Self> {
        Some(match name {
            "Nothing" => Self::Nothing,
            "Bool" => Self::Bool,
            "Int8" => Self::Int(1),
            "Int16" => Self::Int(2),
            "Int32" => Self::Int(4),
            "Int64" => Self::Int(8),
            "Int128" => Self::Int(16),
            "Int256" => Self::Int(32),
            "UInt8" => Self::UInt(1),
            "UInt16" => Self::UInt(2),
            "UInt32" => Self::UInt(4),
            "UInt64" => Self::UInt(8),
            "UInt128" => Self::UInt(16),
            "UInt256" => Self::UInt(32),
            "Float32" => Self::Float32,
            "Float64" => Self::Float64,
            "BFloat16" => Self::BFloat16,
            "String" => Self::String,
            "Date" => Self::Date,
            "Date32" => Self::Date32,
            "DateTime" => Self::DateTime,
            "Time" => Self::Time,
            "UUID" => Self::Uuid,
            "IPv4" => Self::Ipv4,
            "IPv6" => Self::Ipv6,
            "JSON" if json == JsonForm::Text => Self::Json,
            "Dynamic" => Self::Dynamic,
            "Point" => Self::point(),
            "Ring" | "LineString" => Self::array(Self::point()),
            "Polygon" | "MultiLineString" => Self::array(Self::array(Self::point())),
            "MultiPolygon" => Self::array(Self::array(Self::array(Self::point()))),
            // 이름순이다.
            "Geometry" => Self::Variant(
                [
                    "LineString",
                    "MultiLineString",
                    "MultiPolygon",
                    "Point",
                    "Polygon",
                    "Ring",
                ]
                .into_iter()
                .filter_map(|name| Self::plain(name, json))
                .collect(),
            ),
            // 단위는 값에 없고 수만 온다. 서버도 수로 쓴다.
            name if name.starts_with("Interval") => Self::Int(8),
            _ => return None,
        })
    }

    /// 전체 자릿수로 정해지는 폭의 소수.
    fn decimal(precision: u8, scale: u8) -> Result<Self, Unreadable> {
        let bytes = match precision {
            1..=9 => 4,
            10..=18 => 8,
            19..=38 => 16,
            39..=76 => 32,
            _ => return Err(Unreadable),
        };
        if scale > precision {
            return Err(Unreadable);
        }
        Ok(Self::Decimal { bytes, scale })
    }

    /// 값 앞에 붙은 이진 부호를 읽는다. 바이트가 모자라면 [`Stop::Short`]다.
    pub(crate) fn from_binary(cursor: &mut Cursor<'_>, json: JsonForm) -> Result<Self, Stop> {
        Self::binary(cursor, json, MAX_DEPTH)
    }

    fn binary(cursor: &mut Cursor<'_>, json: JsonForm, depth: usize) -> Result<Self, Stop> {
        let depth = depth.checked_sub(1).ok_or(Stop::Unreadable)?;
        let inner = |cursor: &mut Cursor<'_>| Self::binary(cursor, json, depth);
        let named = |cursor: &mut Cursor<'_>| {
            cursor.string()?;
            Self::binary(cursor, json, depth)
        };
        Ok(match cursor.byte()? {
            0x00 => Self::Nothing,
            code @ 0x01..=0x06 => Self::UInt(1 << (code - 0x01)),
            code @ 0x07..=0x0C => Self::Int(1 << (code - 0x07)),
            0x0D => Self::Float32,
            0x0E => Self::Float64,
            0x0F => Self::Date,
            0x10 => Self::Date32,
            0x11 => Self::DateTime,
            0x12 => {
                cursor.string()?;
                Self::DateTime
            }
            0x13 => Self::DateTime64(digits(cursor.byte()?)?),
            0x14 => {
                let scale = digits(cursor.byte()?)?;
                cursor.string()?;
                Self::DateTime64(scale)
            }
            0x15 => Self::String,
            0x16 => Self::FixedString(cursor.count()?),
            code @ (0x17 | 0x18) => {
                let bytes = code - 0x16;
                let labels = many(cursor, |cursor| {
                    let label = String::from_utf8_lossy(cursor.string()?).into();
                    let value = if bytes == 1 {
                        i16::from(i8::from_le_bytes(cursor.array()?))
                    } else {
                        i16::from_le_bytes(cursor.array()?)
                    };
                    Ok((value, label))
                })?;
                Self::Enum { bytes, labels }
            }
            0x19..=0x1C => {
                let (precision, scale) = (cursor.byte()?, cursor.byte()?);
                Self::decimal(precision, scale)?
            }
            0x1D => Self::Uuid,
            0x1E => Self::array(inner(cursor)?),
            0x1F => Self::Tuple(many(cursor, inner)?),
            0x20 => Self::Tuple(many(cursor, named)?),
            0x22 => {
                // 단위.
                cursor.byte()?;
                Self::Int(8)
            }
            0x23 => Self::Nullable(Box::new(inner(cursor)?)),
            0x26 => inner(cursor)?,
            0x27 => Self::Map(Box::new((inner(cursor)?, inner(cursor)?))),
            0x28 => Self::Ipv4,
            0x29 => Self::Ipv6,
            0x2A => Self::Variant(many(cursor, inner)?),
            0x2B => {
                cursor.byte()?;
                Self::Dynamic
            }
            0x2C => {
                let name = cursor.string()?;
                std::str::from_utf8(name)
                    .ok()
                    .and_then(|name| Self::plain(name, json))
                    .ok_or(Stop::Unreadable)?
            }
            0x2D => Self::Bool,
            0x2F => Self::array(Self::Tuple(many(cursor, named)?)),
            0x31 => Self::BFloat16,
            0x32 => Self::Time,
            0x34 => Self::Time64(digits(cursor.byte()?)?),
            _ => return Err(Stop::Unreadable),
        })
    }
}

/// 개수가 앞에 붙은 목록. 개수만큼 미리 잡지 않는다.
fn many<T>(
    cursor: &mut Cursor<'_>,
    mut each: impl FnMut(&mut Cursor<'_>) -> Result<T, Stop>,
) -> Result<Box<[T]>, Stop> {
    let count = cursor.count()?;
    let mut all = Vec::new();
    for _ in 0..count {
        all.push(each(cursor)?);
    }
    Ok(all.into())
}

/// 소수 초의 자릿수.
fn digits(scale: u8) -> Result<u8, Unreadable> {
    (scale <= 9).then_some(scale).ok_or(Unreadable)
}

/// 타입의 이름을 앞에서부터 읽는다.
struct Names<'a> {
    rest: &'a str,
    json: JsonForm,
}

impl<'a> Names<'a> {
    fn whole(&mut self, depth: usize) -> Result<Type, Unreadable> {
        let depth = depth.checked_sub(1).ok_or(Unreadable)?;
        let name = self.word();
        if !self.eat('(') {
            return Type::plain(name, self.json).ok_or(Unreadable);
        }
        let found = match name {
            "Nullable" => Type::Nullable(Box::new(self.whole(depth)?)),
            // 값은 안쪽 타입 그대로 온다.
            "LowCardinality" => self.whole(depth)?,
            "Array" => Type::array(self.whole(depth)?),
            "Map" => {
                let key = self.whole(depth)?;
                self.expect(',')?;
                Type::Map(Box::new((key, self.whole(depth)?)))
            }
            "Tuple" => Type::Tuple(self.fields(depth)?),
            "Nested" => Type::array(Type::Tuple(self.fields(depth)?)),
            "Variant" => Type::Variant(self.list(|names| names.whole(depth))?),
            "Enum8" => self.labels(1)?,
            "Enum16" => self.labels(2)?,
            "FixedString" => Type::FixedString(self.number()?),
            "Decimal" => {
                let precision = self.number()?;
                self.expect(',')?;
                Type::decimal(precision, self.number()?)?
            }
            "DateTime" => {
                self.quoted()?;
                Type::DateTime
            }
            "DateTime64" => {
                let scale = digits(self.number()?)?;
                if self.eat(',') {
                    self.quoted()?;
                }
                Type::DateTime64(scale)
            }
            "Time64" => Type::Time64(digits(self.number()?)?),
            "QBit" => {
                let element = self.whole(depth)?;
                self.expect(',')?;
                self.number::<usize>()?;
                Type::array(element)
            }
            // 앞은 집계 함수의 이름이고 매개변수가 붙기도 한다. 값은 뒤의 타입이다.
            "SimpleAggregateFunction" => {
                self.word();
                if self.eat('(') {
                    self.skip_to_close()?;
                }
                self.expect(',')?;
                self.whole(depth)?
            }
            "JSON" if self.json == JsonForm::Text => {
                self.skip_to_close()?;
                return Ok(Type::Json);
            }
            "Dynamic" => {
                self.skip_to_close()?;
                return Ok(Type::Dynamic);
            }
            _ => return Err(Unreadable),
        };
        self.expect(')')?;
        Ok(found)
    }

    /// `a Int8, b String`이나 `Int8, String`.
    fn fields(&mut self, depth: usize) -> Result<Box<[Type]>, Unreadable> {
        self.list(|names| {
            if names.rest.starts_with(['`', '"']) {
                names.quoted()?;
                return names.whole(depth);
            }
            // 이름이 있으면 낱말 뒤에 다른 낱말이 온다.
            let before = names.rest;
            names.word();
            if !names.rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
                names.rest = before;
            }
            names.whole(depth)
        })
    }

    /// `'a' = 1, 'b' = 2`.
    fn labels(&mut self, bytes: u8) -> Result<Type, Unreadable> {
        let labels = self.list(|names| {
            let label = names.quoted()?;
            names.expect('=')?;
            Ok((names.number()?, label.into()))
        })?;
        Ok(Type::Enum { bytes, labels })
    }

    /// `)` 앞까지 쉼표로 나눈 것.
    fn list<T>(
        &mut self,
        mut each: impl FnMut(&mut Self) -> Result<T, Unreadable>,
    ) -> Result<Box<[T]>, Unreadable> {
        let mut all = Vec::new();
        if self.rest.starts_with(')') {
            return Ok(all.into());
        }
        loop {
            all.push(each(self)?);
            if !self.eat(',') {
                return Ok(all.into());
            }
        }
    }

    fn word(&mut self) -> &'a str {
        let end = self
            .rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(self.rest.len());
        self.take(end)
    }

    fn number<T: std::str::FromStr>(&mut self) -> Result<T, Unreadable> {
        let end = self
            .rest
            .find(|c: char| !(c.is_ascii_digit() || c == '-'))
            .unwrap_or(self.rest.len());
        self.take(end).parse().map_err(|_| Unreadable)
    }

    /// 따옴표로 감싼 글. 따옴표는 첫 글자가 정한다.
    fn quoted(&mut self) -> Result<String, Unreadable> {
        let mut chars = self.rest.char_indices();
        let (_, quote) = chars
            .next()
            .filter(|(_, c)| matches!(c, '\'' | '`' | '"'))
            .ok_or(Unreadable)?;
        let mut text = String::new();
        while let Some((at, c)) = chars.next() {
            if c == quote {
                self.take(at + c.len_utf8());
                return Ok(text);
            }
            if c != '\\' {
                text.push(c);
                continue;
            }
            text.push(match chars.next().ok_or(Unreadable)?.1 {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                '0' => '\0',
                other => other,
            });
        }
        Err(Unreadable)
    }

    /// 짝이 맞는 `)`까지 건너뛴다. 여는 괄호는 읽었다.
    fn skip_to_close(&mut self) -> Result<(), Unreadable> {
        let mut open = 1;
        while let Some(c) = self.rest.chars().next() {
            match c {
                '\'' | '`' | '"' => {
                    self.quoted()?;
                    continue;
                }
                '(' => open += 1,
                ')' => open -= 1,
                _ => {}
            }
            self.take(c.len_utf8());
            if open == 0 {
                return Ok(());
            }
        }
        Err(Unreadable)
    }

    fn eat(&mut self, mark: char) -> bool {
        let found = self.rest.starts_with(mark);
        if found {
            self.take(mark.len_utf8());
        }
        found
    }

    fn expect(&mut self, mark: char) -> Result<(), Unreadable> {
        self.eat(mark).then_some(()).ok_or(Unreadable)
    }

    /// `end`바이트를 읽고 뒤의 빈칸을 건너뛴다.
    fn take(&mut self, end: usize) -> &'a str {
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest.trim_start();
        taken
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::ColumnKind;

    use super::{JsonForm, Type, Unreadable};
    use crate::decode::{Cursor, Stop};

    fn parse(name: &str) -> Result<Type, Unreadable> {
        Type::parse(name, JsonForm::Text)
    }

    #[test]
    fn nested_names_are_read() {
        assert_eq!(
            parse("LowCardinality(Nullable(String))"),
            Ok(Type::Nullable(Box::new(Type::String)))
        );
        assert_eq!(
            parse("Map(String, Array(Decimal(18, 3)))"),
            Ok(Type::Map(Box::new((
                Type::String,
                Type::array(Type::Decimal { bytes: 8, scale: 3 })
            ))))
        );
        let pair = Type::Tuple(Box::new([Type::Int(1), Type::DateTime64(3)]));
        for name in [
            "Tuple(Int8, DateTime64(3))",
            "Tuple(a Int8, b DateTime64(3, 'Asia/Seoul'))",
            "Tuple(`a b),(` Int8, `c\\`d` DateTime64(3))",
        ] {
            assert_eq!(parse(name), Ok(pair.clone()), "{name}");
        }
        assert_eq!(
            parse("Nested(a Int8, b DateTime64(3))"),
            Ok(Type::array(pair))
        );
        assert_eq!(parse("Tuple()"), Ok(Type::Tuple(Box::new([]))));
        assert_eq!(
            parse("SimpleAggregateFunction(quantiles(0.5, 0.9), Array(Float64))"),
            Ok(Type::array(Type::Float64))
        );
        assert_eq!(
            parse("Variant(Dynamic(max_types=3), JSON(a.b UInt32, SKIP `x)`))"),
            Ok(Type::Variant(Box::new([Type::Dynamic, Type::Json])))
        );
    }

    #[test]
    fn enum_labels_keep_every_character() {
        assert_eq!(
            parse(r"Enum16('a\'b, c' = 1, 'd=e\\' = -2)"),
            Ok(Type::Enum {
                bytes: 2,
                labels: Box::new([(1, "a'b, c".into()), (-2, "d=e\\".into())]),
            })
        );
    }

    /// 길이를 모르는 타입을 짐작하면 뒤의 값이 모두 어긋난다.
    #[test]
    fn unknown_or_broken_names_are_refused() {
        for name in [
            "",
            "AggregateFunction(sum, UInt8)",
            "Array(AggregateFunction(sum, UInt8))",
            "Object('json')",
            "NewType",
            "NewType(3)",
            "Array(String",
            "Array(String))",
            "Decimal(80, 2)",
            "Decimal(5, 6)",
            "DateTime64(12)",
            "Enum8('a)",
            "Map(String)",
        ] {
            assert_eq!(parse(name), Err(Unreadable), "{name}");
        }
        assert_eq!(Type::parse("JSON", JsonForm::Binary), Err(Unreadable));
        let deep = format!("{}Int8{}", "Array(".repeat(5_000), ")".repeat(5_000));
        assert_eq!(parse(&deep), Err(Unreadable));
    }

    #[test]
    fn kinds_follow_the_values() {
        for (name, kind) in [
            ("UInt64", ColumnKind::Int),
            ("Int128", ColumnKind::Decimal),
            ("Nullable(DateTime('UTC'))", ColumnKind::TimestampTz),
            ("Enum8('a' = 1)", ColumnKind::Text),
            ("IntervalDay", ColumnKind::Int),
            ("Array(Int8)", ColumnKind::Array),
            ("Ring", ColumnKind::Array),
            ("Point", ColumnKind::Composite),
            ("Geometry", ColumnKind::Composite),
        ] {
            assert_eq!(parse(name).unwrap().kind(), kind, "{name}");
        }
    }

    /// 이름으로 읽은 것과 같은 타입이다.
    #[test]
    fn binary_codes_match_the_names() {
        let read = |data: &[u8]| Type::from_binary(&mut Cursor::new(data), JsonForm::Text);
        for (code, name) in [
            (&b"\x06"[..], "UInt256"),
            (b"\x0a", "Int64"),
            (b"\x12\x03UTC", "DateTime('UTC')"),
            (b"\x14\x09\x03UTC", "DateTime64(9, 'UTC')"),
            (b"\x17\x02\x01a\x01\x01b\xff", "Enum8('a' = 1, 'b' = -1)"),
            (b"\x18\x01\x01a\x00\x01", "Enum16('a' = 256)"),
            (b"\x1a\x12\x03", "Decimal(18, 3)"),
            (b"\x20\x02\x01a\x07\x01b\x15", "Tuple(a Int8, b String)"),
            (
                b"\x1e\x23\x26\x15",
                "Array(Nullable(LowCardinality(String)))",
            ),
            (
                b"\x27\x15\x2a\x02\x15\x01",
                "Map(String, Variant(String, UInt8))",
            ),
            (b"\x2c\x05Point", "Point"),
            (b"\x2f\x01\x01a\x2d", "Nested(a Bool)"),
        ] {
            assert_eq!(read(code), Ok(parse(name).unwrap()), "{name}");
            assert_eq!(read(&code[..code.len() - 1]), Err(Stop::Short), "{name}");
        }
        assert_eq!(read(b"\x25"), Err(Stop::Unreadable));
        assert_eq!(read(&[0x1e; 10_000]), Err(Stop::Unreadable));
    }
}
