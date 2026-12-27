//! 템플릿(#178)을 넣은 뒤 채울 자리를 따라간다. 에디터 없이 시험하는 순수 로직이다.
//!
//! 채우는 동안 고칠 수 있는 곳은 지금 자리뿐이다. 글이 바뀔 때마다 지금 자리의 앞뒤가 그대로인지 보고, 아니면 그만둔다.
//! 이름이 같은 자리들은 첫 자리에서 한 번만 채운다. 그 자리를 떠날 때 나머지를 같은 글로 바꾼다. 보는 글은 템플릿이 든
//! 만큼이라 큰 스크립트에서도 키마다 글 전체를 읽지 않는다.

use std::ops::Range;

use dadb_core::ExpandedSnippet;
use gpui_kit::component::input::Rope;

use crate::completion_items::rope_text;

/// 옮길 쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Tab
    Next,
    /// Shift+Tab
    Previous,
}

/// 다른 자리로 옮기면서 할 일.
#[derive(Debug, PartialEq, Eq)]
pub struct Move {
    /// 이름이 같은 자리에 넣을 글. 뒤에서부터라 차례로 바꿔도 남은 자리가 밀리지 않는다.
    pub edits: Vec<(Range<usize>, String)>,
    /// 다 바꾼 뒤 고를 곳.
    pub select: Range<usize>,
    /// 마지막 자리까지 채웠다.
    pub finished: bool,
}

#[derive(Debug)]
struct Stop {
    /// 이름이 같은 자리들의 번호([`SnippetFill::shared`]의 자리).
    group: usize,
    range: Range<usize>,
}

/// 채우는 중인 템플릿. 자리는 글 전체의 바이트 자리다.
#[derive(Debug)]
pub struct SnippetFill {
    start: usize,
    /// 글에 나온 순서의 자리. 비어 있지 않다.
    stops: Vec<Stop>,
    /// 지금 자리. 늘 같은 이름 가운데 첫 자리다.
    current: usize,
    /// 묶음마다 자리에 든 글. 처음에는 이름이다.
    shared: Vec<String>,
    /// 다 채운 뒤 커서가 갈 자리와, 그 앞에 있는 자리의 수.
    end: usize,
    before_end: usize,
    /// 템플릿의 끝.
    tail: usize,
    /// 템플릿에서 지금 자리의 앞과 뒤.
    around: (String, String),
    /// 마지막으로 본 글의 길이.
    len: usize,
}

impl SnippetFill {
    /// `start`에 `snippet`을 막 넣은 글로 시작한다. 채울 자리가 없으면 `None`이다.
    pub fn begin(text: &Rope, start: usize, snippet: &ExpandedSnippet) -> Option<Self> {
        let mut shared: Vec<String> = Vec::new();
        let stops: Vec<Stop> = snippet
            .stops
            .iter()
            .map(|range| {
                let name = &snippet.text[range.clone()];
                let group = shared
                    .iter()
                    .position(|known| known == name)
                    .unwrap_or_else(|| {
                        shared.push(name.to_owned());
                        shared.len() - 1
                    });
                Stop {
                    group,
                    range: start + range.start..start + range.end,
                }
            })
            .collect();
        if stops.is_empty() {
            return None;
        }
        let ends = snippet.stops.iter().map(|range| range.end);
        let mut fill = Self {
            start,
            stops,
            current: 0,
            shared,
            end: start + snippet.end,
            before_end: ends.filter(|end| *end <= snippet.end).count(),
            tail: start + snippet.text.len(),
            around: (String::new(), String::new()),
            len: 0,
        };
        fill.settle(text);
        Some(fill)
    }

    /// 지금 자리.
    pub fn current(&self) -> Range<usize> {
        self.stops[self.current].range.clone()
    }

    /// 글이 바뀌었다. 지금 자리 안에서 바뀌었으면 자리를 맞추고 `true`를 준다. 아니면 더 따라가지 않는다.
    pub fn follow(&mut self, text: &Rope, cursor: usize) -> bool {
        let stop = self.current();
        let Some(end) = (stop.end + text.len()).checked_sub(self.len) else {
            return false;
        };
        let (before, after) = &self.around;
        let inside = (stop.start..=end).contains(&cursor)
            && holds(text, self.start, before)
            && holds(text, end, after);
        if inside {
            self.resize(self.current, end);
            self.len = text.len();
        }
        inside
    }

    /// 다음이나 앞 자리로 간다. 커서나 고른 곳이 지금 자리 밖에 있으면 `None`이다. 부른 쪽은 [`Move::edits`]를 넣고
    /// 고른 뒤 [`Self::settle`]을 부른다.
    pub fn step(
        &mut self,
        text: &Rope,
        selection: &Range<usize>,
        direction: Direction,
    ) -> Option<Move> {
        let stop = self.current();
        if selection.start < stop.start || selection.end > stop.end {
            return None;
        }
        let edits = self.share(text);
        let next = match direction {
            Direction::Next => (self.current + 1..self.stops.len()).find(|ix| self.leads(*ix)),
            // 첫 자리에서는 그대로 있는다. 내어쓰기로 넘기면 채우던 줄이 움직인다.
            Direction::Previous => (0..self.current)
                .rev()
                .find(|ix| self.leads(*ix))
                .or(Some(self.current)),
        };
        if let Some(next) = next {
            self.current = next;
        }
        Some(Move {
            edits,
            select: next.map_or(self.end..self.end, |_| self.current()),
            finished: next.is_none(),
        })
    }

    /// 자리를 옮긴 뒤의 글로 지금 자리의 앞뒤를 다시 적는다.
    pub fn settle(&mut self, text: &Rope) {
        let stop = self.current();
        self.around = (
            rope_text(text, self.start..stop.start),
            rope_text(text, stop.end..self.tail),
        );
        self.len = text.len();
    }

    /// 이름이 같은 자리 가운데 첫 자리인지.
    fn leads(&self, ix: usize) -> bool {
        let group = self.stops[ix].group;
        self.stops[..ix].iter().all(|stop| stop.group != group)
    }

    /// 지금 자리의 글을 이름이 같은 나머지 자리에 넣는다.
    fn share(&mut self, text: &Rope) -> Vec<(Range<usize>, String)> {
        let group = self.stops[self.current].group;
        let typed = rope_text(text, self.current());
        if typed == self.shared[group] {
            return Vec::new();
        }
        let others: Vec<usize> = (self.current + 1..self.stops.len())
            .filter(|ix| self.stops[*ix].group == group)
            .collect();
        let edits = others
            .iter()
            .rev()
            .map(|ix| (self.stops[*ix].range.clone(), typed.clone()))
            .collect();
        for ix in others {
            self.resize(ix, self.stops[ix].range.start + typed.len());
        }
        self.shared[group] = typed;
        edits
    }

    /// 자리 하나의 끝을 옮기고 그 뒤의 것을 모두 그만큼 민다.
    fn resize(&mut self, ix: usize, end: usize) {
        let old = self.stops[ix].range.end;
        // 뒤에 있는 것은 옛 끝보다 앞서지 않는다.
        let moved = |at: usize| at - old + end;
        self.stops[ix].range.end = end;
        for stop in &mut self.stops[ix + 1..] {
            stop.range = moved(stop.range.start)..moved(stop.range.end);
        }
        if self.before_end > ix {
            self.end = moved(self.end);
        }
        self.tail = moved(self.tail);
    }
}

/// `text`의 `at`부터 `expected`가 들어 있는지.
fn holds(text: &Rope, at: usize, expected: &str) -> bool {
    let end = at + expected.len();
    end <= text.len()
        && text.is_char_boundary(at)
        && text.is_char_boundary(end)
        && text.slice(at..end) == *expected
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use dadb_core::expand_snippet;
    use gpui_kit::component::input::Rope;

    use super::{Direction, SnippetFill};

    /// 에디터 대신 글과 고른 곳을 든다.
    struct Typing {
        text: Rope,
        selection: Range<usize>,
        fill: Option<SnippetFill>,
    }

    impl Typing {
        /// `before`와 `after` 사이에 `body`를 막 넣었다.
        fn insert(before: &str, body: &str, after: &str) -> Self {
            let snippet = expand_snippet(body, "");
            let text = Rope::from(format!("{before}{}{after}", snippet.text));
            let fill = SnippetFill::begin(&text, before.len(), &snippet);
            let selection = fill.as_ref().map_or(0..0, SnippetFill::current);
            Self {
                text,
                selection,
                fill,
            }
        }

        fn selected(&self) -> String {
            self.text.slice(self.selection.clone()).to_string()
        }

        /// 고른 곳에 `typed`를 넣는다.
        fn write(&mut self, typed: &str) -> &mut Self {
            self.text.remove(self.selection.clone());
            self.text.insert(self.selection.start, typed);
            let cursor = self.selection.start + typed.len();
            self.selection = cursor..cursor;
            if let Some(fill) = &mut self.fill
                && !fill.follow(&self.text, cursor)
            {
                self.fill = None;
            }
            self
        }

        /// 채우는 중이 아니거나 자리 밖이면 `false`다(들여쓰기).
        fn go(&mut self, direction: Direction) -> bool {
            let Some(fill) = &mut self.fill else {
                return false;
            };
            let Some(step) = fill.step(&self.text, &self.selection, direction) else {
                return false;
            };
            for (range, text) in step.edits {
                self.text.remove(range.clone());
                self.text.insert(range.start, &text);
            }
            fill.settle(&self.text);
            self.selection = step.select;
            if step.finished {
                self.fill = None;
            }
            true
        }
    }

    #[test]
    fn stops_are_filled_in_order() {
        let mut typing = Typing::insert("a;\n", "SELECT * FROM ${테이블} WHERE ${조건};", "\nb;");
        assert_eq!(typing.selected(), "테이블");
        typing.write("u").write("s").write("ers");
        assert!(typing.go(Direction::Next));
        assert_eq!(typing.selected(), "조건");
        typing.write("id = 1");
        assert!(typing.go(Direction::Next));
        assert_eq!(typing.text, "a;\nSELECT * FROM users WHERE id = 1;\nb;");
        assert_eq!(typing.text.slice(typing.selection.end..), "\nb;");
        assert!(!typing.go(Direction::Next), "다 채운 뒤의 Tab은 들여쓰기다");
    }

    #[test]
    fn previous_stop_can_be_refilled() {
        let mut typing = Typing::insert("", "${a}, ${b}${cursor}, x", "");
        assert!(typing.go(Direction::Previous), "첫 자리에 머문다");
        assert_eq!(typing.selected(), "a");
        typing.write("one");
        typing.go(Direction::Next);
        typing.write("two");
        typing.go(Direction::Previous);
        assert_eq!(typing.selected(), "one");
        typing.write("");
        typing.go(Direction::Next);
        assert_eq!(typing.selected(), "two");
        typing.go(Direction::Next);
        assert_eq!(typing.text, ", two, x");
        assert_eq!(typing.selection, 5..5);
    }

    /// 이름이 같은 자리는 한 번만 채운다. 돌아가 고치면 나머지도 다시 바뀐다.
    #[test]
    fn same_names_are_filled_together() {
        let mut typing = Typing::insert(
            "",
            "WITH ${이름} AS (${쿼리}) SELECT ${이름}.* FROM ${이름}",
            "",
        );
        typing.write("t");
        typing.go(Direction::Next);
        assert_eq!(typing.selected(), "쿼리");
        assert_eq!(typing.text, "WITH t AS (쿼리) SELECT t.* FROM t");
        typing.write("SELECT 1");
        typing.go(Direction::Previous);
        typing.write("recent");
        typing.go(Direction::Next);
        assert_eq!(typing.selected(), "SELECT 1");
        typing.go(Direction::Next);
        assert_eq!(
            typing.text,
            "WITH recent AS (SELECT 1) SELECT recent.* FROM recent"
        );
        assert_eq!(typing.selection.start, typing.text.len());
    }

    #[test]
    fn touching_stops_stay_apart() {
        let mut typing = Typing::insert("(", "${a}${b}", ")");
        typing.write("");
        typing.go(Direction::Next);
        typing.write("");
        typing.write("y");
        typing.go(Direction::Previous);
        assert_eq!(typing.selection, 1..1);
        typing.write("x");
        typing.go(Direction::Next);
        assert_eq!(typing.selected(), "y");
        assert_eq!(typing.text, "(xy)");
    }

    /// 자리 밖을 고치거나 자리 밖에 커서를 두고 옮기면 그만둔다.
    #[test]
    fn edits_elsewhere_end_it() {
        let body = "SELECT ${a} FROM ${b}";
        let start = "x\n".len();
        for at in [0, start, start + 10, start + 16, start + 18] {
            let mut typing = Typing::insert("x\n", body, "\nyy");
            typing.selection = at..at;
            assert!(
                !typing.go(Direction::Next),
                "{at}에 커서를 두고 누른 Tab은 들여쓰기다"
            );
            typing.write("z");
            assert!(typing.fill.is_none(), "{at}을 고쳤다");
        }
        let mut undone = Typing::insert("", body, "");
        undone.text = Rope::from("sf");
        let mut fill = undone.fill.take().expect("채우는 중이다");
        assert!(!fill.follow(&undone.text, 2), "되돌리기");
    }

    #[test]
    fn nothing_to_fill() {
        assert!(Typing::insert("", "SELECT 1;", "").fill.is_none());
    }
}
