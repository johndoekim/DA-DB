//! CSV 가져오기 창의 글(#169).

use std::io;

use dadb_core::{EmptyFields, QueryError, Text, UndoSupport, plural, tr, tr_format};

use crate::csv_file::FileError;
use crate::query_state::{COMMIT_ROLLED_BACK_TEXT, query_error_text, with_commas};
use crate::session::{ImportError, ImportFailure, Imported, SaveFailure, SaveOutcome, Undo};

/// 넣는 중에 세션이 사라졌다.
pub const LOST_TEXT: Text = Text::new(
    "연결이 끊겨 가져온 행이 저장됐는지 알 수 없습니다. 다시 연결해 테이블을 확인하세요",
    "The connection was lost, so it is not known whether the rows were saved. Reconnect and check \
     the table",
);

/// 빈 칸 규칙의 이름.
pub fn empty_label(empty: EmptyFields) -> &'static str {
    match empty {
        EmptyFields::NullUnlessQuoted => tr!(
            "NULL로 넣기(따옴표로 감싼 빈 칸은 빈 문자열)",
            "Import as NULL (quoted empty fields as empty text)"
        ),
        EmptyFields::Null => tr!("모두 NULL로 넣기", "Import all as NULL"),
        EmptyFields::Text => tr!("모두 빈 문자열로 넣기", "Import all as empty text"),
    }
}

/// 넣은 행 수: `1,234행`, `1,234 rows`.
pub fn rows_text(rows: u64) -> String {
    let count = usize::try_from(rows).unwrap_or(usize::MAX);
    let (rows_en, rows) = (plural(count, "row", "rows"), with_commas(count));
    tr_format!("{rows}행", "{rows} {rows_en}")
}

/// 파일을 열거나 읽지 못했다.
pub fn file_unreadable(error: &io::Error) -> String {
    tr_format!(
        "파일을 읽지 못했습니다: {error}",
        "Could not read the file: {error}"
    )
}

/// 가져오기의 결과. `support`는 그 테이블에서 넣은 행을 되돌릴 수 있는지다.
pub fn end_text(result: &Result<Imported, Box<ImportError>>, support: &UndoSupport) -> String {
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
        failure_text(&error.failure),
        undo_text(&error.undo, support)
    )
}

fn done_text(imported: &Imported) -> String {
    let rows = rows_text(imported.rows);
    let mut text = match imported.outcome {
        SaveOutcome::Committed => tr_format!("{rows}을 넣었습니다", "Imported {rows}"),
        SaveOutcome::InTransaction => tr_format!(
            "{rows}을 넣었습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다",
            "Imported {rows}. The rows stay in the transaction until you commit or roll back"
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

fn failure_text(failure: &ImportFailure) -> String {
    match failure {
        ImportFailure::Cancelled => {
            tr!("가져오기를 취소했습니다", "The import was canceled").into()
        }
        ImportFailure::Transaction(SaveFailure::TransactionFailed) => tr!(
            "트랜잭션이 실패 상태라 시작하지 않았습니다. 먼저 롤백하세요",
            "Not started because the transaction is in a failed state. Roll back first"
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
        ) => tr!("가져오지 못했습니다", "Could not import").into(),
        ImportFailure::File(FileError::Io(error)) => file_unreadable(error),
        ImportFailure::File(error) => match error.line() {
            Some(line) => tr_format!("{line}번째 줄: {error}", "Line {line}: {error}"),
            None => error.to_string(),
        },
        ImportFailure::Rows {
            lines: (first, last),
            error,
        } => {
            let error = query_error_text(error);
            if first == last {
                tr_format!(
                    "{first}번째 줄을 넣지 못했습니다: {error}",
                    "Could not import line {first}: {error}"
                )
            } else {
                tr_format!(
                    "{first}~{last}번째 줄에 넣지 못한 행이 있습니다: {error}",
                    "Could not import a row in lines {first} to {last}: {error}"
                )
            }
        }
    }
}

/// 되돌린 결과.
fn undo_text(undo: &Undo, support: &UndoSupport) -> String {
    if let (UndoSupport::None(engine), false) = (support, matches!(undo, Undo::Nothing)) {
        return tr_format!(
            "{engine} 테이블은 트랜잭션을 지원하지 않아 이미 넣은 행은 남아 있습니다",
            "Rows already imported are still in the table because {engine} tables do not support \
             transactions"
        );
    }
    match undo {
        Undo::Nothing => tr!("넣은 행은 없습니다", "No rows were imported").into(),
        Undo::RolledBack => tr!(
            "넣은 행을 모두 되돌렸습니다. 테이블은 그대로입니다",
            "All imported rows were undone. The table is unchanged"
        )
        .into(),
        Undo::ToSavepoint => tr!(
            "가져온 행만 되돌렸습니다. 앞서 연 트랜잭션은 그대로입니다",
            "Only the imported rows were undone. The transaction opened earlier is still open"
        )
        .into(),
        Undo::WholeTransaction => tr!(
            "트랜잭션 전체가 롤백됐습니다. 가져오기 앞의 변경도 되돌려졌습니다",
            "The whole transaction was rolled back. Changes made before the import were undone too"
        )
        .into(),
        Undo::Failed(error) => tr_format!(
            "되돌리지 못했습니다: {}. 트랜잭션 상태를 확인하고 롤백하세요",
            "Could not undo it: {}. Check the transaction state and roll back",
            query_error_text(error)
        ),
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

    use super::end_text;
    use crate::csv_file::FileError;
    use crate::session::{ImportError, ImportFailure, Imported, SaveFailure, SaveOutcome, Undo};

    fn done(outcome: SaveOutcome, rows: u64, inserted: Option<u64>) -> String {
        end_text(
            &Ok(Imported {
                outcome,
                rows,
                inserted,
            }),
            &UndoSupport::Full,
        )
    }

    fn failed(failure: ImportFailure, undo: Undo, support: &UndoSupport) -> String {
        end_text(&Err(Box::new(ImportError { failure, undo })), support)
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
             가져오기 앞의 변경도 되돌려졌습니다"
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
                ImportFailure::File(FileError::Changed),
                Undo::ToSavepoint,
                full
            ),
            "미리 본 뒤에 파일이 바뀌었습니다. 파일을 다시 고르세요. 가져온 행만 되돌렸습니다. 앞서 \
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
