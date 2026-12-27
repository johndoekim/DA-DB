//! 줄 단위 글자 형식: CSV, JSON, SQL `INSERT`(#83).
//!
//! 줄 하나를 [`String`]에 모아 인코딩한 뒤 쓴다. 모으는 곳과 인코딩 버퍼는 되쓴다.

use std::io::{self, Write};

use dadb_core::{
    CSV_BOM, ColumnInfo, CsvEncoding, SqlDialect, TextTable, UtcOffsetSource, Value, insert_prefix,
    json_keys, tr, write_field, write_json_string, write_json_value, write_name, write_sql_literal,
};
use encoding_rs::{EUC_KR, Encoder, EncoderResult};

use super::format::ExportSpec;

/// 쓰는 형식과 열마다 미리 만든 것.
enum Kind {
    Csv(TextTable),
    /// `keys`는 보이는 열마다 `"키":`.
    Json {
        keys: Vec<String>,
    },
    /// `prefix`는 `INSERT INTO … VALUES (`.
    Sql {
        table: String,
        dialect: SqlDialect,
        prefix: String,
    },
}

/// 줄 단위 글자 파일의 몸통.
pub(super) struct TextBody<W: Write> {
    out: W,
    kind: Kind,
    /// CP949로 쓸 때의 인코더. 없으면 UTF-8이다.
    encoder: Option<Encoder>,
    /// 줄 하나를 모으는 곳.
    line: String,
    /// 인코딩한 줄.
    bytes: Vec<u8>,
    /// 쓴 값 행 수. JSON이 행 사이 쉼표를 넣는다.
    rows: usize,
    /// CP949로 바꿀 수 없어 `?`로 쓴 글자 수.
    replaced: usize,
}

impl<W: Write> TextBody<W> {
    /// `out`에 쓸 몸통. CSV UTF-8 BOM이면 BOM을 먼저 쓴다. XLSX는 받지 않는다.
    pub(super) fn new(out: W, spec: &ExportSpec) -> io::Result<Self> {
        let (kind, encoder, bom) = match spec {
            ExportSpec::Csv {
                separator,
                encoding,
            } => (
                Kind::Csv(TextTable::Csv(*separator)),
                (*encoding == CsvEncoding::Cp949).then(|| EUC_KR.new_encoder()),
                *encoding == CsvEncoding::Utf8Bom,
            ),
            ExportSpec::Json => (Kind::Json { keys: Vec::new() }, None, false),
            ExportSpec::Sql { table, dialect } => (
                Kind::Sql {
                    table: table.clone(),
                    dialect: *dialect,
                    prefix: String::new(),
                },
                None,
                false,
            ),
            ExportSpec::Xlsx => {
                return Err(io::Error::other(tr!(
                    "XLSX는 텍스트로 쓸 수 없습니다",
                    "XLSX cannot be written as text"
                )));
            }
        };
        let mut body = Self {
            out,
            kind,
            encoder,
            line: String::new(),
            bytes: Vec::new(),
            rows: 0,
            replaced: 0,
        };
        if bom {
            body.line.push_str(CSV_BOM);
            body.write_line()?;
        }
        Ok(body)
    }

    /// 열 이름을 `cols`(결과 열 번호) 순서로 쓰거나(CSV), 열마다 쓸 것을 만든다(JSON 키, SQL 머리). JSON은 여는
    /// `[`를 쓴다.
    pub(super) fn write_header(
        &mut self,
        columns: &[ColumnInfo],
        cols: &[usize],
    ) -> io::Result<()> {
        let names = cols
            .iter()
            .map(|&col| columns.get(col).map_or("", |info| &*info.name));
        match &mut self.kind {
            Kind::Csv(table) => {
                let table = *table;
                for (ix, name) in names.enumerate() {
                    if ix > 0 {
                        self.line.push(table.separator());
                    }
                    write_name(&mut self.line, name, table);
                }
                self.line.push_str(table.line_end());
            }
            Kind::Json { keys } => {
                *keys = json_keys(names)
                    .iter()
                    .map(|key| {
                        let mut out = String::new();
                        write_json_string(&mut out, key);
                        out.push(':');
                        out
                    })
                    .collect();
                self.line.push('[');
            }
            Kind::Sql {
                table,
                dialect,
                prefix,
            } => {
                *prefix = insert_prefix(table, names, *dialect);
            }
        }
        self.write_line()
    }

    /// 값 줄 하나를 `cols` 순서로 쓴다. 없는 값은 NULL처럼 쓴다.
    pub(super) fn write_row<'v>(
        &mut self,
        mut value: impl FnMut(usize) -> Option<&'v Value>,
        cols: &[usize],
        zone: &dyn UtcOffsetSource,
    ) -> io::Result<()> {
        match &self.kind {
            Kind::Csv(table) => {
                let table = *table;
                for (ix, &col) in cols.iter().enumerate() {
                    if ix > 0 {
                        self.line.push(table.separator());
                    }
                    if let Some(value) = value(col) {
                        write_field(&mut self.line, value, table, zone);
                    }
                }
                self.line.push_str(table.line_end());
            }
            Kind::Json { keys } => {
                self.line
                    .push_str(if self.rows == 0 { "\n{" } else { ",\n{" });
                for (ix, (&col, key)) in cols.iter().zip(keys).enumerate() {
                    if ix > 0 {
                        self.line.push(',');
                    }
                    self.line.push_str(key);
                    write_json_value(&mut self.line, value(col).unwrap_or(&Value::Null), zone);
                }
                self.line.push('}');
            }
            Kind::Sql {
                dialect, prefix, ..
            } => {
                self.line.push_str(prefix);
                for (ix, &col) in cols.iter().enumerate() {
                    if ix > 0 {
                        self.line.push_str(", ");
                    }
                    let value = value(col).unwrap_or(&Value::Null);
                    write_sql_literal(&mut self.line, value, *dialect, zone);
                }
                self.line.push_str(");\n");
            }
        }
        self.rows += 1;
        self.write_line()
    }

    /// 끝을 쓰고(JSON은 닫는 `]`) 내보낸다. 쓴 곳과 바꾼 글자 수를 돌려준다.
    pub(super) fn finish(mut self) -> io::Result<(W, usize)> {
        if matches!(self.kind, Kind::Json { .. }) {
            self.line
                .push_str(if self.rows == 0 { "]\n" } else { "\n]\n" });
            self.write_line()?;
        }
        self.out.flush()?;
        Ok((self.out, self.replaced))
    }

    /// 쓰던 것을 버리고 쓴 곳을 돌려준다.
    pub(super) fn into_inner(self) -> W {
        self.out
    }

    /// 모은 글자를 인코딩해 쓰고 비운다.
    fn write_line(&mut self) -> io::Result<()> {
        match &mut self.encoder {
            None => self.out.write_all(self.line.as_bytes())?,
            Some(encoder) => {
                self.replaced += encode_replacing(encoder, &self.line, &mut self.bytes);
                self.out.write_all(&self.bytes)?;
            }
        }
        self.line.clear();
        Ok(())
    }
}

/// `rows`를 파일로 쓸 때와 같은 글로 만든다(클립보드에 넣을 JSON과 `INSERT`, #164). `rows`는 결과 열 번호로 값을 찾는 함수다.
///
/// # Errors
///
/// 글자 형식이 아니면(XLSX, CP949로 쓰는 CSV) 실패한다.
pub fn text_of<'v, R>(
    spec: &ExportSpec,
    columns: &[ColumnInfo],
    cols: &[usize],
    rows: impl IntoIterator<Item = R>,
    zone: &dyn UtcOffsetSource,
) -> io::Result<String>
where
    R: FnMut(usize) -> Option<&'v Value>,
{
    let mut body = TextBody::new(Vec::new(), spec)?;
    body.write_header(columns, cols)?;
    for row in rows {
        body.write_row(row, cols, zone)?;
    }
    let (bytes, _) = body.finish()?;
    String::from_utf8(bytes).map_err(io::Error::other)
}

/// `text`를 `encoder`로 `bytes`에 바꾼다(앞 내용은 지운다). 바꿀 수 없는 글자는 `?`로 쓰고 그 수를 돌려준다. CP949는
/// 상태가 없는 인코딩이라 줄마다 따로 바꿔도 된다.
pub(super) fn encode_replacing(encoder: &mut Encoder, text: &str, bytes: &mut Vec<u8>) -> usize {
    bytes.clear();
    let mut rest = text;
    let mut replaced = 0;
    loop {
        let room = encoder
            .max_buffer_length_from_utf8_without_replacement(rest.len())
            .unwrap_or(rest.len() * 2 + 16);
        bytes.reserve(room);
        let (result, read) =
            encoder.encode_from_utf8_to_vec_without_replacement(rest, bytes, false);
        rest = &rest[read..];
        match result {
            EncoderResult::InputEmpty => return replaced,
            EncoderResult::OutputFull => {}
            EncoderResult::Unmappable(_) => {
                bytes.push(b'?');
                replaced += 1;
            }
        }
    }
}
