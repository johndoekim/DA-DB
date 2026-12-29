//! 구조를 바꾼 결과의 글.

use dadb_core::{QueryError, Text, plural, tr, tr_format};

use crate::query_state::{COMMIT_ROLLED_BACK_TEXT, query_error_text};
use crate::session::{AlterError, AlterFailure, AlterLeft, SaveFailure, SaveOutcome, Undo};

/// 되돌릴 수 없는 DB(MySQL)에 열린 트랜잭션이 있다.
pub const OPEN_TRANSACTION_TEXT: Text = Text::new(
    "커밋하지 않은 트랜잭션이 있습니다. 구조를 바꾸면 서버가 그 트랜잭션을 커밋하므로 먼저 커밋하거나 롤백하세요",
    "There is an uncommitted transaction. Changing the structure would commit it, so commit or roll \
     back first",
);

/// 실행하는 중에 세션이 사라졌다.
pub const LOST_TEXT: Text = Text::new(
    "연결이 끊겨 구조가 바뀌었는지 알 수 없습니다. 다시 연결해 확인하세요",
    "The connection was lost, so it is not known whether the structure changed. Reconnect and check",
);

const CHANGED_TEXT: Text = Text::new(
    "창을 연 뒤 테이블의 구조가 바뀌어 실행하지 않았습니다. 창을 닫고 다시 여세요",
    "Not run because the table structure changed after this dialog opened. Close it and open it \
     again",
);

/// 문장마다 끝에 `;`을 붙여 이은 글. 확인 화면, 새 탭, 실행 기록에 쓴다.
pub fn script(statements: &[String]) -> String {
    statements
        .iter()
        .map(|statement| format!("{statement};"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 바꾼 결과. `done`은 무엇을 했는지다.
pub fn end_text(done: &str, outcome: SaveOutcome) -> String {
    match outcome {
        SaveOutcome::Committed => done.to_owned(),
        SaveOutcome::InTransaction => tr_format!(
            "{done}. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다",
            "{done}. The change stays in the transaction until you commit or roll back"
        ),
    }
}

/// 바꾸지 못한 까닭과 남은 것.
pub fn failed_text(error: &AlterError) -> String {
    // 커밋을 보낸 뒤 연결이 끊기면 서버가 커밋했는지 알 수 없다. 되돌릴 수 없는 DB는 문장마다 그렇다.
    let unknown = matches!(
        (&error.failure, &error.left),
        (
            AlterFailure::Transaction(SaveFailure::Commit(QueryError::ConnectionLost(_))),
            _
        ) | (
            AlterFailure::Statement {
                error: QueryError::ConnectionLost(_),
                ..
            },
            AlterLeft::Applied(_),
        )
    );
    if unknown {
        return LOST_TEXT.get().to_owned();
    }
    let text = failure_text(&error.failure);
    // 시작하지 않은 것이면 바뀐 것이 없다고 다시 말하지 않는다.
    let not_started = matches!(
        error.failure,
        AlterFailure::OpenTransaction | AlterFailure::Changed
    ) && matches!(
        error.left,
        AlterLeft::Undone(Undo::Nothing | Undo::RolledBack | Undo::ToSavepoint)
            | AlterLeft::Applied(0)
    );
    if not_started {
        return text;
    }
    format!("{text}. {}", left_text(&error.left))
}

fn failure_text(failure: &AlterFailure) -> String {
    match failure {
        AlterFailure::Cancelled => tr!("취소했습니다", "Canceled").into(),
        AlterFailure::OpenTransaction => OPEN_TRANSACTION_TEXT.get().into(),
        AlterFailure::Changed => CHANGED_TEXT.get().into(),
        AlterFailure::Read(error) => tr_format!(
            "테이블의 구조를 읽지 못했습니다: {}",
            "Could not read the table structure: {}",
            query_error_text(error)
        ),
        AlterFailure::Transaction(SaveFailure::TransactionFailed) => tr!(
            "트랜잭션이 실패 상태라 시작하지 않았습니다. 먼저 롤백하세요",
            "Not started because the transaction is in a failed state. Roll back first"
        )
        .into(),
        AlterFailure::Transaction(SaveFailure::NoSavepoint) => tr!(
            "열린 트랜잭션이 있어 시작하지 않았습니다. 이 데이터베이스는 트랜잭션의 일부만 되돌릴 수 없으므로 먼저 커밋하거나 롤백하세요",
            "Not started because a transaction is open. This database cannot undo part of a \
             transaction, so commit or roll back first"
        )
        .into(),
        AlterFailure::Transaction(SaveFailure::CommitRolledBack) => {
            COMMIT_ROLLED_BACK_TEXT.get().into()
        }
        AlterFailure::Transaction(SaveFailure::Commit(error)) => tr_format!(
            "커밋하지 못했습니다: {}",
            "Could not commit: {}",
            query_error_text(error)
        ),
        AlterFailure::Transaction(
            SaveFailure::Wrap(error)
            | SaveFailure::Check(error)
            | SaveFailure::Statement { error, .. },
        ) => tr_format!(
            "트랜잭션을 열지 못했습니다: {}",
            "Could not start a transaction: {}",
            query_error_text(error)
        ),
        // 행을 견주거나 하나씩 바꾸는 저장에서만 나온다.
        AlterFailure::Transaction(
            SaveFailure::Cancelled
            | SaveFailure::Conflict(_)
            | SaveFailure::RowsAffected { .. }
            | SaveFailure::NotReturned { .. },
        ) => tr!("구조를 바꾸지 못했습니다", "Could not change the structure").into(),
        AlterFailure::Statement { index: 0, error } => query_error_text(error),
        AlterFailure::Statement { index, error } => {
            let (at, error) = (index + 1, query_error_text(error));
            tr_format!(
                "{at}번째 문장을 실행하지 못했습니다: {error}",
                "Could not run statement {at}: {error}"
            )
        }
    }
}

/// 실패한 뒤 남은 것.
fn left_text(left: &AlterLeft) -> String {
    let undo = match left {
        AlterLeft::Undone(undo) => undo,
        AlterLeft::Applied(0) => &Undo::Nothing,
        AlterLeft::Applied(count) => {
            let statements_en = plural(*count, "statement", "statements");
            return tr_format!(
                "앞의 문장 {count}개는 이미 실행되어 되돌릴 수 없습니다. 창을 닫고 다시 여세요",
                "The first {count} {statements_en} already ran and cannot be undone. Close this \
                 dialog and open it again"
            );
        }
    };
    match undo {
        Undo::Nothing => tr!("바뀐 것은 없습니다", "Nothing was changed").into(),
        Undo::RolledBack => tr!(
            "모두 되돌려 바뀐 것은 없습니다",
            "Everything was undone, so nothing was changed"
        )
        .into(),
        Undo::ToSavepoint => tr!(
            "이번 변경만 되돌렸습니다. 앞서 연 트랜잭션은 그대로입니다",
            "Only this change was undone. The transaction opened earlier is still open"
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
            "이 데이터베이스에는 트랜잭션이 없어 앞서 실행한 문장은 저장된 채로 남습니다",
            "This database has no transactions, so statements that already ran stay applied"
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
