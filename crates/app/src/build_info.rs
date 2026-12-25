//! 이 빌드가 무엇인지(#116). 설정 창의 `정보`, 로그, 크래시 기록이 같은 값을 쓴다.

use dadb_core::tr;

/// 앱 버전. `Cargo.toml`의 `version`이다.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 배포 빌드를 만든 커밋. `scripts/package.ps1`이 넣는다. 개발 빌드에는 없다.
pub const COMMIT: Option<&str> = option_env!("DADB_BUILD_COMMIT");

/// 화면과 기록에 쓰는 빌드 이름.
pub fn build_label() -> &'static str {
    match COMMIT {
        Some(commit) => commit,
        None => tr!("개발 빌드", "Development build"),
    }
}
