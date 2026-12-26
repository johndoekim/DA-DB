//! 실행 전에 무엇을 할지 정한다: 바로 보낼지, 막을지, 확인을 받을지. 화면과 상관없는 순수 함수다.
//!
//! 판별은 core([`dadb_core::find_risks`] 등)가 하고, 여기서는 연결의 접근 방식과 실행 중인 문장을 함께 보고
//! 할 일과 화면 문구를 정한다.

use dadb_core::{
    AccessMode, Risk, RiskKind, SqlDialect, TransactionStatus, find_risks, is_read_only_sql,
    lifts_read_only, tr,
};

use crate::run_text::RunText;

/// 확인 창에 보이는 문장 미리 보기의 줄 수.
const PREVIEW_LINES: usize = 3;
/// 미리 보기 한 줄의 글자 수. 확인 창 너비(약 500px)에 들어가는 만큼이다.
const PREVIEW_CHARS: usize = 120;

/// 실행 요청에 할 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunCheck {
    /// 확인 없이 보낸다.
    Go,
    /// 읽기 전용 연결에서 읽기 전용을 푸는 문장이라 보내지 않는다.
    Blocked,
    /// 확인을 받은 뒤 보낸다. 실행 중인 쓰기 확인을 먼저, 위험한 SQL 확인을 다음에 띄운다.
    Ask {
        /// 실행 중인 쓰기 문장의 미리 보기. 없으면 묻지 않는다.
        running_write: Option<String>,
        /// 위험한 문장마다 한 줄. 비었으면 묻지 않는다.
        risks: Vec<RiskLine>,
    },
}

/// 위험한 문장 하나의 확인 창 문구.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskLine {
    /// 판정 설명(대상 이름이 있으면 함께).
    pub text: String,
    /// 그 문장의 미리 보기.
    pub preview: String,
}

/// 실행 요청에 할 일을 정한다. `statements`는 실제로 보낼 문장들이고, `running`은 지금 실행 중인(취소
/// 버튼이 보이는) 문장이다. 에디터의 다른 문장은 보지 않는다.
///
/// 읽기 전용 연결은 확인 창을 띄우지 않는다. 쓰기는 DB가 거절하고, 실행 중인 문장도 쓰기일 수 없다.
/// 읽기 전용을 푸는 문장이 하나라도 있으면 보내지 않는다.
pub fn check_run(
    statements: &[&str],
    dialect: SqlDialect,
    access: AccessMode,
    running: Option<&str>,
) -> RunCheck {
    if access == AccessMode::ReadOnly {
        return if statements.iter().any(|sql| lifts_read_only(sql, dialect)) {
            RunCheck::Blocked
        } else {
            RunCheck::Go
        };
    }
    let running_write = running_write(dialect, access, running);
    let risks: Vec<RiskLine> = statements
        .iter()
        .flat_map(|sql| {
            find_risks(sql, dialect)
                .into_iter()
                .map(move |risk| RiskLine {
                    text: risk_text(&risk),
                    preview: risk_preview(sql, &risk),
                })
        })
        .collect();
    if running_write.is_none() && risks.is_empty() {
        RunCheck::Go
    } else {
        RunCheck::Ask {
            running_write,
            risks,
        }
    }
}

/// 확인할 문장들. SQL Server의 `GO 3`은 같은 문장을 세 번 보내지만(#76) 확인 창에는 한 번만 보인다. 되풀이는 이미
/// 지난 자리로 돌아가는 범위다.
pub fn statements_to_check(text: &RunText) -> Vec<&str> {
    let mut checked_to = 0;
    text.ranges()
        .iter()
        .zip(text.statements())
        .filter(|(range, _)| {
            let new = range.end > checked_to;
            checked_to = checked_to.max(range.end);
            new
        })
        .map(|(_, sql)| sql)
        .collect()
}

/// 실행 중인 문장이 쓰기 문장이면 그 미리 보기. 다시 실행하거나 연결을 바꾸면 그 문장이 취소된다.
pub fn running_write(
    dialect: SqlDialect,
    access: AccessMode,
    running: Option<&str>,
) -> Option<String> {
    running
        .filter(|sql| is_write(dialect, access, sql))
        .map(statement_preview)
}

/// 잃으면 안 되는 쓰기일 수 있는 문장인지. `SELECT f()`는 읽기로 본다(함수 안은 알 수 없다).
///
/// 읽기 전용 연결은 DB가 쓰기를 거절한다. 임시 테이블 쓰기는 허용하지만, 연결을 닫으면 사라지는 값이라 잃을
/// 작업으로 보지 않는다.
fn is_write(dialect: SqlDialect, access: AccessMode, sql: &str) -> bool {
    match access {
        AccessMode::ReadWrite => !is_read_only_sql(sql, dialect),
        AccessMode::ReadOnly => false,
    }
}

/// 열린 결과(더 받을 행이 남은 결과)를 닫는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseHow {
    /// 취소를 보내고 결과가 끝날 때까지 받는다. 잃을 작업이 없다.
    Cancel,
    /// 취소하지 않고 남은 행을 끝까지 받아서 버린다.
    Drain,
}

/// 열린 결과를 닫는 방법(#63, 수행계획서 4절). 오래 열린 결과, 다시 실행과 같은 연결의 다른 탭 실행, 내보내기 실패,
/// 커밋 앞에서 세션이 이 규칙으로 닫는다. 사용자가 누른 취소와 연결을 버리는 일은 늘 취소한다(잃는 작업 확인을
/// 거친다). `transaction`은 그 결과를 받는 동안의 상태 칸 값(문장 앞의 상태)이고, `cancel_keeps_transaction`은
/// 그 문장에 대한 드라이버 능력([`dadb_core::Driver::cancel_keeps_transaction`])이다.
///
/// - 쓰기 결과(`DELETE … RETURNING`, `CALL`)는 취소하지 않는다. 문장이 끝나야 커밋되고, 취소하면 되돌리는 서버(SQLite,
///   MariaDB)가 있으며, 사용자는 첫 묶음을 보고 실행됐다고 알고 있다(22-1).
/// - 읽기는 트랜잭션 밖이면 취소한다. 트랜잭션 안이면 드라이버가 그 문장을 취소해도 트랜잭션이 남는다고 할 때만 취소한다
///   (54-3). PostgreSQL 서버는 트랜잭션 안의 취소가 트랜잭션을 실패 상태로 만들어 커밋하지 않은 변경을 잃는다(54-1).
///   드라이버가 저장점으로 되돌릴 수 있는 읽기만 남는다(#122).
pub fn close_rule(
    dialect: SqlDialect,
    access: AccessMode,
    sql: &str,
    transaction: TransactionStatus,
    cancel_keeps_transaction: bool,
) -> CloseHow {
    if is_write(dialect, access, sql) {
        return CloseHow::Drain;
    }
    match transaction {
        TransactionStatus::Idle => CloseHow::Cancel,
        TransactionStatus::InTransaction | TransactionStatus::Failed
            if cancel_keeps_transaction =>
        {
            CloseHow::Cancel
        }
        TransactionStatus::InTransaction | TransactionStatus::Failed => CloseHow::Drain,
    }
}

/// 실행 중인 문장을 취소하면 트랜잭션을 잃는지(#63 최종 검토). 잃으면 그 트랜잭션 상태다. 다시 실행과 탭 닫기·옮기기는
/// 실행 중인 문장을 취소한다. 드라이버가 그 문장을 취소해도 트랜잭션이 남는다고 하지 않으면(PostgreSQL의 쓰기와 모르는
/// 함수를 부르는 읽기) 트랜잭션이 실패해 커밋하지 않은 변경을 잃으므로 묻는다. 쓰기는 실행 중인 쓰기 확인이 따로 묻지만, 같은
/// 드라이버에서는 트랜잭션도 잃으므로 함께 적는다. 읽기 전용 연결은 잃을 쓰기가 없다.
pub fn cancel_loses_transaction(
    access: AccessMode,
    running: Option<&str>,
    transaction: TransactionStatus,
    cancel_keeps_transaction: bool,
) -> Option<TransactionStatus> {
    (running.is_some()
        && access == AccessMode::ReadWrite
        && transaction != TransactionStatus::Idle
        && !cancel_keeps_transaction)
        .then_some(transaction)
}

/// 연결을 버리면(다른 연결로 연결, 다시 연결, 연결된 항목 삭제, 창 닫기) 잃는 작업.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LosingWork {
    /// 취소될 실행 중인 쓰기 문장의 미리 보기.
    pub running_write: Option<String>,
    /// 롤백될 트랜잭션의 상태. [`TransactionStatus::Idle`]은 넣지 않는다.
    pub transaction: Option<TransactionStatus>,
    /// 버려질 저장하지 않은 셀 편집 건수(#71). 0이면 없다.
    pub unsaved_edits: usize,
}

/// 잃는 것 가운데 가장 무거운 것. 확인 창의 제목과 단추 문구를 정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Losing {
    /// 트랜잭션이 롤백된다.
    Rollback,
    /// 실행 중인 쓰기가 취소된다.
    Cancel,
    /// 저장하지 않은 셀 편집만 버린다.
    Discard,
}

impl LosingWork {
    /// `work`에 버려질 셀 편집 `edits`건을 더한다. 둘 다 없으면 `None`.
    pub fn with_edits(work: Option<Self>, edits: usize) -> Option<Self> {
        match work {
            Some(work) => Some(Self {
                unsaved_edits: work.unsaved_edits + edits,
                ..work
            }),
            None => (edits > 0).then_some(Self {
                running_write: None,
                transaction: None,
                unsaved_edits: edits,
            }),
        }
    }

    /// 함께 버릴 연결들의 잃는 작업을 하나로 모은다(#161). 문장은 첫 것을, 트랜잭션은 처음 본 상태를 남기고 편집 수는 더한다.
    pub fn merge(works: impl IntoIterator<Item = Self>) -> Option<Self> {
        works.into_iter().reduce(|all, work| Self {
            running_write: all.running_write.or(work.running_write),
            transaction: all.transaction.or(work.transaction),
            unsaved_edits: all.unsaved_edits + work.unsaved_edits,
        })
    }

    /// 잃는 것 가운데 가장 무거운 것.
    pub fn losing(&self) -> Losing {
        if self.transaction.is_some() {
            Losing::Rollback
        } else if self.running_write.is_some() {
            Losing::Cancel
        } else {
            Losing::Discard
        }
    }
}

/// 연결을 버리면 잃는 작업. 없으면 `None`이다. `running`은 연결에서 돌고 있는 문장들이다: 실행 중인 문장과, 취소하지
/// 않고 남은 행을 받아서 버리는 중인 결과의 문장(22-1). 그 가운데 첫 쓰기를 넣는다.
///
/// 읽기 전용 연결은 늘 `None`이다. 실행 중인 문장이 쓰기일 수 없고, 열린 트랜잭션에도 롤백될 쓰기가 없다.
/// 실패한 트랜잭션도 넣는다. `ROLLBACK TO SAVEPOINT`로 앞의 변경을 되살릴 수 있기 때문이다.
pub fn losing_work<'a>(
    dialect: SqlDialect,
    access: AccessMode,
    running: impl IntoIterator<Item = &'a str>,
    transaction: TransactionStatus,
) -> Option<LosingWork> {
    if access == AccessMode::ReadOnly {
        return None;
    }
    let running_write = running
        .into_iter()
        .find_map(|sql| running_write(dialect, access, Some(sql)));
    let transaction = match transaction {
        TransactionStatus::Idle => None,
        open @ (TransactionStatus::InTransaction | TransactionStatus::Failed) => Some(open),
    };
    (running_write.is_some() || transaction.is_some()).then_some(LosingWork {
        running_write,
        transaction,
        unsaved_edits: 0,
    })
}

/// 판정 하나의 확인 창 문구. 대상 이름을 알면 `: {대상}`을 붙인다.
pub fn risk_text(risk: &Risk) -> String {
    let text = match risk.kind {
        RiskKind::UpdateWithoutWhere => tr!(
            "WHERE 없는 UPDATE라 모든 행을 바꿉니다",
            "UPDATE without WHERE changes every row"
        ),
        RiskKind::DeleteWithoutWhere => tr!(
            "WHERE 없는 DELETE라 모든 행을 지웁니다",
            "DELETE without WHERE deletes every row"
        ),
        RiskKind::Drop => tr!("DROP으로 객체를 지웁니다", "DROP deletes the object"),
        RiskKind::Truncate => tr!(
            "TRUNCATE로 모든 행을 지웁니다",
            "TRUNCATE deletes every row"
        ),
        RiskKind::DropColumn => tr!(
            "열을 지웁니다. 열의 데이터도 사라집니다",
            "Drops a column. The data in the column is lost too"
        ),
        RiskKind::DoBlock => tr!(
            "DO 블록 안에 UPDATE·DELETE·DROP·TRUNCATE가 있습니다",
            "The DO block contains UPDATE, DELETE, DROP or TRUNCATE"
        ),
    };
    match &risk.target {
        Some(target) => format!("{text}: {target}"),
        None => text.to_owned(),
    }
}

/// 확인 창에 보일 문장 미리 보기: 앞 3줄, 줄마다 120글자. 넘치면 `…`를 붙이고, 제어 문자는 공백 하나로
/// 바꾼다.
pub fn statement_preview(sql: &str) -> String {
    focused_preview(sql.trim(), 0)
}

/// 위험한 문장의 미리 보기. 위험한 키워드([`Risk::at`])의 줄이 앞 3줄 밖이면 첫 줄, `…`, 그 줄을 보인다. 긴 `WITH`
/// 뒤의 `DELETE`도 확인 창에 보인다(#75).
fn risk_preview(sql: &str, risk: &Risk) -> String {
    let statement = &sql[risk.statement.clone()];
    let at = risk.at.saturating_sub(risk.statement.start);
    // 문장 범위는 토큰에서 토큰까지라 앞뒤 공백이 없다.
    focused_preview(statement, at)
}

/// `text`의 미리 보기. `at`(바이트 위치)이 있는 줄을 늘 보인다.
fn focused_preview(text: &str, at: usize) -> String {
    let focus = text
        .get(..at)
        .map_or(0, |before| before.matches('\n').count());
    let lines: Vec<&str> = text.lines().collect();
    let mut shown: Vec<String> = if focus < PREVIEW_LINES {
        lines
            .iter()
            .take(PREVIEW_LINES)
            .map(|line| clean_line(line))
            .collect()
    } else {
        vec![
            clean_line(lines[0]),
            "…".to_owned(),
            clean_line(lines[focus]),
        ]
    };
    if lines.len() > focus.max(PREVIEW_LINES - 1) + 1 {
        shown.push("…".to_owned());
    }
    shown.join("\n")
}

/// 미리 보기 한 줄: 제어 문자는 공백으로, [`PREVIEW_CHARS`]를 넘으면 자르고 `…`.
fn clean_line(line: &str) -> String {
    let clean: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.chars().count() > PREVIEW_CHARS {
        let cut: String = clean.chars().take(PREVIEW_CHARS).collect();
        format!("{cut}…")
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{AccessMode, Risk, RiskKind, SqlDialect};

    use dadb_core::TransactionStatus;

    use super::{
        CloseHow, Losing, LosingWork, RiskLine, RunCheck, cancel_loses_transaction, check_run,
        close_rule, losing_work, risk_text, statement_preview, statements_to_check,
    };
    use crate::run_text::RunText;

    const PG: SqlDialect = SqlDialect::Postgres;

    #[test]
    fn idle_read_outside_transaction_is_cancelled() {
        for sql in [
            "SELECT * FROM t",
            "/* 앞 주석 */ SELECT 1",
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "SHOW search_path",
            "EXPLAIN SELECT 1",
        ] {
            assert_eq!(
                close_rule(
                    PG,
                    AccessMode::ReadWrite,
                    sql,
                    TransactionStatus::Idle,
                    false
                ),
                CloseHow::Cancel,
                "{sql}"
            );
        }
    }

    /// `GO 3`은 문장을 세 번 보내지만 확인 창은 한 번만 묻는다.
    #[test]
    fn repeated_batches_are_checked_once() {
        let source = "DELETE a; DELETE b\nGO 3\nDELETE a";
        let ranges = dadb_core::statements_to_run(source, 0..source.len(), SqlDialect::SqlServer);
        assert_eq!(ranges.len(), 7);
        let text = RunText::new(source.to_owned(), ranges);
        let statements = statements_to_check(&text);
        assert_eq!(statements, ["DELETE a", "DELETE b", "DELETE a"]);
        let RunCheck::Ask { risks, .. } = check_run(
            &statements,
            SqlDialect::SqlServer,
            AccessMode::ReadWrite,
            None,
        ) else {
            panic!("확인을 받아야 한다");
        };
        assert_eq!(risks.len(), 3);
    }

    /// 트랜잭션 밖이어도 쓰기 결과는 취소하지 않는다. 문장이 끝나야 커밋되고, 취소하면 되돌리는 서버가 있다.
    #[test]
    fn write_result_outside_transaction_is_drained() {
        for (dialect, sql) in [
            (PG, "DELETE FROM t RETURNING *"),
            (PG, "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d"),
            (PG, "EXPLAIN ANALYZE DELETE FROM t"),
            (SqlDialect::MySql, "CALL p()"),
            (SqlDialect::Sqlite, "INSERT INTO t VALUES (1) RETURNING *"),
        ] {
            assert_eq!(
                close_rule(
                    dialect,
                    AccessMode::ReadWrite,
                    sql,
                    TransactionStatus::Idle,
                    false
                ),
                CloseHow::Drain,
                "{sql}"
            );
        }
    }

    /// 트랜잭션 안이면 취소가 트랜잭션을 깨뜨릴 수 있다(PostgreSQL 서버). 읽기 전용 연결이어도 같다.
    #[test]
    fn open_transaction_is_drained() {
        for access in [AccessMode::ReadWrite, AccessMode::ReadOnly] {
            for transaction in [TransactionStatus::InTransaction, TransactionStatus::Failed] {
                assert_eq!(
                    close_rule(PG, access, "SELECT * FROM t", transaction, false),
                    CloseHow::Drain,
                    "{access:?} {transaction:?}"
                );
            }
        }
    }

    /// 드라이버가 그 문장을 취소해도 트랜잭션이 남는다고 하면 트랜잭션 안의 읽기도 취소한다. 쓰기는 그래도 받아서
    /// 버린다(54-3).
    #[test]
    fn read_inside_transaction_is_cancelled_when_driver_keeps_it() {
        for dialect in [SqlDialect::MySql, SqlDialect::Sqlite] {
            for transaction in [TransactionStatus::InTransaction, TransactionStatus::Failed] {
                assert_eq!(
                    close_rule(
                        dialect,
                        AccessMode::ReadWrite,
                        "SELECT * FROM t",
                        transaction,
                        true
                    ),
                    CloseHow::Cancel,
                    "{dialect:?} {transaction:?}"
                );
                assert_eq!(
                    close_rule(
                        dialect,
                        AccessMode::ReadWrite,
                        "DELETE FROM t RETURNING *",
                        transaction,
                        true
                    ),
                    CloseHow::Drain,
                    "{dialect:?} {transaction:?}"
                );
            }
        }
    }

    /// 읽기 전용 연결은 쓸 수 없어 문장을 가리지 않는다.
    #[test]
    fn read_only_connection_cancels_any_statement_outside_transaction() {
        for (dialect, sql) in [(SqlDialect::MySql, "CALL p()"), (PG, "SELECT f()")] {
            assert_eq!(
                close_rule(
                    dialect,
                    AccessMode::ReadOnly,
                    sql,
                    TransactionStatus::Idle,
                    false
                ),
                CloseHow::Cancel,
                "{sql}"
            );
        }
    }

    /// 연결을 버리면 잃는 것: 실행 중인 쓰기와 커밋하지 않은 트랜잭션. 읽기 전용 연결은 잃을 쓰기가 없다.
    #[test]
    fn losing_work_lists_what_is_lost() {
        use AccessMode::{ReadOnly, ReadWrite};
        use TransactionStatus::{Failed, Idle, InTransaction};
        let write = Some("UPDATE t SET a = 1");
        let read = Some("SELECT 1");

        assert_eq!(losing_work(PG, ReadWrite, None, Idle), None);
        assert_eq!(losing_work(PG, ReadWrite, read, Idle), None);
        assert_eq!(
            losing_work(PG, ReadWrite, None, InTransaction),
            Some(LosingWork {
                running_write: None,
                transaction: Some(InTransaction),
                unsaved_edits: 0,
            })
        );
        assert_eq!(
            losing_work(PG, ReadWrite, read, Failed),
            Some(LosingWork {
                running_write: None,
                transaction: Some(Failed),
                unsaved_edits: 0,
            })
        );
        assert_eq!(
            losing_work(PG, ReadWrite, write, Idle),
            Some(LosingWork {
                running_write: Some("UPDATE t SET a = 1".to_owned()),
                transaction: None,
                unsaved_edits: 0,
            })
        );
        assert_eq!(
            losing_work(PG, ReadWrite, write, InTransaction),
            Some(LosingWork {
                running_write: Some("UPDATE t SET a = 1".to_owned()),
                transaction: Some(InTransaction),
                unsaved_edits: 0,
            })
        );
        for transaction in [Idle, InTransaction, Failed] {
            assert_eq!(losing_work(PG, ReadOnly, write, transaction), None);
        }
    }

    /// 실행 중인 문장을 취소하면 트랜잭션을 잃는 경우: 트랜잭션 안이고, 드라이버가 그 문장을 취소해도 트랜잭션이
    /// 남는다고 하지 않으며, 쓰기 연결일 때(#63 최종 검토).
    #[test]
    fn cancel_loses_transaction_only_where_cancel_fails_it() {
        use AccessMode::{ReadOnly, ReadWrite};
        use TransactionStatus::{Failed, Idle, InTransaction};
        let read = Some("SELECT pg_sleep(10)");

        assert_eq!(
            cancel_loses_transaction(ReadWrite, read, InTransaction, false),
            Some(InTransaction)
        );
        assert_eq!(
            cancel_loses_transaction(ReadWrite, read, Failed, false),
            Some(Failed)
        );
        assert_eq!(cancel_loses_transaction(ReadWrite, read, Idle, false), None);
        assert_eq!(
            cancel_loses_transaction(ReadWrite, read, InTransaction, true),
            None
        );
        assert_eq!(
            cancel_loses_transaction(ReadOnly, read, InTransaction, false),
            None
        );
        assert_eq!(
            cancel_loses_transaction(ReadWrite, None, InTransaction, false),
            None
        );
    }

    /// 실행 중인 읽기 뒤에 받아서 버리는 중인 쓰기가 있으면 그 쓰기를 넣는다(#63, 22-1).
    #[test]
    fn losing_work_takes_first_write_among_running() {
        use AccessMode::ReadWrite;
        use TransactionStatus::Idle;

        assert_eq!(
            losing_work(
                PG,
                ReadWrite,
                ["SELECT 1", "DELETE FROM t RETURNING id"],
                Idle
            ),
            Some(LosingWork {
                running_write: Some("DELETE FROM t RETURNING id".to_owned()),
                transaction: None,
                unsaved_edits: 0,
            })
        );
        assert_eq!(
            losing_work(PG, ReadWrite, ["SELECT 1", "SELECT 2"], Idle),
            None
        );
    }

    /// 저장하지 않은 셀 편집(#71)을 더한다. 편집만 있으면 버리기, 쓰기나 트랜잭션이 있으면 그것이 먼저다.
    #[test]
    fn unsaved_edits_join_losing_work() {
        use TransactionStatus::InTransaction;

        assert_eq!(LosingWork::with_edits(None, 0), None);
        let edits = LosingWork::with_edits(None, 3).expect("편집이 있다");
        assert_eq!(edits.unsaved_edits, 3);
        assert_eq!(edits.losing(), Losing::Discard);

        let write = LosingWork {
            running_write: Some("UPDATE t SET a = 1".to_owned()),
            transaction: None,
            unsaved_edits: 0,
        };
        let both = LosingWork::with_edits(Some(write.clone()), 2).expect("쓰기가 있다");
        assert_eq!(both.unsaved_edits, 2);
        assert_eq!(both.losing(), Losing::Cancel);
        assert_eq!(LosingWork::with_edits(Some(write.clone()), 0), Some(write));

        let open = LosingWork {
            running_write: Some("UPDATE t SET a = 1".to_owned()),
            transaction: Some(InTransaction),
            unsaved_edits: 1,
        };
        assert_eq!(open.losing(), Losing::Rollback);
    }

    #[test]
    fn check_run_follows_the_rules() {
        use AccessMode::{ReadOnly, ReadWrite};

        assert_eq!(check_run(&["SELECT 1"], PG, ReadWrite, None), RunCheck::Go);
        assert_eq!(
            check_run(&["DELETE FROM t"], PG, ReadWrite, None),
            RunCheck::Ask {
                running_write: None,
                risks: vec![RiskLine {
                    text: "WHERE 없는 DELETE라 모든 행을 지웁니다: t".into(),
                    preview: "DELETE FROM t".into(),
                }],
            }
        );
        assert_eq!(
            check_run(
                &["SELECT 1"],
                PG,
                ReadWrite,
                Some("UPDATE t SET a = 1 WHERE id = 1")
            ),
            RunCheck::Ask {
                running_write: Some("UPDATE t SET a = 1 WHERE id = 1".into()),
                risks: vec![],
            }
        );
        assert_eq!(
            check_run(&["SELECT 1"], PG, ReadWrite, Some("SELECT pg_sleep(9)")),
            RunCheck::Go
        );
        assert_eq!(
            check_run(&["DELETE FROM t"], PG, ReadOnly, None),
            RunCheck::Go
        );
        assert_eq!(
            check_run(&["BEGIN READ WRITE"], PG, ReadOnly, None),
            RunCheck::Blocked
        );
        assert_eq!(
            check_run(&["BEGIN READ WRITE"], PG, ReadWrite, None),
            RunCheck::Go
        );
        // 읽기 전용 연결에서는 쓰기 문장이 실행 중일 수 없다.
        assert_eq!(
            check_run(&["SELECT 1"], PG, ReadOnly, Some("UPDATE t SET a = 1")),
            RunCheck::Go
        );
    }

    #[test]
    fn checks_only_given_statements() {
        use AccessMode::ReadWrite;

        assert_eq!(check_run(&["SELECT 1"], PG, ReadWrite, None), RunCheck::Go);
        assert_eq!(
            check_run(&["SELECT 1", "DELETE FROM t"], PG, ReadWrite, None),
            RunCheck::Ask {
                running_write: None,
                risks: vec![RiskLine {
                    text: "WHERE 없는 DELETE라 모든 행을 지웁니다: t".into(),
                    preview: "DELETE FROM t".into(),
                }],
            }
        );
    }

    #[test]
    fn read_only_blocks_if_any_statement_lifts() {
        assert_eq!(
            check_run(
                &["SELECT 1", "SET transaction_read_only = off"],
                PG,
                AccessMode::ReadOnly,
                None
            ),
            RunCheck::Blocked
        );
    }

    #[test]
    fn preview_shows_only_the_risky_statement() {
        let RunCheck::Ask { risks, .. } = check_run(
            &["SELECT 1;\nDROP TABLE t;\nSELECT 2"],
            PG,
            AccessMode::ReadWrite,
            None,
        ) else {
            panic!("확인을 받아야 한다");
        };

        assert_eq!(risks.len(), 1);
        assert_eq!(risks[0].preview, "DROP TABLE t");
    }

    /// 위험한 키워드가 앞 3줄 밖이면 첫 줄, `…`, 그 줄을 보인다(#75, 20-8).
    #[test]
    fn statement_preview_shows_risky_line() {
        let preview = |sql: &str| {
            let RunCheck::Ask { risks, .. } = check_run(&[sql], PG, AccessMode::ReadWrite, None)
            else {
                panic!("확인을 받아야 한다: {sql}");
            };
            risks[0].preview.clone()
        };
        let cte = format!(
            "WITH a AS (\n{}  SELECT 0\n)\nDELETE FROM t",
            "  SELECT 1 UNION ALL\n".repeat(20)
        );

        assert_eq!(preview(&cte), "WITH a AS (\n…\nDELETE FROM t");
        assert_eq!(
            preview("WITH a AS (\nSELECT 1\n)\nDELETE\nFROM t"),
            "WITH a AS (\n…\nDELETE\n…",
            "키워드 줄 뒤가 남으면 …"
        );
        assert_eq!(
            preview("WITH a AS (SELECT 1)\nDELETE\nFROM t\nUSING a"),
            "WITH a AS (SELECT 1)\nDELETE\nFROM t\n…",
            "키워드가 앞 3줄 안이면 지금과 같다"
        );
    }

    #[test]
    fn risk_texts() {
        let risk = |kind, target: Option<&str>| Risk {
            kind,
            statement: 0..0,
            at: 0,
            target: target.map(str::to_owned),
        };
        let cases = [
            (
                RiskKind::UpdateWithoutWhere,
                "WHERE 없는 UPDATE라 모든 행을 바꿉니다",
            ),
            (
                RiskKind::DeleteWithoutWhere,
                "WHERE 없는 DELETE라 모든 행을 지웁니다",
            ),
            (RiskKind::Drop, "DROP으로 객체를 지웁니다"),
            (RiskKind::Truncate, "TRUNCATE로 모든 행을 지웁니다"),
            (
                RiskKind::DropColumn,
                "열을 지웁니다. 열의 데이터도 사라집니다",
            ),
            (
                RiskKind::DoBlock,
                "DO 블록 안에 UPDATE·DELETE·DROP·TRUNCATE가 있습니다",
            ),
        ];
        for (kind, text) in cases {
            assert_eq!(risk_text(&risk(kind, None)), text);
            assert_eq!(
                risk_text(&risk(kind, Some("public.\"주문\""))),
                format!("{text}: public.\"주문\"")
            );
        }
    }

    #[test]
    fn statement_preview_limits_lines_and_width() {
        assert_eq!(
            statement_preview("a\nb\nc\nd\ne"),
            "a\nb\nc\n…",
            "넷째 줄부터는 …"
        );
        let long = "가".repeat(200);
        assert_eq!(
            statement_preview(&long),
            format!("{}…", "가".repeat(120)),
            "한글은 글자 단위로 자른다"
        );
        assert_eq!(statement_preview("a\tb\u{7}c"), "a b c");
        assert_eq!(statement_preview("  DELETE FROM t  \r\n"), "DELETE FROM t");
    }
}
