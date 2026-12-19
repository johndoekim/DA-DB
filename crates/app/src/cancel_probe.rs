//! 쿼리 취소 측정(`DADB_CANCEL_PROBE`). 측정 스크립트가 결과 파일 경로를 넣는다.
//!
//! 측정 모드 연결(`DADB_PROBE_CONNECT`)로 연결해 오래 걸리는 문장([`CancelProbe::sql`])을 실행하고, 실행 중이 된 지
//! 1초 뒤 취소 버튼과 같은 처리를 부른다. 그 시각, 바로 다음 프레임의 시각과 상태 줄, "취소됨"이 된
//! 시각을 결과 파일에 쓴다. 서버 쪽(그 연결이 `active`에서 벗어난 시각)은 스크립트가 관찰한다.
//! 시각은 모두 Unix 밀리초라 스크립트의 시각과 바로 비교한다.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::{App, Entity, Window};

use crate::probe_file::write_new;
use crate::query_state::{Elapsed, Progress, QueryState};
use crate::result_panel::ResultPanel;

/// 결과 파일 경로를 담는 환경변수 이름.
pub const CANCEL_PROBE_ENV: &str = "DADB_CANCEL_PROBE";
/// 취소할 문장을 담는 환경변수 이름. 측정 모드 연결의 드라이버에 맞는 문장을 측정 스크립트가 정한다.
pub const CANCEL_PROBE_SQL_ENV: &str = "DADB_CANCEL_PROBE_SQL";
/// 문장을 주지 않았을 때의 것(PostgreSQL). 서버에서 60초 동안 실행 중으로 남는다.
const DEFAULT_SQL: &str = "SELECT pg_sleep(60)";

/// 측정 설정.
pub struct CancelProbe {
    /// 결과 파일.
    pub path: PathBuf,
    /// 취소할 문장.
    pub sql: String,
}

/// 취소할 문장을 읽는다.
pub fn cancel_sql(text: Option<String>) -> String {
    text.filter(|sql| !sql.is_empty())
        .unwrap_or_else(|| DEFAULT_SQL.to_owned())
}

/// 실행 중이 된 뒤 취소하기까지 기다리는 시간. 서버가 실제로 쿼리를 돌리는 중에 취소하려는 것이다.
const WAIT_BEFORE_CANCEL: Duration = Duration::from_secs(1);
/// 연결하고 실행이 시작되기까지, 취소가 끝나기까지 기다리는 최대 시간.
const GIVE_UP: Duration = Duration::from_mins(1);
/// 취소된 뒤 앱을 바로 끝내지 않고 남겨 두는 시간. 스크립트가 연결이 그대로인지 본다.
const LINGER: Duration = Duration::from_secs(2);

/// 결과 파일의 한 줄: `이름<탭>Unix 밀리초<탭>설명`.
pub fn format_line(name: &str, unix_ms: u128, detail: &str) -> String {
    format!("{name}\t{unix_ms}\t{detail}")
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

enum Phase {
    WaitRunning,
    Running { since: Instant },
    Clicked,
    WaitCancelled { since: Instant },
    Linger { until: Instant },
}

struct Runner {
    path: PathBuf,
    results: Entity<ResultPanel>,
    started: Instant,
    phase: Phase,
    lines: Vec<String>,
}

/// 측정을 시작한다. 연결과 실행은 `MainView`가 측정 모드 연결로 한다.
pub fn start(path: PathBuf, results: Entity<ResultPanel>, window: &mut Window) {
    window.activate_window();
    Runner {
        path,
        results,
        started: Instant::now(),
        phase: Phase::WaitRunning,
        lines: Vec::new(),
    }
    .schedule(window);
}

impl Runner {
    fn schedule(self, window: &mut Window) {
        // 바뀐 것이 없어도 다음 프레임을 그리게 해 매 프레임 진행한다.
        window.refresh();
        window.on_next_frame(move |window, cx| self.step(window, cx));
    }

    fn step(mut self, window: &mut Window, cx: &mut App) {
        let state = self.results.read(cx).state(cx);
        let phase = std::mem::replace(&mut self.phase, Phase::WaitRunning);
        self.phase = match phase {
            Phase::WaitRunning if matches!(state, QueryState::Running { .. }) => Phase::Running {
                since: Instant::now(),
            },
            Phase::WaitRunning if self.started.elapsed() > GIVE_UP => {
                return self.finish("error\t0\t실행이 시작되지 않았다", cx);
            }
            Phase::WaitRunning => Phase::WaitRunning,
            Phase::Running { since } if since.elapsed() >= WAIT_BEFORE_CANCEL => {
                // 취소 버튼을 누른 것과 같은 처리다.
                self.results.update(cx, ResultPanel::cancel);
                self.lines.push(format_line("cancel_clicked", now_ms(), ""));
                Phase::Clicked
            }
            Phase::Running { since } => Phase::Running { since },
            Phase::Clicked => {
                // 클릭한 다음 프레임을 그린 직후다. 그 프레임에 그린 상태 줄을 남긴다.
                let columns = 0;
                self.lines.push(format_line(
                    "first_frame_after",
                    now_ms(),
                    &state.status_text(columns, Progress::ONE, Elapsed::Unknown),
                ));
                Phase::WaitCancelled {
                    since: Instant::now(),
                }
            }
            Phase::WaitCancelled { .. } if matches!(state, QueryState::Cancelled { .. }) => {
                self.lines.push(format_line("cancelled", now_ms(), ""));
                Phase::Linger {
                    until: Instant::now() + LINGER,
                }
            }
            Phase::WaitCancelled { since } if since.elapsed() > GIVE_UP => {
                return self.finish("error\t0\t취소되지 않았다", cx);
            }
            Phase::WaitCancelled { since } => Phase::WaitCancelled { since },
            Phase::Linger { until } if Instant::now() < until => Phase::Linger { until },
            Phase::Linger { .. } => return self.finish("done", cx),
        };
        self.schedule(window);
    }

    fn finish(mut self, last: &str, cx: &mut App) {
        self.lines.push(last.to_owned());
        // 쓰기에 실패하면 스크립트가 결과 파일이 없는 것으로 알아챈다.
        let _ = write_new(&self.path, &(self.lines.join("\n") + "\n"));
        cx.quit();
    }
}

#[cfg(test)]
mod tests {
    use super::{cancel_sql, format_line};

    #[test]
    fn cancel_sql_defaults_to_postgres() {
        assert_eq!(cancel_sql(None), "SELECT pg_sleep(60)");
        assert_eq!(cancel_sql(Some(String::new())), "SELECT pg_sleep(60)");
        assert_eq!(
            cancel_sql(Some("WAITFOR DELAY '1'".into())),
            "WAITFOR DELAY '1'"
        );
    }

    #[test]
    fn cancel_probe_lines_have_names_and_times() {
        assert_eq!(
            format_line("first_frame_after", 1_700_000_000_123, "취소 중…"),
            "first_frame_after\t1700000000123\t취소 중…"
        );
        assert_eq!(format_line("cancelled", 5, ""), "cancelled\t5\t");
    }
}
