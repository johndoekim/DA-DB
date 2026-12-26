//! 실행할 글과 그 안의 문장들. 매개변수(#165)에 값을 끼웠으면, 보내는 글과 에디터 글의 자리를 맞춰 볼 수 있다.

use std::iter::once;
use std::ops::Range;

use dadb_core::BoundSql;

/// 실행할 글. 값을 끼운 글은 [`Self::statement`]로만 나간다.
#[derive(Clone, PartialEq, Eq)]
pub struct RunText {
    /// 실행을 요청한 글 전체(에디터 글이나, 결과를 다시 실행하는 글).
    source: String,
    /// 실행할 문장들의 `source` 안 범위.
    ranges: Vec<Range<usize>>,
    bound: Option<BoundSql>,
    /// 결과를 다시 실행하는 글이 비밀번호 이름의 매개변수로 만든 것이면, 실행 기록에 대신 남길 글.
    recorded: Option<String>,
}

impl RunText {
    /// `source` 밖의 범위는 버린다.
    pub fn new(source: String, mut ranges: Vec<Range<usize>>) -> Self {
        ranges.retain(|range| source.get(range.clone()).is_some());
        Self {
            source,
            ranges,
            bound: None,
            recorded: None,
        }
    }

    /// 매개변수에 값을 끼운 것. `bound`는 이 글의 문장들로 만든 것이다.
    pub fn with_values(self, bound: BoundSql) -> Self {
        Self {
            bound: Some(bound),
            ..self
        }
    }

    /// 실행 기록에 문장들 대신 `recorded`를 남긴다.
    pub fn recorded_as(self, recorded: Option<String>) -> Self {
        Self { recorded, ..self }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// 문장들의 [`Self::source`] 안 범위.
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    /// 서버에 보낼 `index`번째 문장.
    pub fn statement(&self, index: usize) -> Option<&str> {
        self.sent(self.ranges.get(index)?).map(|(_, sql)| sql)
    }

    /// 서버에 보낼 문장들.
    pub fn statements(&self) -> impl Iterator<Item = &str> {
        self.ranges
            .iter()
            .filter_map(|range| self.sent(range))
            .map(|(_, sql)| sql)
    }

    /// `index`번째 문장에 비밀번호 이름의 매개변수가 들었으면 실행 기록에 대신 남길 글.
    pub fn recorded(&self, index: usize) -> Option<&str> {
        self.recorded.as_deref().or_else(|| {
            self.bound
                .as_ref()?
                .without_secrets(self.ranges.get(index)?)
        })
    }

    /// 서버에 보낸 `index`번째 문장의 `position`번째 글자가 [`Self::source`]의 몇 번째 글자인지. 둘 다 1부터 세고, 문장의
    /// 마지막 글자 다음까지 받는다.
    pub fn source_position(&self, index: usize, position: u32) -> Option<u32> {
        let (start, sql) = self.sent(self.ranges.get(index)?)?;
        let at = usize::try_from(position).ok()?.checked_sub(1)?;
        let offset = sql
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(once(sql.len()))
            .nth(at)?;
        let offset = start + offset;
        let offset = match &self.bound {
            Some(bound) => bound.source_offset(offset),
            None => offset,
        };
        u32::try_from(self.source.get(..offset)?.chars().count() + 1).ok()
    }

    /// 보내는 글에서 `range` 문장의 처음과 그 글.
    fn sent(&self, range: &Range<usize>) -> Option<(usize, &str)> {
        match &self.bound {
            Some(bound) => {
                let range = bound.range(range);
                Some((range.start, bound.text().get(range)?))
            }
            None => Some((range.start, self.source.get(range.clone())?)),
        }
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{SqlDialect, find_parameters, split_statements};

    use super::RunText;

    const DIALECT: SqlDialect = SqlDialect::Postgres;

    fn text(sql: &str, values: &[&str]) -> RunText {
        let ranges = split_statements(sql, DIALECT);
        let text = RunText::new(sql.to_owned(), ranges);
        if values.is_empty() {
            return text;
        }
        let values: Vec<String> = values.iter().map(|&value| value.to_owned()).collect();
        let bound = find_parameters(sql, text.ranges(), DIALECT)
            .bind(sql, text.ranges(), &values, DIALECT)
            .unwrap();
        text.with_values(bound)
    }

    #[test]
    fn statements_are_sent_with_values() {
        let text = text("SELECT :a; SELECT :비밀번호", &["1", "'x'"]);
        assert_eq!(
            text.statements().collect::<Vec<_>>(),
            ["SELECT 1", "SELECT 'x'"]
        );
        assert_eq!(text.statement(1), Some("SELECT 'x'"));
        assert_eq!(text.statement(2), None);
        assert_eq!(text.recorded(0), None);
        assert_eq!(text.recorded(1), Some("SELECT :비밀번호"));
    }

    #[test]
    fn ranges_outside_the_text_are_dropped() {
        let text = RunText::new("SELECT 1".to_owned(), vec![0..8, 5..50]);
        assert_eq!(text.ranges().len(), 1);
        assert_eq!(text.statement(0), Some("SELECT 1"));
    }

    /// 서버가 센 위치를 에디터 글의 위치로 되돌린다. 문장 둘째부터는 앞 문장의 글자도 센다.
    #[test]
    fn server_positions_point_into_the_source() {
        let sql = "SELECT '가';\nSELECT :name, nope";
        for text in [text(sql, &["'아주 긴 값'"]), text(sql, &["1"])] {
            let sent = text.statement(1).unwrap();
            let at = |sql: &str, word: &str| {
                let before = &sql[..sql.find(word).unwrap()];
                u32::try_from(before.chars().count() + 1).unwrap()
            };
            assert_eq!(
                text.source_position(1, at(sent, "nope")),
                Some(at(sql, "nope"))
            );
            let after = u32::try_from(sent.chars().count() + 1).unwrap();
            assert_eq!(
                text.source_position(1, after),
                Some(u32::try_from(sql.chars().count() + 1).unwrap())
            );
            assert_eq!(text.source_position(1, after + 1), None);
            assert_eq!(text.source_position(1, 0), None);
        }
        let plain = text("SELECT '가'; SELECT nope", &[]);
        assert_eq!(plain.source_position(1, 8), Some(20));
    }
}
