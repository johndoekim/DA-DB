//! 연결의 트랜잭션 상태.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::sql_check::SqlDialect;

/// 연결의 트랜잭션 상태. 서버(SQLite는 엔진)가 마지막으로 알려 준 값이다.
///
/// 화면은 연결을 버리기 전에 이 값으로 물을지 정한다. 연결을 버리면 서버가 열린 트랜잭션을 롤백한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransactionStatus {
    /// 트랜잭션 밖. 문장마다 자동으로 커밋된다.
    #[default]
    Idle,
    /// 트랜잭션 안(`BEGIN` 뒤, MySQL `autocommit = 0`에서 문장을 실행한 뒤 등). 아직 커밋하지 않았다.
    InTransaction,
    /// 실패한 트랜잭션(PostgreSQL). `ROLLBACK`이나 `ROLLBACK TO SAVEPOINT`까지 서버가 문장을 거절한다.
    Failed,
}

impl TransactionStatus {
    const fn to_u8(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::InTransaction => 1,
            Self::Failed => 2,
        }
    }

    const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::InTransaction,
            2 => Self::Failed,
            _ => Self::Idle,
        }
    }
}

/// 커밋 방식(#63).
///
/// 자동 커밋은 트랜잭션 밖의 문장마다 커밋된다. 수동 커밋은 트랜잭션 밖에서 문장을 실행하면 트랜잭션이 열리고,
/// `COMMIT`이나 `ROLLBACK`으로 끝낼 때까지 이어진다. PostgreSQL 서버와 SQLite 엔진에는 자동 커밋 끄기가 없어
/// 드라이버가 문장 앞에 `BEGIN`을 보낸다([`crate::begins_implicitly`]). MySQL 드라이버는 `SET autocommit`을 쓴다(DDL은
/// 그래도 저절로 커밋된다).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommitMode {
    /// 자동 커밋. 트랜잭션 밖의 문장마다 커밋된다.
    #[default]
    Auto,
    /// 수동 커밋. `COMMIT`이나 `ROLLBACK`까지 트랜잭션이 이어진다.
    Manual,
}

/// 앱이 값을 넣거나 타입을 바꾸는 동안만 세션을 엄격하게 두는 문장(#169, #172). 엄격하지 않은 `MySQL` 서버는 열보다 긴 글을
/// 잘라 넣고 경고만 한다. 다른 DB는 늘 거절한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrictMode {
    /// 지금 설정을 적어 두고 켠다.
    pub on: &'static str,
    /// 적어 둔 설정으로 되돌린다.
    pub restore: &'static str,
}

impl StrictMode {
    /// `dialect`의 문장. 켤 것이 없으면 `None`이다.
    #[must_use]
    pub fn new(dialect: SqlDialect) -> Option<Self> {
        (dialect == SqlDialect::MySql).then_some(Self {
            on: "SET @dadb_sql_mode = @@SESSION.sql_mode, SESSION sql_mode = \
                 CONCAT_WS(',', NULLIF(@@SESSION.sql_mode, ''), 'STRICT_ALL_TABLES')",
            restore: "SET SESSION sql_mode = @dadb_sql_mode",
        })
    }
}

/// 셀 편집의 저장을 감싸는 문장들(#71, #77). 문장마다 따로 보낸다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditTransaction {
    /// 트랜잭션 밖에서 새 트랜잭션을 연다.
    pub begin: &'static str,
    /// 이미 열린 트랜잭션 안에서 쓸 저장점. 저장점이 없는 DB([`SqlDialect::has_savepoints`])는 `None`이다. 그때는 열린
    /// 트랜잭션 안에서 저장하지 않는다.
    pub savepoint: Option<EditSavepoint>,
}

/// 열린 트랜잭션 안의 저장 하나를 감싸는 저장점의 문장들.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditSavepoint {
    /// 저장점을 만든다.
    pub open: &'static str,
    /// 저장점을 지운다. 지우는 문장이 없는 DB(SQL Server)는 `None`이다. 남은 저장점은 트랜잭션이 끝날 때 사라진다.
    pub release: Option<&'static str>,
    /// 저장점까지 되돌린다.
    pub rollback: &'static str,
}

impl EditTransaction {
    /// `dialect`와 지금 커밋 방식에 맞는 문장들. 트랜잭션이 없는 DB면 `None`이다. 저장점 이름은 사용자의 것과 겹치지 않을
    /// 이름이다.
    ///
    /// SQL Server의 여는 문장은 `NOCOUNT`도 끈다. 켜져 있으면 서버가 영향받은 행 수를 알리지 않아, 문장마다 행 하나가
    /// 바뀌었는지 볼 수 없다. 수동 커밋에서는 `BEGIN TRAN`이 트랜잭션을 둘 겹쳐 열어 커밋 한 번으로 저장되지 않으므로, 여는 동안만
    /// 수동 커밋을 끈다.
    #[must_use]
    pub fn new(dialect: SqlDialect, mode: CommitMode) -> Option<Self> {
        match dialect {
            SqlDialect::ClickHouse => None,
            SqlDialect::Postgres | SqlDialect::MySql | SqlDialect::Sqlite => Some(Self {
                begin: "BEGIN",
                savepoint: Some(EditSavepoint {
                    open: "SAVEPOINT dadb_edit",
                    release: Some("RELEASE SAVEPOINT dadb_edit"),
                    rollback: "ROLLBACK TO SAVEPOINT dadb_edit",
                }),
            }),
            SqlDialect::DuckDb => Some(Self {
                begin: "BEGIN",
                savepoint: None,
            }),
            SqlDialect::SqlServer => Some(Self {
                begin: match mode {
                    CommitMode::Auto => "SET NOCOUNT OFF; BEGIN TRAN",
                    CommitMode::Manual => {
                        "SET NOCOUNT OFF; SET IMPLICIT_TRANSACTIONS OFF; BEGIN TRAN; \
                         SET IMPLICIT_TRANSACTIONS ON"
                    }
                },
                savepoint: Some(EditSavepoint {
                    open: "SET NOCOUNT OFF; SAVE TRAN dadb_edit",
                    release: None,
                    rollback: "ROLLBACK TRAN dadb_edit",
                }),
            }),
        }
    }
}

/// 문장 하나를 감싸, 실패해도 트랜잭션을 이어 갈 수 있게 하는 저장점의 문장들(#169).
///
/// `PostgreSQL`은 문장 하나가 실패하면 트랜잭션 전체가 멈춘다. `DuckDB`도 그렇지만 저장점이 없다. 다른 DB는 실패한 문장만
/// 되돌리므로 필요 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatementGuard {
    /// 문장 앞에 저장점을 만든다.
    pub open: &'static str,
    /// 저장점을 지운다.
    pub release: &'static str,
    /// 실패한 문장을 되돌린다.
    pub rollback: &'static str,
}

impl StatementGuard {
    /// `dialect`에서 쓸 문장들. 필요 없으면 `None`이다. 이름은 [`EditTransaction`]의 저장점과도 겹치지 않는다.
    #[must_use]
    pub const fn new(dialect: SqlDialect) -> Option<Self> {
        match dialect {
            SqlDialect::Postgres => Some(Self {
                open: "SAVEPOINT dadb_part",
                release: "RELEASE SAVEPOINT dadb_part",
                rollback: "ROLLBACK TO SAVEPOINT dadb_part",
            }),
            SqlDialect::MySql
            | SqlDialect::Sqlite
            | SqlDialect::SqlServer
            | SqlDialect::ClickHouse
            | SqlDialect::DuckDb => None,
        }
    }
}

/// 연결과 따로 트랜잭션 상태를 읽는 칸. [`Connection::transaction_watch`](crate::Connection::transaction_watch)로
/// 받는다.
///
/// 드라이버가 서버 응답을 받을 때 바꾸고, 화면은 언제든(다른 스레드에서, 결과 스트림이 연결을 빌리는 동안에도)
/// 읽는다.
#[derive(Debug, Default)]
pub struct TransactionWatch(AtomicU8);

impl TransactionWatch {
    /// [`TransactionStatus::Idle`]로 시작하는 칸.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 지금 상태.
    #[must_use]
    pub fn get(&self) -> TransactionStatus {
        TransactionStatus::from_u8(self.0.load(Ordering::SeqCst))
    }

    /// 상태를 바꾼다. 드라이버가 부른다.
    pub fn set(&self, status: TransactionStatus) {
        self.0.store(status.to_u8(), Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::{TransactionStatus, TransactionWatch};

    #[test]
    fn watch_starts_idle_and_keeps_last_set() {
        let watch = TransactionWatch::new();
        assert_eq!(watch.get(), TransactionStatus::Idle);

        for status in [
            TransactionStatus::InTransaction,
            TransactionStatus::Failed,
            TransactionStatus::Idle,
        ] {
            watch.set(status);
            assert_eq!(watch.get(), status);
        }
    }
}
