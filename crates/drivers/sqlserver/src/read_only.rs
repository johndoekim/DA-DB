//! 읽기 전용 연결: 배치마다 앞에 머리글을 붙여 트랜잭션을 커밋할 수 없는 상태로 만든다.
//!
//! T-SQL에는 세션 단위로 쓰기를 거절하게 하는 설정이 없다. 대신 트랜잭션이 "커밋할 수 없는 상태"(`XACT_STATE() = -1`)면 서버가
//! 로그에 쓰는 모든 일을 3930으로 거절하고 읽기는 그대로 한다. `XACT_ABORT`가 켜진 채 `TRY` 안에서 에러를 내면 그 상태가
//! 된다. 배치가 끝나면 서버가 트랜잭션을 롤백하고 3998로 알린다.
//!
//! 빠져나가는 길은 `ROLLBACK`(프로시저 안의 것도)과 다른 서버에 보내는 글이다. 그래서 core의 [`lifts_read_only`]로 보내기
//! 전에 막는다. 화면도 같은 검사를 하지만, 여기서 놓치면 바로 써지므로 드라이버가 한 번 더 본다.

use dadb_core::{ServerError, SqlDialect, lifts_read_only, tr};

/// 머리글. 사용자의 SQL과 같은 줄에 붙여 서버가 알리는 줄 번호가 어긋나지 않게 한다. `THROW`가 낸 에러는 `CATCH`가 삼킨다.
///
/// 앞 배치가 켠 `NOEXEC`·`FMTONLY`가 남아 있으면 서버가 머리글을 실행하지 않고 지나가므로 먼저 끈다.
const PREFIX: &str = "SET NOEXEC OFF; SET FMTONLY OFF; SET XACT_ABORT ON; BEGIN TRY BEGIN TRAN; \
                      THROW 50000, 'x', 1; END TRY BEGIN CATCH END CATCH; ";

/// 배치가 끝날 때 서버가 트랜잭션을 롤백했다는 에러. 읽기 전용 연결에서는 늘 온다.
pub(crate) const ROLLED_BACK_AT_END: i32 = 3998;

/// 읽기 전용이 걸렸는지 보는 SQL과 걸렸을 때의 값.
pub(crate) const CHECK: &str = "SELECT XACT_STATE()";
pub(crate) const APPLIED: i64 = -1;

/// 읽기 전용이라 거절된 에러: 커밋할 수 없는 트랜잭션에서 로그에 쓰기와 `BEGIN TRAN`·`COMMIT`(3930), 트랜잭션 안에서 쓸 수 없는 문장(226, 574, 3021,
/// 6007, 6115), 머리글 때문에 배치의 첫 문장이 아니게 된 `CREATE PROCEDURE` 등(111).
const REFUSED: [i32; 7] = [3930, 226, 574, 3021, 6007, 6115, 111];
/// `SET SHOWPLAN_…`은 배치에 혼자 있어야 하는데 머리글이 앞에 붙는다.
const ALONE_IN_BATCH: i32 = 1067;

/// 서버에 보낼 배치. 읽기 전용을 풀 수 있는 문장이면 보내지 않고 에러를 돌려준다.
pub(crate) fn guarded(sql: &str) -> Result<String, ServerError> {
    if lifts_read_only(sql, SqlDialect::SqlServer) {
        return Err(ServerError {
            sqlstate: "".into(),
            message: tr!(
                "읽기 전용을 풀 수 있는 문장이라 서버에 보내지 않았습니다",
                "This statement could turn off read-only mode, so it was not sent to the server"
            )
            .into(),
            detail: None,
            hint: None,
            position: None,
            native_code: None,
        });
    }
    Ok(format!("{PREFIX}{sql}"))
}

/// 읽기 전용이라 난 에러에 까닭을 단다. 서버의 글(`The current transaction cannot be committed …`)만으로는 알 수 없다.
pub(crate) fn explain(mut err: ServerError) -> ServerError {
    err.hint = match err.native_code {
        Some(ALONE_IN_BATCH) => Some(
            tr!(
                "읽기 전용 연결에서는 실행 계획 설정을 켤 수 없습니다",
                "Execution plan settings cannot be turned on in a read-only connection"
            )
            .into(),
        ),
        Some(code) if REFUSED.contains(&code) => Some(
            tr!(
                "읽기 전용 연결에서는 쓰기와 트랜잭션 문장을 실행할 수 없습니다",
                "Write and transaction statements cannot be run in a read-only connection"
            )
            .into(),
        ),
        _ => err.hint,
    };
    err
}

#[cfg(test)]
mod tests {
    use dadb_core::ServerError;

    use super::{explain, guarded};

    fn error(code: i32) -> ServerError {
        ServerError {
            sqlstate: "".into(),
            message: "m".into(),
            detail: None,
            hint: None,
            position: None,
            native_code: Some(code),
        }
    }

    /// 사용자의 첫 줄이 배치의 첫 줄이어야 서버가 알리는 줄 번호가 맞는다.
    #[test]
    fn prefix_stays_on_first_line() {
        let batch = guarded("SELECT 1\nFROM t").unwrap();

        let (first, rest) = batch.split_once('\n').unwrap();
        assert!(first.ends_with(" SELECT 1"), "{first}");
        assert_eq!(rest, "FROM t");
    }

    #[test]
    fn statements_that_lift_read_only_are_refused() {
        for sql in [
            "ROLLBACK",
            "SELECT 1; rollback tran",
            "EXEC dbo.p",
            "EXEC (@sql)",
            "SET NOEXEC ON",
        ] {
            assert!(guarded(sql).is_err(), "{sql}");
        }
        for sql in [
            "SELECT 'ROLLBACK'",
            "EXEC sp_help 't'",
            "INSERT t VALUES (1)",
        ] {
            assert!(guarded(sql).is_ok(), "{sql}");
        }
    }

    #[test]
    fn refused_writes_tell_why() {
        assert!(explain(error(3930)).hint.unwrap().contains("쓰기"));
        assert!(explain(error(1067)).hint.unwrap().contains("실행 계획"));
        assert_eq!(explain(error(208)).hint, None);
    }
}
