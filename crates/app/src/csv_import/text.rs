//! CSV 가져오기 창의 글(#169).

use std::io;

use dadb_core::{EmptyFields, tr, tr_format};

/// 빈 칸 규칙의 이름.
pub fn empty_label(empty: EmptyFields) -> &'static str {
    match empty {
        EmptyFields::NullUnlessQuoted => tr!(
            "NULL로 넣기(따옴표로 감싼 빈 칸은 빈 문자열)",
            "Import as NULL (quoted empty fields as empty text)"
        ),
        EmptyFields::Null => tr!("모두 NULL로 넣기", "Import all as NULL"),
        EmptyFields::Text => tr!("모두 빈 문자열로 넣기", "Import all as empty text"),
    }
}

/// 파일을 열거나 읽지 못했다.
pub fn file_unreadable(error: &io::Error) -> String {
    tr_format!(
        "파일을 읽지 못했습니다: {error}",
        "Could not read the file: {error}"
    )
}
