//! 파일의 앞부분을 보고 구분자와 머리글을 짐작하고, 파일의 열을 테이블의 열에 잇는다(#169). 틀리면 사용자가 고친다.

use super::csv::{CsvRecord, csv_sample};
use crate::export::CsvSeparator;

/// 구분자를 짐작할 때 보는 줄 수.
const GUESS_RECORDS: usize = 50;

/// 구분자를 짐작한다. 줄마다 칸 수가 고르게 나오는 것을 고르고, 비슷하면 칸이 많은 것을 고른다. 어느 것으로도 나뉘지
/// 않으면(열 하나) 쉼표다.
#[must_use]
pub fn guess_separator(sample: &str) -> CsvSeparator {
    let score = |separator: CsvSeparator| {
        // 끊긴 마지막 줄은 칸 수가 모자라 뺀다. 줄이 하나뿐인 글은 다시 전체로 읽는다.
        let mut records = csv_sample(sample, separator, GUESS_RECORDS, false);
        if records.is_empty() {
            records = csv_sample(sample, separator, 1, true);
        }
        let widths: Vec<usize> = records
            .iter()
            .filter(|record| !record.is_blank())
            .map(CsvRecord::width)
            .collect();
        match widths.first() {
            None | Some(1) => (0, 0),
            Some(&first) => {
                let same = widths.iter().filter(|&&width| width == first).count();
                (same * 100 / widths.len(), first)
            }
        }
    };
    let mut best = (CsvSeparator::Comma, (0, 0));
    for separator in CsvSeparator::ALL {
        let score = score(separator);
        if score > best.1 {
            best = (separator, score);
        }
    }
    best.0
}

/// 첫 줄이 머리글인지 짐작한다. `columns`는 테이블의 열 이름이다.
///
/// 열 이름과 같은 칸이 하나라도 있으면 머리글이다. 없으면 값처럼 보이는 칸(숫자로 시작하는 칸, 빈 칸)이 있을 때만 값으로
/// 본다. 머리글이 있는 파일이 더 흔하다.
#[must_use]
pub fn guess_header<'c>(first: &CsvRecord, columns: impl IntoIterator<Item = &'c str>) -> bool {
    let named = columns.into_iter().any(|column| {
        first
            .fields()
            .any(|field| plain_name(field.text) == plain_name(column))
    });
    let looks_like_value = |text: &str| {
        let text = text.trim();
        text.is_empty()
            || text.starts_with(|ch: char| ch.is_ascii_digit() || matches!(ch, '-' | '+'))
    };
    named || !first.fields().any(|field| looks_like_value(field.text))
}

/// 테이블의 열마다 이을 파일의 칸. 파일의 칸 하나는 한 열에만 잇는다.
///
/// 머리글이 있으면 이름으로 잇는다. 똑같은 이름, 대소문자만 다른 이름, 띄어쓰기와 `_`·`-`까지 무시한 이름 차례로 찾는다.
/// 머리글이 없으면 앞에서부터 차례로 잇는다.
#[must_use]
pub fn match_fields(
    header: Option<&CsvRecord>,
    width: usize,
    columns: &[&str],
) -> Vec<Option<usize>> {
    let Some(header) = header else {
        return (0..columns.len())
            .map(|index| (index < width).then_some(index))
            .collect();
    };
    let names: Vec<&str> = (0..width)
        .map(|index| header.field(index).map_or("", |field| field.text.trim()))
        .collect();
    match_names(&names, columns)
}

/// 받는 열(`columns`)마다 이을, 이름이 같은 보내는 열(`names`)의 번호. 보내는 열 하나는 한 열에만 잇는다.
#[must_use]
pub fn match_names(names: &[&str], columns: &[&str]) -> Vec<Option<usize>> {
    let mut matched = vec![None; columns.len()];
    let mut used = vec![false; names.len()];
    let same: [fn(&str, &str) -> bool; 3] = [
        |a, b| a == b,
        |a, b| a.to_lowercase() == b.to_lowercase(),
        |a, b| plain_name(a) == plain_name(b),
    ];
    for same in same {
        for (column, slot) in columns.iter().zip(&mut matched) {
            if slot.is_some() {
                continue;
            }
            let found = names
                .iter()
                .zip(&used)
                .position(|(name, used)| !used && same(name, column));
            if let Some(index) = found {
                used[index] = true;
                *slot = Some(index);
            }
        }
    }
    matched
}

/// 견주기 위한 이름: 소문자로 바꾸고 띄어쓰기, `_`, `-`를 뺀다.
fn plain_name(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '_' | '-'))
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{guess_header, guess_separator, match_fields};
    use crate::export::CsvSeparator::{Comma, Pipe, Semicolon, Tab};
    use crate::import::csv::{CsvRecord, csv_sample};

    fn record(text: &str) -> CsvRecord {
        csv_sample(text, Comma, 1, true).remove(0)
    }

    #[test]
    fn separator_gives_even_records() {
        for (text, expected) in [
            ("a,b,c\n1,2,3\n", Comma),
            ("a;b;c\n1,5;2,5;3\n1;2;3\n", Semicolon),
            ("a\tb\nx, y\tz\n", Tab),
            ("a|b|c\n1|2|3\n", Pipe),
            ("name,memo\nkim,\"a;b;c\"\nlee,x;y\n", Comma),
            ("id\n1\n2\n", Comma),
            ("a;b", Semicolon),
            ("", Comma),
            // 앞부분만 읽어 마지막 줄이 끊겼다.
            ("a;b;c\n1;2;3\n4", Semicolon),
        ] {
            assert_eq!(guess_separator(text), expected, "{text:?}");
        }
    }

    #[test]
    fn header_is_guessed_from_names_and_shapes() {
        let columns = ["id", "user_name"];
        for (first, expected) in [
            ("id,2024", true),
            ("User Name,x", true),
            ("이름,메모", true),
            ("1,kim", false),
            ("kim,,x", false),
            ("kim,-3", false),
        ] {
            assert_eq!(guess_header(&record(first), columns), expected, "{first}");
        }
    }

    #[test]
    fn fields_match_by_name_or_order() {
        let columns = ["id", "name", "user_id", "memo"];
        assert_eq!(
            match_fields(Some(&record("User ID,ID, name ")), 3, &columns),
            [Some(1), Some(2), Some(0), None]
        );
        // 정확히 같은 이름이 먼저다. 칸 하나를 두 열에 잇지 않는다.
        assert_eq!(
            match_fields(Some(&record("ID,id")), 2, &["Id", "id"]),
            [Some(0), Some(1)]
        );
        assert_eq!(
            match_fields(None, 2, &columns),
            [Some(0), Some(1), None, None]
        );
    }
}
