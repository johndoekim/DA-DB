//! 데이터 찾기 한 번(#168)의 진행과 결과. 화면과 조회를 모른다.

use std::sync::Arc;

use dadb_core::{FoundRows, plural, tr, tr_format};

use crate::query_state::with_commas;

/// 테이블마다 기다리는 시간(초). 이보다 오래 걸리면 건너뛴다. 테이블이 하나면 끝까지 기다린다.
pub const TABLE_SECONDS: u64 = 30;

/// 테이블 하나에서 알릴 것. 찾지 못한 테이블은 남기지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Found(FoundRows),
    /// 조회가 실패한 이유.
    Failed(String),
    /// [`TABLE_SECONDS`] 안에 끝나지 않았다.
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub table: Arc<str>,
    pub outcome: Outcome,
}

/// 끝난 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    Finished,
    Stopped,
    /// 연결을 잃었다. 화면에 보일 글이다.
    Lost(String),
}

/// 찾기 한 번.
#[derive(Debug)]
pub struct Run {
    pub schema: Arc<str>,
    pub text: Arc<str>,
    tables: Vec<Arc<str>>,
    /// 찾아본 테이블 수. 다음은 이 자리의 테이블이다.
    done: usize,
    /// 찾아볼 열이 없던 테이블 수.
    without_columns: usize,
    rows: Vec<RunRow>,
    end: Option<End>,
}

impl Run {
    pub fn new(schema: Arc<str>, text: &str, tables: Vec<Arc<str>>) -> Self {
        Self {
            schema,
            text: text.into(),
            tables,
            done: 0,
            without_columns: 0,
            rows: Vec::new(),
            end: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.end.is_none()
    }

    /// 지금 찾아볼 테이블. 끝났으면 `None`이다.
    pub fn current(&self) -> Option<&Arc<str>> {
        if self.is_running() {
            self.tables.get(self.done)
        } else {
            None
        }
    }

    /// 테이블마다 시간 제한을 두는지.
    pub fn is_limited(&self) -> bool {
        self.tables.len() > 1
    }

    pub fn rows(&self) -> &[RunRow] {
        &self.rows
    }

    /// 지금 테이블을 마치고 다음으로 간다. `found`가 `None`이면 찾아볼 열이 없었다.
    pub fn answered(&mut self, found: Option<FoundRows>) {
        match found {
            None => {
                self.without_columns += 1;
                self.advance(None);
            }
            Some(found) if found.rows == 0 => self.advance(None),
            Some(found) => self.advance(Some(Outcome::Found(found))),
        }
    }

    /// 지금 테이블을 `outcome`으로 마치고 다음으로 간다. 마지막이었으면 끝난다.
    pub fn advance(&mut self, outcome: Option<Outcome>) {
        let Some(table) = self.current().cloned() else {
            return;
        };
        if let Some(outcome) = outcome {
            self.rows.push(RunRow { table, outcome });
        }
        self.done += 1;
        if self.done == self.tables.len() {
            self.end = Some(End::Finished);
        }
    }

    pub fn stop(&mut self) {
        self.end.get_or_insert(End::Stopped);
    }

    pub fn lose(&mut self, message: String) {
        self.end.get_or_insert(End::Lost(message));
    }

    /// 찾은 것 없이 멈췄다. 같은 글로도 다시 찾을 수 있다.
    pub fn is_abandoned(&self) -> bool {
        self.end == Some(End::Stopped) && self.rows.is_empty()
    }

    pub fn is_lost(&self) -> bool {
        matches!(self.end, Some(End::Lost(_)))
    }

    /// 목록 위의 한 줄.
    pub fn summary(&self) -> String {
        let (total, done) = (with_commas(self.tables.len()), with_commas(self.done));
        let tables_en = plural(self.tables.len(), "table", "tables");
        match &self.end {
            Some(End::Lost(message)) => message.clone(),
            Some(End::Stopped) => tr_format!(
                "멈췄습니다. 테이블 {total}개 중 {done}개를 찾아봤습니다",
                "Stopped. Searched {done} of {total} {tables_en}"
            ),
            Some(End::Finished) => self.finished_text(&total, tables_en),
            None => {
                let table = self.current().map_or("", |table| table);
                tr_format!(
                    "테이블 {total}개 중 {done}개를 찾아봤습니다. 지금은 {table} 차례입니다",
                    "Searched {done} of {total} {tables_en}. Now searching {table}"
                )
            }
        }
    }

    fn finished_text(&self, total: &str, tables_en: &str) -> String {
        if self.without_columns == self.tables.len() {
            return tr!(
                "찾아볼 열이 없습니다. 숫자 열만 있는 테이블에서는 숫자로만 찾을 수 있습니다",
                "No column to search. Tables with only number columns need a number"
            )
            .to_owned();
        }
        let hits = self
            .rows
            .iter()
            .filter(|row| matches!(row.outcome, Outcome::Found(_)))
            .count();
        let missed = self.rows.len() - hits;
        let mut text = if hits == 0 {
            let value = &self.text;
            tr_format!(
                "테이블 {total}개에서 찾지 못했습니다: {value}",
                "Not found in {total} {tables_en}: {value}"
            )
        } else {
            let hits = with_commas(hits);
            tr_format!(
                "테이블 {total}개 중 {hits}개에서 찾았습니다",
                "Found in {hits} of {total} {tables_en}"
            )
        };
        if missed > 0 {
            let missed = with_commas(missed);
            text.push_str(&tr_format!(
                ". {missed}개는 찾아보지 못했습니다",
                ". {missed} could not be searched"
            ));
        }
        text
    }
}

/// 결과 한 줄의 설명.
pub fn outcome_text(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Found(found) => {
            let columns: Vec<&str> = found.columns.iter().map(|(name, _)| &**name).collect();
            let columns = columns.join(", ");
            let count = usize::try_from(found.rows).unwrap_or(usize::MAX);
            let (rows, rows_en) = (with_commas(count), plural(count, "row", "rows"));
            if found.capped {
                tr_format!("{rows}행 이상 · {columns}", "{rows}+ {rows_en} · {columns}")
            } else {
                tr_format!("{rows}행 · {columns}", "{rows} {rows_en} · {columns}")
            }
        }
        Outcome::Failed(message) => message.clone(),
        Outcome::TimedOut => tr_format!(
            "{TABLE_SECONDS}초 안에 끝나지 않아 건너뛰었습니다",
            "Skipped after {TABLE_SECONDS} seconds"
        ),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::FoundRows;

    use super::{Outcome, Run, outcome_text};

    fn run(tables: &[&str]) -> Run {
        let tables = tables.iter().map(|name| (*name).into()).collect();
        Run::new("app".into(), "kim", tables)
    }

    fn found(rows: u64, capped: bool) -> FoundRows {
        FoundRows {
            rows,
            capped,
            columns: vec![("name".into(), rows), ("note".into(), 1)],
            open_sql: String::new(),
        }
    }

    #[test]
    fn progress_names_the_table_in_turn() {
        let mut run = run(&["a", "b", "c"]);
        assert_eq!(
            run.summary(),
            "테이블 3개 중 0개를 찾아봤습니다. 지금은 a 차례입니다"
        );
        run.answered(Some(found(0, false)));
        assert_eq!(run.current().map(|table| &**table), Some("b"));
        run.stop();
        assert_eq!(run.current(), None);
        assert_eq!(
            run.summary(),
            "멈췄습니다. 테이블 3개 중 1개를 찾아봤습니다"
        );
    }

    #[test]
    fn end_counts_tables_that_were_not_searched() {
        let mut run = run(&["a", "b", "c", "d"]);
        run.answered(Some(found(2, false)));
        run.advance(Some(Outcome::Failed("권한이 없습니다".into())));
        run.advance(Some(Outcome::TimedOut));
        assert!(run.is_running());
        run.answered(None);
        assert!(!run.is_running());
        assert_eq!(
            run.summary(),
            "테이블 4개 중 1개에서 찾았습니다. 2개는 찾아보지 못했습니다"
        );
        let texts: Vec<String> = run
            .rows()
            .iter()
            .map(|row| format!("{} {}", row.table, outcome_text(&row.outcome)))
            .collect();
        assert_eq!(
            texts,
            [
                "a 2행 · name, note",
                "b 권한이 없습니다",
                "c 30초 안에 끝나지 않아 건너뛰었습니다"
            ]
        );
        assert_eq!(
            outcome_text(&Outcome::Found(found(100, true))),
            "100행 이상 · name, note"
        );
    }

    /// 찾지 못한 것과 찾아볼 열이 없던 것을 가른다.
    #[test]
    fn nothing_found_is_told_apart_from_nothing_to_search() {
        let mut searched = run(&["a", "b"]);
        searched.answered(None);
        searched.answered(Some(found(0, false)));
        assert_eq!(searched.summary(), "테이블 2개에서 찾지 못했습니다: kim");

        let mut none = run(&["a"]);
        none.answered(None);
        assert!(none.summary().starts_with("찾아볼 열이 없습니다"));
    }

    /// 끊긴 뒤에 온 멈추기는 이유를 덮지 않는다.
    #[test]
    fn lost_reason_stays() {
        let mut run = run(&["a"]);
        run.lose("연결이 끊겼습니다".into());
        run.stop();
        assert!(run.is_lost());
        assert_eq!(run.summary(), "연결이 끊겼습니다");
    }
}
