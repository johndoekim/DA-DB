//! 내보내기 형식과 선택지(#83).

use dadb_core::{CsvEncoding, CsvSeparator, ExportFormat, SqlDialect, tr};

/// CSV 구분자의 고르는 창 이름.
pub fn separator_label(separator: CsvSeparator) -> &'static str {
    match separator {
        CsvSeparator::Comma => tr!("쉼표(,)", "Comma (,)"),
        CsvSeparator::Semicolon => tr!("세미콜론(;)", "Semicolon (;)"),
        CsvSeparator::Tab => tr!("탭", "Tab"),
        CsvSeparator::Pipe => tr!("세로 막대(|)", "Vertical bar (|)"),
    }
}

/// 무엇을 어떻게 쓸지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportSpec {
    Csv {
        separator: CsvSeparator,
        encoding: CsvEncoding,
    },
    Json,
    /// `table`은 넣은 글자 그대로 `INSERT INTO` 뒤에 쓴다. 값과 열 이름은 `dialect`로 쓴다.
    Sql {
        table: String,
        dialect: SqlDialect,
    },
    Xlsx,
}

impl ExportSpec {
    /// 처음 값과 같은 CSV(쉼표, UTF-8 BOM). 테스트가 쓴다.
    #[cfg(test)]
    pub const CSV: Self = Self::Csv {
        separator: CsvSeparator::Comma,
        encoding: CsvEncoding::Utf8Bom,
    };

    pub const fn format(&self) -> ExportFormat {
        match self {
            Self::Csv { .. } => ExportFormat::Csv,
            Self::Json => ExportFormat::Json,
            Self::Sql { .. } => ExportFormat::Sql,
            Self::Xlsx => ExportFormat::Xlsx,
        }
    }
}

/// 쓰면서 바꾼 것. 끝 알림에 덧붙인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WriteNotes {
    /// CP949로 바꿀 수 없어 `?`로 쓴 글자 수.
    pub replaced: usize,
    /// XLSX 칸 한도를 넘어 자른 칸 수.
    pub cut: usize,
    /// XLSX 시트 수. 한 시트면 1, XLSX가 아니면 0이다.
    pub sheets: usize,
}

/// 저장 창의 기본 파일 이름: `result_{YYYYMMDD}_{HHMMSS}.{확장자}`. `at`은 PC 시각이다.
pub fn default_file_name(at: chrono::NaiveDateTime, format: ExportFormat) -> String {
    format!(
        "result_{}.{}",
        at.format("%Y%m%d_%H%M%S"),
        format.extension()
    )
}
