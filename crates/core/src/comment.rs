//! 줄 주석을 붙이고 떼는 판단(#156). 에디터의 `Ctrl+/`가 쓴다.

use std::collections::BTreeSet;
use std::ops::Range;

/// 줄 주석의 시작. 다섯 DB가 모두 주석으로 읽는다.
const DASHES: &str = "--";
/// 붙이는 표시. `MySQL`은 `--` 뒤에 공백이 있어야 주석으로 읽는다.
const MARK: &str = "-- ";

/// 글의 한 구간을 바꾸고 고를 곳. 위치는 모두 바이트다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentEdit {
    /// 바꿀 구간(바꾸기 전 글의 위치).
    pub range: Range<usize>,
    /// 그 자리에 넣을 글.
    pub text: String,
    /// 바꾼 뒤에 고를 곳. 받은 선택과 차례가 같다.
    pub selections: Vec<Range<usize>>,
}

/// 줄 하나에서 바꿀 곳. 표시를 붙이면 `removed`가 0, 떼면 `added`가 비어 있다.
struct Change {
    at: usize,
    removed: usize,
    added: &'static str,
}

struct Line<'t> {
    start: usize,
    /// 들여쓰기(공백과 탭)의 길이.
    indent: usize,
    body: &'t str,
}

/// 고른 줄을 줄 주석으로 바꾸거나 되돌린다. 고른 것이 없는 선택(커서)은 그 줄이다.
///
/// 글이 있는 줄이 모두 주석이면 표시를 떼고, 하나라도 아니면 모두 붙인다. 이미 주석인 줄에도 붙이므로 다시 떼면 처음
/// 글이 된다. 빈 줄은 두고, 빈 줄만 골랐으면 그 줄에 붙인다. 표시는 고른 줄 가운데 가장 얕은 들여쓰기 자리에 나란히
/// 붙인다.
///
/// 줄만 보고 정한다. 여러 줄에 걸친 문자열이나 블록 주석 안인지는 보지 않는다. `selections`의 위치는 글자 경계여야 한다.
/// 선택이 없으면 `None`이다.
#[must_use]
pub fn toggle_line_comments(text: &str, selections: &[Range<usize>]) -> Option<CommentEdit> {
    let lines: Vec<Line> = selections
        .iter()
        .flat_map(|selection| line_starts(text, selection))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|start| line_at(text, start))
        .collect();
    let changes = changes(&lines);
    let (first, last) = (changes.first()?, changes.last()?);
    let range = first.at..last.at + last.removed;

    let mut replaced = String::with_capacity(range.len() + changes.len() * MARK.len());
    let mut copied = range.start;
    for change in &changes {
        replaced.push_str(&text[copied..change.at]);
        replaced.push_str(change.added);
        copied = change.at + change.removed;
    }
    let selections = selections
        .iter()
        .map(|selection| {
            // 고른 구간의 앞은 표시 앞에 남아 표시까지 고른 채로 둔다. 커서와 구간의 끝은 표시 뒤로 간다.
            let end = moved(&changes, selection.end, true);
            let start = if selection.is_empty() {
                end
            } else {
                moved(&changes, selection.start, false)
            };
            start..end
        })
        .collect();
    Some(CommentEdit {
        range,
        text: replaced,
        selections,
    })
}

/// 선택이 걸친 줄의 시작들. 다음 줄의 맨 앞에서 끝나는 선택에는 그 줄이 들지 않는다.
fn line_starts(text: &str, selection: &Range<usize>) -> impl Iterator<Item = usize> {
    let first = text[..selection.start]
        .rfind('\n')
        .map_or(0, |newline| newline + 1);
    let last = if !selection.is_empty() && text[..selection.end].ends_with('\n') {
        selection.end - 1
    } else {
        selection.end
    };
    std::iter::once(first).chain(
        text[first..last]
            .match_indices('\n')
            .map(move |(newline, _)| first + newline + 1),
    )
}

fn line_at(text: &str, start: usize) -> Line<'_> {
    let rest = &text[start..];
    let line = rest.find('\n').map_or(rest, |end| &rest[..end]);
    let body = line.trim_start_matches([' ', '\t']);
    Line {
        start,
        indent: line.len() - body.len(),
        body,
    }
}

fn changes(lines: &[Line]) -> Vec<Change> {
    let written: Vec<&Line> = lines
        .iter()
        .filter(|line| !line.body.trim().is_empty())
        .collect();
    if written.is_empty() {
        return lines
            .iter()
            .map(|line| added_at(line.start + line.indent))
            .collect();
    }
    if written.iter().all(|line| line.body.starts_with(DASHES)) {
        return written
            .iter()
            .map(|line| Change {
                at: line.start + line.indent,
                removed: if line.body.starts_with(MARK) {
                    MARK.len()
                } else {
                    DASHES.len()
                },
                added: "",
            })
            .collect();
    }
    let indent = written.iter().map(|line| line.indent).min().unwrap_or(0);
    written
        .iter()
        .map(|line| added_at(line.start + indent))
        .collect()
}

fn added_at(at: usize) -> Change {
    Change {
        at,
        removed: 0,
        added: MARK,
    }
}

/// 바꾼 뒤의 위치. 표시를 붙인 바로 그 자리면 `after`일 때만 표시 뒤로 간다. 뗀 표시 안이면 표시가 있던 자리다.
fn moved(changes: &[Change], position: usize, after: bool) -> usize {
    changes
        .iter()
        .take_while(|change| change.at < position || (after && change.at == position))
        .fold(position, |moved, change| {
            moved + change.added.len() - change.removed.min(position - change.at)
        })
}

#[cfg(test)]
mod tests {
    use super::toggle_line_comments;

    /// 글의 `[`와 `]`는 고른 구간, `|`는 커서다.
    fn parse(marked: &str) -> (String, Vec<std::ops::Range<usize>>) {
        let (mut text, mut selections, mut open) = (String::new(), Vec::new(), 0);
        for ch in marked.chars() {
            match ch {
                '|' => selections.push(text.len()..text.len()),
                '[' => open = text.len(),
                ']' => selections.push(open..text.len()),
                _ => text.push(ch),
            }
        }
        (text, selections)
    }

    #[track_caller]
    fn check(before: &str, after: &str) {
        let (mut text, selections) = parse(before);
        let edit = toggle_line_comments(&text, &selections).expect("선택이 있다");
        text.replace_range(edit.range, &edit.text);
        let (expected, expected_selections) = parse(after);
        assert_eq!(text, expected);
        assert_eq!(edit.selections, expected_selections, "{text:?}");
    }

    /// 붙였다가 떼면 글도 고른 곳도 처음과 같다.
    #[track_caller]
    fn check_both(plain: &str, commented: &str) {
        check(plain, commented);
        check(commented, plain);
    }

    #[test]
    fn cursor_line_toggles() {
        check_both("SELECT 1;\nSEL|ECT 2;\n", "SELECT 1;\n-- SEL|ECT 2;\n");
        check_both("SELECT 1|", "-- SELECT 1|");
        check_both("|SELECT 1", "-- |SELECT 1");
        // 한글은 여러 바이트다.
        check_both("SELECT '가|나'", "-- SELECT '가|나'");
    }

    #[test]
    fn selected_lines_toggle_together() {
        check_both("a\n[SELECT *\nFROM t]\nb", "a\n[-- SELECT *\n-- FROM t]\nb");
        // 다음 줄의 맨 앞에서 끝난 선택에는 그 줄이 들지 않는다.
        check_both("[a\nb\n]c", "[-- a\n-- b\n]c");
        check_both("x[a\nb]c", "-- x[a\n-- b]c");
    }

    #[test]
    fn marks_line_up_at_the_shallowest_indent() {
        check_both(
            "[  SELECT\n    a,\n\tb\n  FROM t]",
            "[ --  SELECT\n --    a,\n\t-- b\n --  FROM t]",
        );
        check_both("[  a\n    b]", "[  -- a\n  --   b]");
    }

    #[test]
    fn blank_lines_are_left_alone() {
        check_both("[a\n\n  \nb]", "[-- a\n\n  \n-- b]");
        check_both("[a\r\n\r\nb]", "[-- a\r\n\r\n-- b]");
        // 빈 줄뿐이면 거기에 붙여 바로 주석을 쓴다.
        check_both("a\n|\nb", "a\n-- |\nb");
        check_both("  |", "  -- |");
        check_both("|", "-- |");
    }

    #[test]
    fn mixed_lines_all_get_a_mark_and_come_back() {
        check_both("[-- note\nSELECT 1]", "[-- -- note\n-- SELECT 1]");
    }

    #[test]
    fn marks_without_a_space_come_off() {
        check("--SEL|ECT 1", "SEL|ECT 1");
        check("[--a\n--  b]", "[a\n b]");
        // 표시 안의 커서는 표시가 있던 자리로 간다.
        check("  -|- a", "  |a");
    }

    #[test]
    fn several_selections_toggle_as_one() {
        check_both("a|a\nb\nc[c]\nd", "-- a|a\nb\n-- c[c]\nd");
        // 같은 줄을 둘이 골라도 한 번만 붙인다.
        check_both("a|b|c", "-- a|b|c");
        assert_eq!(toggle_line_comments("a", &[]), None);
    }
}
