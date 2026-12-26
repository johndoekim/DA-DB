//! 문서 조각([`Doc`])을 한 줄 길이에 맞춰 글로 쓴다.
//!
//! 묶음([`Doc::Group`])은 남은 자리에 들어가면 한 줄로, 넘치면 그 안의 줄바꿈 자리를 모두 푼다. 줄바꿈과 공백은 다음 글이
//! 나올 때 쓰므로 줄 끝에 공백이 남지 않고 빈 줄이 생기지 않는다.

use std::slice::Iter;

/// 한 줄의 길이(칸).
pub(crate) const LINE_WIDTH: usize = 80;
/// 원래 들여쓰기가 깊어도 남기는 자리.
const ROOM: usize = 40;
/// 한 단계 들여쓰기. 에디터의 `Tab`과 같다.
const INDENT: &str = "  ";

/// 문서 조각.
#[derive(Debug)]
pub(super) enum Doc {
    /// 낱말 하나. 번호는 [`Words`]의 차례다.
    Atom(usize),
    Space,
    /// 한 줄이면 공백, 풀리면 줄바꿈.
    Line,
    /// 한 줄이면 없음, 풀리면 줄바꿈.
    Soft,
    /// 풀린 묶음에서도 다음 줄바꿈 자리까지 들어가면 공백이다. 줄을 채운다.
    Wrap,
    /// 늘 줄바꿈. 든 묶음을 모두 푼다.
    Hard,
    Group(Block),
    Indent(Block),
}

/// 이어진 조각들.
#[derive(Debug)]
pub(super) struct Block {
    docs: Vec<Doc>,
    /// 늘 풀리는지.
    broken: bool,
}

impl Block {
    fn new(docs: Vec<Doc>) -> Self {
        let broken = docs.iter().any(|doc| match doc {
            Doc::Hard => true,
            Doc::Group(block) | Doc::Indent(block) => block.broken,
            _ => false,
        });
        Self { docs, broken }
    }
}

/// 들어가면 한 줄인 묶음.
pub(super) fn group(docs: Vec<Doc>) -> Doc {
    Doc::Group(Block::new(docs))
}

/// 늘 푸는 묶음.
pub(super) fn broken(docs: Vec<Doc>) -> Doc {
    Doc::Group(Block { docs, broken: true })
}

/// 안의 줄바꿈을 한 단계 들여쓴다.
pub(super) fn indent(docs: Vec<Doc>) -> Doc {
    Doc::Indent(Block::new(docs))
}

/// 낱말의 글.
pub(super) trait Words {
    fn count(&self) -> usize;
    fn text(&self, index: usize) -> std::borrow::Cow<'_, str>;
}

/// 글이 들어갈 자리.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place<'a> {
    /// 줄마다 앞에 붙는 원래 들여쓰기.
    pub base: &'a str,
    /// 첫 낱말의 자리(칸).
    pub column: usize,
    pub newline: &'a str,
}

/// 쓴 글과, 낱말마다 그 글에서 시작하는 바이트 위치.
#[derive(Debug)]
pub(super) struct Printed {
    pub text: String,
    pub starts: Vec<usize>,
}

/// 조각들을 풀린 묶음으로 보고 글로 쓴다.
pub(super) fn print(docs: &[Doc], words: &impl Words, place: Place<'_>) -> Printed {
    let base = width(place.base);
    let mut printer = Printer {
        words,
        place,
        base,
        limit: LINE_WIDTH.max(base + ROOM),
        frames: vec![Frame {
            docs: docs.iter(),
            level: 0,
            mode: Mode::Broken,
        }],
        out: Printed {
            text: String::new(),
            starts: vec![0; words.count()],
        },
        column: place.column,
        pending: Pending::None,
    };
    printer.run();
    printer.out
}

/// 글이 차지하는 칸. 한글처럼 넓은 글자는 두 칸이다.
pub(crate) fn width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

fn char_width(ch: char) -> usize {
    if ch >= '\u{1100}' { 2 } else { 1 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Flat,
    Broken,
}

#[derive(Debug, Clone)]
struct Frame<'d> {
    docs: Iter<'d, Doc>,
    level: usize,
    mode: Mode,
}

/// 다음 낱말 앞에 쓸 것.
#[derive(Debug, Clone, Copy)]
enum Pending {
    None,
    Space,
    /// 이 단계로 들여쓴 새 줄.
    Newline(usize),
}

struct Printer<'d, 'a, W> {
    words: &'a W,
    place: Place<'a>,
    base: usize,
    limit: usize,
    frames: Vec<Frame<'d>>,
    out: Printed,
    column: usize,
    pending: Pending,
}

impl<W: Words> Printer<'_, '_, W> {
    fn run(&mut self) {
        while let Some(frame) = self.frames.last_mut() {
            let (level, mode) = (frame.level, frame.mode);
            let Some(doc) = frame.docs.next() else {
                self.frames.pop();
                continue;
            };
            match (doc, mode) {
                (Doc::Atom(index), _) => self.atom(*index),
                (Doc::Space, _) | (Doc::Line | Doc::Wrap, Mode::Flat) => self.space(),
                (Doc::Soft, Mode::Flat) => {}
                (Doc::Line | Doc::Soft, Mode::Broken) | (Doc::Hard, _) => {
                    self.pending = Pending::Newline(level);
                }
                (Doc::Wrap, Mode::Broken) => {
                    self.space();
                    if !self.fits(None) {
                        self.pending = Pending::Newline(level);
                    }
                }
                (Doc::Group(block), _) => {
                    let docs = Frame {
                        docs: block.docs.iter(),
                        level,
                        mode: Mode::Flat,
                    };
                    let flat = !block.broken && (mode == Mode::Flat || self.fits(Some(&docs)));
                    self.frames.push(Frame {
                        mode: if flat { Mode::Flat } else { Mode::Broken },
                        ..docs
                    });
                }
                (Doc::Indent(block), _) => self.frames.push(Frame {
                    docs: block.docs.iter(),
                    level: level + 1,
                    mode,
                }),
            }
        }
    }

    fn space(&mut self) {
        if matches!(self.pending, Pending::None) {
            self.pending = Pending::Space;
        }
    }

    fn atom(&mut self, index: usize) {
        match std::mem::replace(&mut self.pending, Pending::None) {
            Pending::None => {}
            Pending::Space => self.write(" "),
            Pending::Newline(level) => {
                self.out.text.push_str(self.place.newline);
                self.out.text.push_str(self.place.base);
                self.column = self.base;
                self.write(&INDENT.repeat(level));
            }
        }
        self.out.starts[index] = self.out.text.len();
        let words = self.words;
        self.write(&words.text(index));
    }

    fn write(&mut self, text: &str) {
        self.out.text.push_str(text);
        self.column = match text.rfind('\n') {
            Some(newline) => width(&text[newline + 1..]),
            None => self.column + width(text),
        };
    }

    /// `next`를 한 줄로 쓰고 그 뒤를 이어 다음 줄바꿈 자리까지 썼을 때 한 줄에 들어가는지.
    fn fits(&self, next: Option<&Frame<'_>>) -> bool {
        let mut column = match self.pending {
            Pending::None => self.column,
            Pending::Space => self.column + 1,
            Pending::Newline(level) => self.base + level * INDENT.len(),
        };
        let mut work: Vec<Frame<'_>> = next.cloned().into_iter().collect();
        let mut rest = self.frames.iter().rev();
        loop {
            let Some(frame) = work.last_mut() else {
                match rest.next() {
                    Some(frame) => work.push(frame.clone()),
                    None => return true,
                }
                continue;
            };
            let mode = frame.mode;
            let Some(doc) = frame.docs.next() else {
                work.pop();
                continue;
            };
            match (doc, mode) {
                (Doc::Atom(index), _) => {
                    for ch in self.words.text(*index).chars() {
                        if ch == '\n' {
                            return true;
                        }
                        column += char_width(ch);
                        if column > self.limit {
                            return false;
                        }
                    }
                }
                (Doc::Space, _) | (Doc::Line | Doc::Wrap, Mode::Flat) => column += 1,
                (Doc::Soft, Mode::Flat) => {}
                (Doc::Line | Doc::Soft | Doc::Wrap, Mode::Broken) | (Doc::Hard, _) => return true,
                (Doc::Group(block) | Doc::Indent(block), _) => work.push(Frame {
                    docs: block.docs.iter(),
                    level: 0,
                    mode: if block.broken { Mode::Broken } else { mode },
                }),
            }
        }
    }
}
