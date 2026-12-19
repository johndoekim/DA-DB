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
//! 나누는 범위는 검사점부터 커서 뒤 일정 길이까지다. 그 안에서 커서 뒤의 `;`를 찾지 못하면(긴 문장, 닫히지 않은
//! 문자열) 범위를 넓혀 다시 나눈다. 범위 끝에서 잘린 토큰은 그 뒤의 `;`를 삼키므로, 찾은 `;`는 늘 글 전체를 나눈
//! 결과와 같다.

use std::ops::Range;

use crate::sql_check::SqlDialect;
use crate::sql_check::lexer::{Token, TokenKind, tokenize};

/// 검사점 사이의 최소 거리(바이트). 10 MB 글이면 검사점은 160개 안팎이다.
const CHECKPOINT_GAP: usize = 64 * 1024;

/// 처음 나누는 커서 뒤 길이(바이트). 문장 끝을 찾지 못하면 네 배씩 넓힌다.
const FIRST_WINDOW: usize = 16 * 1024;

/// 커서 문장을 찾는 데 쓰는 검사점. 에디터 하나가 하나 든다.
#[derive(Debug, Clone)]
pub struct StatementIndex {
    dialect: SqlDialect,
    /// 문장 시작 자리. 오름차순이다.
    checkpoints: Vec<usize>,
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
        let keep = self.checkpoints.partition_point(|at| *at <= same);
        self.checkpoints.truncate(keep);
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
        let base = self
            .checkpoints
            .iter()
            .rev()
            .find(|at| **at <= cursor)
            .copied()
            .unwrap_or(0);
        let mut window = FIRST_WINDOW;
        loop {
            let chunk = read(base..len.min(cursor.saturating_add(window)));
            let reached_end = base + chunk.len() >= len;
            let mut start = base;
            let mut stop = None;
            for token in tokenize(&chunk, self.dialect)
                .iter()
                .filter(|token| is_boundary(token))
            {
                // 구분 줄은 줄 끝까지 봐야 구분 줄인지 안다(`GO` 뒤의 글).
                let cut = !reached_end && !chunk[token.span.end..].contains(['\n', '\r']);
                if cut && token.kind == TokenKind::Separator {
                    break;
                }
                let end = base + token.span.end;
                if end <= cursor {
                    start = end;
                    if self.restarts_at(&chunk, token) {
                        self.note(end);
                    }
                } else {
                    stop = Some(end);
                    break;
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

    /// `chunk`의 경계 `token` 바로 뒤부터 새로 나눠도 글 전체를 나눈 것과 같은지.
    fn restarts_at(&self, chunk: &str, token: &Token) -> bool {
        match self.dialect {
            SqlDialect::Postgres | SqlDialect::Sqlite => true,
            // 구분 글자가 `;`로 돌아온 자리여야 한다. `;;`로 바꾼 뒤의 `;;`는 아니다.
            SqlDialect::MySql => {
                let text = &chunk[token.span.clone()];
                let default = token.kind == TokenKind::Semicolon
                    || text.split_whitespace().next_back() == Some(";");
                default && line_ends_after(chunk, token.span.end)
            }
            SqlDialect::SqlServer => line_ends_after(chunk, token.span.end),
        }
    }

    /// 문장 시작 자리 `at`을 검사점으로 남길지 본다. 마지막 검사점에서 충분히 멀 때만 뒤에 더한다.
    fn note(&mut self, at: usize) {
        let far = self
            .checkpoints
            .last()
            .map_or(at >= CHECKPOINT_GAP, |last| at >= last + CHECKPOINT_GAP);
        if far {
            self.checkpoints.push(at);
        }
    }
}

/// 문장의 경계인 토큰인지.
fn is_boundary(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Semicolon | TokenKind::Separator)
}

/// `at` 뒤로 같은 줄에 글이 없는지.
fn line_ends_after(text: &str, at: usize) -> bool {
    text[at..]
        .trim_start_matches([' ', '\t'])
        .starts_with(['\n', '\r'])
}

#[cfg(test)]
mod tests {
    use super::{CHECKPOINT_GAP, CursorStatement, StatementIndex, is_boundary};
    use crate::sql_check::SqlDialect;
    use crate::sql_check::lexer::tokenize;

    /// 글 전체를 나눠 정한 커서 문장(끝 `;` 포함).
    fn expected(text: &str, cursor: usize, dialect: SqlDialect) -> std::ops::Range<usize> {
        let semicolons: Vec<usize> = tokenize(text, dialect)
            .iter()
            .filter(|token| is_boundary(token))
            .map(|token| token.span.end)
            .collect();
        let start = semicolons
            .iter()
            .rev()
            .find(|end| **end <= cursor)
            .copied()
            .unwrap_or(0);
        let end = semicolons
            .iter()
            .find(|end| **end > cursor)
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

    fn random_edits(dialect: SqlDialect, pieces: &[&str]) {
        let mut text = String::new();
        let mut seed: u64 = 7;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(seed >> 33).unwrap_or(0)
        };
        while text.len() < 400 * 1024 {
            text.push_str(pieces[next() % pieces.len()]);
        }
        let mut index = StatementIndex::new(dialect);
        for _ in 0..200 {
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
