//! 문장의 열 이름, 선언 타입, 출처를 읽는다.
//!
//! SQLite 엔진은 이름이 UTF-8인지 검사하지 않아, 옛 프로그램이 CP949로 쓴 이름이 든 DB가 있다. `rusqlite`의 안전한 함수
//! (`column_name`, `columns`, `decl_type`)는 그런 이름에서 패닉하고, 그러면 연결 스레드가 죽어 커밋하지 않은 변경까지
//! 잃는다. 바이트로 주는 안전한 함수가 없어 이 파일에서만 C 함수를 직접 부른다. 깨진 글자는 `U+FFFD`로 보인다.

use std::ffi::{CStr, c_char, c_int};
use std::ptr;

use dadb_core::OriginName;
use rusqlite::{Connection, ffi};

use crate::value::Described;

/// `sql`로 준비한 문장의 열 `width`개. `rusqlite`가 문장 포인터를 주지 않아 연결의 문장 목록에서 찾는다. 가상 테이블
/// (FTS5 등)도 같은 연결에 자기 문장을 준비해 두므로 글과 열 수가 맞는 것을 고른다. 없으면 `None`이다.
pub(crate) fn describe(conn: &Connection, sql: &str, width: usize) -> Option<Vec<Described>> {
    let width = c_int::try_from(width).ok()?;
    // SAFETY: 핸들을 이 함수 안에서만 쓰고 닫지 않는다. 연결은 이 스레드에서만 쓴다.
    let db = unsafe { conn.handle() };
    let mut statement = ptr::null_mut();
    loop {
        // SAFETY: `db`는 열린 연결이고, `statement`는 널이거나 바로 앞 호출이 준 문장이다. 그사이 닫은 문장이 없다.
        statement = unsafe { ffi::sqlite3_next_stmt(db, statement) };
        if statement.is_null() {
            return None;
        }
        // SAFETY: `statement`는 닫지 않은 문장이다. 돌려받은 글은 문장이 사는 동안 유효하고 여기서만 읽는다.
        let (text, columns) = unsafe {
            (
                bytes(ffi::sqlite3_sql(statement)),
                ffi::sqlite3_column_count(statement),
            )
        };
        // 문장의 글은 끝의 `;`까지라 `sql`의 앞부분이다.
        if columns == width
            && text.is_some_and(|text| !text.is_empty() && sql.as_bytes().starts_with(text))
        {
            break;
        }
    }
    let columns = (0..width).map(|index| {
        // SAFETY: `statement`는 닫지 않은 문장이고 `index`는 열 수보다 작다. 다음 호출이 앞의 글을 지울 수 있어 바로 복사한다.
        unsafe {
            Described {
                name: lossy(ffi::sqlite3_column_name(statement, index)).unwrap_or_default(),
                declared: lossy(ffi::sqlite3_column_decltype(statement, index)),
                origin: origin(statement, index),
            }
        }
    });
    Some(columns.collect())
}

/// 열이 온 테이블 열(#70). 엔진은 테이블 열에서 오지 않은 열(식, 서브쿼리 등)에 널을 준다. 이름이 UTF-8이 아니면
/// 버린다. 깨진 글자로 바꾼 이름으로 SQL을 만들면 다른 테이블을 가리킬 수 있다.
///
/// 번들 빌드는 `SQLITE_ENABLE_COLUMN_METADATA`를 켜고 컴파일한다(`libsqlite3-sys`).
///
/// # Safety
///
/// `statement`는 닫지 않은 문장이고 `index`는 열 수보다 작아야 한다.
unsafe fn origin(statement: *mut ffi::sqlite3_stmt, index: c_int) -> Option<OriginName> {
    // SAFETY: 부르는 쪽이 문장과 번호를 지킨다. 돌려받은 글은 문장이 사는 동안 유효하고 바로 복사한다.
    unsafe {
        Some(OriginName {
            schema: exact(ffi::sqlite3_column_database_name(statement, index))?,
            relation: exact(ffi::sqlite3_column_table_name(statement, index))?,
            column: exact(ffi::sqlite3_column_origin_name(statement, index))?,
        })
    }
}

/// C 문자열을 복사한다. 널이거나 UTF-8이 아니면 `None`이다.
///
/// # Safety
///
/// [`bytes`]와 같다.
unsafe fn exact(text: *const c_char) -> Option<Box<str>> {
    // SAFETY: 부르는 쪽이 같은 조건을 지킨다. 바로 복사한다.
    let bytes = unsafe { bytes(text) }?;
    std::str::from_utf8(bytes).ok().map(Box::from)
}

/// C 문자열의 바이트. 널이면 `None`이다.
///
/// # Safety
///
/// `text`는 널이거나, 돌려준 값을 쓰는 동안 바뀌지 않는 NUL로 끝나는 문자열이어야 한다.
unsafe fn bytes<'a>(text: *const c_char) -> Option<&'a [u8]> {
    // SAFETY: 널이 아니면 부르는 쪽이 NUL로 끝나는 문자열임을 지킨다.
    (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }.to_bytes())
}

/// C 문자열을 복사한다. UTF-8이 아닌 바이트는 `U+FFFD`로 바꾼다. 널이면 `None`이다.
///
/// # Safety
///
/// [`bytes`]와 같다.
unsafe fn lossy(text: *const c_char) -> Option<Box<str>> {
    // SAFETY: 부르는 쪽이 같은 조건을 지킨다. 바로 복사하므로 그 뒤에 바뀌어도 된다.
    unsafe { bytes(text) }.map(|text| String::from_utf8_lossy(text).into())
}
