//! 콜드 스타트 측정용 준비 시각 기록.
//!
//! 측정 스크립트(`scripts/measure_startup.ps1`)가 환경변수에 결과 파일 경로를 넣고 앱을 띄운다.
//! 앱은 에디터에 포커스를 준 뒤 첫 프레임을 그린 시각을 그 파일에 쓰고 종료한다.
//! 환경변수가 없으면 아무것도 하지 않는다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 결과 파일 경로를 담는 환경변수 이름.
pub const STARTUP_PROBE_ENV: &str = "DADB_STARTUP_PROBE";

/// 환경변수 값에서 결과 파일 경로를 꺼낸다. 값이 없거나 비어 있으면 측정 모드가 아니다.
pub fn probe_path(value: Option<OsString>) -> Option<PathBuf> {
    value.filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// UNIX epoch 이후 밀리초를 10진 정수 문자열로 바꾼다. epoch 이전이면 `"0"`.
pub fn ready_stamp(now: SystemTime) -> String {
    now.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
        .to_string()
}

/// 준비 시각을 결과 파일에 쓴다. 스크립트와의 약속은 "밀리초 정수 한 줄"이다.
pub fn record_ready(path: &Path, now: SystemTime) -> std::io::Result<()> {
    std::fs::write(path, ready_stamp(now))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    use super::{probe_path, ready_stamp, record_ready};

    #[test]
    fn probe_path_is_none_without_value() {
        assert_eq!(probe_path(None), None);
        assert_eq!(probe_path(Some("".into())), None);
    }

    #[test]
    fn probe_path_keeps_given_path() {
        assert_eq!(
            probe_path(Some(r"C:\tmp\ready.txt".into())),
            Some(PathBuf::from(r"C:\tmp\ready.txt"))
        );
    }

    #[test]
    fn ready_stamp_is_epoch_millis() {
        let now = UNIX_EPOCH + Duration::from_millis(1_700_000_000_123);

        assert_eq!(ready_stamp(now), "1700000000123");
    }

    #[test]
    fn record_ready_writes_stamp() {
        let path = std::env::temp_dir().join(format!(
            "dadb_startup_probe_test_{}.txt",
            std::process::id()
        ));
        let now = UNIX_EPOCH + Duration::from_millis(1_700_000_000_123);

        record_ready(&path, now).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();

        assert_eq!(written.trim(), ready_stamp(now));
    }
}
