//! 받은 본문을 행으로 나눈다. 소켓을 모르고 받은 바이트만 본다.
//!
//! 서버는 결과를 보내는 중에 난 오류를 본문 끝에 붙이고 연결을 끊는다. 상태는 이미 200으로 보냈기 때문이다. 오류 앞에는
//! 표식이 있어, 표식일 수 있는 바이트는 자료로 읽지 않는다.

use std::sync::Arc;

use dadb_core::{ColumnInfo, ColumnKind, Value};

use crate::decode::{Cursor, Stop, bytes_or_text, value};
use crate::types::{JsonForm, Type};

/// 행 하나의 최대 크기. 넘으면 형식이 어긋난 것으로 본다.
const MAX_ROW: usize = 1024 * 1024 * 1024;

/// 표식 뒤에 이보다 많이 오면 오류의 글이 아니라 같은 글자가 든 자료다.
const MAX_FAULT: usize = 1024 * 1024;

/// 본문을 읽지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unread {
    /// 읽을 수 없는 타입의 열.
    Column { name: Box<str>, kind: Box<str> },
    /// `Dynamic` 열에 읽을 수 없는 타입의 값이 있다.
    Value { column: Box<str> },
    /// 형식에 맞지 않는다.
    Broken,
}

/// 결과의 열과 읽는 법.
struct Shape {
    columns: Arc<[ColumnInfo]>,
    reading: Reading,
}

enum Reading {
    /// 열마다의 타입.
    Values(Box<[Type]>),
    /// 문장이 형식을 정했다. 줄마다 한 행이다.
    Lines,
}

pub(crate) struct Rows {
    /// 열을 아직 받지 못했으면 `None`이다.
    shape: Option<Shape>,
    json: JsonForm,
    marker: Marker,
    buffer: Vec<u8>,
    /// `buffer`에서 아직 읽지 않은 자리.
    at: usize,
    /// 자료로 읽어도 되는 끝.
    end: usize,
    /// 본문을 다 받았다. 표식의 앞부분처럼 보이는 바이트도 자료다.
    whole: bool,
}

impl Rows {
    /// 타입이 있는 값(`RowBinaryWithNamesAndTypes`). `tag`는 서버가 머리로 알린 오류 표식의 꼬리표다.
    pub(crate) fn values(json: JsonForm, tag: Option<&str>) -> Self {
        Self::new(None, json, tag)
    }

    /// 문장이 정한 `format`의 글.
    pub(crate) fn lines(format: &str, tag: Option<&str>) -> Self {
        let shape = Shape {
            columns: Arc::new([ColumnInfo::new(format, "String", ColumnKind::Text)]),
            reading: Reading::Lines,
        };
        Self::new(Some(shape), JsonForm::Text, tag)
    }

    fn new(shape: Option<Shape>, json: JsonForm, tag: Option<&str>) -> Self {
        Self {
            shape,
            json,
            marker: Marker::new(tag),
            buffer: Vec::new(),
            at: 0,
            end: 0,
            whole: false,
        }
    }

    pub(crate) fn feed(&mut self, piece: Vec<u8>) {
        if self.at == self.buffer.len() {
            self.buffer = piece;
        } else {
            self.buffer.drain(..self.at);
            self.buffer.extend_from_slice(&piece);
        }
        self.marker.moved(self.at);
        self.at = 0;
        self.marker.look(&self.buffer);
        self.end = self.marker.safe(&self.buffer);
    }

    /// 본문이 온전히 끝났다.
    pub(crate) fn end(&mut self) {
        self.whole = true;
        self.end = self.buffer.len();
    }

    /// 아직 읽지 않은 바이트 수.
    pub(crate) fn held(&self) -> usize {
        self.buffer.len() - self.at
    }

    /// 표식 뒤의 오류 글. 응답이 끊겼을 때만 본다.
    pub(crate) fn fault(&self) -> Option<String> {
        let text = self.buffer.get(self.marker.found? + self.marker.skip..)?;
        // 꼬리표가 있으면 글 뒤에 길이와 꼬리표가 다시 온다.
        let text = String::from_utf8_lossy(text);
        let text = match &self.marker.closing {
            Some(closing) => text.split(closing).next().map_or(&*text, |text| {
                text.trim_end()
                    .rsplit_once('\n')
                    .map_or(text, |(text, _)| text)
            }),
            None => &*text,
        };
        Some(text.trim().to_owned())
    }

    /// 자료로 읽어도 되는 바이트.
    fn readable(&self) -> &[u8] {
        self.buffer.get(self.at..self.end).unwrap_or_default()
    }

    /// 열. 아직 다 오지 않았으면 `None`이다.
    pub(crate) fn columns(&mut self) -> Result<Option<Arc<[ColumnInfo]>>, Unread> {
        if let Some(shape) = &self.shape {
            return Ok(Some(Arc::clone(&shape.columns)));
        }
        let data = self.readable();
        let mut cursor = Cursor::new(data);
        let texts = match header(&mut cursor) {
            Ok(texts) => texts,
            Err(Stop::Short) if !self.whole && data.len() < MAX_ROW => return Ok(None),
            Err(_) => return Err(Unread::Broken),
        };
        let read = data.len() - cursor.left();
        let (names, kinds) = texts.split_at(texts.len() / 2);
        let mut columns = Vec::with_capacity(names.len());
        let mut types = Vec::with_capacity(names.len());
        for (name, kind) in names.iter().zip(kinds) {
            let Ok(found) = Type::parse(kind, self.json) else {
                return Err(Unread::Column {
                    name: name.as_str().into(),
                    kind: kind.as_str().into(),
                });
            };
            columns.push(ColumnInfo::new(name.as_str(), kind.as_str(), found.kind()));
            types.push(found);
        }
        // `SELECT tuple()`은 행이 한 바이트도 차지하지 않아 몇 행인지 알 수 없다.
        if types.iter().all(Type::is_empty) {
            let (name, kind) = names.iter().zip(kinds).next().ok_or(Unread::Broken)?;
            return Err(Unread::Column {
                name: name.as_str().into(),
                kind: kind.as_str().into(),
            });
        }
        self.at += read;
        let columns: Arc<[_]> = columns.into();
        self.shape = Some(Shape {
            columns: Arc::clone(&columns),
            reading: Reading::Values(types.into()),
        });
        Ok(Some(columns))
    }

    /// 다음 행의 값을 `values`에 넣고 그 크기를 돌려준다. 모자라면 `None`이고 `values`는 그대로다.
    pub(crate) fn next(&mut self, values: &mut Vec<Value>) -> Result<Option<usize>, Unread> {
        let Some(shape) = &self.shape else {
            return Ok(None);
        };
        let data = self.readable();
        let before = values.len();
        let read = match &shape.reading {
            Reading::Lines => line(data, self.whole).map(|(line, read)| {
                values.push(bytes_or_text(line));
                read
            }),
            Reading::Values(types) => {
                let mut cursor = Cursor::new(data);
                let mut stopped = None;
                for (index, kind) in types.iter().enumerate() {
                    match value(kind, &mut cursor, self.json) {
                        Ok(value) => values.push(value),
                        Err(stop) => {
                            stopped = Some((index, stop));
                            break;
                        }
                    }
                }
                match stopped {
                    None if data.is_empty() => None,
                    None => Some(data.len() - cursor.left()),
                    Some((_, Stop::Short)) => None,
                    Some((index, Stop::Unreadable)) => {
                        return Err(Unread::Value {
                            column: shape.columns[index].name.clone(),
                        });
                    }
                    Some((_, Stop::Broken)) => return Err(Unread::Broken),
                }
            }
        };
        let left = data.len();
        if let Some(read) = read {
            self.at += read;
        } else {
            values.truncate(before);
            // 다 받고도 남은 바이트는 행이 되다 만 것이다.
            if (self.whole && left > 0) || left > MAX_ROW {
                return Err(Unread::Broken);
            }
        }
        Ok(read)
    }
}

/// 열의 이름들과 타입 이름들.
fn header(cursor: &mut Cursor<'_>) -> Result<Vec<String>, Stop> {
    let count = cursor.count()?.checked_mul(2).ok_or(Stop::Broken)?;
    let mut texts = Vec::new();
    for _ in 0..count {
        texts.push(String::from_utf8_lossy(cursor.string()?).into_owned());
    }
    Ok(texts)
}

/// 다음 줄과 줄바꿈까지의 길이. 마지막 줄에는 줄바꿈이 없을 수 있다.
fn line(data: &[u8], whole: bool) -> Option<(&[u8], usize)> {
    match data.iter().position(|byte| *byte == b'\n') {
        Some(end) => {
            let line = &data[..end];
            Some((line.strip_suffix(b"\r").unwrap_or(line), end + 1))
        }
        None => (whole && !data.is_empty()).then_some((data, data.len())),
    }
}

/// 본문 끝에 붙는 오류의 표식.
struct Marker {
    text: Vec<u8>,
    /// 표식에서 오류의 글이 시작하는 자리.
    skip: usize,
    /// 글이 끝난 뒤 다시 오는 꼬리표.
    closing: Option<String>,
    /// 표식을 찾은 자리.
    found: Option<usize>,
    /// 여기까지는 표식이 없다.
    looked: usize,
}

impl Marker {
    /// 새 서버는 응답마다 임의의 꼬리표를 붙인다. 25.8에는 꼬리표가 없어 자료에 같은 글자가 있으면 헷갈릴 수 있다.
    fn new(tag: Option<&str>) -> Self {
        let (text, skip, closing) = if let Some(tag) = tag {
            let text = format!("\r\n__exception__\r\n{tag}\r\n");
            let skip = text.len();
            (text, skip, Some(format!("{tag}\r\n__exception__")))
        } else {
            let text = "__exception__\r\nCode: ".to_owned();
            (text, "__exception__\r\n".len(), None)
        };
        Self {
            text: text.into_bytes(),
            skip,
            closing,
            found: None,
            looked: 0,
        }
    }

    /// 앞의 `by`바이트를 버렸다.
    fn moved(&mut self, by: usize) {
        self.looked = self.looked.saturating_sub(by);
        self.found = self.found.and_then(|at| at.checked_sub(by));
    }

    /// 새로 온 바이트에서 표식을 찾는다.
    fn look(&mut self, data: &[u8]) {
        if let Some(at) = self.found {
            if data.len() - at <= MAX_FAULT {
                return;
            }
            // 오류의 글이 이렇게 길지 않다. 자료였다.
            self.found = None;
            self.looked = at + 1;
        }
        let first = self.text[0];
        while let Some(at) = data[self.looked..].iter().position(|byte| *byte == first) {
            let at = self.looked + at;
            if data[at..].starts_with(&self.text) {
                self.found = Some(at);
                return;
            }
            self.looked = at + 1;
        }
        // 표식이 잘려 왔을 수 있어 끝의 몇 바이트는 다음에 다시 본다.
        self.looked = data.len().saturating_sub(self.text.len() - 1);
    }

    /// 자료로 읽어도 되는 끝. 표식이거나 표식의 앞부분일 수 있는 자리 앞이다.
    fn safe(&self, data: &[u8]) -> usize {
        if let Some(at) = self.found {
            return at;
        }
        let from = data.len().saturating_sub(self.text.len() - 1);
        (from..data.len())
            .find(|at| self.text.starts_with(&data[*at..]))
            .unwrap_or(data.len())
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::Value;

    use super::{MAX_FAULT, Rows, Unread};
    use crate::types::JsonForm;

    /// `n UInt8, s String`의 머리.
    const HEAD: &[u8] = b"\x02\x01n\x01s\x05UInt8\x06String";

    fn all(rows: &mut Rows) -> Result<Vec<Vec<Value>>, Unread> {
        let mut found = Vec::new();
        if rows.columns()?.is_none() {
            return Ok(found);
        }
        loop {
            let mut row = Vec::new();
            match rows.next(&mut row)? {
                Some(_) => found.push(row),
                None => return Ok(found),
            }
        }
    }

    fn row(number: i64, text: &str) -> Vec<Value> {
        vec![Value::Int(number), Value::Text(text.into())]
    }

    fn data() -> Vec<u8> {
        [HEAD, b"\x01\x02ab", b"\x0d\x00", b"\x0a\x03\r\n_"].concat()
    }

    /// 표식의 앞 글자와 같은 자료(`\r\n_`)가 있어도 다 받으면 자료다.
    #[test]
    fn rows_read_the_same_however_they_arrive() {
        let expected = [row(1, "ab"), row(13, ""), row(10, "\r\n_")];
        for tag in [None, Some("abcdefghijklmnop")] {
            for size in 1..=data().len() {
                let mut rows = Rows::values(JsonForm::Text, tag);
                let mut found = Vec::new();
                for piece in data().chunks(size) {
                    rows.feed(piece.to_vec());
                    found.extend(all(&mut rows).unwrap());
                }
                rows.end();
                found.extend(all(&mut rows).unwrap());
                assert_eq!(found, expected, "{size} {tag:?}");
                assert_eq!(rows.fault(), None);
            }
        }
    }

    /// 오류 앞의 행은 남고, 표식은 어디서 잘려도 행으로 읽지 않는다.
    #[test]
    fn fault_after_rows_is_told_apart() {
        let text = "Code: 395. DB::Exception: boom (version 1)";
        let tag = "abcdefghijklmnop";
        for (tag, tail) in [
            (None, format!("__exception__\r\n{text}\n")),
            (
                Some(tag),
                format!("\r\n__exception__\r\n{tag}\r\n{text}\n43 {tag}\r\n__exception__\r\n"),
            ),
        ] {
            let body = [&data()[..], tail.as_bytes()].concat();
            for size in 1..body.len() {
                let mut rows = Rows::values(JsonForm::Text, tag);
                let mut found = Vec::new();
                for piece in body.chunks(size) {
                    rows.feed(piece.to_vec());
                    found.extend(all(&mut rows).unwrap());
                }
                assert_eq!(found.len(), 3, "{size} {tag:?}");
                assert_eq!(rows.fault().as_deref(), Some(text), "{size} {tag:?}");
            }
        }
    }

    /// 자료에 같은 글자가 있다. 25.8의 표식에는 꼬리표가 없다.
    #[test]
    fn data_that_looks_like_a_fault_is_data() {
        let text = "__exception__\r\nCode: 1. x";
        let body = [HEAD, &[1, 25], text.as_bytes(), b"\x02\x01b"].concat();
        let mut rows = Rows::values(JsonForm::Text, None);
        rows.feed(body.clone());
        assert_eq!(all(&mut rows).unwrap(), Vec::<Vec<Value>>::new());
        rows.end();
        assert_eq!(all(&mut rows).unwrap(), [row(1, text), row(2, "b")]);

        // 끝나지 않았어도 오류의 글이라기에는 너무 많이 왔다.
        let mut rows = Rows::values(JsonForm::Text, None);
        rows.feed(body);
        for _ in 0..=MAX_FAULT / 2_000 {
            rows.feed(b"\x03\x00".repeat(1_000));
        }
        let found = all(&mut rows).unwrap();
        assert_eq!(found[..2], [row(1, text), row(2, "b")]);
        assert_eq!(found.len(), 2 + (MAX_FAULT / 2_000 + 1) * 1_000);
    }

    #[test]
    fn unreadable_columns_are_named() {
        let head = b"\x02\x01a\x01b\x05UInt8\x1dAggregateFunction(sum, UInt8)";
        let mut rows = Rows::values(JsonForm::Text, None);
        rows.feed(head.to_vec());
        assert_eq!(
            rows.columns(),
            Err(Unread::Column {
                name: "b".into(),
                kind: "AggregateFunction(sum, UInt8)".into()
            })
        );

        let mut rows = Rows::values(JsonForm::Text, None);
        rows.feed(b"\x01\x01d\x07Dynamic\x15\x01x\x25".to_vec());
        rows.columns().unwrap();
        let mut values = Vec::new();
        rows.next(&mut values).unwrap();
        assert_eq!(
            rows.next(&mut values),
            Err(Unread::Value { column: "d".into() })
        );
    }

    /// 몇 행인지 알 수 없는 결과를 0행으로 보이지 않는다.
    #[test]
    fn rows_without_bytes_are_refused() {
        let columns = |head: &[u8]| {
            let mut rows = Rows::values(JsonForm::Text, None);
            rows.feed(head.to_vec());
            rows.columns().map(|_| ())
        };
        assert!(matches!(
            columns(b"\x01\x01a\x07Tuple()"),
            Err(Unread::Column { .. })
        ));
        assert_eq!(columns(b"\x02\x01a\x01b\x07Tuple()\x05UInt8"), Ok(()));
        assert_eq!(columns(b"\x00"), Err(Unread::Broken));
    }

    #[test]
    fn half_a_row_at_the_end_is_an_error() {
        let mut rows = Rows::values(JsonForm::Text, None);
        rows.feed([HEAD, b"\x01\x05ab"].concat());
        assert_eq!(all(&mut rows), Ok(Vec::new()));
        rows.end();
        assert_eq!(all(&mut rows), Err(Unread::Broken));

        let mut rows = Rows::values(JsonForm::Text, None);
        rows.feed(b"\x02\x01a".to_vec());
        rows.end();
        assert_eq!(rows.columns(), Err(Unread::Broken));
    }

    #[test]
    fn chosen_formats_are_lines() {
        let mut rows = Rows::lines("JSON", None);
        rows.feed(b"{\r\n\n\"a\": \xff".to_vec());
        let text = |text: &str| vec![Value::Text(text.into())];
        assert_eq!(all(&mut rows).unwrap(), [text("{"), text("")]);
        rows.feed(b"}".to_vec());
        rows.end();
        assert_eq!(
            all(&mut rows).unwrap(),
            [vec![Value::Bytes(b"\"a\": \xff}"[..].into())]]
        );
        assert_eq!(rows.held(), 0);
    }
}
