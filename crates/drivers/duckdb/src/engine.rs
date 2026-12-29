//! `DuckDB` 엔진의 안전한 껍데기. `unsafe`는 여기와 [`crate::kind`], [`crate::vector`]에만 있다.
//!
//! 엔진은 실행 파일에 들어 있지 않다. `DuckDB`에 처음 연결할 때 라이브러리 파일을 부르고, 부른 뒤에는 내리지 않는다. 수명은
//! 빌림으로 묶는다: 준비한 문장([`Statement`]), 시작한 문장([`Started`]), 결과([`Answer`])는 연결([`Session`])을 빌린다.
//! 묶음([`Chunk`])은 받은 뒤 결과와 따로 산다.

use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};

use dadb_core::{AccessMode, Value};
use libloading::Library;

use crate::exit;
use crate::ffi::{Api, Handle, RawResult, SUCCESS};
use crate::kind::Kind;
use crate::vector::Column;

/// 함께 배포하는 라이브러리의 버전. C API v1의 없어질 함수를 쓰므로 이 버전만 받는다.
pub const ENGINE_VERSION: &str = "v2.0.1";

/// 여는 설정.
///
/// - 확장을 네트워크로 저절로 내려받지 않는다. `https://` 파일을 읽는 문장 하나가 바깥으로 연결을 만든다.
/// - 오류를 JSON으로 받는다. 글로 받으면 오류가 난 자리를 알 수 없다.
const OPTIONS: [(&CStr, &CStr); 2] = [
    (c"autoinstall_known_extensions", c"false"),
    (c"errors_as_json", c"true"),
];

/// 결과의 종류(`duckdb_result_type`).
const RETURNS_CHANGED_ROWS: i32 = 1;
const RETURNS_ROWS: i32 = 3;

/// 트랜잭션을 열거나 닫는 문장의 종류(`duckdb_statement_type`).
const TRANSACTION_STATEMENT: i32 = 10;

/// 라이브러리를 부르지 못한 이유.
#[derive(Debug)]
pub(crate) enum LoadError {
    /// 그 자리에 파일이 없다.
    Missing,
    /// 파일은 있는데 부르지 못했다(손상, 다른 아키텍처, 필요한 함수가 없음).
    Broken(libloading::Error),
    /// 다른 버전이다.
    OtherVersion { found: String },
}

/// 엔진이 돌려준 오류. 글의 해석은 [`crate::error`]가 한다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Fault {
    pub(crate) text: String,
}

/// 부른 라이브러리 하나와 인스턴스 캐시. 프로세스가 끝날 때까지 산다.
pub(crate) struct Engine {
    api: Api,
    /// 같은 파일을 여는 연결들이 인스턴스 하나를 나눠 쓰게 한다. 엔진 안에서 잠근다.
    cache: Handle,
}

// SAFETY: 함수 포인터는 바뀌지 않고, 캐시는 엔진이 안에서 잠근다.
unsafe impl Send for Engine {}
// SAFETY: 위와 같다.
unsafe impl Sync for Engine {}

/// 부른 엔진. 실패는 남기지 않아, 파일을 갖다 놓으면 앱을 다시 켜지 않아도 된다.
static ENGINE: Mutex<Option<&'static Engine>> = Mutex::new(None);

impl Engine {
    /// 이미 불렀는지. 다른 스레드가 부르는 중이면 아직 아니다.
    pub(crate) fn is_loaded() -> bool {
        ENGINE.try_lock().is_ok_and(|loaded| loaded.is_some())
    }

    /// `library` 파일을 부른다. 이미 불렀으면 그것을 돌려준다.
    pub(crate) fn load(library: &Path) -> Result<&'static Self, LoadError> {
        let mut loaded = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(engine) = *loaded {
            return Ok(engine);
        }
        // 절대 경로로만 부른다. 이름만 주면 작업 폴더나 PATH에 남이 둔 파일이 실행된다.
        if !library.is_absolute() || !library.is_file() {
            return Err(LoadError::Missing);
        }
        // SAFETY: 배포본에 함께 넣은 공식 라이브러리다. 불러올 때 도는 코드는 C 런타임의 초기화뿐이다.
        let library = unsafe { open_library(library) }.map_err(LoadError::Broken)?;
        // SAFETY: 공식 라이브러리이고, 선언은 그 버전의 헤더와 같다. 버전은 바로 아래에서 본다.
        let api = unsafe { Api::new(library) }.map_err(LoadError::Broken)?;
        // SAFETY: 인자가 없고, 엔진이 들고 있는 정적 글을 준다.
        let found = unsafe { text((api.library_version)()) };
        if found != ENGINE_VERSION {
            return Err(LoadError::OtherVersion { found });
        }
        // SAFETY: 인자가 없다.
        let cache = unsafe { (api.create_instance_cache)() };
        let engine: &'static Self = Box::leak(Box::new(Self { api, cache }));
        *loaded = Some(engine);
        Ok(engine)
    }

    /// `path`의 DB에 연결한다. 파일이 없으면 만든다(읽기 전용이면 오류다).
    pub(crate) fn open(&'static self, path: &CStr, access: AccessMode) -> Result<Session, Fault> {
        let mut database = ptr::null_mut();
        let mut message: *mut c_char = ptr::null_mut();
        let mut config = self.config(access)?;
        // SAFETY: 포인터는 모두 살아 있는 지역 변수나 이 엔진이 만든 것이다.
        let state = unsafe {
            (self.api.get_or_create_from_cache)(
                self.cache,
                path.as_ptr(),
                &raw mut database,
                config,
                &raw mut message,
            )
        };
        // SAFETY: 위에서 만든 설정을 한 번만 버린다.
        unsafe { (self.api.destroy_config)(&raw mut config) };
        if state != SUCCESS {
            return Err(Fault {
                text: self.take_text(message),
            });
        }
        let mut connection = ptr::null_mut();
        // SAFETY: 방금 연 DB다.
        if unsafe { (self.api.connect)(database, &raw mut connection) } != SUCCESS {
            // SAFETY: 방금 연 DB를 한 번만 닫는다.
            unsafe { (self.api.close)(&raw mut database) };
            return Err(Fault::default());
        }
        let interrupter = Arc::new(Interrupter {
            engine: self,
            connection: Mutex::new(Some(Connected(connection))),
        });
        exit::watch(&interrupter);
        Ok(Session {
            engine: self,
            database,
            connection,
            interrupter,
        })
    }

    fn config(&self, access: AccessMode) -> Result<Handle, Fault> {
        let mut config = ptr::null_mut();
        // SAFETY: 지역 변수에 새 설정을 받는다.
        if unsafe { (self.api.create_config)(&raw mut config) } != SUCCESS {
            return Err(Fault::default());
        }
        let access = match access {
            AccessMode::ReadOnly => c"READ_ONLY",
            AccessMode::ReadWrite => c"READ_WRITE",
        };
        for (name, value) in OPTIONS.into_iter().chain([(c"access_mode", access)]) {
            // SAFETY: 방금 만든 설정과 0으로 끝나는 글이다.
            if unsafe { (self.api.set_config)(config, name.as_ptr(), value.as_ptr()) } != SUCCESS {
                // SAFETY: 방금 만든 설정을 한 번만 버린다.
                unsafe { (self.api.destroy_config)(&raw mut config) };
                return Err(Fault {
                    text: format!("unknown option {}", name.to_string_lossy()),
                });
            }
        }
        Ok(config)
    }

    /// 엔진이 새로 만들어 준 글을 옮기고 버린다. 없으면 빈 글이다.
    pub(crate) fn take_text(&self, from: *mut c_char) -> String {
        if from.is_null() {
            return String::new();
        }
        // SAFETY: 엔진이 준 0으로 끝나는 글이고, 옮긴 뒤 한 번만 버린다.
        unsafe {
            let copied = text(from);
            (self.api.free)(from.cast());
            copied
        }
    }

    pub(crate) fn api(&self) -> &Api {
        &self.api
    }
}

/// 라이브러리 파일을 부른다. 그 파일이 기대는 것도 같은 폴더와 시스템 폴더에서만 찾는다.
///
/// # Safety
///
/// 믿을 수 있는 파일이어야 한다. 부르면 그 안의 초기화 코드가 돈다.
#[cfg(windows)]
unsafe fn open_library(file: &Path) -> Result<Library, libloading::Error> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library as Loaded,
    };
    let places = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    // SAFETY: 부르는 쪽이 보장한다.
    unsafe { Loaded::load_with_flags(file, places) }.map(Into::into)
}

/// 라이브러리 파일을 부른다.
///
/// # Safety
///
/// 믿을 수 있는 파일이어야 한다. 부르면 그 안의 초기화 코드가 돈다.
#[cfg(not(windows))]
unsafe fn open_library(file: &Path) -> Result<Library, libloading::Error> {
    // SAFETY: 부르는 쪽이 보장한다.
    unsafe { Library::new(file) }
}

/// 0으로 끝나는 글을 옮긴다. 없으면 빈 글이다.
///
/// # Safety
///
/// `from`이 비었거나 0으로 끝나는 살아 있는 글이어야 한다.
unsafe fn text(from: *const c_char) -> String {
    if from.is_null() {
        return String::new();
    }
    // SAFETY: 부르는 쪽이 보장한다.
    unsafe { CStr::from_ptr(from) }
        .to_string_lossy()
        .into_owned()
}

/// 연결 포인터. 스레드 사이로 옮기려고 감싼다.
struct Connected(Handle);

// SAFETY: 멈추기(`duckdb_interrupt`)에만 쓴다. 엔진이 다른 스레드에서 부르라고 만든 함수다.
unsafe impl Send for Connected {}

/// 다른 스레드에서 실행 중인 문장을 멈춘다. 연결이 닫혔으면 아무 일도 하지 않는다.
pub(crate) struct Interrupter {
    engine: &'static Engine,
    /// 연결을 닫기 전에 비운다. 잠금이 있어 닫는 중인 연결에 부르지 않는다.
    connection: Mutex<Option<Connected>>,
}

impl Interrupter {
    pub(crate) fn interrupt(&self) {
        let connection = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(Connected(connection)) = &*connection {
            // SAFETY: 잠금을 쥐고 있어 연결이 아직 닫히지 않았다.
            unsafe { (self.engine.api.interrupt)(*connection) };
        }
    }
}

/// 연결 하나. 연 스레드에서만 쓴다(포인터라 `Send`가 아니다).
pub(crate) struct Session {
    engine: &'static Engine,
    database: Handle,
    connection: Handle,
    interrupter: Arc<Interrupter>,
}

impl Session {
    pub(crate) fn interrupter(&self) -> Arc<Interrupter> {
        Arc::clone(&self.interrupter)
    }

    /// 문장 하나를 준비한다. 문장이 둘 이상이거나 없으면 오류다.
    pub(crate) fn prepare(&self, sql: &str) -> Result<Statement<'_>, Fault> {
        let sql = CString::new(sql).map_err(|err| Fault {
            text: err.to_string(),
        })?;
        let mut statement = Statement {
            session: self,
            handle: ptr::null_mut(),
        };
        // SAFETY: 살아 있는 연결과 0으로 끝나는 글이다.
        let state = unsafe {
            (self.engine.api.prepare)(self.connection, sql.as_ptr(), &raw mut statement.handle)
        };
        if state == SUCCESS {
            return Ok(statement);
        }
        // SAFETY: 실패한 준비도 오류 글을 들고 있다. 글은 문장을 버리기 전까지 산다.
        let text = unsafe { text((self.engine.api.prepare_error)(statement.handle)) };
        Err(Fault { text })
    }

    /// 앱이 만든 문장 하나를 실행하고 행을 모두 받는다. `values`는 `$1`부터의 값이다.
    pub(crate) fn rows(&self, sql: &str, values: &[&str]) -> Result<Vec<Vec<Value>>, Fault> {
        let mut statement = self.prepare(sql)?;
        for (index, value) in (1..).zip(values) {
            statement.bind(index, value)?;
        }
        let mut answer = statement.start()?.finish()?;
        let kinds: Vec<Kind> = answer.columns().into_iter().map(|(_, kind)| kind).collect();
        let mut rows = Vec::new();
        while let Some(chunk) = answer.next()? {
            let columns = Column::all(&chunk, &kinds);
            rows.extend(
                (0..chunk.rows())
                    .map(|row| columns.iter().map(|column| column.value(row)).collect()),
            );
        }
        Ok(rows)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // 멈추기가 닫힌 연결을 부르지 않게 먼저 비운다.
        *self
            .interrupter
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        // SAFETY: 이 연결과 DB를 한 번만 닫는다. 빌린 결과는 이미 없다.
        unsafe {
            (self.engine.api.disconnect)(&raw mut self.connection);
            (self.engine.api.close)(&raw mut self.database);
        }
    }
}

/// 준비한 문장.
pub(crate) struct Statement<'s> {
    session: &'s Session,
    handle: Handle,
}

impl<'s> Statement<'s> {
    fn api(&self) -> &'static Api {
        &self.session.engine.api
    }

    /// 값을 넣어야 하는 매개변수의 수.
    pub(crate) fn parameters(&self) -> u64 {
        // SAFETY: 준비한 문장이다.
        unsafe { (self.api().nparams)(self.handle) }
    }

    /// 트랜잭션을 열거나 닫는 문장인지.
    pub(crate) fn is_transaction(&self) -> bool {
        // SAFETY: 준비한 문장이다.
        unsafe { (self.api().prepared_statement_type)(self.handle) == TRANSACTION_STATEMENT }
    }

    fn bind(&mut self, index: u64, value: &str) -> Result<(), Fault> {
        let value = CString::new(value).map_err(|err| Fault {
            text: err.to_string(),
        })?;
        // SAFETY: 준비한 문장과 0으로 끝나는 글이다. 엔진은 글을 옮겨 간다.
        match unsafe { (self.api().bind_varchar)(self.handle, index, value.as_ptr()) } {
            SUCCESS => Ok(()),
            _ => Err(Fault {
                text: format!("no parameter ${index}"),
            }),
        }
    }

    /// 시작한다. 돌아온 뒤의 멈추기([`Interrupter`])는 이 문장에 걸린다.
    pub(crate) fn start(self) -> Result<Started<'s>, Fault> {
        let mut started = Started {
            handle: ptr::null_mut(),
            statement: self,
        };
        let api = started.statement.api();
        // SAFETY: 준비한 문장이다. 실패해도 `Started`가 버린다.
        let state = unsafe {
            (api.pending_prepared_streaming)(started.statement.handle, &raw mut started.handle)
        };
        if state == SUCCESS {
            return Ok(started);
        }
        // SAFETY: 실패한 시작도 오류 글을 들고 있다. 바로 옮긴다.
        let text = unsafe { text((api.pending_error)(started.handle)) };
        Err(Fault { text })
    }
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        // SAFETY: 이 문장을 한 번만 버린다. 비어 있으면 아무 일도 하지 않는다.
        unsafe { (self.api().destroy_prepare)(&raw mut self.handle) };
    }
}

/// 시작한 문장. 아직 결과가 없다.
pub(crate) struct Started<'s> {
    handle: Handle,
    /// 이보다 늦게 버린다(칸은 적은 차례로 버리고, 이 값의 `Drop`이 그보다 먼저 돈다).
    statement: Statement<'s>,
}

impl<'s> Started<'s> {
    /// 결과가 나오기 시작할 때까지 돌린다. 쓰기 문장은 끝까지 돈다.
    pub(crate) fn finish(self) -> Result<Answer<'s>, Fault> {
        let mut answer = Answer {
            raw: RawResult::EMPTY,
            started: self,
        };
        // SAFETY: 시작한 문장이고, 결과는 `Answer`가 버린다.
        let state =
            unsafe { (answer.api().execute_pending)(answer.started.handle, &raw mut answer.raw) };
        match answer.fault() {
            Some(fault) => Err(fault),
            None if state != SUCCESS => Err(Fault::default()),
            None => Ok(answer),
        }
    }
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        // SAFETY: 이 값을 한 번만 버린다. 비어 있으면 아무 일도 하지 않는다.
        unsafe { (self.statement.api().destroy_pending)(&raw mut self.handle) };
    }
}

/// 문장이 돌려주는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Returns {
    /// 행.
    Rows,
    /// 바뀐 행의 수 하나.
    ChangedRows,
    /// 없음.
    Nothing,
}

/// 문장 하나의 결과. 버리면 엔진이 문장을 멈춘다.
pub(crate) struct Answer<'s> {
    raw: RawResult,
    /// 결과보다 늦게 버린다(결과는 이 값의 `Drop`이 먼저 버린다).
    started: Started<'s>,
}

impl Answer<'_> {
    fn engine(&self) -> &'static Engine {
        self.started.statement.session.engine
    }

    fn api(&self) -> &'static Api {
        &self.engine().api
    }

    pub(crate) fn returns(&self) -> Returns {
        // SAFETY: 살아 있는 결과다. 값으로 넘겨도 엔진은 안의 포인터를 버리지 않는다.
        match unsafe { (self.api().result_return_type)(self.raw) } {
            RETURNS_ROWS => Returns::Rows,
            RETURNS_CHANGED_ROWS => Returns::ChangedRows,
            _ => Returns::Nothing,
        }
    }

    /// 아직 도는 문장인지. 쓰기 문장(`RETURNING`)은 결과를 받기 전에 끝나 있어, 멈춰도 되돌려지지 않는다.
    pub(crate) fn is_running(&self) -> bool {
        // SAFETY: 살아 있는 결과다.
        unsafe { (self.api().result_is_streaming)(self.raw) }
    }

    /// 열의 이름과 타입.
    pub(crate) fn columns(&mut self) -> Vec<(String, Kind)> {
        let (engine, api) = (self.engine(), self.api());
        // SAFETY: 살아 있는 결과다.
        let count = unsafe { (api.column_count)(&raw mut self.raw) };
        (0..count)
            .map(|index| {
                // SAFETY: 살아 있는 결과다. 이름은 결과가 들고 있어 바로 옮긴다.
                let name = unsafe { text((api.column_name)(&raw mut self.raw, index)) };
                // SAFETY: 살아 있는 결과다. 새로 만들어 준 설명은 `Kind::take`가 버린다.
                let described = unsafe { (api.column_logical_type)(&raw mut self.raw, index) };
                (name, Kind::take(engine, described))
            })
            .collect()
    }

    /// 다음 묶음. 끝났으면 `None`이다.
    pub(crate) fn next(&mut self) -> Result<Option<Chunk>, Fault> {
        // SAFETY: 살아 있는 결과다.
        let handle = unsafe { (self.api().fetch_chunk)(self.raw) };
        if handle.is_null() {
            return self.fault().map_or(Ok(None), Err);
        }
        Ok(Some(Chunk {
            engine: self.engine(),
            handle,
        }))
    }

    fn fault(&mut self) -> Option<Fault> {
        // SAFETY: 살아 있는 결과다. 오류 글은 결과가 들고 있어 바로 옮긴다.
        unsafe {
            let message = (self.api().result_error)(&raw mut self.raw);
            (!message.is_null()).then(|| Fault {
                text: text(message),
            })
        }
    }
}

impl Drop for Answer<'_> {
    fn drop(&mut self) {
        // SAFETY: 이 결과를 한 번만 버린다.
        unsafe { (self.api().destroy_result)(&raw mut self.raw) };
    }
}

/// 행 묶음 하나(많아야 2,048행). 엔진이 새로 만들어 넘긴 것이라 결과를 닫은 뒤에도 유효하다.
pub(crate) struct Chunk {
    engine: &'static Engine,
    handle: Handle,
}

impl Chunk {
    pub(crate) fn rows(&self) -> usize {
        // SAFETY: 살아 있는 묶음이다.
        let rows = unsafe { (self.engine.api.data_chunk_get_size)(self.handle) };
        usize::try_from(rows).unwrap_or(0)
    }

    /// `index`번째 열의 벡터. 묶음이 살아 있는 동안만 쓴다.
    pub(crate) fn vector(&self, index: u64) -> Handle {
        // SAFETY: 살아 있는 묶음이고, 열 번호는 결과의 열 수보다 작다.
        unsafe { (self.engine.api.data_chunk_get_vector)(self.handle, index) }
    }

    pub(crate) fn engine(&self) -> &'static Engine {
        self.engine
    }
}

impl Drop for Chunk {
    fn drop(&mut self) {
        // SAFETY: 이 묶음을 한 번만 버린다.
        unsafe { (self.engine.api.destroy_data_chunk)(&raw mut self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use dadb_core::ConnectError;

    use super::{Engine, LoadError};
    use crate::error::load_error;

    /// 사용자가 볼 글과 자세한 이유.
    fn told(library: &Path) -> (String, bool) {
        let err = Engine::load(library).map(|_| ()).unwrap_err();
        let ConnectError::Rejected(err) = load_error(&err, library) else {
            panic!("거절이어야 한다");
        };
        assert!(err.message.contains(&*library.to_string_lossy()), "{err}");
        (err.message.into(), err.detail.is_some())
    }

    /// 파일이 없거나 망가졌으면 무엇을 할지 알린다. 앱은 계속 돈다.
    #[test]
    fn a_missing_or_broken_library_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("엔진.dll");
        let (missing, detail) = told(&library);
        assert!(!detail, "{missing}");
        std::fs::write(&library, "라이브러리가 아니다").unwrap();
        let (broken, detail) = told(&library);
        assert!(detail, "{broken}");
        assert_ne!(missing, broken);
    }

    /// 이름만으로는 찾지 않는다. 작업 폴더나 `PATH`의 파일을 부르게 된다.
    #[test]
    fn a_relative_path_is_not_searched() {
        for name in ["duckdb.dll", "kernel32.dll", "libc.so.6"] {
            assert!(matches!(
                Engine::load(Path::new(name)),
                Err(LoadError::Missing)
            ));
        }
    }
}
