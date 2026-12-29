//! 행을 넣은 결과의 글.

use dadb_core::{QueryError, Text, UndoSupport, plural, tr, tr_format};

use crate::csv_file::FileError;
use crate::csv_import::file_unreadable;
use crate::import_feed::{FeedError, SourceError};
use crate::query_state::{COMMIT_ROLLED_BACK_TEXT, query_error_text, with_commas};
use crate::session::{ImportError, ImportFailure, Imported, SaveFailure, SaveOutcome, Undo};

/// 오류에서 넣지 못한 자리를 세는 단위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowUnit {
    /// 파일의 줄.
    Line,
    /// 읽은 결과의 행.
    Row,
}

/// 넣는 중에 세션이 사라졌다.
pub const LOST_TEXT: Text = Text::new(
    "연결이 끊겨 넣은 행이 저장됐는지 알 수 없습니다. 다시 연결해 테이블을 확인하세요",
    "The connection was lost, so it is not known whether the rows were saved. Reconnect and check \
     the table",
);

/// 넣은 행 수: `1,234행`, `1,234 rows`.
pub fn rows_text(rows: u64) -> String {
    let count = usize::try_from(rows).unwrap_or(usize::MAX);
    let (rows_en, rows) = (plural(count, "row", "rows"), with_commas(count));
    tr_format!("{rows}행", "{rows} {rows_en}")
}

/// 넣은 결과. `support`는 그 테이블에서 넣은 행을 되돌릴 수 있는지다.
pub fn end_text(
    result: &Result<Imported, Box<ImportError>>,
    support: &UndoSupport,
    unit: RowUnit,
) -> String {
    let error = match result {
        Ok(imported) => return done_text(imported),
        Err(error) => error,
    };
    // 커밋을 보낸 뒤 연결이 끊기면 서버가 커밋했는지 알 수 없다.
    if matches!(
        &error.failure,
        ImportFailure::Transaction(SaveFailure::Commit(QueryError::ConnectionLost(_)))
    ) {
        return LOST_TEXT.get().to_owned();
    }
    format!(
        "{}. {}",
        failure_text(&error.failure, unit),
        undo_text(&error.undo, support)
    )
}

fn done_text(imported: &Imported) -> String {
    let rows = rows_text(imported.rows);
    let mut text = match imported.outcome {
        SaveOutcome::Committed => tr_format!("{rows}을 넣었습니다", "Added {rows}"),
        SaveOutcome::InTransaction => tr_format!(
            "{rows}을 넣었습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다",
            "Added {rows}. The rows stay in the transaction until you commit or roll back"
        ),
    };
    if let Some(inserted) = imported.inserted.filter(|count| *count != imported.rows) {
        let inserted = rows_text(inserted);
        text.push_str(&tr_format!(
            ". 서버가 알린 수는 {inserted}입니다(트리거나 규칙이 행을 바꿨을 수 있습니다)",
            ". The server reported {inserted} (a trigger or rule may have changed the rows)"
        ));
    }
    text
}

fn failure_text(failure: &ImportFailure, unit: RowUnit) -> String {
    match failure {
        ImportFailure::Cancelled => tr!("취소했습니다", "Canceled").into(),
        ImportFailure::Transaction(SaveFailure::TransactionFailed) => tr!(
            "트랜잭션이 실패 상태라 시작하지 않았습니다. 먼저 롤백하세요",
            "Not started because the transaction is in a failed state. Roll back first"
        )
        .into(),
        ImportFailure::Transaction(SaveFailure::NoSavepoint) => tr!(
            "열린 트랜잭션이 있어 시작하지 않았습니다. 이 데이터베이스는 트랜잭션의 일부만 되돌릴 수 없으므로 먼저 커밋하거나 롤백하세요",
            "Not started because a transaction is open. This database cannot undo part of a \
             transaction, so commit or roll back first"
        )
        .into(),
        ImportFailure::Transaction(SaveFailure::CommitRolledBack) => {
            COMMIT_ROLLED_BACK_TEXT.get().into()
        }
        ImportFailure::Transaction(SaveFailure::Commit(error)) => tr_format!(
            "커밋하지 못했습니다: {}",
            "Could not commit: {}",
            query_error_text(error)
        ),
        ImportFailure::Transaction(
            SaveFailure::Wrap(error)
            | SaveFailure::Check(error)
            | SaveFailure::Statement { error, .. },
        ) => tr_format!(
            "트랜잭션을 열지 못했습니다: {}",
            "Could not start a transaction: {}",
            query_error_text(error)
        ),
        // 행을 견주거나 하나씩 바꾸는 저장에서만 나온다.
        ImportFailure::Transaction(
            SaveFailure::Cancelled
            | SaveFailure::Conflict(_)
            | SaveFailure::RowsAffected { .. }
            | SaveFailure::NotReturned { .. },
        ) => tr!("행을 넣지 못했습니다", "Could not add the rows").into(),
        ImportFailure::Feed(FeedError::File(FileError::Io(error))) => file_unreadable(error),
        // 창에서 취소하면 받는 쪽도 취소된다. 보내는 쪽만 취소된 것은 그 연결을 버렸기 때문이다.
        ImportFailure::Feed(FeedError::Source(SourceError::Query(error)))
            if matches!(**error, QueryError::Cancelled) =>
        {
            tr!(
                "보내는 연결이 끊겨 그만뒀습니다",
                "Stopped because the source connection was closed"
            )
            .into()
        }
        ImportFailure::Feed(FeedError::Source(SourceError::Query(error))) => tr_format!(
            "보내는 연결에서 읽지 못했습니다: {}",
            "Could not read from the source connection: {}",
            query_error_text(error)
        ),
        ImportFailure::Feed(error) => match (error.line(), unit) {
            (Some(line), RowUnit::Line) => {
                tr_format!("{line}번째 줄: {error}", "Line {line}: {error}")
            }
            (Some(row), RowUnit::Row) => {
                tr_format!("{row}번째 행: {error}", "Row {row}: {error}")
            }
            (None, _) => error.to_string(),
        },
        ImportFailure::Rows {
            lines: (first, last),
            error,
        } => {
            let error = query_error_text(error);
            match (first == last, unit) {
                (true, RowUnit::Line) => tr_format!(
                    "{first}번째 줄을 넣지 못했습니다: {error}",
                    "Could not add line {first}: {error}"
                ),
                (true, RowUnit::Row) => tr_format!(
                    "{first}번째 행을 넣지 못했습니다: {error}",
                    "Could not add row {first}: {error}"
                ),
                (false, RowUnit::Line) => tr_format!(
                    "{first}~{last}번째 줄에 넣지 못한 행이 있습니다: {error}",
                    "Could not add a row in lines {first} to {last}: {error}"
                ),
                (false, RowUnit::Row) => tr_format!(
                    "{first}~{last}번째 행 가운데 넣지 못한 행이 있습니다: {error}",
                    "Could not add one of rows {first} to {last}: {error}"
                ),
            }
        }
    }
}

/// 되돌린 결과.
fn undo_text(undo: &Undo, support: &UndoSupport) -> String {
    if let (UndoSupport::None(engine), false) = (support, matches!(undo, Undo::Nothing)) {
        return tr_format!(
            "{engine} 테이블은 트랜잭션을 지원하지 않아 이미 넣은 행은 남아 있습니다",
            "Rows already added are still in the table because {engine} tables do not support \
             transactions"
        );
    }
    match undo {
        Undo::Nothing => tr!("넣은 행은 없습니다", "No rows were added").into(),
        Undo::RolledBack => tr!(
            "넣은 행을 모두 되돌렸습니다. 테이블은 그대로입니다",
            "All added rows were undone. The table is unchanged"
        )
        .into(),
        Undo::ToSavepoint => tr!(
            "넣은 행만 되돌렸습니다. 앞서 연 트랜잭션은 그대로입니다",
            "Only the added rows were undone. The transaction opened earlier is still open"
        )
        .into(),
        Undo::WholeTransaction => tr!(
            "트랜잭션 전체가 롤백됐습니다. 시작하기 전의 변경도 되돌려졌습니다",
            "The whole transaction was rolled back. Changes made before you started were undone too"
        )
        .into(),
        Undo::Failed(error) => tr_format!(
            "되돌리지 못했습니다: {}. 트랜잭션 상태를 확인하고 롤백하세요",
            "Could not undo it: {}. Check the transaction state and roll back",
            query_error_text(error)
        ),
        Undo::NoTransaction => tr!(
            "이 데이터베이스에는 트랜잭션이 없어 이미 넣은 행은 남아 있습니다",
            "This database has no transactions, so rows already added are still in the table"
        )
        .into(),
        Undo::LeftFailed => tr!(
            "앞서 연 트랜잭션이 실패 상태가 됐습니다. 롤백해야 다음 문장을 실행할 수 있습니다",
            "The transaction opened earlier is now in a failed state. Roll back before you run \
             another statement"
        )
        .into(),
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{QueryError, ServerError, UndoSupport};

    use super::{RowUnit, end_text};
    use crate::csv_file::FileError;
    use crate::import_feed::FeedError;
    use crate::session::{ImportError, ImportFailure, Imported, SaveFailure, SaveOutcome, Undo};

    fn done(outcome: SaveOutcome, rows: u64, inserted: Option<u64>) -> String {
        end_text(
            &Ok(Imported {
                outcome,
                rows,
                inserted,
            }),
            &UndoSupport::Full,
            RowUnit::Line,
        )
    }

    fn failed(failure: ImportFailure, undo: Undo, support: &UndoSupport) -> String {
        end_text(
            &Err(Box::new(ImportError { failure, undo })),
            support,
            RowUnit::Line,
        )
    }

    fn server(message: &str) -> QueryError {
        QueryError::Server(ServerError {
            sqlstate: "23505".into(),
            message: message.into(),
            detail: None,
            hint: None,
            position: None,
            native_code: None,
        })
    }

    #[test]
    fn success_tells_the_count_and_the_transaction() {
        assert_eq!(
            done(SaveOutcome::Committed, 1_234, Some(1_234)),
            "1,234행을 넣었습니다"
        );
        assert_eq!(
            done(SaveOutcome::InTransaction, 1, None),
            "1행을 넣었습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다"
        );
        assert_eq!(
            done(SaveOutcome::Committed, 3, Some(2)),
            "3행을 넣었습니다. 서버가 알린 수는 2행입니다(트리거나 규칙이 행을 바꿨을 수 있습니다)"
        );
    }

    #[test]
    fn failure_tells_the_line_and_what_is_left() {
        let full = &UndoSupport::Full;
        let rows = |lines| ImportFailure::Rows {
            lines,
            error: server("중복된 키"),
        };
        assert_eq!(
            failed(rows((7, 7)), Undo::RolledBack, full),
            "7번째 줄을 넣지 못했습니다: 중복된 키 (SQLSTATE 23505). 넣은 행을 모두 되돌렸습니다. 테이블은 \
             그대로입니다"
        );
        assert_eq!(
            failed(rows((2, 1_001)), Undo::WholeTransaction, full),
            "2~1001번째 줄에 넣지 못한 행이 있습니다: 중복된 키 (SQLSTATE 23505). 트랜잭션 전체가 롤백됐습니다. \
             시작하기 전의 변경도 되돌려졌습니다"
        );
        assert_eq!(
            failed(
                rows((7, 7)),
                Undo::RolledBack,
                &UndoSupport::None("MyISAM".into())
            ),
            "7번째 줄을 넣지 못했습니다: 중복된 키 (SQLSTATE 23505). MyISAM 테이블은 트랜잭션을 지원하지 않아 이미 \
             넣은 행은 남아 있습니다"
        );
        assert_eq!(
            failed(
                ImportFailure::Feed(FeedError::File(FileError::Changed)),
                Undo::ToSavepoint,
                full
            ),
            "미리 본 뒤에 파일이 바뀌었습니다. 파일을 다시 고르세요. 넣은 행만 되돌렸습니다. 앞서 \
             연 트랜잭션은 그대로입니다"
        );
    }

    /// 커밋을 보낸 뒤 끊기면 되돌렸다고 말할 수 없다.
    #[test]
    fn lost_commit_is_unknown() {
        let lost = ImportFailure::Transaction(SaveFailure::Commit(QueryError::ConnectionLost(
            "끊김".into(),
        )));
        assert_eq!(
            failed(lost, Undo::RolledBack, &UndoSupport::Full),
            super::LOST_TEXT.get()
        );
    }
}
