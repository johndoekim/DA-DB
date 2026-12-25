//! 연결 패널의 너비와 접힘(#85), 값 패널의 너비와 열림, 객체 패널의 너비, 접은 폴더(#123)를 설정 폴더의 화면 배치
//! 파일(`layout.toml`)에 남긴다.
//!
//! 읽기는 앱이 뜰 때 설정 폴더를 찾는 시작 스레드가 한다(`main.rs`). 그래서 첫 화면부터 남긴 너비로 그린다. 쓰기는
//! 끌기를 끝낼 때와 접고 펼 때 `dadb-io` 스레드에서 한다. 쓰기 바로 전에 파일을 다시 읽어, 이 빌드가 쓰면 안 되는
//! 파일(더 높은 버전, 모르는 칸, 깨진 파일)이면 쓰지 않는다(설정 파일과 같은 규칙). 시작할 때 이미 그런 파일이었으면
//! 그 실행에서는 아예 쓰지 않는다.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use dadb_config::{LoadedLayout, SettingsProblem, UiLayout, read_layout, write_layout};
use dadb_core::tr;
use gpui_kit::{App, AppContext as _, Pixels, Task, px};

use crate::diagnostics::{self, SavedFile};
use crate::io_worker::IoWorker;

/// 화면 배치 파일을 쓸 곳. 설정 폴더와 `dadb-io` 스레드다.
#[derive(Clone)]
pub struct LayoutStore {
    dir: PathBuf,
    io: Arc<IoWorker>,
}

impl LayoutStore {
    /// 시작할 때 읽은 결과가 `loaded`인 화면 배치 파일을 쓸 곳. 그 파일이 쓰면 안 되는 파일(더 새 버전, 모르는 칸,
    /// 깨짐, 읽지 못함, 늦음)이었으면 `None`이라 그 실행에서는 쓰지 않는다(#85 최종 검토). 쓰기 전에 다시 읽기만 하면,
    /// 시작할 때 잠깐 읽지 못했거나 실행 중에 고친 파일의 너비를 처음 값으로 덮는다.
    pub fn open(dir: PathBuf, io: Arc<IoWorker>, loaded: &LoadedLayout) -> Option<Self> {
        loaded.problem.is_none().then_some(Self { dir, io })
    }
}

/// 화면 배치를 저장한 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutSaved {
    /// 파일에 썼다.
    Written,
    /// 이 빌드가 쓰면 안 되는 파일이라 쓰지 않았다.
    Kept(SettingsProblem),
    /// 쓰지 못했다(권한, 디스크).
    Failed(String),
    /// 설정 폴더가 없다.
    Unavailable,
}

/// f32가 정확히 담는 가장 큰 정수(2^24). 화면 너비는 이보다 훨씬 작다.
const MAX_EXACT_WIDTH: u32 = 1 << 24;

/// 남긴 너비(`saved`)로 그릴 패널 너비. 없으면 처음 값(`initial`)이고, 손으로 고친 파일이 범위를 넘으면 범위로 자른다.
pub fn panel_width(saved: Option<u32>, initial: Pixels, range: Range<Pixels>) -> Pixels {
    saved.map_or(initial, |width| {
        #[expect(
            clippy::cast_precision_loss,
            reason = "f32가 정확히 담는 범위로 먼저 자른다"
        )]
        let width = width.min(MAX_EXACT_WIDTH) as f32;
        px(width).clamp(range.start, range.end)
    })
}

/// 파일에 남길 너비(px, 반올림).
pub fn saved_width(width: Pixels) -> u32 {
    let width = f32::from(width).round();
    if width.is_finite() && width > 0. {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "양수로 거르고 u32에 드는 범위로 잘랐다"
        )]
        let width = width.min(16_777_216.) as u32;
        width
    } else {
        0
    }
}

/// 화면 배치를 `dadb-io`에서 쓴다. 돌려준 작업을 떼어 둬도(`detach`) 쓴다.
pub fn save_layout(
    store: Option<&LayoutStore>,
    layout: UiLayout,
    cx: &mut App,
) -> Task<LayoutSaved> {
    let Some(store) = store else {
        return Task::ready(LayoutSaved::Unavailable);
    };
    let dir = store.dir.clone();
    let job = store.io.run(move || match read_layout(&dir).problem {
        Some(problem) => LayoutSaved::Kept(problem),
        None => match write_layout(&dir, &layout) {
            Ok(()) => LayoutSaved::Written,
            Err(err) => {
                diagnostics::record_save_failure(SavedFile::Layout, &err);
                LayoutSaved::Failed(err.to_string())
            }
        },
    });
    cx.background_spawn(async move {
        job.await.unwrap_or_else(|| {
            LayoutSaved::Failed(tr!("파일 작업이 멈췄습니다", "The file worker stopped").to_owned())
        })
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::px;

    use super::{panel_width, saved_width};

    #[test]
    fn panel_width_clamps() {
        let width = |saved| panel_width(saved, px(300.), px(200.)..px(640.));
        assert_eq!(width(None), px(300.));
        assert_eq!(width(Some(10)), px(200.));
        assert_eq!(width(Some(0)), px(200.));
        assert_eq!(width(Some(5000)), px(640.));
        assert_eq!(width(Some(u32::MAX)), px(640.));
        assert_eq!(width(Some(420)), px(420.));
    }

    #[test]
    fn saved_width_rounds() {
        assert_eq!(saved_width(px(419.6)), 420);
        assert_eq!(saved_width(px(300.)), 300);
        assert_eq!(saved_width(px(-3.)), 0);
        assert_eq!(saved_width(px(900.)), 900);
        assert_eq!(saved_width(px(f32::INFINITY)), 0);
    }
}
