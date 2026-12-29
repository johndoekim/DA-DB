//! 엔진 라이브러리 파일의 자리.
//!
//! 실행 파일이 있는 폴더에서만 찾는다. `PATH`나 작업 폴더에서 찾으면 남이 둔 같은 이름의 파일이 앱 안에서 실행된다.

use std::io;
use std::path::PathBuf;

/// 라이브러리 파일의 이름. 공식 배포본의 이름 그대로다.
const FILE_NAME: &str = if cfg!(windows) {
    "duckdb.dll"
} else if cfg!(target_os = "macos") {
    "libduckdb.dylib"
} else {
    "libduckdb.so"
};

/// 라이브러리 파일이 있어야 하는 절대 경로. 개발 빌드는 실행 파일 옆에 없으면 저장소의 `target/duckdb/`를 본다
/// (`scripts/fetch_duckdb.ps1`이 거기에 받는다).
pub(crate) fn path() -> io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let beside = executable.with_file_name(FILE_NAME);
    #[cfg(debug_assertions)]
    if !beside.is_file() {
        let fetched = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../target/duckdb"
        ))
        .join(crate::ENGINE_VERSION)
        .join(FILE_NAME);
        if let Ok(fetched) = std::path::absolute(fetched)
            && fetched.is_file()
        {
            return Ok(fetched);
        }
    }
    Ok(beside)
}
