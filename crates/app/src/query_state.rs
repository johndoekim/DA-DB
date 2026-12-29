//! 실행 하나의 상태와 화면 문구. 화면과 상관없는 순수 함수라 DB 없이 테스트한다.
//!
//! 세션 이벤트가 오면 [`QueryState::on_event`]로 다음 상태를 정한다. 지금 실행이 아닌 이벤트(다시
//! 실행하기 전에 보낸 실행의 늦은 응답)는 상태를 바꾸지 않는다.

use std::path::Path;
use std::time::Duration;

use dadb_core::{
    ChunkLimit, ClientCopy, CommandOutcome, FixedOffset, QueryError, SshFailure, Text, Value,
    plural, tr, tr_format,
};

use crate::cancel_gate::CancelReport;
use crate::export::{ExportFormat, WriteNotes};
use crate::run_guard::CloseHow;
use crate::session::{RunId, SessionEvent};

/// 커밋 문장이 롤백으로 끝났을 때의 상태 줄. 에러가 아니라서 따로 알리지 않으면 커밋됐다고 보기 쉽다.
pub const COMMIT_ROLLED_BACK_TEXT: Text = Text::new(
    "커밋하지 못하고 롤백했습니다(트랜잭션이 실패 상태였습니다)",
    "Could not commit, so the transaction was rolled back (it was in a failed state)",
);

/// 커밋 문장 뒤에도 트랜잭션이 열려 있을 때의 상태 줄([`CommandOutcome::CommitLeftOpen`]).
const COMMIT_LEFT_OPEN_TEXT: Text = Text::new(
    "아직 커밋되지 않았습니다(겹쳐 연 트랜잭션의 안쪽만 닫혔습니다). 한 번 더 커밋하세요",
    "Not committed yet (only the inner level of a nested transaction was closed). Commit once more",
);

/// 취소로 끝난 실행 뒤 연결의 트랜잭션이 없어졌을 때(서버가 트랜잭션 전체를 되돌림, 28-1)의 알림 줄. SQLite 엔진은
/// 트랜잭션 안의 쓰기를 끊으면 트랜잭션 전체를 되돌린다.
pub const CANCEL_ROLLED_BACK_TEXT: Text = Text::new(
    "취소로 트랜잭션이 롤백됐습니다. 앞의 변경도 되돌려졌습니다",
    "Canceling rolled back the transaction. Earlier changes were undone too",
);

/// 영어 글에서 행 수 뒤에 붙는 말.
fn rows_en(rows: usize) -> &'static str {
    plural(rows, "row", "rows")
}

/// 결과의 크기: `1,234행 × 5열`.
fn size_text(rows: usize, columns: usize) -> String {
    let (rows_en, columns_en) = (rows_en(rows), plural(columns, "column", "columns"));
    tr_format!(
        "{}행 × {columns}열",
        "{} {rows_en} × {columns} {columns_en}",
        with_commas(rows)
    )
}

/// 저장한 새 행(#104) 가운데 표에 다 보이지 못한 것을 저장 글 뒤에 붙인다. `unread`는 다시 읽지 못해 넣지 않은 새
/// 행 수, `blank_expressions`는 다시 읽은 새 행에 식·집계 열이 있어 NULL로 둔 것이다.
pub fn with_new_row_notes(mut text: String, unread: usize, blank_expressions: bool) -> String {
    if unread > 0 {
        text.push_str(&tr_format!(
            ". 새 행 {unread}개는 다시 읽지 못해 표에 넣지 않았습니다(다시 실행하면 보입니다)",
            ". New rows not shown in the grid because they could not be read back: {unread} (run \
             the query again to see them)"
        ));
    }
    if blank_expressions {
        text.push_str(tr!(
            ". 새 행의 식 열은 NULL로 두었습니다(다시 실행하면 보입니다)",
            ". Expression columns of new rows are shown as NULL (run the query again to see them)"
        ));
    }
    text
}

/// 저장 실패 글의 행 수: `3개`, 모르면 `알 수 없는 수의`.
fn row_count_text(rows: Option<u64>) -> String {
    rows.map_or_else(
        || tr!("알 수 없는 수의", "an unknown number of rows").to_owned(),
        |rows| {
            let rows_en = plural(rows, "row", "rows");
            tr_format!("{rows}개", "{rows} {rows_en}")
        },
    )
}

/// 셀 편집 저장의 결과(#71). 알림 줄에 보인다. `count`는 저장한 변경 건수다.
pub fn save_text(
    result: &Result<crate::session::Saved, Box<crate::session::SaveError>>,
    count: usize,
) -> String {
    use crate::session::{SaveFailure, SaveOutcome, Saved};
    let changes_en = plural(count, "change", "changes");
    let error = match result {
        Ok(Saved {
            outcome: SaveOutcome::Committed,
            ..
        }) => {
            return tr_format!(
                "변경 {count}건을 저장했습니다",
                "Saved {count} {changes_en}"
            );
        }
        Ok(Saved {
            outcome: SaveOutcome::InTransaction,
            ..
        }) => {
            return tr_format!(
                "변경 {count}건을 저장했습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다",
                "Saved {count} {changes_en}. Saved changes stay in the transaction until you \
                 commit or roll back"
            );
        }
        Err(error) => error,
    };
    // 커밋을 보낸 뒤 연결이 끊기면 서버가 커밋했는지 알 수 없다(#71 최종 검토). 되돌리기도 보내지 못한다.
    if matches!(
        &error.failure,
        SaveFailure::Commit(dadb_core::QueryError::ConnectionLost(_))
    ) {
        return EDIT_SAVE_LOST_TEXT.get().to_owned();
    }
    format!(
        "{}. {}",
        save_failure_text(&error.failure),
        undo_text(&error.undo)
    )
}

/// 셀 편집 저장이 실패한 까닭.
fn save_failure_text(failure: &crate::session::SaveFailure) -> String {
    use crate::session::SaveFailure;
    match failure {
        SaveFailure::TransactionFailed => tr!(
            "트랜잭션이 실패 상태라 저장하지 않았습니다. 먼저 롤백하세요",
            "Not saved because the transaction is in a failed state. Roll back first"
        )
        .to_owned(),
        SaveFailure::NoSavepoint => tr!(
            "열린 트랜잭션이 있어 저장하지 않았습니다. 이 데이터베이스는 실패한 저장만 되돌릴 수 없으므로 먼저 커밋하거나 롤백하세요",
            "Not saved because a transaction is open. This database cannot undo only a failed save, so \
             commit or roll back first"
        )
        .to_owned(),
        SaveFailure::Cancelled => tr!("저장을 취소했습니다", "Saving was canceled").to_owned(),
        SaveFailure::Wrap(error) => {
            tr_format!(
                "트랜잭션을 열지 못해 저장하지 않았습니다: {}",
                "Not saved because a transaction could not be started: {}",
                query_error_text(error)
            )
        }
        SaveFailure::Check(error) => {
            tr_format!(
                "현재 값을 읽지 못했습니다: {}",
                "Could not read the current values: {}",
                query_error_text(error)
            )
        }
        SaveFailure::Conflict(conflicts) => tr_format!(
            "조회한 뒤 다른 곳에서 바뀐 행이 {}개 있습니다",
            "Rows changed elsewhere after you ran the query: {}",
            with_commas(conflicts.len())
        ),
        SaveFailure::Statement { index, error } => tr_format!(
            "{}번째 문장이 실패했습니다: {}",
            "Statement {} failed: {}",
            index + 1,
            query_error_text(error)
        ),
        SaveFailure::RowsAffected { index, rows } => tr_format!(
            "{}번째 문장이 {} 행을 바꿨습니다(1개여야 합니다). 그 행이 바뀌었거나 삭제됐을 수 \
             있습니다",
            "Statement {} changed {} (expected 1 row). The row may have been changed or deleted",
            index + 1,
            row_count_text(*rows)
        ),
        SaveFailure::NotReturned { index, rows } => tr_format!(
            "{}번째 문장(새 행)이 {} 행을 돌려줬습니다(1개여야 합니다). 트리거나 규칙이 넣을 행을 \
             바꿨을 수 있습니다",
            "Statement {} (new row) returned {} (expected 1 row). A trigger or rule may have \
             changed the row to insert",
            index + 1,
            row_count_text(*rows)
        ),
        SaveFailure::Commit(error) => tr_format!(
            "커밋하지 못했습니다: {}",
            "Could not commit: {}",
            query_error_text(error)
        ),
        SaveFailure::CommitRolledBack => COMMIT_ROLLED_BACK_TEXT.get().to_owned(),
    }
}

/// 저장이 실패한 뒤 되돌린 결과.
fn undo_text(undo: &crate::session::Undo) -> String {
    use crate::session::Undo;
    match undo {
        Undo::Nothing => tr!("바뀐 것은 없습니다", "Nothing was changed").to_owned(),
        Undo::RolledBack => tr!(
            "저장하지 않고 되돌렸습니다",
            "Nothing was saved and everything was undone"
        )
        .to_owned(),
        Undo::ToSavepoint => tr!(
            "이번 저장만 되돌렸습니다. 앞서 연 트랜잭션은 그대로입니다",
            "Only this save was undone. The transaction opened earlier is still open"
        )
        .to_owned(),
        Undo::WholeTransaction => tr!(
            "트랜잭션 전체가 롤백됐습니다. 이번 저장 앞의 변경도 되돌려졌습니다",
            "The whole transaction was rolled back. Changes made before this save were undone \
                 too"
        )
        .to_owned(),
        Undo::Failed(error) => tr_format!(
            "되돌리지 못했습니다: {}. 트랜잭션 상태를 확인하고 롤백하세요",
            "Could not undo it: {}. Check the transaction state and roll back",
            query_error_text(error)
        ),
        Undo::NoTransaction => tr!(
            "이 데이터베이스에는 트랜잭션이 없어 앞서 실행한 문장은 저장된 채로 남습니다",
            "This database has no transactions, so statements that already ran stay applied"
        )
        .to_owned(),
        Undo::LeftFailed => tr!(
            "앞서 연 트랜잭션이 실패 상태가 됐습니다. 롤백해야 다음 문장을 실행할 수 있습니다",
            "The transaction opened earlier is now in a failed state. Roll back before you \
                 run another statement"
        )
        .to_owned(),
    }
}

/// 끝난 열 없는 문장의 상태 줄.
fn command_text(rows_affected: Option<u64>, outcome: CommandOutcome) -> String {
    match (outcome, rows_affected) {
        (CommandOutcome::CommitRolledBack, _) => COMMIT_ROLLED_BACK_TEXT.get().to_owned(),
        (CommandOutcome::CommitLeftOpen, _) => COMMIT_LEFT_OPEN_TEXT.get().to_owned(),
        (CommandOutcome::Done, Some(rows)) => {
            tr_format!(
                "완료: 영향받은 행 {}",
                "Done. Rows affected: {}",
                with_commas_u64(rows)
            )
        }
        (CommandOutcome::Done, None) => tr!("완료", "Done").to_owned(),
    }
}

/// 커밋·롤백 단추의 결과(#63). 알림 줄에 보인다.
pub fn finish_text(
    kind: crate::session::FinishKind,
    result: &Result<dadb_core::CommandOutcome, dadb_core::QueryError>,
) -> String {
    use crate::session::FinishKind;
    use dadb_core::CommandOutcome;
    match (kind, result) {
        (FinishKind::Commit, Ok(CommandOutcome::Done)) => {
            tr!("커밋했습니다", "Committed").to_owned()
        }
        (FinishKind::Commit, Ok(CommandOutcome::CommitRolledBack)) => {
            COMMIT_ROLLED_BACK_TEXT.get().to_owned()
        }
        (FinishKind::Commit, Ok(CommandOutcome::CommitLeftOpen)) => {
            COMMIT_LEFT_OPEN_TEXT.get().to_owned()
        }
        (FinishKind::Rollback, Ok(_)) => tr!("롤백했습니다", "Rolled back").to_owned(),
        (FinishKind::Commit, Err(error)) => {
            tr_format!(
                "커밋하지 못했습니다: {}",
                "Could not commit: {}",
                query_error_text(error)
            )
        }
        (FinishKind::Rollback, Err(error)) => {
            tr_format!(
                "롤백하지 못했습니다: {}",
                "Could not roll back: {}",
                query_error_text(error)
            )
        }
    }
}

/// 커밋 방식 단추의 결과(#63). 알림 줄에 보인다.
pub fn commit_mode_text(
    mode: dadb_core::CommitMode,
    result: &Result<(), crate::session::SetModeError>,
) -> String {
    use crate::session::SetModeError;
    match (mode, result) {
        (dadb_core::CommitMode::Manual, Ok(())) => tr!(
            "수동 커밋으로 바꿨습니다. 커밋하거나 롤백할 때까지 변경이 트랜잭션에 남습니다",
            "Switched to manual commit. Changes stay in the transaction until you commit or \
                 roll back"
        )
        .to_owned(),
        (dadb_core::CommitMode::Auto, Ok(())) => tr!(
            "자동 커밋으로 바꿨습니다. 문장마다 바로 커밋합니다",
            "Switched to auto-commit. Each statement is committed right away"
        )
        .to_owned(),
        (_, Err(SetModeError::TransactionOpen)) => tr!(
            "트랜잭션이 열려 있어 자동 커밋으로 바꾸지 않았습니다. 먼저 커밋하거나 롤백하세요",
            "Did not switch to auto-commit because a transaction is open. Commit or roll back \
                 first"
        )
        .to_owned(),
        (_, Err(SetModeError::Query(error))) => {
            tr_format!(
                "커밋 방식을 바꾸지 못했습니다: {}",
                "Could not change the commit mode: {}",
                query_error_text(error)
            )
        }
    }
}

/// 앞 결과를 취소하지 않고 남은 행을 받아서 버린 뒤 실행할 때의 알림 줄(#63, 22-1·54-1). 큰 결과면 기다리는 까닭이다.
pub const QUEUED_TEXT: Text = Text::new(
    "앞 결과의 남은 행을 받아서 버린 뒤 실행합니다(취소하면 쓰기나 트랜잭션을 잃습니다)",
    "Runs after the remaining rows of the previous result are fetched and discarded (canceling \
     would lose writes or the transaction)",
);

/// 탭을 주는 앞 문장 결과의 최대 수. 앞 결과 19개와 마지막 결과 하나로 탭 20개다(수행계획서 3.6절).
/// 앞 탭은 묶음 하나(최대 4 MB)를 들고 있어 최악 80 MB다.
pub const EARLIER_TABS: usize = 19;
/// 탭 이름에 보이는 문장 앞부분의 글자 묶음 수.
const TAB_LABEL_CHARS: usize = 30;
/// 탭 이름을 만들 때 문장에서 모으는 최대 글자 수. 묶음 30개에 넉넉하고, 아주 긴 문장 전체를 훑지 않는다.
const TAB_LABEL_SCAN: usize = 400;

/// 결과 탭 이름: `{번호}: {문장 앞부분}`. `index`는 0부터 센 문장 번호다. 이어진 공백 문자(줄바꿈 포함)는
/// 공백 하나로 줄이고, 앞부분이 글자 묶음 30개를 넘으면 자르고 `…`를 붙인다.
pub fn tab_label(index: usize, sql: &str) -> String {
    let mut head = String::new();
    let mut taken = 0;
    let mut pending_space = false;
    let mut more = false;
    for ch in sql.trim().chars() {
        if taken == TAB_LABEL_SCAN {
            more = true;
            break;
        }
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space {
            head.push(' ');
            taken += 1;
            pending_space = false;
        }
        head.push(ch);
        taken += 1;
    }
    // 묶음 단위로 자르기와 그리지 않을 글자 빼기는 셀 표시와 같게 한다.
    let mut text = Value::Text(head.into()).display_text(TAB_LABEL_CHARS, &FixedOffset::UTC);
    if more && !text.ends_with('…') {
        text.push('…');
    }
    format!("{}: {text}", index + 1)
}

/// 문장이 결과를 여럿 냈을 때(#76)의 탭 이름. `tab_label`의 문장 번호 뒤에 몇 번째(0부터 센 `part`) 결과인지 붙인다:
/// `2-1: SELECT …`. 결과가 하나면(`None`) 그대로다.
pub fn result_label(label: &str, part: Option<usize>) -> String {
    match (part, label.split_once(": ")) {
        (Some(part), Some((number, head))) => format!("{number}-{}: {head}", part + 1),
        _ => label.to_owned(),
    }
}

/// 앞 문장 탭의 안내 문구. `truncated`이면 첫 묶음까지만 받은 것이다.
pub fn earlier_tab_text(rows: usize, columns: usize, truncated: bool) -> String {
    if truncated {
        let (rows_en, columns_en) = (rows_en(rows), plural(columns, "column", "columns"));
        tr_format!(
            "처음 {}행만 받았습니다(나머지는 받아서 버렸습니다) · {columns}열",
            "Only the first {} {rows_en} fetched (the rest discarded) · {columns} {columns_en}",
            with_commas(rows)
        )
    } else {
        size_text(rows, columns)
    }
}

/// 고정 탭(#82) 상한.
pub const PINNED_TABS: usize = 5;
/// 고정 탭이 상한만큼 있어 고정하지 않았을 때의 알림.
pub const PIN_LIMIT_TEXT: Text = Text::new(
    "고정 탭은 5개까지입니다. 다른 고정 탭을 해제하고 고정하세요",
    "You can pin up to 5 tabs. Unpin another tab first",
);
/// 고정 탭 합계가 메모리 상한을 넘어 고정하지 않았을 때의 알림.
pub const PIN_MEMORY_TEXT: Text = Text::new(
    "고정한 결과 합계가 256 MiB를 넘어 고정하지 않았습니다. 다른 고정 탭을 해제하고 고정하세요",
    "Not pinned because pinned results would exceed 256 MiB in total. Unpin another tab first",
);

/// `n`번째 고정 탭의 이름. 결과 탭 이름(`문장 번호: 글 머리`)의 문장 번호를 `고정 n`으로 바꾼다.
pub fn pinned_label(n: usize, label: &str) -> String {
    let head = label.split_once(": ").map_or(label, |(_, head)| head);
    tr_format!("고정 {n}: {head}", "Pinned {n}: {head}")
}

/// 고정 탭의 탭 안내. 고정한 때의 연결 이름과 행·열 수. `partial`이면 더 받을 행이 남은 결과를 받은 행까지 고정했다.
pub fn pinned_tab_text(connection: &str, rows: usize, columns: usize, partial: bool) -> String {
    let size = if partial {
        let (rows_en, columns_en) = (rows_en(rows), plural(columns, "column", "columns"));
        tr_format!(
            "받은 {}행만 · {columns}열",
            "Only the {} {rows_en} fetched · {columns} {columns_en}",
            with_commas(rows)
        )
    } else {
        size_text(rows, columns)
    };
    if connection.is_empty() {
        tr_format!("고정한 결과 · {size}", "Pinned result · {size}")
    } else {
        tr_format!(
            "고정한 결과({connection}) · {size}",
            "Pinned result ({connection}) · {size}"
        )
    }
}

/// 결과를 여럿 내는 문장(#76)의 열린 결과를 끝까지 내보낸 뒤의 알림. 뒤 결과는 받지 않고 닫는다.
pub const EXPORT_REST_CLOSED_TEXT: Text = Text::new(
    "내보낸 결과까지만 받고 문장을 닫았습니다. 뒤에 결과가 더 있으면 다시 실행해 확인하세요",
    "Only the exported result was fetched and the statement was closed. If more results follow \
     it, run it again to see them",
);

/// 복사한 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    Cell,
    Row,
    Column {
        rows: usize,
    },
    /// 범위(#82).
    Range {
        rows: usize,
        cols: usize,
    },
}

/// 복사한 뒤의 알림 문구.
pub fn copied_text(copied: Copied) -> String {
    match copied {
        Copied::Cell => tr!("셀을 복사했습니다", "Copied the cell").to_owned(),
        Copied::Row => tr!("행을 복사했습니다", "Copied the row").to_owned(),
        Copied::Column { rows } => {
            let rows_en = rows_en(rows);
            tr_format!(
                "열을 복사했습니다({}행)",
                "Copied the column ({} {rows_en})",
                with_commas(rows)
            )
        }
        Copied::Range { rows, cols } => {
            let (rows_en, columns_en) = (rows_en(rows), plural(cols, "column", "columns"));
            tr_format!(
                "범위를 복사했습니다({}행 × {}열)",
                "Copied the range ({} {rows_en} × {} {columns_en})",
                with_commas(rows),
                with_commas(cols)
            )
        }
    }
}

/// 닫힌 결과(끝까지 받았거나 더 받을 수 없는 결과, 앞 문장 탭)를 내보낸 뒤의 알림 문구. `complete`이면
/// 결과를 끝까지 받았다. `rows`는 파일에 쓴 행 수다. 닫힌 결과는 보이는 순서로 쓰므로 `file.sort`는 보지 않는다.
pub fn closed_export_text(rows: usize, complete: bool, file: FileRows) -> String {
    let rows_en = rows_en(rows);
    let rows = with_commas(rows);
    let to = file.format.with_ro();
    let text = match (complete, file.filter) {
        (true, filter) => filter.append_note(tr_format!(
            "{to} {rows}행을 내보냈습니다",
            "Exported {rows} {rows_en} to {to}"
        )),
        (false, FileFilter::All) => tr_format!(
            "받은 {rows}행만 {to} 내보냈습니다",
            "Exported only the {rows} {rows_en} fetched to {to}"
        ),
        // "받은 N행만"이라 하면 N을 받은 행 수로 읽는다.
        (false, FileFilter::Matching) => {
            tr_format!(
                "받은 행 중 필터에 맞는 {rows}행만 {to} 내보냈습니다",
                "Exported only the {rows} fetched {rows_en} matching the filter to {to}"
            )
        }
    };
    append_write_notes(text, file.notes)
}

/// 열린 결과를 끝까지 내보냈을 때의 상태 줄 글. 다시 실행해 내보냈으면(#83) 표에 받은 행이 없으므로 표의 행 수를
/// 적지 않는다.
fn exported_text(shown: usize, written: usize, file: FileRows) -> String {
    let (to, rows, rows_en) = (
        file.format.with_ro(),
        with_commas(written),
        rows_en(written),
    );
    file.append_notes(match file.source {
        FileSource::Table => tr_format!(
            "{to} {rows}행을 내보냈습니다(표에는 {}행)",
            "Exported {rows} {rows_en} to {to} ({} in the grid)",
            with_commas(shown)
        ),
        FileSource::Rerun => tr_format!(
            "다시 실행해 {to} {rows}행을 내보냈습니다",
            "Ran it again and exported {rows} {rows_en} to {to}"
        ),
        FileSource::Task => tr_format!(
            "{to} {rows}행을 내보냈습니다",
            "Exported {rows} {rows_en} to {to}"
        ),
    })
}

/// 저장한 작업(#179)이 만든 파일의 알림 문구.
pub fn written_to_text(path: &Path) -> String {
    let path = path.display();
    tr_format!("파일: {path}", "File: {path}")
}

/// 다시 실행하거나 연결을 바꾼 뒤에 앞 결과의 내보내기가 파일을 끝냈을 때의 알림 문구(36-1). 결과를 끝까지
/// 받은 뒤 파일만 끝내던 내보내기라 새 실행이 그만두지 않는다.
pub fn finished_export_text(rows: usize, file: FileRows) -> String {
    let (to, rows_en) = (file.format.with_ro(), rows_en(rows));
    file.append_notes(tr_format!(
        "앞 결과를 {to} {}행 내보냈습니다",
        "Exported {} {rows_en} of the previous result to {to}",
        with_commas(rows)
    ))
}

/// 내보낸 파일의 형식과, 파일이 표와 다른 점. 알림 문구 뒤에 붙인다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileRows {
    pub format: ExportFormat,
    pub source: FileSource,
    pub sort: FileSort,
    pub filter: FileFilter,
    /// 쓰면서 바꾼 것. 파일을 끝내야 안다.
    pub notes: WriteNotes,
}

/// 파일에 쓴 행이 어디서 왔는지(#83).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSource {
    /// 표의 결과(받아 둔 행과, 열린 결과면 이어 받은 행).
    Table,
    /// 마지막 문장을 다시 실행해 받은 행. 표에는 붙이지 않았다.
    Rerun,
    /// 저장한 작업(#179)이 받은 행. 표에는 붙이지 않았다.
    Task,
}

impl FileRows {
    /// 표와 같은 CSV(정렬도 거르기도 하지 않았다).
    #[cfg(test)]
    pub const PLAIN: Self = Self {
        format: ExportFormat::Csv,
        source: FileSource::Table,
        sort: FileSort::Unsorted,
        filter: FileFilter::All,
        notes: WriteNotes {
            replaced: 0,
            cut: 0,
            sheets: 0,
        },
    };

    fn append_notes(self, text: String) -> String {
        let text = self.filter.append_note(text);
        let text = match self.sort {
            FileSort::Unsorted => text,
            FileSort::Ignored => tr_format!(
                "{text} · 정렬은 반영하지 않았습니다",
                "{text} · The sort order was not applied"
            ),
        };
        append_write_notes(text, self.notes)
    }
}

/// 쓰면서 바꾼 것을 알림 문구 뒤에 붙인다.
fn append_write_notes(mut text: String, notes: WriteNotes) -> String {
    use std::fmt::Write as _;
    // String에 쓰기는 실패하지 않는다.
    if notes.replaced > 0 {
        let _ = write!(
            text,
            "{}",
            tr_format!(
                " · CP949로 바꿀 수 없는 글자 {}개를 ?로 썼습니다",
                " · Characters written as ? because CP949 does not have them: {}",
                with_commas(notes.replaced)
            )
        );
    }
    if notes.cut > 0 {
        let _ = write!(
            text,
            "{}",
            tr_format!(
                " · {}자를 넘는 셀 {}개를 잘랐습니다",
                " · Cells cut because they exceed {} characters: {}",
                with_commas(dadb_core::XLSX_MAX_CELL_CHARS),
                with_commas(notes.cut)
            )
        );
    }
    if notes.sheets > 1 {
        let _ = write!(
            text,
            "{}",
            tr_format!(
                " · 시트 {}개로 나눴습니다",
                " · Split into {} sheets",
                with_commas(notes.sheets)
            )
        );
    }
    text
}

/// 표의 정렬을 파일에 반영했는지(이어 받으며 내보낼 때).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSort {
    /// 표를 정렬하지 않았다.
    Unsorted,
    /// 표는 정렬했지만 파일은 받은 순서다.
    Ignored,
}

/// 파일에 거르기 조건을 적용했는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFilter {
    /// 모든 행을 썼다.
    All,
    /// 거르기 조건에 맞는 행만 썼다.
    Matching,
}

impl FileFilter {
    fn append_note(self, text: String) -> String {
        match self {
            Self::All => text,
            Self::Matching => tr_format!(
                "{text} · 필터에 맞는 행만 썼습니다",
                "{text} · Only rows matching the filter were written"
            ),
        }
    }
}

/// 정렬·거르기가 끝나기 전에 닫힌 결과를 내보내려 했을 때의 알림 문구.
pub const VIEW_PENDING_TEXT: Text = Text::new(
    "정렬·필터가 끝난 뒤에 다시 내보내세요",
    "Export again after sorting or filtering finishes",
);

/// 다시 실행했지만 열 있는 결과를 받지 못해(실패, 취소, 열 없는 문장) 내보내지 않았을 때의 알림 문구(#83). 까닭은
/// 상태 줄에 보인다.
pub fn rerun_not_exported_text(format: ExportFormat) -> String {
    tr_format!(
        "결과를 받지 못해 {} 내보내지 않았습니다",
        "Not exported to {} because no result was returned",
        format.with_ro()
    )
}

/// 다시 실행한 결과의 열 이름이 내보내기 창을 연 때와 달라 내보내지 않았을 때의 알림 문구(#83). 거르기와 열 순서가
/// 열 번호로 걸려 있어 쓰지 않는다. 결과는 표에 받는다.
pub fn rerun_columns_changed_text(format: ExportFormat) -> String {
    tr_format!(
        "다시 실행한 결과의 열이 달라 {} 내보내지 않았습니다. 결과는 표에 받습니다",
        "Not exported to {} because running it again returned different columns. The result is \
         loaded into the grid",
        format.with_ro()
    )
}

/// 닫힌 결과를 내보내다 쓰지 못했을 때의 알림 문구. `reason`은 `std::io::Error`의 글이다.
pub fn export_failed_text(reason: &str, format: ExportFormat) -> String {
    tr_format!(
        "{} 쓰지 못했습니다: {reason}",
        "Could not write the {} file: {reason}",
        format.with_object()
    )
}

/// 취소 요청이 느렸거나 실패했을 때의 알림 문구(#75, 22-14). 실패 까닭은 드라이버의 `CancelError` 글이다.
pub fn cancel_report_text(report: &CancelReport) -> String {
    match report {
        CancelReport::Slow(took) => tr_format!(
            "취소 요청에 {:.1}초 걸렸습니다",
            "The cancel request took {:.1} s",
            took.as_secs_f64()
        ),
        CancelReport::Failed(reason) => tr_format!(
            "취소 요청이 실패했습니다: {reason}",
            "The cancel request failed: {reason}"
        ),
    }
}

/// 내보내기를 취소했거나(취소, 연결 끊김) 결과를 받지 못해 그만뒀을 때의 알림 문구.
pub fn export_cancelled_text(format: ExportFormat) -> String {
    tr_format!(
        "{} 내보내기를 취소했습니다. 파일은 남기지 않았습니다",
        "The {} export was canceled. No file was left behind",
        format.name()
    )
}

/// 연결을 바꾸며 버린 일을 알리는 문구. `previous`는 이전 연결 이름, `state`와 `progress`는 바꾸기 직전의
/// 실행 상태다. 알릴 것이 없으면 `None`.
///
/// 결과는 비우므로, 취소 버튼이 보이던 실행(서버 쿼리가 아직 돌던 실행)만 알린다. 여러 문장이면 앞 문장은
/// 이미 커밋됐으므로 몇 번째에서 멈췄는지 남겨, 스크립트를 처음부터 다시 돌리지 않게 한다. 남은 행을 이어
/// 받으며 쓰던 CSV는 다시 실행할 때처럼 그만두므로 그것도 알린다. 결과를 끝까지 받아 파일을 끝내는 중이면
/// 쓰는 작업이 이미 끝 명령을 받아 파일을 끝까지 쓰므로 여기서 알리지 않는다. 그 파일은 끝난 뒤에
/// [`finished_export_text`]로 알린다(36-1).
pub fn connection_switched_text(
    previous: &str,
    state: &QueryState,
    progress: Progress,
) -> Option<String> {
    // 실행 중이면 취소한다. 더 받을 행이 남은 결과는 닫기만 한다. 취소할지는 세션이 열린 결과 닫기 규칙으로 정한다
    // (#63).
    let busy = state.is_busy();
    let cut = state.can_cancel().then(|| {
        if progress.count <= 1 {
            if busy {
                tr_format!(
                    "이전 연결({previous})의 실행을 취소했습니다",
                    "Canceled the statement running on the previous connection ({previous})"
                )
            } else {
                tr_format!(
                    "이전 연결({previous})의 열린 결과를 닫았습니다",
                    "Closed the open result of the previous connection ({previous})"
                )
            }
        } else {
            let ran = if progress.index > 0 {
                tr_format!(
                    "(앞 {}개는 실행됨)",
                    " (completed before that: {})",
                    progress.index
                )
            } else {
                String::new()
            };
            let (number, count) = (progress.index + 1, progress.count);
            if busy {
                tr_format!(
                    "이전 연결({previous})의 실행을 문장 {number}/{count}에서 취소했습니다{ran}",
                    "Canceled at statement {number}/{count} on the previous connection \
                     ({previous}){ran}"
                )
            } else {
                tr_format!(
                    "이전 연결({previous})의 실행을 문장 {number}/{count}에서 멈추고 결과를 \
                     닫았습니다{ran}",
                    "Stopped at statement {number}/{count} on the previous connection \
                     ({previous}) and closed the result{ran}"
                )
            }
        }
    });
    // 남은 행을 이어 받으며 쓰는 중이면 취소 버튼도 보이므로 `cut`이 있다.
    let export = match state {
        QueryState::Exporting { format, .. } => Some(*format),
        _ => None,
    };
    cut.map(|cut| match export {
        Some(format) => format!("{cut} · {}", export_cancelled_text(format)),
        None => cut,
    })
}

/// 저장 창이 떠 있는 동안 결과가 바뀌어 내보내지 않았을 때의 알림 문구.
pub fn result_changed_text(format: ExportFormat) -> String {
    tr_format!(
        "결과가 바뀌어 {} 내보내지 않았습니다",
        "Not exported to {} because the result changed",
        format.with_ro()
    )
}

/// 고른 것 없이 복사하려 했을 때의 알림 문구.
pub const NOTHING_TO_COPY_TEXT: Text = Text::new(
    "복사할 셀, 행, 열을 먼저 선택하세요",
    "Select a cell, row or column to copy first",
);

/// 정렬 작업이 도는 동안의 안내 문구.
pub const SORTING_TEXT: Text = Text::new("정렬 중…", "Sorting…");

/// 거르는 작업(정렬과 함께일 수도)이 도는 동안의 안내 문구.
pub const FILTERING_TEXT: Text = Text::new("필터 적용 중…", "Filtering…");

/// 열·범위 복사 글자를 만드는 동안의 알림 문구.
pub const COPYING_TEXT: Text = Text::new("복사하는 중…", "Copying…");

/// 더 받을 행이 남은 결과를 이어 받지 않게 막는 것. 둘 다 풀어야 이어 받는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchHeld {
    /// 거르기만 했다.
    Filter,
    /// 정렬도 했다.
    SortAndFilter,
}

/// 거른 결과의 안내 문구. `shown`은 맞는 행, `received`는 받은 행 수다. `held`가 있으면 더 받을 행이 남은
/// 결과라, 거르는(정렬하는) 동안 이어 받지 않는다고 알린다.
pub fn filtered_text(shown: usize, received: usize, held: Option<FetchHeld>) -> String {
    if let Some(held) = held {
        let what = match held {
            FetchHeld::Filter => tr!("필터를", "filter"),
            FetchHeld::SortAndFilter => tr!("정렬과 필터를", "sort and filter"),
        };
        tr_format!(
            "받은 {}행 중 {}행이 맞습니다. {what} 해제하면 이어 받습니다",
            "Matching rows: {1} of {0} fetched. Clear the {what} to fetch more",
            with_commas(received),
            with_commas(shown)
        )
    } else {
        tr_format!(
            "{}행 중 {}행이 맞습니다",
            "Matching rows: {1} of {0}",
            with_commas(received),
            with_commas(shown)
        )
    }
}

/// 더 받을 행이 남은 결과를 받은 행만 정렬했을 때의 안내 문구.
pub fn partial_sort_text(received: usize) -> String {
    tr_format!(
        "받은 {}행만 정렬했습니다. 원래 순서로 돌리면 이어 받습니다",
        "Only the rows fetched so far ({}) are sorted. Restore the original order to fetch more",
        with_commas(received)
    )
}

/// 탭 상한을 넘어 버린 앞 결과가 있으면 상태 줄 뒤에 붙일 문구.
pub fn dropped_text(dropped: usize) -> Option<String> {
    (dropped > 0).then(|| {
        tr_format!(
            " · 결과 {dropped}개는 탭 상한({}개)을 넘어 표시하지 않았습니다",
            " · Results over the {}-tab limit are not shown: {dropped}",
            EARLIER_TABS + 1
        )
    })
}

/// 한 번에 받는 행 수.
pub const CHUNK_ROWS: usize = 1_000;
/// 한 번에 받는 값 바이트. 측정 쿼리(10만 행 × 20열, 작은 값)는 1,000행이 이보다 훨씬 작아 묶음 크기가
/// 그대로다. 긴 값이 많은 결과만 묶음이 작아져, 묶음 하나가 수백 MB가 되는 일을 막는다.
pub const CHUNK_BYTES: usize = 4 * 1024 * 1024;
/// 한 번에 받는 묶음의 한도.
pub const CHUNK: ChunkLimit = ChunkLimit {
    rows: CHUNK_ROWS,
    bytes: CHUNK_BYTES,
};
/// 더 받을 행이 남은 결과를 이만큼(분) 더 받지 않으면 닫는다. 사람이 결과를 보고 판단하는 동안에는
/// 닫히지 않고, 자리를 비운 사이 몇 시간씩 서버 쿼리가 열려 있지 않을 만큼이다.
pub const IDLE_CLOSE_MINUTES: u64 = 5;
/// 창을 닫을 때 취소 요청이 서버에 닿기를 기다리는 최대 시간. 원격 서버(TLS 연결 포함)에도 대개
/// 닿고, 닿지 못해도 창이 오래 남지 않을 만큼이다.
pub const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// 세션 작업이 예기치 않게 끝났을 때(패닉 포함) 연결 상태와 실행 상태에 보이는 문구.
pub const SESSION_ENDED_TEXT: Text = Text::new(
    "연결 작업이 예기치 않게 끝났습니다. 다시 연결하세요",
    "The connection task ended unexpectedly. Reconnect",
);
/// 표 끝까지 남은 행이 이보다 적으면 다음 묶음을 요청한다. 묶음의 절반이다. GPUI Kit 기본값(20행)은
/// 빠르게 스크롤하면 빈 끝에 닿는다.
pub const LOAD_MORE_THRESHOLD: usize = 500;

/// 걸린 시간의 표기. 1초 미만은 ms, 1분 미만은 초(소수 둘째 자리, 버림), 그 이상은 분과 초다.
pub fn elapsed_text(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    if secs == 0 {
        format!("{} ms", elapsed.subsec_millis())
    } else if secs < 60 {
        tr_format!(
            "{secs}.{:02}초",
            "{secs}.{:02} s",
            elapsed.subsec_millis() / 10
        )
    } else {
        tr_format!("{}분 {}초", "{} min {} s", secs / 60, secs % 60)
    }
}

/// 첫 응답을 기다리는 동안의 문구. 1초가 지나면 초 단위로 센다.
pub fn waiting_text(waited: Duration) -> String {
    let secs = waited.as_secs();
    if secs == 0 {
        tr!("실행 중…", "Running…").to_owned()
    } else if secs < 60 {
        tr_format!("실행 중… {secs}초", "Running… {secs} s")
    } else {
        tr_format!(
            "실행 중… {}분 {}초",
            "Running… {} min {} s",
            secs / 60,
            secs % 60
        )
    }
}

/// 다음 묶음을 요청할 남은 행 수. 마지막 묶음의 절반이고 [`LOAD_MORE_THRESHOLD`]를 넘지 않는다.
///
/// 바이트 한도로 묶음이 작아진 결과(긴 값)에서 500행을 기준으로 두면, 묶음이 올 때마다 곧바로 다음을
/// 요청해 바이트 한도가 막으려던 메모리를 결국 잡는다.
pub fn load_more_threshold(last_chunk_rows: usize) -> usize {
    (last_chunk_rows / 2).clamp(1, LOAD_MORE_THRESHOLD)
}

/// 여러 문장을 실행할 때 지금 몇 번째 문장인지. `index`는 0부터 센다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub index: usize,
    pub count: usize,
}

impl Progress {
    /// 문장 하나만 실행한다.
    pub const ONE: Self = Self { index: 0, count: 1 };
}

/// 상태 줄에 보일 실행 시간.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elapsed {
    /// 보이지 않는다.
    Unknown,
    /// 첫 응답을 기다린 지 이만큼 지났다.
    Waiting(Duration),
    /// 첫 응답까지 이만큼 걸렸다.
    Took(Duration),
}

/// 실행 하나의 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryState {
    /// 실행한 적 없음.
    Idle,
    /// 연결하지 않고 실행하려 했다. `connection`은 탭이 가리키지만 열려 있지 않은 연결의 이름이다(#123).
    NotConnected { connection: Option<String> },
    /// 실행을 보냈고 첫 응답을 기다린다. 오래 걸리는 쿼리는 여기서 기다린다(#8).
    Running { run: RunId },
    /// 결과를 받는 중이다. `fetching`이면 다음 묶음을 요청해 두었다. `fully_read`면 드라이버가 남은 행을 모두 받아
    /// 두어 쉬어도 닫지 않는다(28-8).
    Streaming {
        run: RunId,
        received: usize,
        more: bool,
        fetching: bool,
        fully_read: bool,
    },
    /// 결과를 끝까지 받았고, 같은 문장의 다음 결과나 문장의 끝을 기다린다(#76).
    AwaitingNext { run: RunId, received: usize },
    /// 결과를 끝까지 받았다.
    Done { rows: usize },
    /// 열이 없는 문장이 끝났다. 여러 문장 실행의 중간이면 커밋 문장이 롤백으로 끝나 멈춘 것이다.
    CommandDone {
        rows_affected: Option<u64>,
        outcome: CommandOutcome,
    },
    /// 취소를 보냈고 응답을 기다린다. 이때 온 행은 붙이지 않는다.
    Cancelling { run: RunId, received: usize },
    /// 취소됐다. 그때까지 받은 행은 표에 남는다.
    Cancelled { received: usize },
    /// 실패했다. `position`은 SQL 안의 글자 위치(1부터)다.
    Failed {
        message: String,
        position: Option<u32>,
    },
    /// 읽기 전용 연결에서 읽기 전용을 푸는 문장이라 보내지 않았다.
    ReadOnlyBlocked,
    /// 커서나 선택 영역에 실행할 문장이 없었다(빈 에디터, 주석만).
    NothingToRun,
    /// 더 받을 행이 남은 결과를 오래 더 받지 않아 닫았다. 받은 행은 표에 남는다. `how`는 닫은 방법이다(54-2).
    IdleClosed { received: usize, how: CloseHow },
    /// 같은 연결의 다른 탭이 실행해 더 받을 행이 남은 결과를 닫았다(#61). 받은 행은 표에 남는다. 취소할지는 세션이
    /// 열린 결과 닫기 규칙으로 정했다(#63).
    Closed { received: usize },
    /// 열린 결과를 `format`으로 내보내며 남은 행을 이어 받는다. 이어 받은 행은 표에 붙이지 않으므로
    /// `received`는 표의 행 수 그대로다. `written`은 파일에 쓴 행 수다.
    Exporting {
        run: RunId,
        received: usize,
        written: usize,
        format: ExportFormat,
    },
    /// 이어 받던 결과를 끝까지 받았고, 쓰는 작업이 파일을 끝내기를 기다린다. 서버 쪽 실행은 끝나 취소할 것이
    /// 없다.
    ExportFinishing {
        received: usize,
        written: usize,
        format: ExportFormat,
    },
    /// 열린 결과를 끝까지 내보냈다. 표에는 `shown`행만 있다. `file`은 형식과, 파일이 표와 다른 점(정렬을
    /// 반영하지 않음, 맞는 행만 씀)이다.
    Exported {
        shown: usize,
        written: usize,
        file: FileRows,
    },
    /// 열린 결과를 내보내다 쓰지 못했다. `rest`는 그때 결과에 남은 행이다.
    ExportFailed {
        message: String,
        received: usize,
        rest: RestRows,
        format: ExportFormat,
    },
}

/// 이어 받으며 내보내다 쓰지 못했을 때 결과에 남은 행.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestRows {
    /// 결과를 닫았다. 취소할지는 세션이 열린 결과 닫기 규칙으로 정한다(#63): 취소하면 쓰기나
    /// 트랜잭션을 잃는 결과는 남은 행을 받아서 버리고, 나머지는 취소한다.
    Closed,
    /// 결과를 끝까지 받은 뒤(파일을 끝내다) 실패했다. 남은 행이 없다.
    AllReceived,
}

impl QueryState {
    /// 받은 행에서 `removed`행을 지우고 `added`행(#104 다시 읽은 새 행)을 붙인 뒤의 상태(#71 저장). 끝난 결과의 행 수를
    /// 바꾼다. 받는 중인 결과는 저장 전에 닫으므로 그대로 둔다.
    #[must_use]
    pub fn rows_changed(self, removed: usize, added: usize) -> Self {
        let change = |rows: usize| rows.saturating_sub(removed) + added;
        match self {
            Self::Done { rows } => Self::Done { rows: change(rows) },
            Self::Cancelled { received } => Self::Cancelled {
                received: change(received),
            },
            Self::Closed { received } => Self::Closed {
                received: change(received),
            },
            Self::IdleClosed { received, how } => Self::IdleClosed {
                received: change(received),
                how,
            },
            Self::Exported {
                shown,
                written,
                file,
            } => Self::Exported {
                shown: change(shown),
                written,
                file,
            },
            other => other,
        }
    }

    /// 보일 결과가 있거나, 실행 중이라 곧 생기는지. 실행한 적이 없거나 보내지 못했거나 행 없이 실패·취소로 끝났으면
    /// 아니다. 이미 연 테이블 탭을 다시 골랐을 때 다시 실행할지를 정한다(#154).
    pub fn holds_result(&self) -> bool {
        !matches!(
            self,
            Self::Idle
                | Self::NotConnected { .. }
                | Self::Failed { .. }
                | Self::ReadOnlyBlocked
                | Self::NothingToRun
                | Self::Cancelled { received: 0 }
                | Self::Closed { received: 0 }
        )
    }

    /// 지금 실행의 번호. 끝났거나 실행 중이 아니면 `None`이다.
    pub fn active_run(&self) -> Option<RunId> {
        match self {
            Self::Running { run }
            | Self::Streaming { run, .. }
            | Self::AwaitingNext { run, .. }
            | Self::Cancelling { run, .. }
            | Self::Exporting { run, .. } => Some(*run),
            Self::Idle
            | Self::NotConnected { .. }
            | Self::Done { .. }
            | Self::CommandDone { .. }
            | Self::Cancelled { .. }
            | Self::Failed { .. }
            | Self::ReadOnlyBlocked
            | Self::NothingToRun
            | Self::IdleClosed { .. }
            | Self::Closed { .. }
            | Self::ExportFinishing { .. }
            | Self::Exported { .. }
            | Self::ExportFailed { .. } => None,
        }
    }

    /// 지금 결과의 행을 모두 받았는지.
    pub fn received_all(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::AwaitingNext { .. })
    }

    /// 열린 결과(더 받을 행이 남음)를 `format`으로 내보내며 남은 행을 이어 받기 시작한다. 그 밖의 상태는
    /// 그대로다.
    #[must_use]
    pub fn start_export(self, format: ExportFormat) -> Self {
        match self {
            Self::Streaming {
                run,
                received,
                more: true,
                ..
            } => Self::Exporting {
                run,
                received,
                written: 0,
                format,
            },
            state => state,
        }
    }

    /// 이어 받던 결과를 끝까지 받았다. 쓰는 작업이 파일을 끝내기만 기다린다. 이어 받으며 내보내는 중이
    /// 아니면 그대로다.
    #[must_use]
    pub fn export_received_all(self) -> Self {
        match self {
            Self::Exporting {
                received,
                written,
                format,
                ..
            } => Self::ExportFinishing {
                received,
                written,
                format,
            },
            state => state,
        }
    }

    /// 쓰는 작업이 지금까지 `written`행을 썼다. 내보내는 중이 아니면 그대로다.
    #[must_use]
    pub fn export_wrote(self, written: usize) -> Self {
        match self {
            Self::Exporting {
                run,
                received,
                format,
                ..
            } => Self::Exporting {
                run,
                received,
                written,
                format,
            },
            Self::ExportFinishing {
                received, format, ..
            } => Self::ExportFinishing {
                received,
                written,
                format,
            },
            state => state,
        }
    }

    /// 이어 받은 행까지 모두 썼다. 내보내는 중이 아니면 그대로다.
    #[must_use]
    pub fn export_done(self, written: usize, file: FileRows) -> Self {
        match self {
            Self::Exporting { received, .. } | Self::ExportFinishing { received, .. } => {
                Self::Exported {
                    shown: received,
                    written,
                    file,
                }
            }
            state => state,
        }
    }

    /// 이어 받아 쓰다 실패했다. 내보내는 중이 아니면 그대로다.
    #[must_use]
    pub fn export_failed(self, message: String) -> Self {
        match self {
            Self::Exporting {
                received, format, ..
            } => Self::ExportFailed {
                message,
                received,
                rest: RestRows::Closed,
                format,
            },
            Self::ExportFinishing {
                received, format, ..
            } => Self::ExportFailed {
                message,
                received,
                rest: RestRows::AllReceived,
                format,
            },
            state => state,
        }
    }

    /// 세션 이벤트를 받아 다음 상태를 정한다.
    #[must_use]
    pub fn on_event(self, event: &SessionEvent) -> Self {
        if self.active_run() != Some(event.run()) {
            return self;
        }
        match (self, event) {
            (
                Self::Running { run } | Self::AwaitingNext { run, .. },
                SessionEvent::Columns { .. },
            ) => Self::Streaming {
                run,
                received: 0,
                more: true,
                fetching: true,
                fully_read: false,
            },
            // 취소 중에 같은 문장의 다음 결과가 열렸다. 앞 결과의 행은 앞 결과 탭으로 갔다.
            (Self::Cancelling { run, .. }, SessionEvent::Columns { .. }) => {
                Self::Cancelling { run, received: 0 }
            }
            (Self::Streaming { run, received, .. }, SessionEvent::ResultEnd { .. }) => {
                Self::AwaitingNext { run, received }
            }
            (
                Self::Streaming { run, received, .. },
                SessionEvent::Chunk {
                    chunk, fully_read, ..
                },
            ) => Self::Streaming {
                run,
                received: received + chunk.row_count(),
                more: true,
                fetching: false,
                fully_read: *fully_read,
            },
            // 취소를 보냈어도 결과가 오면 붙인다. 쿼리가 먼저 끝났으면 정상 결과로 끝난다.
            (Self::Cancelling { run, received }, SessionEvent::Chunk { chunk, .. }) => {
                Self::Cancelling {
                    run,
                    received: received + chunk.row_count(),
                }
            }
            (
                Self::Streaming { received, .. }
                | Self::AwaitingNext { received, .. }
                | Self::Cancelling { received, .. },
                SessionEvent::End { .. },
            ) => Self::Done { rows: received },
            // 내보내는 중에는 다음 묶음을 곧바로 요청하므로 닫힐 일이 없지만, 닫혔으면 더 오지 않는다.
            (
                Self::Streaming { received, .. } | Self::Exporting { received, .. },
                SessionEvent::IdleClosed { how, .. },
            ) => Self::IdleClosed {
                received,
                how: *how,
            },
            (
                Self::Cancelling { received, .. },
                SessionEvent::Closed { .. }
                | SessionEvent::IdleClosed { .. }
                | SessionEvent::Failed {
                    error: QueryError::Cancelled,
                    ..
                },
            ) => Self::Cancelled { received },
            // 취소를 보냈어도 문장이 먼저 끝났으면 변경은 이미 반영됐다. 취소됨이 아니라 완료로 보인다.
            (
                _,
                SessionEvent::Command {
                    rows_affected,
                    outcome,
                    ..
                },
            ) => Self::CommandDone {
                rows_affected: *rows_affected,
                outcome: *outcome,
            },
            (_, SessionEvent::Failed { error, .. }) => Self::Failed {
                message: query_error_text(error),
                position: error_position(error),
            },
            // 그 밖(취소 중에 온 열, 내보내는 중에 온 묶음과 끝 포함)은 그대로다. 내보내는 중의 끝은 쓰는
            // 작업이 다 썼다고 알릴 때 정한다.
            (state, _) => state,
        }
    }

    /// 세션을 버렸다(연결 끊김, 세션 종료, 쓰고 있는 연결 삭제). 지금 실행에는 이벤트가 더 오지 않는다.
    /// 세션은 버려질 때 취소를 보내므로 취소됨으로 끝낸다.
    #[must_use]
    pub fn session_dropped(self) -> Self {
        match self {
            Self::Running { .. } => Self::Cancelled { received: 0 },
            Self::Streaming { received, .. }
            | Self::AwaitingNext { received, .. }
            | Self::Cancelling { received, .. }
            | Self::Exporting { received, .. } => Self::Cancelled { received },
            state => state,
        }
    }

    /// 취소를 눌렀다. 실행 중이거나 받는 중이면 취소 중으로 바꾼다. 취소 중이면 그대로다(다시
    /// 누를 수 있다).
    #[must_use]
    pub fn request_cancel(self) -> Self {
        match self {
            Self::Running { run } => Self::Cancelling { run, received: 0 },
            Self::Streaming { run, received, .. }
            | Self::AwaitingNext { run, received }
            | Self::Exporting { run, received, .. } => Self::Cancelling { run, received },
            state => state,
        }
    }

    /// 요청해 둔 묶음이 아직 표에 붙을 수 있는지(#104). 다음 묶음을 요청해 두었거나, 취소를 보냈어도 그 묶음이 먼저 올
    /// 수 있다.
    pub fn chunk_pending(&self) -> bool {
        matches!(
            self,
            Self::Streaming { fetching: true, .. } | Self::Cancelling { .. }
        )
    }

    /// 취소 버튼을 보여 줄 때인지. 다 받지 않은 결과가 열려 있으면 서버 쿼리가 아직 돌고 있다.
    pub fn can_cancel(&self) -> bool {
        match self {
            Self::Running { .. }
            | Self::AwaitingNext { .. }
            | Self::Cancelling { .. }
            | Self::Exporting { .. } => true,
            Self::Streaming { more, .. } => *more,
            Self::Idle
            | Self::NotConnected { .. }
            | Self::Done { .. }
            | Self::CommandDone { .. }
            | Self::Cancelled { .. }
            | Self::Failed { .. }
            | Self::ReadOnlyBlocked
            | Self::NothingToRun
            | Self::IdleClosed { .. }
            | Self::Closed { .. }
            | Self::ExportFinishing { .. }
            | Self::Exported { .. }
            | Self::ExportFailed { .. } => false,
        }
    }

    /// 결과를 다 받지 않았고 몇 행이 남았는지 모르는지. 다 센 결과(`Done`)와 파일로 끝까지 쓴 결과는 아니다.
    pub fn has_unread_rows(&self) -> bool {
        match self {
            Self::Streaming { more, .. } => *more,
            Self::Cancelled { .. }
            | Self::IdleClosed { .. }
            | Self::Closed { .. }
            | Self::ExportFailed { .. } => true,
            Self::Idle
            | Self::NotConnected { .. }
            | Self::Running { .. }
            | Self::AwaitingNext { .. }
            | Self::Cancelling { .. }
            | Self::Done { .. }
            | Self::CommandDone { .. }
            | Self::Failed { .. }
            | Self::ReadOnlyBlocked
            | Self::NothingToRun
            | Self::Exporting { .. }
            | Self::ExportFinishing { .. }
            | Self::Exported { .. } => false,
        }
    }

    /// 연결에서 일을 하는 중인지: 첫 응답이나 같은 문장의 다음 결과를 기다리거나, 취소가 끝나기를 기다리거나, CSV로
    /// 내보내며 남은 행을 이어 받는다. 연결 하나를 탭들이 나눠 쓸 때 다른 탭의 실행을 막는다(#61). 더 받을 행이 남은
    /// 결과를 열어 두기만 했으면(묶음을 받는 중이어도) 아니다. 그 결과는 다른 탭이 실행하면 닫는다.
    pub fn is_busy(&self) -> bool {
        match self {
            Self::Running { .. }
            | Self::AwaitingNext { .. }
            | Self::Cancelling { .. }
            | Self::Exporting { .. } => true,
            Self::Idle
            | Self::NotConnected { .. }
            | Self::Streaming { .. }
            | Self::Done { .. }
            | Self::CommandDone { .. }
            | Self::Cancelled { .. }
            | Self::Failed { .. }
            | Self::ReadOnlyBlocked
            | Self::NothingToRun
            | Self::IdleClosed { .. }
            | Self::Closed { .. }
            | Self::ExportFinishing { .. }
            | Self::Exported { .. }
            | Self::ExportFailed { .. } => false,
        }
    }

    /// 다음 묶음을 요청했다.
    #[must_use]
    pub fn fetch_requested(self) -> Self {
        match self {
            Self::Streaming {
                run,
                received,
                more,
                fully_read,
                ..
            } => Self::Streaming {
                run,
                received,
                more,
                fetching: true,
                fully_read,
            },
            state => state,
        }
    }

    /// 다음 묶음을 요청할 때인지(더 있고 요청 중이 아님).
    pub fn wants_more(&self) -> bool {
        matches!(
            self,
            Self::Streaming {
                more: true,
                fetching: false,
                ..
            }
        )
    }

    /// 상태 줄 문구. `columns`는 결과의 열 수, `progress`는 여러 문장 실행의 진행이다.
    ///
    /// 문장이 여럿이면 실행 중에는 몇 번째 문장인지, 끝나면 몇 개를 실행했는지 앞에 붙인다. 첫 문장이
    /// 아닌 곳에서 실패하면 앞 문장들이 이미 실행됐다고 알린다. 마지막이 아닌 커밋 문장이 롤백으로 끝나 멈췄으면
    /// 에러가 아니어도 뒤 문장을 실행하지 않았다고 알린다.
    ///
    /// `elapsed`가 `Waiting`이면 실행 중 문구에 기다린 시간을, `Took`이면 끝난 문구 뒤에 ` · 35 ms`처럼 걸린
    /// 시간을 붙인다.
    pub fn status_text(&self, columns: usize, progress: Progress, elapsed: Elapsed) -> String {
        let text = match (self, elapsed) {
            (Self::Running { .. }, Elapsed::Waiting(waited)) => waiting_text(waited),
            _ => self.plain_text(columns),
        };
        let text = if progress.count <= 1 {
            text
        } else {
            let number = progress.index + 1;
            match self {
                Self::Running { .. } => tr_format!(
                    "문장 {number}/{} {text}",
                    "Statement {number}/{} · {text}",
                    progress.count
                ),
                Self::CommandDone {
                    outcome: CommandOutcome::CommitRolledBack,
                    ..
                } if number < progress.count => {
                    let ran = if progress.index > 0 {
                        tr_format!(
                            "(앞 {}개는 실행됨)",
                            " (completed before that: {})",
                            progress.index
                        )
                    } else {
                        String::new()
                    };
                    tr_format!(
                        "문장 {number}/{}에서 멈춤{ran}: {text}",
                        "Stopped at statement {number}/{}{ran}: {text}",
                        progress.count
                    )
                }
                Self::Streaming { .. }
                | Self::AwaitingNext { .. }
                | Self::Done { .. }
                | Self::CommandDone { .. }
                | Self::Exporting { .. }
                | Self::ExportFinishing { .. }
                | Self::Exported { .. }
                | Self::ExportFailed { .. } => {
                    tr_format!(
                        "문장 {}개 실행 · {text}",
                        "Ran {} statements · {text}",
                        progress.count
                    )
                }
                Self::Failed { message, .. } if progress.index > 0 => tr_format!(
                    "문장 {number}/{}에서 실패(앞 {}개는 실행됨): {message}",
                    "Failed at statement {number}/{} (completed before that: {}): {message}",
                    progress.count,
                    progress.index
                ),
                // 앞 문장들은 이미 커밋됐다. 스크립트를 처음부터 다시 돌리지 않게 알린다.
                Self::Cancelled { received } if progress.index > 0 => {
                    let rows = if *received > 0 {
                        tr_format!(", {}행 받음", ", rows fetched: {}", with_commas(*received))
                    } else {
                        String::new()
                    };
                    tr_format!(
                        "문장 {number}/{}에서 취소됨(앞 {}개는 실행됨{rows})",
                        "Canceled at statement {number}/{} (completed before that: {}{rows})",
                        progress.count,
                        progress.index
                    )
                }
                _ => text,
            }
        };
        match (self, elapsed) {
            (
                Self::Streaming { .. }
                | Self::Done { .. }
                | Self::CommandDone { .. }
                | Self::Failed { .. }
                | Self::Cancelled { .. }
                | Self::Exporting { .. }
                | Self::ExportFinishing { .. }
                | Self::Exported { .. }
                | Self::ExportFailed { .. },
                Elapsed::Took(took),
            ) => format!("{text} · {}", elapsed_text(took)),
            _ => text,
        }
    }

    /// 시킨 일이 되지 않은 상태인지. 화면은 이 상태의 글을 눈에 띄게, 줄이지 않고 보인다(#146).
    pub fn is_problem(&self) -> bool {
        matches!(
            self,
            Self::Failed { .. }
                | Self::ExportFailed { .. }
                | Self::NotConnected { .. }
                | Self::ReadOnlyBlocked
        )
    }

    /// 문장 하나일 때의 상태 줄 문구.
    fn plain_text(&self, columns: usize) -> String {
        match self {
            Self::Idle => tr!("결과 없음", "No results").to_owned(),
            Self::NothingToRun => {
                tr!("실행할 문장이 없습니다", "There is no statement to run").to_owned()
            }
            Self::NotConnected { connection: None } => {
                tr!("먼저 연결하세요", "Connect first").to_owned()
            }
            Self::NotConnected {
                connection: Some(name),
            } => tr_format!(
                "\"{name}\"에 연결되어 있지 않습니다. 먼저 연결하세요",
                "Not connected to \"{name}\". Connect first"
            ),
            Self::ReadOnlyBlocked => tr!(
                "읽기 전용 연결입니다. 쓰려면 연결 편집에서 읽기 전용을 끄세요",
                "This connection is read-only. To write, turn off read-only when you edit the \
                     connection"
            )
            .to_owned(),
            Self::Running { .. } => tr!("실행 중…", "Running…").to_owned(),
            Self::Streaming {
                received,
                fetching,
                fully_read,
                ..
            } => streaming_text(*received, *fetching, *fully_read),
            Self::AwaitingNext { received, .. } => {
                let rows_en = rows_en(*received);
                tr_format!(
                    "{}행 받음. 문장의 나머지를 실행 중…",
                    "{} {rows_en} fetched. Running the rest of the statement…",
                    with_commas(*received)
                )
            }
            Self::IdleClosed { received, how } => idle_closed_text(*received, *how),
            Self::Closed { received } => {
                let rows_en = rows_en(*received);
                tr_format!(
                    "결과를 닫았습니다({}행만 보입니다)",
                    "The result was closed (showing only {} {rows_en})",
                    with_commas(*received)
                )
            }
            Self::Done { rows } => size_text(*rows, columns),
            Self::CommandDone {
                rows_affected,
                outcome,
            } => command_text(*rows_affected, *outcome),
            Self::Cancelling { .. } => tr!("취소 중…", "Canceling…").to_owned(),
            Self::Cancelled { received } => {
                let rows_en = rows_en(*received);
                tr_format!(
                    "취소됨({}행 받음)",
                    "Canceled ({} {rows_en} fetched)",
                    with_commas(*received)
                )
            }
            Self::Failed { message, position } => failed_text(message, *position),
            Self::Exporting {
                written, format, ..
            }
            | Self::ExportFinishing {
                written, format, ..
            } => {
                let (to, rows_en) = (format.with_ro(), rows_en(*written));
                tr_format!(
                    "{to} 내보내는 중… {}행",
                    "Exporting to {to}… {} {rows_en}",
                    with_commas(*written)
                )
            }
            Self::Exported {
                shown,
                written,
                file,
            } => exported_text(*shown, *written, *file),
            Self::ExportFailed {
                message,
                rest: RestRows::Closed,
                format,
                ..
            } => tr_format!(
                "{} 쓰지 못했습니다: {message}. 결과를 닫았습니다",
                "Could not write the {} file: {message}. The result was closed",
                format.with_object()
            ),
            Self::ExportFailed {
                message,
                rest: RestRows::AllReceived,
                format,
                ..
            } => export_failed_text(message, *format),
        }
    }
}

/// 실패한 문장의 상태 줄. 서버가 자리를 알려 줬으면 함께 보인다.
fn failed_text(message: &str, position: Option<u32>) -> String {
    match position {
        Some(position) => tr_format!(
            "오류: {message} ({position}번째 글자)",
            "Error: {message} (at character {position})"
        ),
        None => tr_format!("오류: {message}", "Error: {message}"),
    }
}

/// 받는 중이거나 더 받을 수 있는 결과의 상태 줄.
fn streaming_text(received: usize, fetching: bool, fully_read: bool) -> String {
    let (rows, rows_en) = (with_commas(received), rows_en(received));
    if fetching {
        tr_format!("{rows}행 받는 중…", "Fetching… {rows} {rows_en}")
    } else if fully_read {
        tr_format!(
            "{rows}행 받음(더 있음)",
            "{rows} {rows_en} fetched (more available)"
        )
    } else {
        tr_format!(
            "{rows}행 받음(더 있음, {IDLE_CLOSE_MINUTES}분 동안 더 받지 않으면 닫습니다)",
            "{rows} {rows_en} fetched (more available, closes after {IDLE_CLOSE_MINUTES} min \
             without fetching)"
        )
    }
}

/// 한동안 더 받지 않아 닫은 결과의 상태 줄.
fn idle_closed_text(received: usize, how: CloseHow) -> String {
    let (rows, rows_en) = (with_commas(received), rows_en(received));
    match how {
        CloseHow::Cancel => tr_format!(
            "{IDLE_CLOSE_MINUTES}분 동안 더 받지 않아 결과를 취소하고 닫았습니다({rows}행만 \
             보입니다)",
            "The result was canceled and closed after {IDLE_CLOSE_MINUTES} min without fetching \
             (showing only {rows} {rows_en})"
        ),
        CloseHow::Drain => tr_format!(
            "{IDLE_CLOSE_MINUTES}분 동안 더 받지 않아 결과를 닫았습니다. 쓰기나 트랜잭션을 잃지 \
             않도록 취소하지 않고 남은 행을 받아서 버립니다({rows}행만 보입니다)",
            "The result was closed after {IDLE_CLOSE_MINUTES} min without fetching. The remaining \
             rows are fetched and discarded instead of canceled, so writes and the transaction \
             are not lost (showing only {rows} {rows_en})"
        ),
    }
}

/// 실행 에러를 화면에 보일 문장으로 바꾼다. `_` 갈래를 두지 않아 에러 종류가 늘면 여기서 컴파일
/// 에러가 난다.
pub fn query_error_text(err: &QueryError) -> String {
    match err {
        QueryError::Server(server) => server.to_string(),
        // 터널이 끊긴 것이면 그 까닭을 보인다(`tunnel::explain_lost`가 바꿔 담는다).
        // 서버가 끊으며 까닭을 보냈으면(PostgreSQL FATAL 등) 붙인다.
        QueryError::ConnectionLost(cause) => match cause.downcast_ref::<SshFailure>() {
            Some(lost) => tr_format!("{lost}. 다시 연결하세요", "{lost}. Reconnect"),
            None => match err.lost_reason() {
                Some(reason) => tr_format!(
                    "연결이 끊겼습니다(서버: {reason}). 다시 연결하세요",
                    "The connection was lost (server: {reason}). Reconnect"
                ),
                None => tr!(
                    "연결이 끊겼습니다. 다시 연결하세요",
                    "The connection was lost. Reconnect"
                )
                .to_owned(),
            },
        },
        QueryError::ParametersUnsupported { .. } => tr!(
            "값을 넣지 않은 매개변수($1 등)가 있어 실행할 수 없습니다",
            "The SQL cannot be run because a parameter (such as $1) has no value"
        )
        .to_owned(),
        QueryError::Decode { column, source } => {
            tr_format!(
                "열 \"{column}\"의 값을 해석하지 못했습니다: {source}",
                "Could not decode the value of column \"{column}\": {source}"
            )
        }
        QueryError::ClientCopy(copy) => match copy {
            ClientCopy::FromStdin => {
                tr!(
                    "COPY … FROM STDIN은 이 앱에서 쓸 수 없습니다. 서버 파일 경로를 쓰세요",
                    "COPY … FROM STDIN is not available in this app. Use a file path on the server"
                )
            }
            ClientCopy::ToStdout => {
                tr!(
                    "COPY … TO STDOUT은 이 연결에서 쓸 수 없습니다. SELECT로 조회하세요",
                    "COPY … TO STDOUT is not available on this connection. Use SELECT instead"
                )
            }
            ClientCopy::BinaryToStdout => {
                tr!(
                    "binary 형식은 텍스트로 표시할 수 없습니다. text나 csv 형식으로 COPY하세요",
                    "The binary format cannot be shown as text. Use the text or csv format with \
                     COPY"
                )
            }
            ClientCopy::OtherEncodingToStdout => {
                tr!(
                    "UTF8이 아닌 ENCODING의 COPY 결과는 텍스트로 표시할 수 없습니다. ENCODING을 \
                     빼고 COPY하세요",
                    "COPY output with an ENCODING other than UTF8 cannot be shown as text. Use \
                     COPY without ENCODING"
                )
            }
        }
        .to_owned(),
        QueryError::Unexpected(_) => tr!(
            "드라이버가 처리하지 못한 SQL입니다",
            "The driver could not handle this SQL"
        )
        .to_owned(),
        QueryError::Cancelled => tr!("취소됨", "Canceled").to_owned(),
    }
}

fn error_position(err: &QueryError) -> Option<u32> {
    match err {
        QueryError::Server(server) => server.position,
        QueryError::Cancelled
        | QueryError::ConnectionLost(_)
        | QueryError::ParametersUnsupported { .. }
        | QueryError::Decode { .. }
        | QueryError::ClientCopy(_)
        | QueryError::Unexpected(_) => None,
    }
}

/// PostgreSQL 서버가 알려 준 에러 위치(1부터 센 글자)를 에디터 위치(0부터 센 줄, 글자)로 바꾼다.
/// 바이트가 아니라 글자로 센다. 위치가 글자 수 + 1이면 입력 끝(`SELECT * FROM`처럼 문장이 덜 끝난
/// 문법 에러)이라 마지막 글자 뒤를 돌려준다. 그보다 크면 `None`이다.
pub fn line_col(sql: &str, position: u32) -> Option<(u32, u32)> {
    let index = usize::try_from(position).ok()?.checked_sub(1)?;
    let mut line = 0_u32;
    let mut column = 0_u32;
    let mut count = 0;
    for (ix, ch) in sql.chars().enumerate() {
        if ix == index {
            return Some((line, column));
        }
        if ch == '\n' {
            line += 1;
            column = 0;
        } else {
            column += 1;
        }
        count = ix + 1;
    }
    (index == count).then_some((line, column))
}

/// 셀 편집(#71): 고칠 대상을 트리 연결로 판별하는 중이다.
pub const EDIT_CHECKING_TEXT: Text = Text::new(
    "편집할 수 있는지 확인하는 중…",
    "Checking whether this can be edited…",
);
/// 고정 탭이나 앞 문장의 탭에서 고치려 했다.
pub const EDIT_LAST_RESULT_TEXT: Text = Text::new(
    "마지막 문장의 결과만 편집할 수 있습니다",
    "Only the result of the last statement can be edited",
);
/// 식·집계처럼 테이블 열이 아닌 결과 열이다.
pub const EDIT_NOT_TABLE_COLUMN_TEXT: Text = Text::new(
    "테이블 열이 아니라 편집할 수 없습니다",
    "This is not a table column, so it cannot be edited",
);
/// 줄바꿈이 든 값은 한 줄 입력란에서 고치지 않는다.
pub const EDIT_MULTILINE_TEXT: Text = Text::new(
    "여러 줄 값은 값 패널에서 편집하세요",
    "Edit values with line breaks in the value panel",
);
/// 긴 값([`crate::cell_edit::CELL_EDITOR_MAX_BYTES`] 넘음)은 한 줄 입력란에서 고치지 않는다.
pub const EDIT_LONG_TEXT: Text = Text::new(
    "4 KiB를 넘는 긴 값은 값 패널에서 편집하세요",
    "Edit values over 4 KiB in the value panel",
);
/// 값 패널에서 적용하지 않은 글이 있는데 다른 셀을 골랐거나 셀 값이 바뀌었다.
pub const EDIT_PANEL_DROPPED_TEXT: Text = Text::new(
    "값 패널에서 적용하지 않은 내용을 버렸습니다",
    "Text that was not applied in the value panel was discarded",
);
/// 지울 표시를 한 행의 칸을 고치려 했다.
pub const EDIT_DELETED_ROW_TEXT: Text = Text::new(
    "지울 행입니다. 지우기를 취소한 뒤 편집하세요",
    "This row is marked for deletion. Undo the deletion before you edit it",
);
/// 변경 건수 한도([`crate::cell_edit::SAVE_LIMIT`])에 닿았다.
pub const EDIT_LIMIT_TEXT: Text = Text::new(
    "변경은 한 번에 1,000건까지 저장합니다. 먼저 저장하거나 되돌리세요",
    "You can save up to 1,000 changes at a time. Save or discard them first",
);
pub const EDIT_READ_ONLY_TEXT: Text = Text::new(
    "읽기 전용 연결이라 편집할 수 없습니다",
    "This connection is read-only, so the result cannot be edited",
);
pub const EDIT_NOT_CONNECTED_TEXT: Text = Text::new(
    "연결되어 있지 않아 편집할 수 없습니다",
    "Not connected, so the result cannot be edited",
);
pub const EDIT_NO_CATALOG_TEXT: Text = Text::new(
    "트리 연결이 없어 편집할 수 있는지 알 수 없습니다",
    "Cannot tell whether this can be edited because there is no tree connection",
);
/// 판별을 기다리던 중 트리 연결(모델)이 사라졌다(연결을 끊거나 지움).
pub const EDIT_CATALOG_CLOSED_TEXT: Text = Text::new(
    "트리 연결이 닫혀 편집할 수 있는지 알 수 없습니다",
    "Cannot tell whether this can be edited because the tree connection is closed",
);

/// 결과 표의 메뉴: 고른 행과 외래 키로 이어진 행을 연다(#158).
pub const LINKED_ROWS_LABEL: Text = Text::new("연결된 행 열기…", "Open related rows…");
/// 테이블이나 결과를 다른 연결의 테이블에 넣는 메뉴 항목(#170).
pub const COPY_TO_LABEL: Text = Text::new("다른 연결로 복사…", "Copy to another connection…");
/// 외래 키를 묻는 중.
pub const LINKED_SEARCHING_TEXT: Text =
    Text::new("외래 키를 확인하는 중입니다…", "Looking up foreign keys…");
/// 셀을 고르지 않고 F4를 눌렀다.
pub const LINKED_PICK_TEXT: Text = Text::new(
    "연결된 행을 열려면 셀을 선택하세요",
    "Select a cell to open related rows",
);
/// 고정한 결과에서 F4를 눌렀다.
pub const LINKED_PINNED_TEXT: Text = Text::new(
    "고정한 결과에서는 연결된 행을 열 수 없습니다",
    "Related rows cannot be opened from a pinned result",
);
/// 식이나 집계처럼 테이블 열에서 오지 않은 셀이다.
pub const NOT_LINKED_COLUMN_TEXT: Text = Text::new(
    "테이블의 열이 아니어서 연결된 행을 찾을 수 없습니다",
    "This is not a table column, so it has no related rows",
);
/// 테이블에 외래 키가 없고 참조하는 테이블도 없다.
pub const NO_FOREIGN_KEY_TEXT: Text = Text::new(
    "이 테이블과 외래 키로 연결된 테이블이 없습니다",
    "No table is connected to this one by a foreign key",
);
pub const LINKED_NOT_CONNECTED_TEXT: Text = Text::new(
    "연결되어 있지 않아 연결된 행을 찾을 수 없습니다",
    "Not connected, so related rows cannot be found",
);
/// 트리 연결이 없거나 답을 기다리던 중 사라졌다.
pub const LINKED_NO_CATALOG_TEXT: Text = Text::new(
    "트리 연결이 없어 연결된 행을 찾을 수 없습니다",
    "Cannot find related rows because there is no tree connection",
);

/// 외래 키를 읽지 못했다.
pub fn linked_failed_text(message: &str) -> String {
    tr_format!(
        "연결된 행을 찾지 못했습니다: {message}",
        "Could not find related rows: {message}"
    )
}

/// 고칠 대상을 판별하지 못했다. 다음에 고칠 때 다시 묻는다.
pub fn edit_target_failed_text(message: &str) -> String {
    tr_format!(
        "편집할 수 있는지 알 수 없습니다: {message}",
        "Cannot tell whether this can be edited: {message}"
    )
}

/// 변경 줄의 저장하지 않은 변경 건수.
pub fn edit_count_text(count: usize) -> String {
    let changes_en = plural(count, "change", "changes");
    tr_format!("변경 {}건", "{} {changes_en}", with_commas(count))
}

/// 변경을 저장하는 동안 고치거나 다시 실행하려 했다.
pub const EDIT_SAVING_TEXT: Text = Text::new("변경을 저장하는 중입니다", "Changes are being saved");
/// 다음 묶음을 받는 중에 행을 더하려 했다(#104). 새 행은 받은 행 뒤라, 그 묶음이 오면 새 행이 밀려 고른 칸이 다른
/// 행을 가리킨다.
pub const EDIT_FETCHING_TEXT: Text = Text::new(
    "받는 중인 행을 다 받은 뒤 행을 추가하세요",
    "Add a row after the rows being fetched arrive",
);
/// 복제할 행을 고르지 않았다(#157).
pub const DUPLICATE_PICK_TEXT: Text =
    Text::new("복제할 행을 선택하세요", "Select a row to duplicate");
/// 붙여넣을 자리를 고르지 않았다(#157).
pub const PASTE_PICK_TEXT: Text =
    Text::new("붙여넣을 셀을 선택하세요", "Select the cell to paste into");
/// 클립보드에 글이 없다(#157).
pub const PASTE_NOTHING_TEXT: Text = Text::new(
    "클립보드에 붙여넣을 텍스트가 없습니다",
    "There is no text on the clipboard to paste",
);
/// 붙여넣을 표의 열이 고른 자리부터 남은 열보다 많다(#157).
pub const PASTE_COLUMNS_TEXT: Text = Text::new(
    "복사한 열이 선택한 셀부터 남은 열보다 많아 붙여넣지 않았습니다",
    "Nothing was pasted because the copied cells have more columns than are left from the \
     selected cell",
);
/// 받은 행에서 시작해 붙여넣을 행이 모자란다(#157). 새 행으로 넘치게 하면 아직 받지 않은 행을 겹쳐 넣을 수 있다.
pub const PASTE_ROWS_TEXT: Text = Text::new(
    "복사한 행이 선택한 셀부터 남은 행보다 많아 붙여넣지 않았습니다. 새 행으로 넣으려면 행을 추가한 뒤 그 행에 \
     붙여넣으세요",
    "Nothing was pasted because the copied cells have more rows than are left from the selected \
     cell. To insert new rows, add a row and paste into it",
);

/// 셀 `cells`개에 붙여넣었다(#157).
pub fn pasted_text(cells: usize) -> String {
    let (count, cells_en) = (with_commas(cells), plural(cells, "cell", "cells"));
    tr_format!(
        "셀 {count}개에 붙여넣었습니다",
        "Pasted into {count} {cells_en}"
    )
}

/// 복제하면서 값을 옮기지 못해 기본값으로 둔 칸이 `cells`개다(#157).
pub fn not_duplicated_text(cells: usize) -> String {
    let (count, cells_en) = (with_commas(cells), plural(cells, "cell was", "cells were"));
    tr_format!(
        "값을 표시하지 못하는 셀 {count}개는 기본값으로 두었습니다",
        "{count} {cells_en} left at the default because the value cannot be shown"
    )
}

/// 정렬·거르기 작업 중에 저장하려 했다. 저장 전 행으로 만든 순서가 반영한 뒤에 걸리면 다른 행이 보인다.
pub const EDIT_SORTING_TEXT: Text = Text::new(
    "정렬·필터가 끝난 뒤 저장하세요",
    "Save after sorting or filtering finishes",
);
/// 이 탭이 연결에서 일하는 중(실행, 취소, 내보내기)에 저장하려 했다.
pub const EDIT_RUN_BUSY_TEXT: Text =
    Text::new("실행이 끝난 뒤 저장하세요", "Save after the run finishes");
/// 커밋·롤백이나 커밋 방식 바꾸기의 답을 기다리는 중에 저장하려 했다.
pub const EDIT_COMMAND_BUSY_TEXT: Text = Text::new(
    "커밋·롤백이 끝난 뒤 저장하세요",
    "Save after the commit or rollback finishes",
);
/// 키를 바꾼 행의 새 키가 함께 저장할 다른 행의 원래 키와 같다(#71 최종 검토). 그 행이 그사이 지워졌으면 그 행의
/// 문장이 키를 바꾼 행을 가리킨다.
pub const EDIT_KEY_CLASH_TEXT: Text = Text::new(
    "바꾼 키가 함께 저장할 다른 행의 키와 같아 저장하지 않았습니다. 키를 바꾼 행을 따로 저장하세요",
    "Not saved because a changed key is the same as the key of another row being saved. Save the \
     row with the changed key separately",
);
/// 저장 확인 창이 떠 있는 사이 변경이 바뀌었다.
pub const EDIT_CHANGED_TEXT: Text = Text::new(
    "변경이 달라져 저장하지 않았습니다. 다시 저장하세요",
    "Not saved because the changes are different now. Save again",
);
/// 저장을 취소하는 중이다.
pub const EDIT_SAVE_CANCELLING_TEXT: Text = Text::new("저장을 취소하는 중…", "Canceling the save…");
/// 저장하는 동안 연결이 끊겼다. 저장했는지 알 수 없다.
pub const EDIT_SAVE_LOST_TEXT: Text = Text::new(
    "연결이 끊겨 저장했는지 알 수 없습니다. 다시 연결해 실행하면 DB의 값이 보입니다",
    "The connection was lost, so it is not known whether the changes were saved. Reconnect and \
     run the query to see the values in the database",
);
/// 저장한 변경이 든 트랜잭션이 롤백됐다(롤백 단추, 연결 끊김).
pub const EDIT_SAVED_ROLLED_BACK_TEXT: Text = Text::new(
    "저장한 변경이 든 트랜잭션이 롤백됐습니다. 표의 값이 DB와 다를 수 있습니다",
    "The transaction with the saved changes was rolled back. Values in the grid may differ from \
     the database",
);

/// 변경을 저장하는 중이다.
pub fn saving_text(count: usize) -> String {
    let changes_en = plural(count, "change", "changes");
    tr_format!(
        "변경 {}건을 저장하는 중…",
        "Saving {} {changes_en}…",
        with_commas(count)
    )
}

/// 다른 곳에서 바뀐 행(#121)을 지금 값으로 바꾼 뒤의 알림. `missing`은 찾지 못해 변경을 버린 행 수, `left`는 남은
/// 변경 건수다.
pub fn settled_text(missing: usize, left: usize) -> String {
    let gone = if missing == 0 {
        String::new()
    } else {
        tr_format!(
            "찾지 못한 행 {}개의 변경은 버렸습니다. ",
            "Changes to rows that were not found were discarded ({}). ",
            with_commas(missing)
        )
    };
    if left == 0 {
        tr_format!(
            "{gone}저장할 변경이 없습니다",
            "{gone}There are no changes to save"
        )
    } else {
        tr_format!(
            "{gone}저장하지 않은 변경이 {}건 남았습니다",
            "{gone}Unsaved changes left: {}",
            with_commas(left)
        )
    }
}

/// 세 자리마다 쉼표를 넣는다: 100000 → "100,000".
pub fn with_commas(n: usize) -> String {
    group_digits(&n.to_string())
}

pub fn with_commas_u64(n: u64) -> String {
    group_digits(&n.to_string())
}

/// 수의 글에서 정수 부분에 세 자리마다 쉼표를 넣는다: `-1234.50` → `-1,234.50`. 수가 아니거나 지수가 든 글은 그대로다.
pub fn group_number(text: &str) -> String {
    let (sign, digits) = text
        .strip_prefix('-')
        .map_or(("", text), |rest| ("-", rest));
    let (whole, fraction) = digits.split_at(digits.find('.').unwrap_or(digits.len()));
    let all_digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || !all_digits(whole) || !all_digits(fraction.trim_start_matches('.')) {
        return text.to_owned();
    }
    format!("{sign}{}{fraction}", group_digits(whole))
}

fn group_digits(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dadb_core::{
        ColumnInfo, ColumnKind, CommandOutcome, Language, QueryError, ResultChunk, ServerClosed,
        ServerError, SshFailure, Value, with_language,
    };

    use super::{
        QueryState, cancel_report_text, group_number, line_col, query_error_text, with_commas,
    };
    use crate::cancel_gate::CancelReport;
    use crate::run_guard::CloseHow;
    use crate::session::{RunId, SessionEvent};

    use dadb_core::ClientCopy;

    use std::time::Duration;

    use super::{Elapsed, Progress, elapsed_text, load_more_threshold, waiting_text};

    const ONE: Progress = Progress::ONE;
    const UNKNOWN: Elapsed = Elapsed::Unknown;

    const RUN: RunId = RunId(7);
    const OLD: RunId = RunId(6);

    fn chunk(rows: usize) -> ResultChunk {
        ResultChunk::new(1, vec![Value::Int(1); rows]).unwrap()
    }

    fn columns() -> SessionEvent {
        SessionEvent::Columns {
            run: RUN,
            columns: Arc::from([ColumnInfo::new("a", "int4", ColumnKind::Int)]),
        }
    }

    fn server_error(position: Option<u32>) -> QueryError {
        QueryError::Server(ServerError {
            sqlstate: "42601".into(),
            message: "syntax error at or near \"fake\"".into(),
            detail: None,
            hint: None,
            position,
            native_code: None,
        })
    }

    fn streaming(received: usize) -> QueryState {
        QueryState::Running { run: RUN }
            .on_event(&columns())
            .on_event(&SessionEvent::Chunk {
                run: RUN,
                chunk: chunk(received),
                fully_read: false,
            })
    }

    #[test]
    fn running_then_columns_and_chunk_is_streaming() {
        let after_columns = QueryState::Running { run: RUN }.on_event(&columns());
        assert_eq!(
            after_columns,
            QueryState::Streaming {
                run: RUN,
                received: 0,
                more: true,
                fetching: true,
                fully_read: false,
            }
        );

        assert_eq!(
            streaming(1_000),
            QueryState::Streaming {
                run: RUN,
                received: 1_000,
                more: true,
                fetching: false,
                fully_read: false,
            }
        );
    }

    /// 드라이버가 남은 행을 다 받아 둔 결과는 쉬어도 닫지 않으므로 5분 글이 없다(28-8).
    #[test]
    fn fully_read_streaming_has_no_idle_close_text() {
        let open = QueryState::Running { run: RUN }
            .on_event(&columns())
            .on_event(&SessionEvent::Chunk {
                run: RUN,
                chunk: chunk(1_000),
                fully_read: true,
            });

        assert_eq!(open.status_text(1, ONE, UNKNOWN), "1,000행 받음(더 있음)");
        assert!(open.wants_more());
        assert_eq!(
            open.fetch_requested().on_event(&SessionEvent::Chunk {
                run: RUN,
                chunk: chunk(1_000),
                fully_read: false,
            }),
            QueryState::Streaming {
                run: RUN,
                received: 2_000,
                more: true,
                fetching: false,
                fully_read: false,
            }
        );
    }

    #[test]
    fn cancel_report_text_says_how_long_or_why() {
        assert_eq!(
            cancel_report_text(&CancelReport::Slow(Duration::from_millis(4_250))),
            "취소 요청에 4.2초 걸렸습니다"
        );
        assert_eq!(
            cancel_report_text(&CancelReport::Failed("서버에 닿지 못했습니다".to_owned())),
            "취소 요청이 실패했습니다: 서버에 닿지 못했습니다"
        );
    }

    #[test]
    fn end_is_done_with_row_count() {
        let done = streaming(1_000).on_event(&SessionEvent::End { run: RUN });

        assert_eq!(done, QueryState::Done { rows: 1_000 });
    }

    #[test]
    fn command_is_command_done() {
        for outcome in [
            CommandOutcome::Done,
            CommandOutcome::CommitRolledBack,
            CommandOutcome::CommitLeftOpen,
        ] {
            let done = QueryState::Running { run: RUN }.on_event(&SessionEvent::Command {
                run: RUN,
                rows_affected: Some(3),
                outcome,
            });

            assert_eq!(
                done,
                QueryState::CommandDone {
                    rows_affected: Some(3),
                    outcome
                }
            );
        }
    }

    #[test]
    fn failed_keeps_message_and_position() {
        let failed = QueryState::Running { run: RUN }.on_event(&SessionEvent::Failed {
            run: RUN,
            error: server_error(Some(6)),
        });

        assert_eq!(
            failed,
            QueryState::Failed {
                message: "syntax error at or near \"fake\" (SQLSTATE 42601)".into(),
                position: Some(6)
            }
        );
    }

    #[test]
    fn events_of_old_run_are_ignored() {
        let running = QueryState::Running { run: RUN };

        for event in [
            SessionEvent::End { run: OLD },
            SessionEvent::Closed { run: OLD },
            SessionEvent::Command {
                run: OLD,
                rows_affected: None,
                outcome: CommandOutcome::Done,
            },
            SessionEvent::Failed {
                run: OLD,
                error: QueryError::Cancelled,
            },
        ] {
            assert_eq!(running.clone().on_event(&event), running, "{event:?}");
        }
    }

    #[test]
    fn fetch_requested_blocks_wants_more_until_chunk() {
        let idle = streaming(1_000);
        assert!(idle.wants_more());

        let fetching = idle.fetch_requested();
        assert!(!fetching.wants_more());

        let next = fetching.on_event(&SessionEvent::Chunk {
            run: RUN,
            chunk: chunk(1_000),
            fully_read: false,
        });
        assert!(next.wants_more());
        assert!(!QueryState::Done { rows: 1 }.wants_more());
    }

    /// 시킨 일이 되지 않은 상태만 문제로 보인다. 사용자가 취소했거나 오래 쉬어 닫은 결과는 문제가 아니다(#146).
    #[test]
    fn only_refused_or_failed_is_a_problem() {
        let problems = [
            QueryState::Failed {
                message: "없는 열".to_owned(),
                position: None,
            },
            QueryState::NotConnected { connection: None },
            QueryState::ReadOnlyBlocked,
        ];
        let normal = [
            QueryState::Idle,
            QueryState::NothingToRun,
            QueryState::Running { run: RUN },
            streaming(1_000),
            QueryState::Done { rows: 0 },
            QueryState::Cancelled { received: 10 },
            QueryState::Closed { received: 10 },
        ];

        assert!(problems.iter().all(QueryState::is_problem));
        assert!(!normal.iter().any(QueryState::is_problem));
    }

    #[test]
    fn status_texts() {
        assert_eq!(QueryState::Idle.status_text(0, ONE, UNKNOWN), "결과 없음");
        assert_eq!(
            QueryState::Running { run: RUN }.status_text(0, ONE, UNKNOWN),
            "실행 중…"
        );
        assert_eq!(
            streaming(1_000).status_text(20, ONE, UNKNOWN),
            "1,000행 받음(더 있음, 5분 동안 더 받지 않으면 닫습니다)"
        );
        assert_eq!(
            streaming(1_000)
                .fetch_requested()
                .status_text(20, ONE, UNKNOWN),
            "1,000행 받는 중…"
        );
        assert_eq!(
            QueryState::Done { rows: 100_000 }.status_text(20, ONE, UNKNOWN),
            "100,000행 × 20열"
        );
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: Some(3),
                outcome: CommandOutcome::Done
            }
            .status_text(0, ONE, UNKNOWN),
            "완료: 영향받은 행 3"
        );
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: None,
                outcome: CommandOutcome::Done
            }
            .status_text(0, ONE, UNKNOWN),
            "완료"
        );
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: Some(0),
                outcome: CommandOutcome::CommitRolledBack
            }
            .status_text(0, ONE, UNKNOWN),
            "커밋하지 못하고 롤백했습니다(트랜잭션이 실패 상태였습니다)"
        );
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: None,
                outcome: CommandOutcome::CommitLeftOpen
            }
            .status_text(0, ONE, UNKNOWN),
            "아직 커밋되지 않았습니다(겹쳐 연 트랜잭션의 안쪽만 닫혔습니다). 한 번 더 커밋하세요"
        );
        assert_eq!(
            QueryState::Failed {
                message: "문법 오류".into(),
                position: Some(6)
            }
            .status_text(0, ONE, UNKNOWN),
            "오류: 문법 오류 (6번째 글자)"
        );
        assert_eq!(
            QueryState::NotConnected { connection: None }.status_text(0, ONE, UNKNOWN),
            "먼저 연결하세요"
        );
        assert_eq!(
            QueryState::NotConnected {
                connection: Some("로컬 PG".into())
            }
            .status_text(0, ONE, UNKNOWN),
            "\"로컬 PG\"에 연결되어 있지 않습니다. 먼저 연결하세요"
        );
    }

    /// 영어는 하나와 여럿을 가르고, 끼워 넣는 시간과 오류까지 영어로 나온다.
    #[test]
    fn status_texts_in_english() {
        let text = |state: &QueryState, columns, elapsed| {
            with_language(Language::English, || {
                state.status_text(columns, ONE, elapsed)
            })
        };
        let done = |rows| QueryState::Done { rows };
        assert_eq!(text(&done(1), 1, UNKNOWN), "1 row × 1 column");
        assert_eq!(text(&done(2), 20, UNKNOWN), "2 rows × 20 columns");
        assert_eq!(text(&done(0), 1, UNKNOWN), "0 rows × 1 column");
        assert_eq!(
            text(&streaming(1), 1, UNKNOWN),
            "1 row fetched (more available, closes after 5 min without fetching)"
        );
        assert_eq!(
            text(&streaming(1_000).fetch_requested(), 1, UNKNOWN),
            "Fetching… 1,000 rows"
        );
        assert_eq!(
            text(
                &QueryState::CommandDone {
                    rows_affected: Some(1),
                    outcome: CommandOutcome::Done
                },
                0,
                UNKNOWN
            ),
            "Done. Rows affected: 1"
        );
        let running = QueryState::Running { run: RUN };
        assert_eq!(text(&running, 0, UNKNOWN), "Running…");
        let canceled = QueryState::Cancelled { received: 1 };
        assert_eq!(text(&canceled, 1, UNKNOWN), "Canceled (1 row fetched)");
        // 오류 글은 이벤트를 받을 때 만든다.
        let lost = with_language(Language::English, || {
            QueryState::Running { run: RUN }
                .on_event(&SessionEvent::Failed {
                    run: RUN,
                    error: QueryError::ConnectionLost("reset".into()),
                })
                .status_text(0, ONE, Elapsed::Took(Duration::from_millis(1_239)))
        });
        assert_eq!(lost, "Error: The connection was lost. Reconnect · 1.23 s");
    }

    #[test]
    fn elapsed_text_units() {
        let ms = Duration::from_millis;
        assert_eq!(elapsed_text(ms(0)), "0 ms");
        assert_eq!(elapsed_text(ms(35)), "35 ms");
        assert_eq!(elapsed_text(ms(999)), "999 ms");
        assert_eq!(elapsed_text(ms(1_000)), "1.00초");
        assert_eq!(elapsed_text(ms(1_239)), "1.23초");
        assert_eq!(elapsed_text(ms(59_999)), "59.99초");
        assert_eq!(elapsed_text(ms(60_000)), "1분 0초");
        assert_eq!(elapsed_text(ms(63_500)), "1분 3초");
        assert_eq!(elapsed_text(ms(3_725_000)), "62분 5초");
    }

    #[test]
    fn waiting_text_units() {
        let ms = Duration::from_millis;
        assert_eq!(waiting_text(ms(500)), "실행 중…");
        assert_eq!(waiting_text(ms(3_900)), "실행 중… 3초");
        assert_eq!(waiting_text(ms(65_000)), "실행 중… 1분 5초");
    }

    #[test]
    fn status_with_timing() {
        let took = Elapsed::Took(Duration::from_millis(35));
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: Some(3),
                outcome: CommandOutcome::Done
            }
            .status_text(0, ONE, took),
            "완료: 영향받은 행 3 · 35 ms"
        );
        assert_eq!(
            QueryState::CommandDone {
                rows_affected: Some(0),
                outcome: CommandOutcome::CommitRolledBack
            }
            .status_text(0, Progress { index: 0, count: 3 }, took),
            "문장 1/3에서 멈춤: 커밋하지 못하고 롤백했습니다(트랜잭션이 실패 상태였습니다) · 35 ms"
        );
        assert_eq!(
            QueryState::Running { run: RUN }.status_text(
                0,
                ONE,
                Elapsed::Waiting(Duration::from_secs(3))
            ),
            "실행 중… 3초"
        );
        assert_eq!(
            QueryState::Running { run: RUN }.status_text(
                0,
                Progress { index: 1, count: 5 },
                Elapsed::Waiting(Duration::from_secs(3))
            ),
            "문장 2/5 실행 중… 3초"
        );
        assert_eq!(
            QueryState::IdleClosed {
                received: 1_000,
                how: CloseHow::Cancel
            }
            .status_text(20, ONE, took),
            "5분 동안 더 받지 않아 결과를 취소하고 닫았습니다(1,000행만 보입니다)"
        );
        // 취소하지 않고 받아서 버린 까닭을 알린다(54-2).
        assert_eq!(
            QueryState::IdleClosed {
                received: 1_000,
                how: CloseHow::Drain
            }
            .status_text(20, ONE, took),
            "5분 동안 더 받지 않아 결과를 닫았습니다. 쓰기나 트랜잭션을 잃지 않도록 취소하지 않고 \
             남은 행을 받아서 버립니다(1,000행만 보입니다)"
        );
    }

    #[test]
    fn idle_close_ends_streaming() {
        let closed = streaming(1_000).on_event(&SessionEvent::IdleClosed {
            run: RUN,
            how: CloseHow::Drain,
        });

        assert_eq!(
            closed,
            QueryState::IdleClosed {
                received: 1_000,
                how: CloseHow::Drain
            }
        );
        assert_eq!(closed.active_run(), None);
        assert!(!closed.can_cancel());
    }

    #[test]
    fn load_more_threshold_follows_last_chunk() {
        assert_eq!(load_more_threshold(1_000), 500);
        assert_eq!(load_more_threshold(40), 20);
        assert_eq!(load_more_threshold(1), 1);
        assert_eq!(load_more_threshold(0), 1);
    }

    #[test]
    fn batch_status_texts() {
        let at = |index, count| Progress { index, count };

        assert_eq!(
            QueryState::Running { run: RUN }.status_text(20, at(1, 5), UNKNOWN),
            "문장 2/5 실행 중…"
        );
        assert_eq!(
            QueryState::Done { rows: 10 }.status_text(20, at(4, 5), UNKNOWN),
            "문장 5개 실행 · 10행 × 20열"
        );
        assert_eq!(
            QueryState::Failed {
                message: "x".into(),
                position: None
            }
            .status_text(20, at(2, 5), UNKNOWN),
            "문장 3/5에서 실패(앞 2개는 실행됨): x"
        );
        assert_eq!(
            QueryState::Failed {
                message: "x".into(),
                position: None
            }
            .status_text(20, at(0, 5), UNKNOWN),
            "오류: x"
        );
        assert_eq!(
            QueryState::Done { rows: 10 }.status_text(20, at(0, 1), UNKNOWN),
            "10행 × 20열"
        );
        let rolled_back = QueryState::CommandDone {
            rows_affected: Some(0),
            outcome: CommandOutcome::CommitRolledBack,
        };
        assert_eq!(
            rolled_back.status_text(0, at(0, 5), UNKNOWN),
            "문장 1/5에서 멈춤: 커밋하지 못하고 롤백했습니다(트랜잭션이 실패 상태였습니다)"
        );
        assert_eq!(
            rolled_back.status_text(0, at(2, 5), UNKNOWN),
            "문장 3/5에서 멈춤(앞 2개는 실행됨): 커밋하지 못하고 롤백했습니다(트랜잭션이 실패 \
             상태였습니다)"
        );
        assert_eq!(
            rolled_back.status_text(0, at(4, 5), UNKNOWN),
            "문장 5개 실행 · 커밋하지 못하고 롤백했습니다(트랜잭션이 실패 상태였습니다)"
        );
        assert_eq!(
            QueryState::NothingToRun.status_text(0, ONE, UNKNOWN),
            "실행할 문장이 없습니다"
        );
        assert_eq!(
            QueryState::Cancelled { received: 0 }.status_text(0, at(2, 5), UNKNOWN),
            "문장 3/5에서 취소됨(앞 2개는 실행됨)"
        );
        assert_eq!(
            QueryState::Cancelled { received: 1_000 }.status_text(20, at(4, 5), UNKNOWN),
            "문장 5/5에서 취소됨(앞 4개는 실행됨, 1,000행 받음)"
        );
        assert_eq!(
            QueryState::Cancelled { received: 0 }.status_text(0, at(0, 5), UNKNOWN),
            "취소됨(0행 받음)"
        );
    }

    /// 저장 알림(#71)은 실패한 까닭과 되돌린 결과를 함께 말한다.
    #[test]
    fn new_row_notes_follow_save_text() {
        let saved = || "변경 2건을 저장했습니다".to_owned();
        assert_eq!(super::with_new_row_notes(saved(), 0, false), saved());
        assert_eq!(
            super::with_new_row_notes(saved(), 1, true),
            "변경 2건을 저장했습니다. 새 행 1개는 다시 읽지 못해 표에 넣지 않았습니다(다시 \
             실행하면 보입니다). 새 행의 식 열은 NULL로 두었습니다(다시 실행하면 보입니다)"
        );
    }

    #[test]
    fn rows_changed_counts_removed_and_added() {
        assert_eq!(
            QueryState::Done { rows: 5 }.rows_changed(2, 3),
            QueryState::Done { rows: 6 }
        );
        assert_eq!(
            QueryState::Closed { received: 1 }.rows_changed(2, 1),
            QueryState::Closed { received: 1 }
        );
    }

    #[test]
    fn save_texts() {
        use crate::session::{SaveError, SaveFailure, SaveOutcome, Saved, Undo};
        let failed =
            |failure, undo| super::save_text(&Err(Box::new(SaveError { failure, undo })), 3);
        let ok = |outcome| {
            Ok(Saved {
                outcome,
                rows: Vec::new(),
            })
        };
        assert_eq!(
            super::save_text(&ok(SaveOutcome::Committed), 3),
            "변경 3건을 저장했습니다"
        );
        assert_eq!(
            super::save_text(&ok(SaveOutcome::InTransaction), 1),
            "변경 1건을 저장했습니다. 커밋하거나 롤백할 때까지 트랜잭션에 남습니다"
        );
        let cases = [
            (
                failed(SaveFailure::TransactionFailed, Undo::Nothing),
                "트랜잭션이 실패 상태라 저장하지 않았습니다. 먼저 롤백하세요. 바뀐 것은 없습니다",
            ),
            (
                failed(SaveFailure::Cancelled, Undo::RolledBack),
                "저장을 취소했습니다. 저장하지 않고 되돌렸습니다",
            ),
            (
                failed(SaveFailure::Wrap(server_error(None)), Undo::Nothing),
                "트랜잭션을 열지 못해 저장하지 않았습니다: syntax error at or near \"fake\" \
                 (SQLSTATE 42601). 바뀐 것은 없습니다",
            ),
            (
                failed(
                    SaveFailure::Statement {
                        index: 1,
                        error: server_error(None),
                    },
                    Undo::ToSavepoint,
                ),
                "2번째 문장이 실패했습니다: syntax error at or near \"fake\" (SQLSTATE 42601). \
                 이번 저장만 되돌렸습니다. 앞서 연 트랜잭션은 그대로입니다",
            ),
            (
                failed(
                    SaveFailure::RowsAffected {
                        index: 0,
                        rows: Some(0),
                    },
                    Undo::RolledBack,
                ),
                "1번째 문장이 0개 행을 바꿨습니다(1개여야 합니다). 그 행이 바뀌었거나 삭제됐을 수 \
                 있습니다. 저장하지 않고 되돌렸습니다",
            ),
            (
                failed(
                    SaveFailure::RowsAffected {
                        index: 2,
                        rows: None,
                    },
                    Undo::WholeTransaction,
                ),
                "3번째 문장이 알 수 없는 수의 행을 바꿨습니다(1개여야 합니다). 그 행이 바뀌었거나 \
                 삭제됐을 수 있습니다. 트랜잭션 전체가 롤백됐습니다. 이번 저장 앞의 변경도 \
                 되돌려졌습니다",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn save_texts_for_commit_and_returned_rows() {
        use crate::session::{SaveError, SaveFailure, Undo};
        let failed =
            |failure, undo| super::save_text(&Err(Box::new(SaveError { failure, undo })), 3);
        let cases = [
            (
                failed(
                    SaveFailure::Commit(server_error(None)),
                    Undo::Failed(QueryError::ConnectionLost("x".into())),
                ),
                "커밋하지 못했습니다: syntax error at or near \"fake\" (SQLSTATE 42601). 되돌리지 \
                 못했습니다: 연결이 끊겼습니다. 다시 연결하세요. 트랜잭션 상태를 확인하고 \
                 롤백하세요",
            ),
            (
                failed(
                    SaveFailure::NotReturned {
                        index: 1,
                        rows: Some(0),
                    },
                    Undo::RolledBack,
                ),
                "2번째 문장(새 행)이 0개 행을 돌려줬습니다(1개여야 합니다). 트리거나 규칙이 넣을 \
                 행을 바꿨을 수 있습니다. 저장하지 않고 되돌렸습니다",
            ),
            (
                failed(SaveFailure::CommitRolledBack, Undo::RolledBack),
                "커밋하지 못하고 롤백했습니다(트랜잭션이 실패 상태였습니다). 저장하지 않고 \
                 되돌렸습니다",
            ),
            (
                failed(SaveFailure::Wrap(server_error(None)), Undo::LeftFailed),
                "트랜잭션을 열지 못해 저장하지 않았습니다: syntax error at or near \"fake\" \
                 (SQLSTATE 42601). 앞서 연 트랜잭션이 실패 상태가 됐습니다. 롤백해야 다음 문장을 \
                 실행할 수 있습니다",
            ),
            // 커밋을 보낸 뒤 연결이 끊기면 커밋했는지 알 수 없다(#71 최종 검토).
            (
                failed(
                    SaveFailure::Commit(QueryError::ConnectionLost("x".into())),
                    Undo::Failed(QueryError::ConnectionLost("x".into())),
                ),
                super::EDIT_SAVE_LOST_TEXT.get(),
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn query_error_texts() {
        assert_eq!(
            query_error_text(&server_error(None)),
            "syntax error at or near \"fake\" (SQLSTATE 42601)"
        );
        assert_eq!(
            query_error_text(&QueryError::ConnectionLost("x".into())),
            "연결이 끊겼습니다. 다시 연결하세요"
        );
        // 서버가 끊으며 보낸 까닭이 있으면 붙인다(#75, 21-10).
        let closed = ServerClosed {
            message: "terminating connection due to administrator command".into(),
            source: "closed".into(),
        };
        assert_eq!(
            query_error_text(&QueryError::ConnectionLost(Box::new(closed))),
            "연결이 끊겼습니다(서버: terminating connection due to administrator command). 다시 \
             연결하세요"
        );
        let lost = SshFailure::Lost("SSH 터널이 끊겼습니다: 응답이 없습니다".into());
        assert_eq!(
            query_error_text(&QueryError::ConnectionLost(Box::new(lost))),
            "SSH 터널이 끊겼습니다: 응답이 없습니다. 다시 연결하세요"
        );
        assert_eq!(
            query_error_text(&QueryError::Unexpected("x".into())),
            "드라이버가 처리하지 못한 SQL입니다"
        );
        assert_eq!(
            query_error_text(&QueryError::ClientCopy(ClientCopy::FromStdin)),
            "COPY … FROM STDIN은 이 앱에서 쓸 수 없습니다. 서버 파일 경로를 쓰세요"
        );
        assert_eq!(
            query_error_text(&QueryError::ClientCopy(ClientCopy::BinaryToStdout)),
            "binary 형식은 텍스트로 표시할 수 없습니다. text나 csv 형식으로 COPY하세요"
        );
        assert_eq!(
            query_error_text(&QueryError::ClientCopy(ClientCopy::OtherEncodingToStdout)),
            "UTF8이 아닌 ENCODING의 COPY 결과는 텍스트로 표시할 수 없습니다. ENCODING을 빼고 \
             COPY하세요"
        );
        assert_eq!(query_error_text(&QueryError::Cancelled), "취소됨");
        assert_eq!(
            query_error_text(&QueryError::ParametersUnsupported { count: 1 }),
            "값을 넣지 않은 매개변수($1 등)가 있어 실행할 수 없습니다"
        );
        assert_eq!(
            query_error_text(&QueryError::Decode {
                column: "c".into(),
                source: "UTF-8이 아닌 문자열입니다".into(),
            }),
            "열 \"c\"의 값을 해석하지 못했습니다: UTF-8이 아닌 문자열입니다"
        );
    }

    #[test]
    fn cancel_request_moves_to_cancelling() {
        assert_eq!(
            QueryState::Running { run: RUN }.request_cancel(),
            QueryState::Cancelling {
                run: RUN,
                received: 0
            }
        );
        assert_eq!(
            streaming(1_000).request_cancel(),
            QueryState::Cancelling {
                run: RUN,
                received: 1_000
            }
        );
        let cancelling = streaming(1_000).request_cancel();
        assert_eq!(cancelling.clone().request_cancel(), cancelling);
        assert_eq!(
            QueryState::Done { rows: 3 }.request_cancel(),
            QueryState::Done { rows: 3 }
        );
    }

    /// 취소를 보낸 사이에 다음 결과가 열리면(#76) 받은 행은 그 결과부터 센다. 표도 그 결과로 바뀐다.
    #[test]
    fn cancelling_counts_rows_of_the_result_that_opened() {
        let cancelling = QueryState::AwaitingNext {
            run: RUN,
            received: 3,
        }
        .request_cancel();

        let opened = cancelling.on_event(&SessionEvent::Columns {
            run: RUN,
            columns: Arc::from([]),
        });

        assert_eq!(
            opened.on_event(&SessionEvent::Closed { run: RUN }),
            QueryState::Cancelled { received: 0 }
        );
    }

    #[test]
    fn cancelling_keeps_rows_that_arrive_and_ends_cancelled_on_close() {
        let cancelling = streaming(1_000).request_cancel();

        let after_chunk = cancelling.clone().on_event(&SessionEvent::Chunk {
            run: RUN,
            chunk: chunk(1_000),
            fully_read: false,
        });
        assert_eq!(
            after_chunk,
            QueryState::Cancelling {
                run: RUN,
                received: 2_000
            }
        );
        assert_eq!(
            after_chunk.on_event(&SessionEvent::Closed { run: RUN }),
            QueryState::Cancelled { received: 2_000 }
        );
        assert_eq!(
            cancelling.clone().on_event(&SessionEvent::Failed {
                run: RUN,
                error: QueryError::Cancelled
            }),
            QueryState::Cancelled { received: 1_000 }
        );
        assert!(matches!(
            cancelling.on_event(&SessionEvent::Failed {
                run: RUN,
                error: server_error(None)
            }),
            QueryState::Failed { .. }
        ));
    }

    /// 취소를 보냈어도 쿼리가 먼저 끝났으면 정상 결과로 끝난다(수행계획서 3.6절).
    #[test]
    fn cancel_ends_with_result_when_query_finishes_first() {
        let done = QueryState::Running { run: RUN }
            .request_cancel()
            .on_event(&columns())
            .on_event(&SessionEvent::Chunk {
                run: RUN,
                chunk: chunk(10),
                fully_read: false,
            })
            .on_event(&SessionEvent::End { run: RUN });

        assert_eq!(done, QueryState::Done { rows: 10 });
    }

    /// 세션을 버리면(다시 연결, 연결 끊김) 그 실행에는 이벤트가 더 오지 않는다. 세션이 취소를
    /// 보내므로 취소됨으로 끝낸다.
    #[test]
    fn dropping_session_ends_active_run_as_cancelled() {
        assert_eq!(
            QueryState::Running { run: RUN }.session_dropped(),
            QueryState::Cancelled { received: 0 }
        );
        assert_eq!(
            streaming(1_000).session_dropped(),
            QueryState::Cancelled { received: 1_000 }
        );
        assert_eq!(
            streaming(1_000).request_cancel().session_dropped(),
            QueryState::Cancelled { received: 1_000 }
        );
        assert_eq!(
            QueryState::Done { rows: 3 }.session_dropped(),
            QueryState::Done { rows: 3 }
        );
        assert_eq!(QueryState::Idle.session_dropped(), QueryState::Idle);
    }

    #[test]
    fn command_after_cancel_is_command_done() {
        let cancelling = QueryState::Running { run: RUN }.request_cancel();

        let done = cancelling.on_event(&SessionEvent::Command {
            run: RUN,
            rows_affected: Some(5),
            outcome: CommandOutcome::Done,
        });

        assert_eq!(
            done,
            QueryState::CommandDone {
                rows_affected: Some(5),
                outcome: CommandOutcome::Done
            }
        );
    }

    #[test]
    fn unread_rows_remain_when_result_was_cut() {
        assert!(streaming(1_000).has_unread_rows());
        assert!(QueryState::Cancelled { received: 1 }.has_unread_rows());
        assert!(QueryState::Closed { received: 1 }.has_unread_rows());
        assert!(!QueryState::Done { rows: 1 }.has_unread_rows());
        assert!(!QueryState::Running { run: RUN }.has_unread_rows());
        assert!(!QueryState::Idle.has_unread_rows());
    }

    #[test]
    fn numbers_are_grouped_only_in_the_whole_part() {
        let cases = [
            ("1234", "1,234"),
            ("-1234567.12345", "-1,234,567.12345"),
            ("12", "12"),
            ("1e+20", "1e+20"),
            ("NaN", "NaN"),
            ("-Infinity", "-Infinity"),
            ("2024-01-31", "2024-01-31"),
            ("1234 days", "1234 days"),
            ("", ""),
        ];
        for (text, grouped) in cases {
            assert_eq!(group_number(text), grouped);
        }
    }

    #[test]
    fn can_cancel_only_while_running_or_streaming_more() {
        assert!(QueryState::Running { run: RUN }.can_cancel());
        assert!(streaming(1_000).can_cancel());
        assert!(streaming(1_000).request_cancel().can_cancel());
        assert!(!QueryState::Idle.can_cancel());
        assert!(!QueryState::Done { rows: 1 }.can_cancel());
        assert!(!QueryState::Cancelled { received: 1 }.can_cancel());
        assert!(
            !QueryState::Failed {
                message: String::new(),
                position: None
            }
            .can_cancel()
        );
    }

    #[test]
    fn cancel_status_texts() {
        assert_eq!(
            streaming(1_000)
                .request_cancel()
                .status_text(20, ONE, UNKNOWN),
            "취소 중…"
        );
        assert_eq!(
            QueryState::Cancelled { received: 1_000 }.status_text(20, ONE, UNKNOWN),
            "취소됨(1,000행 받음)"
        );
    }

    #[test]
    fn with_commas_groups_thousands() {
        assert_eq!(with_commas(0), "0");
        assert_eq!(with_commas(999), "999");
        assert_eq!(with_commas(1_000), "1,000");
        assert_eq!(with_commas(100_000), "100,000");
        assert_eq!(with_commas(1_234_567), "1,234,567");
    }

    #[test]
    fn line_col_accepts_end_of_input() {
        assert_eq!(line_col("SELECT * FROM", 14), Some((0, 13)));
        assert_eq!(line_col("a\nbc", 5), Some((1, 2)));
        assert_eq!(line_col("ab", 4), None);
        assert_eq!(line_col("", 1), Some((0, 0)));
    }

    #[test]
    fn line_col_counts_characters_not_bytes() {
        let sql = "SELECT '가나'\nFRM x";

        assert_eq!(line_col(sql, 13), Some((1, 0)));
        assert_eq!(line_col(sql, 9), Some((0, 8)));
        assert_eq!(line_col(sql, 1), Some((0, 0)));
        assert_eq!(line_col(sql, 0), None);
        // 글자 수(17) + 1은 입력 끝이다.
        assert_eq!(line_col(sql, 18), Some((1, 5)));
        assert_eq!(line_col(sql, 19), None);
    }
}

#[cfg(test)]
mod tab_tests {
    use super::{dropped_text, earlier_tab_text, pinned_label, pinned_tab_text, tab_label};

    #[test]
    fn tab_label_collapses_whitespace_and_cuts_at_graphemes() {
        assert_eq!(
            tab_label(2, "SELECT *\n  FROM\torders"),
            "3: SELECT * FROM orders"
        );

        let long = "SELECT abcdefghijklmnopqrstuvwxyz0123456789";
        assert_eq!(tab_label(0, long), "1: SELECT abcdefghijklmnopqrstuvw…");

        let nfd = "\u{1112}\u{1161}\u{11AB}".repeat(40);
        let label = tab_label(0, &nfd);
        assert_eq!(
            label,
            format!("1: {}…", "\u{1112}\u{1161}\u{11AB}".repeat(30))
        );
    }

    #[test]
    fn tab_label_of_huge_statement_is_short() {
        let huge = format!("INSERT INTO t VALUES {}", "(1),".repeat(500_000));

        let label = tab_label(4, &huge);

        assert!(label.starts_with("5: INSERT INTO t VALUES (1),"), "{label}");
        assert!(label.ends_with('…'), "{label}");
        assert!(label.chars().count() < 40, "{label}");
    }

    #[test]
    fn earlier_tab_text_tells_whether_rows_were_cut() {
        assert_eq!(earlier_tab_text(10, 20, false), "10행 × 20열");
        assert_eq!(
            earlier_tab_text(1_000, 20, true),
            "처음 1,000행만 받았습니다(나머지는 받아서 버렸습니다) · 20열"
        );
    }

    #[test]
    fn pinned_texts_name_tab_connection_and_rows() {
        assert_eq!(pinned_label(2, "3: SELECT 1"), "고정 2: SELECT 1");
        assert_eq!(pinned_label(1, "a: b: c"), "고정 1: b: c");
        assert_eq!(
            pinned_tab_text("운영 PG", 1_500, 3, false),
            "고정한 결과(운영 PG) · 1,500행 × 3열"
        );
        assert_eq!(
            pinned_tab_text("운영 PG", 1_000, 3, true),
            "고정한 결과(운영 PG) · 받은 1,000행만 · 3열"
        );
        assert_eq!(pinned_tab_text("", 1, 1, false), "고정한 결과 · 1행 × 1열");
    }

    #[test]
    fn dropped_text_names_the_tab_limit() {
        assert_eq!(dropped_text(0), None);
        assert_eq!(
            dropped_text(2).as_deref(),
            Some(" · 결과 2개는 탭 상한(20개)을 넘어 표시하지 않았습니다")
        );
    }
}

#[cfg(test)]
mod export_tests {
    use std::time::Duration;

    use dadb_core::{QueryError, ResultChunk, Value};

    use super::{
        Elapsed, FileFilter, FileRows, FileSort, FileSource, Progress, QueryState, RestRows,
        closed_export_text, export_failed_text, finished_export_text, rerun_columns_changed_text,
        rerun_not_exported_text,
    };
    use crate::export::{ExportFormat, WriteNotes};

    /// 표는 정렬했지만 파일은 받은 순서다.
    const SORT_IGNORED: FileRows = FileRows {
        sort: FileSort::Ignored,
        ..FileRows::PLAIN
    };

    /// 닫힌 결과를 `filter`로 쓴 CSV.
    const fn closed(filter: FileFilter) -> FileRows {
        FileRows {
            filter,
            ..FileRows::PLAIN
        }
    }
    use crate::run_guard::CloseHow;
    use crate::session::{RunId, SessionEvent};

    const RUN: RunId = RunId(7);

    fn streaming(fetching: bool) -> QueryState {
        QueryState::Streaming {
            run: RUN,
            received: 1_000,
            more: true,
            fetching,
            fully_read: false,
        }
    }

    fn exporting() -> QueryState {
        QueryState::Exporting {
            run: RUN,
            received: 1_000,
            written: 0,
            format: ExportFormat::Csv,
        }
    }

    #[test]
    fn export_continues_only_an_open_result() {
        assert_eq!(
            streaming(false).start_export(ExportFormat::Csv),
            exporting()
        );
        assert_eq!(streaming(true).start_export(ExportFormat::Csv), exporting());
        assert_eq!(
            QueryState::Done { rows: 10 }.start_export(ExportFormat::Csv),
            QueryState::Done { rows: 10 }
        );
    }

    #[test]
    fn exporting_is_active_and_cancellable_but_does_not_fetch() {
        let state = exporting();

        assert_eq!(state.active_run(), Some(RUN));
        assert!(state.can_cancel());
        assert!(!state.wants_more());
    }

    #[test]
    fn exporting_keeps_state_on_chunks_and_end() {
        let chunk = ResultChunk::new(1, vec![Value::Int(1); 1_000]).unwrap();

        for event in [
            SessionEvent::Chunk {
                run: RUN,
                chunk,
                fully_read: false,
            },
            SessionEvent::End { run: RUN },
        ] {
            assert_eq!(exporting().on_event(&event), exporting(), "{event:?}");
        }
    }

    #[test]
    fn exporting_ends_on_failure_cancel_drop_or_idle_close() {
        let failed = exporting().on_event(&SessionEvent::Failed {
            run: RUN,
            error: QueryError::ConnectionLost("끊김".into()),
        });
        assert!(matches!(failed, QueryState::Failed { .. }), "{failed:?}");
        assert_eq!(
            exporting().request_cancel(),
            QueryState::Cancelling {
                run: RUN,
                received: 1_000
            }
        );
        assert_eq!(
            exporting().session_dropped(),
            QueryState::Cancelled { received: 1_000 }
        );
        assert_eq!(
            exporting().on_event(&SessionEvent::IdleClosed {
                run: RUN,
                how: CloseHow::Drain,
            }),
            QueryState::IdleClosed {
                received: 1_000,
                how: CloseHow::Drain
            }
        );
    }

    #[test]
    fn export_counts_written_rows_then_ends() {
        let wrote = exporting().export_wrote(2_500);
        assert_eq!(
            wrote,
            QueryState::Exporting {
                run: RUN,
                received: 1_000,
                written: 2_500,
                format: ExportFormat::Csv,
            }
        );

        assert_eq!(
            wrote.clone().export_done(2_500, SORT_IGNORED),
            QueryState::Exported {
                shown: 1_000,
                written: 2_500,
                file: SORT_IGNORED
            }
        );
        assert_eq!(
            wrote.export_failed("디스크가 가득 찼다".into()),
            QueryState::ExportFailed {
                message: "디스크가 가득 찼다".into(),
                received: 1_000,
                rest: RestRows::Closed,
                format: ExportFormat::Csv,
            }
        );
        // 내보내는 중이 아니면(취소한 뒤 늦게 온 진행) 바꾸지 않는다.
        let cancelled = QueryState::Cancelled { received: 1_000 };
        assert_eq!(cancelled.clone().export_wrote(5), cancelled);
        assert_eq!(cancelled.clone().export_done(5, FileRows::PLAIN), cancelled);
        assert_eq!(cancelled.clone().export_failed("x".into()), cancelled);
    }

    #[test]
    fn export_status_texts() {
        let one = Progress::ONE;
        let unknown = Elapsed::Unknown;
        assert_eq!(
            exporting()
                .export_wrote(2_500)
                .status_text(20, one, unknown),
            "CSV로 내보내는 중… 2,500행"
        );
        let exported = QueryState::Exported {
            shown: 1_000,
            written: 2_500,
            file: FileRows::PLAIN,
        };
        assert_eq!(
            exported.status_text(20, one, unknown),
            "CSV로 2,500행을 내보냈습니다(표에는 1,000행)"
        );
        assert_eq!(
            QueryState::Exported {
                shown: 1_000,
                written: 2_500,
                file: SORT_IGNORED
            }
            .status_text(20, one, unknown),
            "CSV로 2,500행을 내보냈습니다(표에는 1,000행) · 정렬은 반영하지 않았습니다"
        );
        assert_eq!(
            QueryState::Exported {
                shown: 1_000,
                written: 300,
                file: FileRows {
                    sort: FileSort::Ignored,
                    filter: FileFilter::Matching,
                    ..FileRows::PLAIN
                }
            }
            .status_text(20, one, unknown),
            "CSV로 300행을 내보냈습니다(표에는 1,000행) · 필터에 맞는 행만 썼습니다 · 정렬은 \
             반영하지 않았습니다"
        );
        assert_eq!(
            QueryState::ExportFailed {
                message: "디스크가 가득 찼다".into(),
                received: 1_000,
                rest: RestRows::Closed,
                format: ExportFormat::Csv,
            }
            .status_text(20, one, unknown),
            "CSV를 쓰지 못했습니다: 디스크가 가득 찼다. 결과를 닫았습니다"
        );
        // 여러 문장이면 앞에 문장 수를, 첫 응답까지 걸린 시간은 뒤에 붙인다(받는 중과 같다).
        assert_eq!(
            exported.status_text(
                20,
                Progress { index: 1, count: 2 },
                Elapsed::Took(Duration::from_millis(35))
            ),
            "문장 2개 실행 · CSV로 2,500행을 내보냈습니다(표에는 1,000행) · 35 ms"
        );
    }

    /// 다시 실행해 내보낸 결과(#83)는 표에 받은 행이 없으므로 표의 행 수를 적지 않고, 다시 실행했다고 적는다.
    #[test]
    fn rerun_export_texts_name_the_rerun() {
        let (one, unknown) = (Progress::ONE, Elapsed::Unknown);
        let rerun = FileRows {
            source: FileSource::Rerun,
            ..FileRows::PLAIN
        };
        assert_eq!(
            QueryState::Exported {
                shown: 0,
                written: 2_500,
                file: rerun
            }
            .status_text(20, one, unknown),
            "다시 실행해 CSV로 2,500행을 내보냈습니다"
        );
        assert_eq!(
            QueryState::Exported {
                shown: 0,
                written: 300,
                file: FileRows {
                    format: ExportFormat::Xlsx,
                    sort: FileSort::Ignored,
                    filter: FileFilter::Matching,
                    ..rerun
                }
            }
            .status_text(20, one, unknown),
            "다시 실행해 XLSX로 300행을 내보냈습니다 · 필터에 맞는 행만 썼습니다 · 정렬은 \
             반영하지 않았습니다"
        );
        assert_eq!(
            rerun_not_exported_text(ExportFormat::Json),
            "결과를 받지 못해 JSON으로 내보내지 않았습니다"
        );
        assert_eq!(
            rerun_columns_changed_text(ExportFormat::Sql),
            "다시 실행한 결과의 열이 달라 SQL INSERT로 내보내지 않았습니다. 결과는 표에 받습니다"
        );
    }

    /// 결과를 끝까지 받은 뒤에는 쓰는 작업이 파일을 끝내기만 기다린다. 서버 쪽 실행은 끝났으므로 취소할
    /// 것이 없다(최종 검토 1번).
    #[test]
    fn finishing_export_waits_only_for_the_file() {
        let finishing = exporting().export_wrote(1_500).export_received_all();
        assert_eq!(
            finishing,
            QueryState::ExportFinishing {
                received: 1_000,
                written: 1_500,
                format: ExportFormat::Csv,
            }
        );

        assert_eq!(finishing.active_run(), None);
        assert!(!finishing.can_cancel());
        assert_eq!(finishing.clone().request_cancel(), finishing);
        assert_eq!(finishing.clone().session_dropped(), finishing);
        assert_eq!(
            finishing.status_text(20, Progress::ONE, Elapsed::Unknown),
            "CSV로 내보내는 중… 1,500행"
        );
        assert_eq!(
            finishing
                .export_wrote(2_500)
                .export_done(2_500, FileRows::PLAIN),
            QueryState::Exported {
                shown: 1_000,
                written: 2_500,
                file: FileRows::PLAIN
            }
        );
        // 이어 받으며 내보내는 중이 아니면 바꾸지 않는다.
        let done = QueryState::Done { rows: 10 };
        assert_eq!(done.clone().export_received_all(), done);
    }

    /// 결과를 끝까지 받은 뒤에 쓰지 못했으면 받아서 버릴 행이 없다(최종 검토 3번).
    #[test]
    fn export_failure_after_end_does_not_mention_rest() {
        let failed = exporting()
            .export_received_all()
            .export_failed("파일을 다른 프로그램이 쓰고 있다".into());

        assert_eq!(
            failed,
            QueryState::ExportFailed {
                message: "파일을 다른 프로그램이 쓰고 있다".into(),
                received: 1_000,
                rest: RestRows::AllReceived,
                format: ExportFormat::Csv,
            }
        );
        assert_eq!(
            failed.status_text(20, Progress::ONE, Elapsed::Unknown),
            "CSV를 쓰지 못했습니다: 파일을 다른 프로그램이 쓰고 있다"
        );
    }

    #[test]
    fn closed_export_notices() {
        assert_eq!(
            closed_export_text(10, true, closed(FileFilter::All)),
            "CSV로 10행을 내보냈습니다"
        );
        assert_eq!(
            closed_export_text(3, true, closed(FileFilter::Matching)),
            "CSV로 3행을 내보냈습니다 · 필터에 맞는 행만 썼습니다"
        );
        assert_eq!(
            finished_export_text(2_500, SORT_IGNORED),
            "앞 결과를 CSV로 2,500행 내보냈습니다 · 정렬은 반영하지 않았습니다"
        );
        assert_eq!(
            closed_export_text(1_000, false, closed(FileFilter::All)),
            "받은 1,000행만 CSV로 내보냈습니다"
        );
        assert_eq!(
            closed_export_text(40, false, closed(FileFilter::Matching)),
            "받은 행 중 필터에 맞는 40행만 CSV로 내보냈습니다"
        );
        assert_eq!(
            export_failed_text("디스크가 가득 찼다", ExportFormat::Csv),
            "CSV를 쓰지 못했습니다: 디스크가 가득 찼다"
        );
    }

    /// 다른 형식은 그 이름으로 알리고, 쓰면서 바꾼 것을 덧붙인다(#83).
    #[test]
    fn export_notices_name_format_and_notes() {
        let xlsx = FileRows {
            format: ExportFormat::Xlsx,
            notes: WriteNotes {
                replaced: 0,
                cut: 2,
                sheets: 3,
            },
            ..FileRows::PLAIN
        };
        assert_eq!(
            closed_export_text(1_500, true, xlsx),
            "XLSX로 1,500행을 내보냈습니다 · 32,767자를 넘는 셀 2개를 잘랐습니다 · 시트 3개로 \
             나눴습니다"
        );
        let cp949 = FileRows {
            notes: WriteNotes {
                replaced: 4,
                ..WriteNotes::default()
            },
            ..FileRows::PLAIN
        };
        assert_eq!(
            closed_export_text(10, true, cp949),
            "CSV로 10행을 내보냈습니다 · CP949로 바꿀 수 없는 글자 4개를 ?로 썼습니다"
        );
        let json = FileRows {
            format: ExportFormat::Json,
            ..SORT_IGNORED
        };
        assert_eq!(
            finished_export_text(2_500, json),
            "앞 결과를 JSON으로 2,500행 내보냈습니다 · 정렬은 반영하지 않았습니다"
        );
        assert_eq!(
            export_failed_text("디스크가 가득 찼다", ExportFormat::Sql),
            "SQL INSERT를 쓰지 못했습니다: 디스크가 가득 찼다"
        );
        assert_eq!(
            exporting()
                .export_wrote(10)
                .export_failed("x".into())
                .status_text(20, Progress::ONE, Elapsed::Unknown),
            "CSV를 쓰지 못했습니다: x. 결과를 닫았습니다"
        );
        let json_exporting = QueryState::Streaming {
            run: RUN,
            received: 0,
            more: true,
            fetching: true,
            fully_read: false,
        }
        .start_export(ExportFormat::Json)
        .export_wrote(7);
        assert_eq!(
            json_exporting.status_text(20, Progress::ONE, Elapsed::Unknown),
            "JSON으로 내보내는 중… 7행"
        );
    }
}

#[cfg(test)]
mod transaction_text_tests {
    use dadb_core::{CommandOutcome, CommitMode, QueryError};

    use super::{COMMIT_ROLLED_BACK_TEXT, commit_mode_text, finish_text};
    use crate::session::{FinishKind, SetModeError};

    #[test]
    fn finish_tells_what_happened() {
        assert_eq!(
            finish_text(FinishKind::Commit, &Ok(CommandOutcome::Done)),
            "커밋했습니다"
        );
        // 실패한 트랜잭션의 커밋은 롤백으로 끝났다고 알린다.
        assert_eq!(
            finish_text(FinishKind::Commit, &Ok(CommandOutcome::CommitRolledBack)),
            COMMIT_ROLLED_BACK_TEXT.get()
        );
        // 안쪽만 닫힌 커밋을 커밋했다고 하지 않는다.
        assert!(
            finish_text(FinishKind::Commit, &Ok(CommandOutcome::CommitLeftOpen))
                .contains("아직 커밋되지 않았습니다")
        );
        assert_eq!(
            finish_text(FinishKind::Rollback, &Ok(CommandOutcome::Done)),
            "롤백했습니다"
        );
        assert_eq!(
            finish_text(
                FinishKind::Commit,
                &Err(QueryError::ConnectionLost("끊김".into()))
            ),
            "커밋하지 못했습니다: 연결이 끊겼습니다. 다시 연결하세요"
        );
        assert!(
            finish_text(FinishKind::Rollback, &Err(QueryError::Cancelled))
                .starts_with("롤백하지 못했습니다: ")
        );
    }

    #[test]
    fn commit_mode_tells_what_changed() {
        assert!(
            commit_mode_text(CommitMode::Manual, &Ok(())).starts_with("수동 커밋으로 바꿨습니다")
        );
        assert!(
            commit_mode_text(CommitMode::Auto, &Ok(())).starts_with("자동 커밋으로 바꿨습니다")
        );
        assert!(
            commit_mode_text(
                CommitMode::Auto,
                &Err(SetModeError::Query(QueryError::Cancelled))
            )
            .starts_with("커밋 방식을 바꾸지 못했습니다: ")
        );
        assert!(
            commit_mode_text(CommitMode::Auto, &Err(SetModeError::TransactionOpen))
                .starts_with("트랜잭션이 열려 있어 자동 커밋으로 바꾸지 않았습니다")
        );
    }
}

#[cfg(test)]
mod switch_tests {
    use crate::export::ExportFormat;
    use dadb_core::CommandOutcome;

    use super::{FileRows, Progress, QueryState, RestRows, connection_switched_text};
    use crate::run_guard::CloseHow;
    use crate::session::RunId;

    const RUN: RunId = RunId(7);
    const NAME: &str = "로컬 PG";

    fn text(state: &QueryState, progress: Progress) -> Option<String> {
        connection_switched_text(NAME, state, progress)
    }

    fn script(index: usize) -> Progress {
        Progress { index, count: 3 }
    }

    #[test]
    fn cut_run_names_previous_connection() {
        let cut = "이전 연결(로컬 PG)의 실행을 취소했습니다";
        for state in [
            QueryState::Running { run: RUN },
            QueryState::Cancelling {
                run: RUN,
                received: 0,
            },
        ] {
            assert_eq!(
                text(&state, Progress::ONE).as_deref(),
                Some(cut),
                "{state:?}"
            );
        }
    }

    /// 더 받을 행이 남은 결과는 취소하지 않고 닫는다고 알린다. 취소할지는 세션의 닫기 규칙이 정한다(#63).
    #[test]
    fn open_result_is_closed_not_cancelled() {
        let open = QueryState::Streaming {
            run: RUN,
            received: 1_000,
            more: true,
            fetching: false,
            fully_read: false,
        };
        assert_eq!(
            text(&open, Progress::ONE).as_deref(),
            Some("이전 연결(로컬 PG)의 열린 결과를 닫았습니다")
        );
        assert_eq!(
            text(&open, script(1)).as_deref(),
            Some(
                "이전 연결(로컬 PG)의 실행을 문장 2/3에서 멈추고 결과를 닫았습니다(앞 1개는 실행됨)"
            )
        );
    }

    #[test]
    fn cut_script_tells_where_it_stopped() {
        let running = QueryState::Running { run: RUN };
        assert_eq!(
            text(&running, script(1)).as_deref(),
            Some("이전 연결(로컬 PG)의 실행을 문장 2/3에서 취소했습니다(앞 1개는 실행됨)")
        );
        assert_eq!(
            text(&running, script(0)).as_deref(),
            Some("이전 연결(로컬 PG)의 실행을 문장 1/3에서 취소했습니다")
        );
    }

    #[test]
    fn cut_export_mentions_file() {
        let exporting = QueryState::Exporting {
            run: RUN,
            received: 1_000,
            written: 1_000,
            format: ExportFormat::Csv,
        };
        assert_eq!(
            text(&exporting, Progress::ONE).as_deref(),
            Some(
                "이전 연결(로컬 PG)의 실행을 취소했습니다 · CSV 내보내기를 취소했습니다. 파일은 \
                 남기지 않았습니다"
            )
        );
    }

    #[test]
    fn finished_results_need_no_notice() {
        for state in [
            QueryState::Idle,
            QueryState::NotConnected { connection: None },
            // 행을 다 받았고 끝(`End`)만 기다린다. 취소할 서버 쿼리가 없다.
            QueryState::Streaming {
                run: RUN,
                received: 10,
                more: false,
                fetching: false,
                fully_read: false,
            },
            QueryState::Done { rows: 10 },
            QueryState::CommandDone {
                rows_affected: Some(1),
                outcome: CommandOutcome::Done,
            },
            // 사용자가 이미 취소했다.
            QueryState::Cancelled { received: 10 },
            QueryState::Failed {
                message: "오류".into(),
                position: None,
            },
            QueryState::ReadOnlyBlocked,
            QueryState::NothingToRun,
            QueryState::IdleClosed {
                received: 1_000,
                how: CloseHow::Drain,
            },
            // 결과를 끝까지 받았다. 쓰는 작업은 파일을 끝까지 쓴다.
            QueryState::ExportFinishing {
                received: 1_000,
                written: 1_000,
                format: ExportFormat::Csv,
            },
            QueryState::Exported {
                shown: 1_000,
                written: 2_000,
                file: FileRows::PLAIN,
            },
            QueryState::ExportFailed {
                message: "디스크가 가득 찼다".into(),
                received: 1_000,
                rest: RestRows::Closed,
                format: ExportFormat::Csv,
            },
        ] {
            assert_eq!(text(&state, script(2)), None, "{state:?}");
        }
    }

    #[test]
    fn busy_means_the_connection_is_working() {
        let run = RunId(1);
        for busy in [
            QueryState::Running { run },
            QueryState::Cancelling { run, received: 3 },
            QueryState::Exporting {
                run,
                received: 3,
                written: 2,
                format: ExportFormat::Csv,
            },
        ] {
            assert!(busy.is_busy(), "{busy:?}");
        }
        // 열어 두기만 한 결과는 받는 중이어도 다른 탭이 실행하면 닫는다.
        for open in [
            QueryState::Streaming {
                run,
                received: 1000,
                more: true,
                fetching: false,
                fully_read: false,
            },
            QueryState::Streaming {
                run,
                received: 1000,
                more: true,
                fetching: true,
                fully_read: false,
            },
            QueryState::Done { rows: 1 },
            QueryState::Idle,
        ] {
            assert!(!open.is_busy(), "{open:?}");
        }
    }
}
