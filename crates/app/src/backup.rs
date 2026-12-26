//! DB의 기본 도구로 백업하고 복원하기(#171): 도구 찾기([`find`]), 돌리기([`run`]), SSH 터널로 잇는 포트([`port`]).
//!
//! 도구의 이름과 인자는 드라이버([`dadb_core::BackupTools`])가 정한다. 여기서는 어느 DB인지 모른다. 도구의 명령줄과 글은
//! 진단 기록에 남기지 않는다. 테이블 이름과 틀린 값이 들 수 있다.

mod feed;
pub mod find;
mod port;
pub mod run;

#[cfg(test)]
pub mod fake_tool;

use std::path::Path;

use dadb_core::ToolText;
use tokio::process::Command;

/// 도구에 글자를 그대로 넘길 수 있는지. 스스로 유니코드로 읽지 않는 도구에는 Windows가 시스템 코드 페이지로 바꿔 준다.
#[cfg(windows)]
pub fn tool_text() -> ToolText {
    // SAFETY: 인자가 없고 시스템 설정을 읽기만 한다.
    match unsafe { windows::Win32::Globalization::GetACP() } {
        windows::Win32::Globalization::CP_UTF8 => ToolText::Utf8,
        _ => ToolText::CodePage,
    }
}

#[cfg(not(windows))]
pub fn tool_text() -> ToolText {
    ToolText::Utf8
}

/// 창을 띄우지 않고 `program`을 돌릴 준비를 한다. 콘솔 프로그램은 Windows에서 검은 창을 띄운다.
fn quiet_process(program: &Path) -> Command {
    #[cfg_attr(
        not(windows),
        expect(unused_mut, reason = "Windows에서만 깃발을 더한다")
    )]
    let mut process = Command::new(program);
    #[cfg(windows)]
    process.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    process
}
