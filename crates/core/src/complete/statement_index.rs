//! 큰 스크립트에서 커서 문장만 꺼낸다(#65 25-4).
//!
//! 커서의 문장은 커서 앞의 마지막 `;` 뒤부터 커서 뒤의 첫 `;`까지다. 문자열·주석 안의 `;`는 세지 않으므로 그 경계를
//! 찾으려면 글의 처음부터 낱말을 나눠야 한다. 키마다 글 전체를 나누지 않게, 문장 시작 자리(`;` 바로 뒤, 낱말 나누기가
//! 깨끗한 자리)를 검사점으로 기억해 두고 커서 앞의 가장 가까운 검사점부터 나눈다. 글이 바뀌면 바뀌지 않은 앞부분
//! 안의 검사점만 남긴다.
//!
//! 클라이언트 구분 줄(T-SQL `GO`, MySQL `DELIMITER`)도 문장의 경계다. 검사점에서 새로 나눈 결과가 글 전체를 나눈 것과
//! 같아야 하므로, 구분 글자가 `;`가 아닌 동안과 `;` 뒤에 같은 줄의 글이 이어지는 자리는 검사점으로 남기지 않는다(뒤
//! 글이 줄 처음으로 읽힌다).
//!
//! T-SQL은 `;`를 대개 쓰지 않아 문장을 시작하는 예약어도 경계다([`statement_starts`]). 경계인지는 그 뒤의 토큰 몇 개도
//! 보아야 안다.
//!
//! 나누는 범위는 검사점부터 커서 뒤 일정 길이까지다. 그 안에서 커서 뒤의 경계를 찾지 못하면(긴 문장, 닫히지 않은
//! 문자열) 범위를 넓혀 다시 나눈다. 범위 끝에서 잘린 토큰은 그 뒤의 `;`를 삼키므로, 찾은 `;`는 늘 글 전체를 나눈
//! 결과와 같다. 범위 끝이라 뒤를 다 보지 못한 경계는 없는 것으로 보지 않고 범위를 넓힌다.

use std::ops::Range;

use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{Token, TokenKind, tokenize};
use crate::sql_check::tsql::{LONGEST_STARTER, START_LOOKAHEAD, statement_starts};

/// 검사점 사이의 최소 거리(바이트). 10 MB 글이면 검사점은 160개 안팎이다. 시험은 작은 글로도 검사점과 범위 넓히기를
/// 자주 지나도록 좁게 잡는다.
const CHECKPOINT_GAP: usize = if cfg!(test) { 512 } else { 64 * 1024 };

/// 처음 나누는 커서 뒤 길이(바이트). 문장 끝을 찾지 못하면 네 배씩 넓힌다.
const FIRST_WINDOW: usize = if cfg!(test) { 16 } else { 16 * 1024 };

/// 커서 문장을 찾는 데 쓰는 검사점. 에디터 하나가 하나 든다.
#[derive(Debug, Clone)]
pub struct StatementIndex {
    dialect: SqlDialect,
    /// 오름차순이다.
    checkpoints: Vec<Checkpoint>,
}

/// 문장이 시작하는 자리. 여기부터 나눠도 글 전체를 나눈 것과 같다.
#[derive(Debug, Clone, Copy)]
struct Checkpoint {
    at: usize,
    /// `at`이 문장의 시작인지 정하느라 본 글의 끝. 이 앞이 바뀌면 다시 정한다.
    seen: usize,
}

/// 앞뒤 문장을 가르는 경계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Boundary {
    /// 뒤 문장이 시작하는 바이트
    pub at: usize,
    /// 앞 문장에 들지 않는 첫 토큰(구분하는 `;` 자신이나 뒤 문장의 첫 토큰)
    pub end: usize,
    /// 뒤 문장의 첫 토큰
    pub next: usize,
}

impl Boundary {
    /// `;`나 구분 줄이 아니라 문장을 시작하는 예약어가 가른 자리인지.
    fn starts_word(&self) -> bool {
        self.end == self.next
    }
}

/// 글의 경계들. 앞에서부터다.
///
/// `cursor`가 닿은 낱말은 아직 치는 중이라 문장을 시작하는 예약어로 보지 않는다. `WHERE use`까지 친 것은 `user_id`일 수 있다.
pub(super) fn boundaries(
    sql: &str,
    tokens: &[Token],
    dialect: SqlDialect,
    cursor: usize,
) -> Vec<Boundary> {
    let starts = match dialect {
        SqlDialect::SqlServer => statement_starts(sql, tokens),
        SqlDialect::Postgres
        | SqlDialect::MySql
        | SqlDialect::Sqlite
        | SqlDialect::ClickHouse
        | SqlDialect::DuckDb => Vec::new(),
    };
    let mut starts = starts.into_iter().peekable();
    tokens
        .iter()
        .enumerate()
        .filter_map(|(index, token)| {
            if starts.next_if_eq(&index).is_some()
                && !(token.span.start < cursor && cursor <= token.span.end)
            {
                return Some(Boundary {
                    at: token.span.start,
                    end: index,
                    next: index,
                });
            }
            matches!(token.kind, TokenKind::Semicolon | TokenKind::Separator).then_some(Boundary {
                at: token.span.end,
                end: index,
                next: index + 1,
            })
        })
        .collect()
}

/// 커서의 문장.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorStatement {
    /// 글에서의 바이트 범위. 끝의 `;`가 있으면 넣는다.
    pub range: Range<usize>,
    /// 그 범위의 글
    pub text: String,
}

impl StatementIndex {
    /// 검사점이 없는 빈 색인. 처음 찾을 때 글의 처음부터 나눈다.
    #[must_use]
    pub fn new(dialect: SqlDialect) -> Self {
        Self {
            dialect,
            checkpoints: Vec::new(),
        }
    }

    /// 이 검사점이 쓰는 방언. 방언이 바뀌면 새로 만든다.
    #[must_use]
    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    /// 글이 바뀌었다. 앞 `same` 바이트만 지난 글과 같다. 그 뒤의 검사점을 버린다.
    pub fn keep_prefix(&mut self, same: usize) {
        // `seen`은 오름차순이 아닐 수 있다(긴 토큰).
        let changed = self.checkpoints.iter().position(|point| point.seen > same);
        self.checkpoints
            .truncate(changed.unwrap_or(self.checkpoints.len()));
    }

    /// `len` 바이트 글에서 `cursor`가 든 문장. `read(range)`는 글의 그 바이트 범위다(범위 끝이 글자 중간이면 글자
    /// 경계로 줄여 돌려줘도 된다).
    pub fn statement_at(
        &mut self,
        len: usize,
        cursor: usize,
        mut read: impl FnMut(Range<usize>) -> String,
    ) -> CursorStatement {
        let cursor = cursor.min(len);
        // 커서가 검사점의 낱말에 닿아 있으면 그 자리는 경계가 아니다([`boundaries`]). 그보다 앞의 검사점에서 시작한다.
        let base = self
            .checkpoints
            .iter()
            .rev()
            .find(|point| point.at + LONGEST_STARTER < cursor)
            .map_or(0, |point| point.at);
        let mut window = FIRST_WINDOW;
        loop {
            let chunk = read(base..len.min(cursor.saturating_add(window)));
            let reached_end = base + chunk.len() >= len;
            let mut start = base;
            let mut stop = None;
            let tokens = tokenize(&chunk, self.dialect);
            for boundary in boundaries(&chunk, &tokens, self.dialect, cursor - base) {
                if !reached_end && !is_settled(&chunk, &tokens, &boundary) {
                    break;
                }
                let at = base + boundary.at;
                if at > cursor {
                    stop = Some(at);
                    break;
                }
                start = at;
                if let Some(seen) = self.restarts_at(&chunk, &tokens, &boundary) {
                    self.note(Checkpoint {
                        at,
                        seen: base + seen,
                    });
                }
            }
            if stop.is_some() || reached_end {
                let end = stop.unwrap_or(base + chunk.len());
                return CursorStatement {
                    range: start..end,
                    text: chunk[start - base..end - base].to_owned(),
                };
            }
            window = window.saturating_mul(4);
        }
    }

    /// `chunk`의 경계부터 새로 나눠도 글 전체를 나눈 것과 같으면, 그것을 정하느라 본 글의 끝(`chunk`의 바이트).
    fn restarts_at(&self, chunk: &str, tokens: &[Token], boundary: &Boundary) -> Option<usize> {
        if boundary.starts_word() {
            return is_settled(chunk, tokens, boundary)
                .then(|| tokens[boundary.next + START_LOOKAHEAD].span.end);
        }
        let token = &tokens[boundary.end];
        match self.dialect {
            SqlDialect::Postgres
            | SqlDialect::Sqlite
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb => Some(boundary.at),
            // 구분 글자가 `;`로 돌아온 자리여야 한다. `;;`로 바꾼 뒤의 `;;`는 아니다.
            SqlDialect::MySql => {
                let text = &chunk[token.span.clone()];
                let default = token.kind == TokenKind::Semicolon
                    || text.split_whitespace().nth(1) == Some(";");
                line_end_after(chunk, boundary.at).filter(|_| default)
            }
            SqlDialect::SqlServer => line_end_after(chunk, boundary.at),
        }
    }

    /// 문장 시작 자리 `at`을 검사점으로 남길지 본다. 마지막 검사점에서 충분히 멀 때만 뒤에 더한다.
    fn note(&mut self, point: Checkpoint) {
        let last = self.checkpoints.last().map_or(0, |last| last.at);
        if point.at >= last + CHECKPOINT_GAP {
            self.checkpoints.push(point);
        }
    }
}

/// `chunk` 뒤에 글이 더 있어도 `boundary`가 그대로인지. 범위 끝에서는 뒤를 다 보지 못했거나 토큰이 잘렸을 수 있다.
fn is_settled(chunk: &str, tokens: &[Token], boundary: &Boundary) -> bool {
    if boundary.starts_word() {
        return boundary.next + START_LOOKAHEAD < tokens.len();
    }
    // 구분 줄은 줄 끝까지 봐야 구분 줄인지 안다(`GO` 뒤의 글).
    tokens[boundary.end].kind != TokenKind::Separator || chunk[boundary.at..].contains(['\n', '\r'])
}

/// `at` 뒤로 같은 줄에 글이 없으면 그 줄바꿈의 끝.
fn line_end_after(text: &str, at: usize) -> Option<usize> {
    let rest = text[at..].trim_start_matches([' ', '\t']);
    rest.starts_with(['\n', '\r'])
        .then(|| text.len() - rest.len() + 1)
}

#[cfg(test)]
mod tests {
    use super::{CHECKPOINT_GAP, CursorStatement, StatementIndex, boundaries};
    use crate::sql_check::SqlDialect;
    use crate::sql_check::lexer::tokenize;

    /// 글 전체를 나눠 정한 커서 문장(끝 `;` 포함).
    fn expected(text: &str, cursor: usize, dialect: SqlDialect) -> std::ops::Range<usize> {
        let starts: Vec<usize> = boundaries(text, &tokenize(text, dialect), dialect, cursor)
            .iter()
            .map(|boundary| boundary.at)
            .collect();
        let start = starts
            .iter()
            .rev()
            .find(|start| **start <= cursor)
            .copied()
            .unwrap_or(0);
        let end = starts
            .iter()
            .find(|start| **start > cursor)
            .copied()
            .unwrap_or(text.len());
        start..end
    }

    fn at(index: &mut StatementIndex, text: &str, cursor: usize) -> CursorStatement {
        index.statement_at(text.len(), cursor, |range| {
            let mut end = range.end;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text[range.start..end].to_owned()
        })
    }

    #[test]
    fn statement_around_cursor() {
        let mut index = StatementIndex::new(SqlDialect::Postgres);
        let text = "SELECT 1; SELECT ';' FROM t; -- ;\nSELECT 3";
        assert_eq!(at(&mut index, text, 3).range, 0..9);
        let second = at(&mut index, text, 20);
        assert_eq!(second.range, 9..28);
        assert_eq!(second.text, " SELECT ';' FROM t;");
        assert_eq!(at(&mut index, text, text.len()).range, 28..text.len());
    }

    /// 무작위로 고친 큰 글에서 검사점으로 찾은 문장이 글 전체를 나눈 결과와 같다.
    #[test]
    fn matches_full_lexing_after_random_edits() {
        random_edits(
            SqlDialect::Postgres,
            &[
                "SELECT a FROM t;\n",
                "INSERT INTO t VALUES ('x;y');\n",
                "/* ; */ UPDATE t SET a = 1;\n",
                "DO $$ BEGIN PERFORM 1; END $$;\n",
                "-- ;\nSELECT 2;\n",
                "SELECT '긴 글;';\n",
            ],
        );
        random_edits(
            SqlDialect::SqlServer,
            &[
                "SELECT a FROM t;\n",
                "SELECT a FROM t x\n",
                "WITH c AS (SELECT 1 a) SELECT a FROM c\n",
                "INSERT INTO t\n\nSELECT 1 ",
                "IF EXISTS (SELECT 1) UPDATE t SET a = 1 ELSE BEGIN\n",
                "DROP TABLE IF EXISTS t -- 지운다\n",
                "CASE WHEN a THEN 1 END\n",
                "CREATE OR ALTER PROCEDURE p @a int AS\n",
                ")",
                "SELECT 1; GO\n",
                "SELECT [a\nGO\nb]\nGO\n",
                "GO 3 -- 세 번\n",
                "/* GO\n */ SELECT N'긴 글;'\n  go  \n",
                "GO",
            ],
        );
        random_edits(
            SqlDialect::MySql,
            &[
                "SELECT a FROM t;\n",
                "DELIMITER //\n",
                "CREATE PROCEDURE p() BEGIN SELECT 1; SELECT '//'; END//\n",
                "DELIMITER ;\n",
                "SELECT 1; DELIMITER $$\n",
                "DELIMITER ;;\n",
                "SELECT 1; SELECT 2;;\n",
                "# 긴 글;\n",
            ],
        );
    }

    /// 검사점 바로 뒤를 고쳐 그 자리가 더는 문장의 시작이 아니게 되면 검사점도 버린다.
    #[test]
    fn edits_next_to_a_checkpoint() {
        let cases = [
            (SqlDialect::Postgres, "SELECT 1;\n"),
            (SqlDialect::MySql, "SELECT 1;\n"),
            (SqlDialect::SqlServer, "SELECT 1;\n"),
            (SqlDialect::SqlServer, "SELECT 1 a\nGO\n"),
            (SqlDialect::SqlServer, "SELECT 1 a\n"),
            (SqlDialect::SqlServer, "IF EXISTS (SELECT 1) PRINT 1\n"),
            (SqlDialect::SqlServer, "MERGE t USING s ON 1 = 1\n"),
            (
                SqlDialect::SqlServer,
                "WITH x AS (SELECT 1 a) SELECT a FROM x\n",
            ),
        ];
        for (dialect, piece) in cases {
            let text = piece.repeat(CHECKPOINT_GAP * 3 / piece.len());
            let mut index = StatementIndex::new(dialect);
            at(&mut index, &text, text.len());
            let first = index.checkpoints.first().expect("검사점이 있다").at;
            for cut in first - 2..first + 12 {
                for insert in ["X", " JOIN ", "GO", "(", "/*", " ", "\n"] {
                    let mut index = index.clone();
                    let mut text = text.clone();
                    text.insert_str(cut, insert);
                    index.keep_prefix(cut);
                    for cursor in [cut, cut + insert.len(), first + 30, first + 300] {
                        assert_eq!(
                            at(&mut index, &text, cursor).range,
                            expected(&text, cursor, dialect),
                            "{dialect:?} {piece:?} {cut}에 {insert:?}, 커서 {cursor}"
                        );
                    }
                }
            }
        }
    }

    /// 커서가 닿아 있는 낱말은 아직 치는 중이라 문장을 시작하지 않는다. 그 낱말이 검사점이어도 같다.
    #[test]
    fn cursor_touches_the_word_at_a_checkpoint() {
        for piece in ["SELECT 1 a\n", "RECONFIGURE\n"] {
            let text = piece.repeat(CHECKPOINT_GAP * 3 / piece.len());
            let mut index = StatementIndex::new(SqlDialect::SqlServer);
            at(&mut index, &text, text.len());
            let first = index.checkpoints.first().expect("검사점이 있다").at;
            for cursor in first..first + 14 {
                assert_eq!(
                    at(&mut index.clone(), &text, cursor).range,
                    expected(&text, cursor, SqlDialect::SqlServer),
                    "{piece:?} 검사점 뒤 {}",
                    cursor - first
                );
            }
        }
    }

    /// `;`가 없는 T-SQL 글에서도 커서 근처만 나눈다.
    #[test]
    fn statements_without_semicolons_leave_checkpoints() {
        let text = "SELECT a FROM t x\n".repeat(CHECKPOINT_GAP / 4);
        let mut index = StatementIndex::new(SqlDialect::SqlServer);
        at(&mut index, &text, text.len());
        let mut read = 0;
        let statement = index.statement_at(text.len(), text.len(), |range| {
            read += range.len();
            text[range].to_owned()
        });
        assert_eq!(statement.text, "SELECT a FROM t x\n");
        assert!(read <= CHECKPOINT_GAP * 2, "{read}바이트를 읽었다");
    }

    fn random_edits(dialect: SqlDialect, pieces: &[&str]) {
        let mut text = String::new();
        let mut seed: u64 = 7;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(seed >> 33).unwrap_or(0)
        };
        while text.len() < 8 * 1024 {
            text.push_str(pieces[next() % pieces.len()]);
        }
        let mut index = StatementIndex::new(dialect);
        for _ in 0..2_000 {
            // 글자 경계의 자리를 하나 골라 조각을 넣거나 지운다.
            let mut cut = next() % text.len();
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            let same = if next() % 2 == 0 {
                text.insert_str(cut, pieces[next() % pieces.len()]);
                cut
            } else {
                let mut end = (cut + next() % 40).min(text.len());
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.replace_range(cut..end, "");
                cut
            };
            index.keep_prefix(same);
            let mut cursor = next() % (text.len() + 1);
            while !text.is_char_boundary(cursor) {
                cursor -= 1;
            }
            let found = at(&mut index, &text, cursor);
            assert_eq!(
                found.range,
                expected(&text, cursor, dialect),
                "{dialect:?} 커서 {cursor}"
            );
            assert_eq!(found.text, text[found.range.clone()]);
        }
    }

    /// `;`로 끝나지만 `;`가 아닌 구분 글자 뒤에서는 새로 나누지 않는다. 나누면 `;`에서 문장이 갈린다.
    #[test]
    fn custom_delimiter_ending_in_semicolon_is_not_a_restart() {
        let mut text = String::from("DELIMITER ;;\n");
        while text.len() < CHECKPOINT_GAP * 3 {
            text.push_str("SELECT 1; SELECT 2;;\n");
        }
        let mut index = StatementIndex::new(SqlDialect::MySql);
        for cursor in [text.len() - 30, text.len() - 5] {
            assert_eq!(
                at(&mut index, &text, cursor).range,
                expected(&text, cursor, SqlDialect::MySql)
            );
        }
    }

    /// 닫히지 않은 문자열이 범위를 넘으면 넓혀서 다시 나눈다.
    #[test]
    fn long_statement_widens_window() {
        let mut index = StatementIndex::new(SqlDialect::Postgres);
        let mut text = String::from("SELECT '");
        text.push_str(&"x;".repeat(50_000));
        text.push_str("'; SELECT 2");
        assert_eq!(
            at(&mut index, &text, 3).range,
            0..text.len() - " SELECT 2".len()
        );
    }
}
