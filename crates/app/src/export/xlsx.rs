//! XLSX 파일의 몸통(#83): 시트를 행마다 압축해 쓰고, 한도를 넘으면 다음 시트를 연다.
//!
//! 칸 XML은 core([`write_xlsx_cell`])가 만든다. 시트 수는 다 쓴 뒤에 알므로 통합 문서(`xl/workbook.xml`)와 그 관계
//! 파일은 맨 끝에 쓴다.

use std::fmt::Write as _;
use std::io::{self, Write};

use dadb_core::{
    ColumnInfo, UtcOffsetSource, Value, XLSX_CONTENT_TYPES, XLSX_MAX_COLUMNS, XLSX_MAX_ROWS,
    XLSX_ROOT_RELS, XLSX_SHEET_END, XLSX_SHEET_START, XLSX_STYLES, XlsxCell, tr, tr_format,
    write_xlsx_cell, write_xlsx_header, xlsx_column_name, xlsx_workbook, xlsx_workbook_rels,
};

use super::format::WriteNotes;
use super::zip::ZipWriter;

/// 시트 XML 하나의 압축 전 크기 상한. `ZIP64` 없이 쓰려면 4 GiB(2³² 바이트)보다 작아야 한다. 닫는 태그 자리를 남긴다.
const SHEET_BYTES: u64 = u32::MAX as u64 - 1024;

/// 시트 이름: `결과`, `결과 2`, ….
fn sheet_name(index: usize) -> String {
    if index == 0 {
        tr!("결과", "Results").to_owned()
    } else {
        tr_format!("결과 {}", "Results {}", index + 1)
    }
}

/// XLSX 파일의 몸통.
pub(super) struct XlsxBody<W: Write> {
    zip: ZipWriter<W>,
    /// 열 이름(머리글 글자)과 엑셀 열 이름(`A`, `B`, …). 시트를 열 때마다 머리글을 다시 쓴다.
    names: Vec<String>,
    letters: Vec<String>,
    /// 연 시트 수.
    sheets: usize,
    /// 지금 시트에 쓴 마지막 행 번호(머리글이 1).
    row: u32,
    /// 시트 하나의 행 수 상한(머리글 포함). 테스트가 줄여 쓴다.
    max_rows: u32,
    line: String,
    cut: usize,
}

impl<W: Write> XlsxBody<W> {
    /// `out`에 쓸 몸통. 시트 목록이 필요 없는 부분(콘텐츠 형식, 관계, 스타일)을 먼저 쓴다.
    pub(super) fn new(out: W, at: chrono::NaiveDateTime) -> io::Result<Self> {
        let mut zip = ZipWriter::new(out, at);
        for (name, text) in [
            ("[Content_Types].xml", XLSX_CONTENT_TYPES),
            ("_rels/.rels", XLSX_ROOT_RELS),
            ("xl/styles.xml", XLSX_STYLES),
        ] {
            zip.start_entry(name)?;
            zip.write_all(text.as_bytes())?;
        }
        Ok(Self {
            zip,
            names: Vec::new(),
            letters: Vec::new(),
            sheets: 0,
            row: 0,
            max_rows: XLSX_MAX_ROWS,
            line: String::new(),
            cut: 0,
        })
    }

    /// 시트 하나의 행 수 상한을 바꾼다(머리글 포함, 테스트용).
    #[cfg(test)]
    pub(super) fn set_max_rows(&mut self, rows: u32) {
        self.max_rows = rows;
    }

    /// 열 이름을 `cols` 순서로 받아 첫 시트를 연다.
    ///
    /// # Errors
    ///
    /// 열이 엑셀 한도(16,384열)보다 많거나 쓰지 못하면 에러다.
    pub(super) fn write_header(
        &mut self,
        columns: &[ColumnInfo],
        cols: &[usize],
    ) -> io::Result<()> {
        if cols.len() > XLSX_MAX_COLUMNS {
            return Err(io::Error::other(tr_format!(
                "XLSX에는 {XLSX_MAX_COLUMNS}열까지 쓸 수 있습니다(결과는 {}열)",
                "XLSX files can have up to {XLSX_MAX_COLUMNS} columns (the result has {})",
                cols.len()
            )));
        }
        self.names = cols
            .iter()
            .map(|&col| {
                columns
                    .get(col)
                    .map_or_else(String::new, |info| info.name.to_string())
            })
            .collect();
        self.letters = (0..cols.len()).map(xlsx_column_name).collect();
        self.open_sheet()
    }

    /// 값 행 하나를 `cols` 순서로 쓴다. 시트 행 한도나 크기 한도에 닿으면 다음 시트에 쓴다.
    pub(super) fn write_row<'v>(
        &mut self,
        mut value: impl FnMut(usize) -> Option<&'v Value>,
        cols: &[usize],
        zone: &dyn UtcOffsetSource,
    ) -> io::Result<()> {
        if self.row >= self.max_rows {
            self.open_sheet()?;
        }
        let row = self.row + 1;
        self.line.clear();
        let _ = write!(self.line, r#"<row r="{row}">"#);
        // 다음 시트에서 다시 만들면 다시 세므로, 쓴 행의 것만 더한다.
        let mut cut = 0;
        for (&col, letter) in cols.iter().zip(&self.letters) {
            if let Some(value) = value(col)
                && write_xlsx_cell(&mut self.line, letter, row, value, zone) == XlsxCell::Cut
            {
                cut += 1;
            }
        }
        self.line.push_str("</row>");
        if self.zip.entry_size() + self.line.len() as u64 > SHEET_BYTES {
            if self.row <= 1 {
                return Err(io::Error::other(tr!(
                    "행 하나가 XLSX 시트 크기 한도(4 GiB)를 넘습니다",
                    "A single row exceeds the XLSX sheet size limit (4 GiB)"
                )));
            }
            // 행 번호가 바뀌므로 다음 시트에서 다시 만든다.
            self.open_sheet()?;
            return self.write_row(value, cols, zone);
        }
        self.zip.write_all(self.line.as_bytes())?;
        self.row = row;
        self.cut += cut;
        Ok(())
    }

    /// 지금 시트를 닫고 통합 문서를 써서 끝낸다. 쓴 곳과 자른 칸 수·시트 수를 돌려준다.
    pub(super) fn finish(mut self) -> io::Result<(W, WriteNotes)> {
        self.close_sheet()?;
        let names: Vec<String> = (0..self.sheets).map(sheet_name).collect();
        self.zip.start_entry("xl/workbook.xml")?;
        self.zip.write_all(xlsx_workbook(&names).as_bytes())?;
        self.zip.start_entry("xl/_rels/workbook.xml.rels")?;
        self.zip
            .write_all(xlsx_workbook_rels(self.sheets).as_bytes())?;
        let notes = WriteNotes {
            replaced: 0,
            cut: self.cut,
            sheets: self.sheets,
        };
        Ok((self.zip.finish()?, notes))
    }

    /// 쓰던 것을 버리고 쓴 곳을 돌려준다.
    pub(super) fn into_inner(self) -> W {
        self.zip.into_inner()
    }

    /// 지금 시트를 닫고 다음 시트를 열어 머리글을 쓴다.
    fn open_sheet(&mut self) -> io::Result<()> {
        self.close_sheet()?;
        self.sheets += 1;
        self.zip
            .start_entry(&format!("xl/worksheets/sheet{}.xml", self.sheets))?;
        self.line.clear();
        self.line.push_str(XLSX_SHEET_START);
        self.line.push_str(r#"<row r="1">"#);
        for (name, letter) in self.names.iter().zip(&self.letters) {
            // 머리글은 시트마다 같으므로 자른 칸은 첫 시트에서만 센다.
            if write_xlsx_header(&mut self.line, letter, name) == XlsxCell::Cut && self.sheets == 1
            {
                self.cut += 1;
            }
        }
        self.line.push_str("</row>");
        self.zip.write_all(self.line.as_bytes())?;
        self.row = 1;
        Ok(())
    }

    /// 열린 시트가 있으면 닫는 태그를 쓴다.
    fn close_sheet(&mut self) -> io::Result<()> {
        if self.sheets > 0 {
            self.zip.write_all(XLSX_SHEET_END.as_bytes())?;
        }
        Ok(())
    }
}
