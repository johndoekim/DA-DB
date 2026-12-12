//! 내보내기 형식과 선택지(#83).

use dadb_core::{CsvSeparator, SqlDialect};

/// 내보낼 파일 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    #[default]
    Csv,
    Json,
    /// 행마다 `INSERT` 문장 하나.
    Sql,
    Xlsx,
}

impl ExportFormat {
    /// 모든 형식(고르는 창의 순서).
    pub const ALL: [Self; 4] = [Self::Csv, Self::Json, Self::Sql, Self::Xlsx];

    /// 파일 이름의 확장자.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Sql => "sql",
            Self::Xlsx => "xlsx",
        }
    }

    /// 고르는 창의 이름.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Sql => "SQL INSERT",
            Self::Xlsx => "XLSX(엑셀)",
        }
    }

    /// 알림의 이름. 뒤에 조사가 붙는다.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Sql => "SQL INSERT",
            Self::Xlsx => "XLSX",
        }
    }

    /// 이름과 `(으)로`: `CSV로`, `JSON으로`.
    pub const fn with_ro(self) -> &'static str {
        match self {
            Self::Csv => "CSV로",
            Self::Json => "JSON으로",
            Self::Sql => "SQL INSERT로",
            Self::Xlsx => "XLSX로",
        }
    }

    /// 이름과 `을/를`: `CSV를`, `JSON을`.
    pub const fn with_object(self) -> &'static str {
        match self {
            Self::Csv => "CSV를",
            Self::Json => "JSON을",
            Self::Sql => "SQL INSERT를",
            Self::Xlsx => "XLSX를",
        }
    }
}

/// CSV 파일의 인코딩(#83 23-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CsvEncoding {
    /// UTF-8, 맨 앞에 BOM. 엑셀이 한글을 깨뜨리지 않고 연다.
    #[default]
    Utf8Bom,
    /// UTF-8, BOM 없음. 다른 프로그램이 BOM을 글자로 읽을 때.
    Utf8,
    /// CP949(windows-949, EUC-KR 확장). 바꿀 수 없는 글자는 `?`로 쓴다.
    Cp949,
}

impl CsvEncoding {
    /// 모든 인코딩(고르는 창의 순서).
    pub const ALL: [Self; 3] = [Self::Utf8Bom, Self::Utf8, Self::Cp949];

    /// 고르는 창의 이름.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8Bom => "UTF-8(BOM)",
            Self::Utf8 => "UTF-8",
            Self::Cp949 => "CP949(EUC-KR)",
        }
    }
}

/// CSV 구분자의 고르는 창 이름.
pub const fn separator_label(separator: CsvSeparator) -> &'static str {
    match separator {
        CsvSeparator::Comma => "쉼표(,)",
        CsvSeparator::Semicolon => "세미콜론(;)",
        CsvSeparator::Tab => "탭",
        CsvSeparator::Pipe => "세로 막대(|)",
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
