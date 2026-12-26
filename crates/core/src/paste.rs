//! 클립보드의 글을 표로 읽는다(#157). 탭으로 칸을, 줄바꿈으로 행을 나눈다. 엑셀과 이 앱의 복사가 이 형식이다.

use std::borrow::Cow;

use crate::lang::Text;

/// 붙여넣을 표. 행마다 칸 수가 같고, 행과 칸이 하나 이상이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedTable<'t> {
    cells: Vec<Cow<'t, str>>,
    columns: usize,
}

impl PastedTable<'_> {
    /// 칸 수.
    #[must_use]
    pub fn columns(&self) -> usize {
        self.columns
    }

    /// 행 수.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.cells.len() / self.columns
    }

    /// 행마다 그 칸들.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &[Cow<'_, str>]> {
        self.cells.chunks_exact(self.columns)
    }
}

/// 표로 읽지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PasteError {
    /// 글이 비었다.
    #[error("{}", NOTHING.get())]
    Empty,
    /// 행마다 칸 수가 다르다.
    #[error("{}", UNEVEN.get())]
    Uneven,
    /// 한도보다 행이 많다. 넘는 순간 그만 읽는다.
    #[error("{}", TOO_MANY.get())]
    TooManyRows,
}

const NOTHING: Text = Text::new("붙여넣을 글이 없습니다", "There is no text to paste");
const UNEVEN: Text = Text::new(
    "줄마다 칸 수가 달라 붙여넣지 않았습니다",
    "Nothing was pasted because the rows have different numbers of cells",
);
const TOO_MANY: Text = Text::new(
    "한 번에 저장할 수 있는 1,000건보다 행이 많아 붙여넣지 않았습니다",
    "Nothing was pasted because it has more rows than the 1,000 that can be saved at once",
);

/// 글을 표로 읽는다. 끝의 줄바꿈 하나는 행으로 세지 않는다(엑셀이 붙인다).
///
/// `"`로 시작해 `"`로 끝나는 칸은 따옴표를 벗기고 `""`를 `"`로 읽는다. 그 안의 탭과 줄바꿈은 값이다. 닫는 따옴표가 없거나
/// 그 뒤에 글이 더 있으면 따옴표도 값이다.
///
/// # Errors
///
/// 글이 비었거나, 행마다 칸 수가 다르거나, `max_rows`행을 넘으면 그 까닭.
pub fn read_pasted_table(text: &str, max_rows: usize) -> Result<PastedTable<'_>, PasteError> {
    if text.is_empty() {
        return Err(PasteError::Empty);
    }
    let mut table = PastedTable {
        cells: Vec::new(),
        columns: 0,
    };
    let (mut rest, mut row_start, mut rows) = (text, 0, 0);
    loop {
        let (cell, after) = read_cell(rest);
        table.cells.push(cell);
        if let Some(next) = after.strip_prefix('\t') {
            rest = next;
            continue;
        }
        let width = table.cells.len() - row_start;
        rows += 1;
        if rows > max_rows {
            return Err(PasteError::TooManyRows);
        }
        if rows > 1 && width != table.columns {
            return Err(PasteError::Uneven);
        }
        table.columns = width;
        row_start = table.cells.len();
        rest = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix(['\n', '\r']))
            .unwrap_or_default();
        if rest.is_empty() {
            return Ok(table);
        }
    }
}

/// 맨 앞 칸과 그 뒤(구분자부터).
fn read_cell(text: &str) -> (Cow<'_, str>, &str) {
    if let Some(quoted) = read_quoted(text) {
        return quoted;
    }
    let end = text.find(['\t', '\n', '\r']).unwrap_or(text.len());
    (Cow::Borrowed(&text[..end]), &text[end..])
}

/// 따옴표로 감싼 칸. 닫는 따옴표 바로 뒤가 구분자나 글의 끝일 때만이다.
fn read_quoted(text: &str) -> Option<(Cow<'_, str>, &str)> {
    let inner = text.strip_prefix('"')?;
    let (mut at, mut doubled) = (0, false);
    loop {
        at += inner[at..].find('"')?;
        if !inner[at + 1..].starts_with('"') {
            break;
        }
        doubled = true;
        at += 2;
    }
    let after = &inner[at + 1..];
    if !(after.is_empty() || after.starts_with(['\t', '\n', '\r'])) {
        return None;
    }
    let value = &inner[..at];
    Some((
        if doubled {
            Cow::Owned(value.replace("\"\"", "\""))
        } else {
            Cow::Borrowed(value)
        },
        after,
    ))
}

#[cfg(test)]
mod tests {
    use super::{PasteError, read_pasted_table};

    fn rows(text: &str) -> Vec<Vec<String>> {
        read_pasted_table(text, 100)
            .expect("표로 읽힌다")
            .rows()
            .map(|row| row.iter().map(ToString::to_string).collect())
            .collect()
    }

    #[test]
    fn tabs_split_cells_and_newlines_split_rows() {
        assert_eq!(rows("a"), [["a"]]);
        assert_eq!(rows("a\tb\nc\td"), [["a", "b"], ["c", "d"]]);
        // 엑셀은 CRLF로 나누고 끝에도 붙인다.
        assert_eq!(rows("1\t가\r\n2\t나\r\n"), [["1", "가"], ["2", "나"]]);
        assert_eq!(rows("a\rb"), [["a"], ["b"]]);
    }

    #[test]
    fn empty_cells_stay() {
        assert_eq!(rows("\t"), [["", ""]]);
        assert_eq!(rows("a\t\n\tb"), [["a", ""], ["", "b"]]);
        // 끝의 줄바꿈은 하나만 뺀다. 빈 칸 하나를 복사한 것과 빈 행이 남는다.
        assert_eq!(rows("\n"), [[""]]);
        assert_eq!(rows("a\n\n"), [["a"], [""]]);
    }

    #[test]
    fn quotes_hold_tabs_newlines_and_quotes() {
        assert_eq!(rows("\"a\tb\"\tc"), [["a\tb", "c"]]);
        assert_eq!(rows("\"1줄\n2줄\"\r\nx"), [["1줄\n2줄"], ["x"]]);
        assert_eq!(rows("\"say \"\"hi\"\"\""), [["say \"hi\""]]);
        assert_eq!(rows("\"\"\tb"), [["", "b"]]);
    }

    #[test]
    fn stray_quotes_are_text() {
        assert_eq!(rows("say \"hi\"\tb"), [["say \"hi\"", "b"]]);
        assert_eq!(rows("\"a\" b\tc"), [["\"a\" b", "c"]]);
        assert_eq!(rows("\"open\tc"), [["\"open", "c"]]);
        assert_eq!(rows("\""), [["\""]]);
    }

    #[test]
    fn refuses_what_is_not_a_table() {
        assert_eq!(read_pasted_table("", 9), Err(PasteError::Empty));
        assert_eq!(read_pasted_table("a\tb\nc", 9), Err(PasteError::Uneven));
        assert_eq!(
            read_pasted_table("a\nb\nc", 2),
            Err(PasteError::TooManyRows)
        );
        assert!(read_pasted_table("a\nb\n", 2).is_ok());
    }
}
