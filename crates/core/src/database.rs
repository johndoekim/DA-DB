//! 서버의 DB(#161). 한 서버에 DB가 여럿이고 연결마다 하나만 보는 DB(PostgreSQL, SQL Server)에서 다른 DB의 이름과 지금 쓰는
//! DB를 나타낸다.

use std::sync::{Arc, Mutex, PoisonError};

/// DB 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseInfo {
    /// 서버가 준 원래 이름. 연결 설정의 DB 이름에 그대로 쓴다.
    pub name: Box<str>,
}

/// 이 연결에서 보이지 않는 다른 DB가 서버에 있을 수 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OtherDatabases {
    /// 없다. DB가 하나뿐이거나(SQLite) 스키마 목록이 이미 서버의 DB다(MySQL).
    #[default]
    None,
    /// 있을 수 있다. [`Connection::databases`](crate::Connection::databases)로 읽는다. 보려면 그 DB로 따로 연결한다.
    Listed,
}

/// 연결과 따로 지금 쓰는 DB의 이름을 읽는 칸.
/// [`Connection::database_watch`](crate::Connection::database_watch)로 받는다.
///
/// 드라이버가 서버 응답을 받을 때 바꾸고(SQL Server의 `USE`), 화면은 언제든 읽는다. 화면은 이 값으로 지금 어느 DB에
/// 실행하는지 보인다. 연결 설정의 이름으로 보이면 `USE` 뒤에 틀린다.
#[derive(Debug)]
pub struct DatabaseWatch(Mutex<Arc<str>>);

impl DatabaseWatch {
    /// `name`으로 시작하는 칸.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self(Mutex::new(Arc::from(name)))
    }

    /// 지금 DB의 이름. 서버가 알려 주지 않았으면 빈 글이다.
    #[must_use]
    pub fn get(&self) -> Arc<str> {
        // 이름을 통째로 바꾸기만 하므로 다른 스레드가 멈췄어도 값은 온전하다.
        Arc::clone(&self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// 이름을 바꾼다. 드라이버가 부른다.
    pub fn set(&self, name: &str) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Arc::from(name);
    }
}

#[cfg(test)]
mod tests {
    use super::DatabaseWatch;

    #[test]
    fn watch_keeps_last_set() {
        let watch = DatabaseWatch::new("app");
        let before = watch.get();
        watch.set("sales");

        assert_eq!((&*before, &*watch.get()), ("app", "sales"));
    }
}
