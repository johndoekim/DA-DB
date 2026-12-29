//! 서버의 카탈로그에 묻고 답을 다 받는다. 사용자가 실행한 문장과 같은 길로 보내므로 취소된다.

use dadb_core::{
    ChunkLimit, Connection as _, Execution, FixedOffset, QueryError, SqlDialect, Value, tr,
    write_sql_literal,
};

use crate::connection::ClickHouseConnection;
use crate::error::unexpected;

const CHUNK: ChunkLimit = ChunkLimit {
    rows: 10_000,
    bytes: 16 * 1024 * 1024,
};

/// 답의 한 행.
pub(crate) struct Row(Box<[Value]>);

impl Row {
    /// 글자 열. 없거나 `NULL`이면 빈 글자다. 이름은 어떤 바이트든 될 수 있어 읽을 수 없는 것은 `�`로 바꾼다.
    pub(crate) fn text(&self, at: usize) -> Box<str> {
        match self.0.get(at) {
            Some(Value::Text(text)) => text.clone(),
            Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes).into(),
            _ => Box::default(),
        }
    }

    /// 비었으면 `None`인 글자 열.
    pub(crate) fn filled(&self, at: usize) -> Option<Box<str>> {
        Some(self.text(at)).filter(|text| !text.is_empty())
    }

    pub(crate) fn number(&self, at: usize) -> Option<i64> {
        match self.0.get(at) {
            Some(Value::Int(number)) => Some(*number),
            _ => None,
        }
    }

    /// 0이 아닌 수다.
    pub(crate) fn is(&self, at: usize) -> bool {
        self.number(at).is_some_and(|number| number != 0)
    }
}

/// `sql`의 모든 행.
pub(crate) async fn ask(
    conn: &mut ClickHouseConnection,
    sql: &str,
) -> Result<Vec<Row>, QueryError> {
    let Execution::Rows(mut stream) = conn.execute(sql).await? else {
        return Err(unexpected(tr!(
            "조회 결과에 열이 없습니다",
            "The query result has no columns"
        )));
    };
    let mut rows = Vec::new();
    while let Some(chunk) = stream.next_chunk(CHUNK).await? {
        rows.extend(
            (0..chunk.row_count())
                .filter_map(|index| chunk.row(index))
                .map(|row| Row(row.into())),
        );
    }
    Ok(rows)
}

/// `text`를 SQL의 글자로 쓴다.
pub(crate) fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    write_sql_literal(
        &mut out,
        &Value::Text(text.into()),
        SqlDialect::ClickHouse,
        &FixedOffset::UTC,
    );
    out
}
