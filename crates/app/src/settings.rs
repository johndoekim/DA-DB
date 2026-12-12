//! 앱 설정의 전역 상태(#84).
//!
//! 앱이 뜰 때 `dadb-io`에서 설정 파일을 읽어 넣는다([`load_settings`]). 읽기 전에는 기본값이고, 기본값은 설정이
//! 생기기 전의 동작이라 그 몇 ms 동안의 차이는 보이지 않는다. 설정을 쓰는 곳(자동완성)은 쓸 때마다 전역 값을
//! 읽으므로, 바꾸면 열린 모든 에디터에 바로 쓰인다.

use std::path::PathBuf;
use std::sync::Arc;

use dadb_config::{CompletionSettings, LoadedSettings, Settings, SettingsProblem, read_settings};
use gpui_kit::{App, Global, Task};

use crate::io_worker::IoWorker;

/// 설정 파일의 상태.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsFile {
    /// 아직 읽지 않았다.
    #[default]
    Unread,
    /// 읽었고 이 빌드가 고쳐 쓸 수 있다(없던 파일 포함).
    Writable,
    /// 이 빌드가 쓰면 안 되는 파일이다. 기본값을 쓰고, 바꾼 설정은 이 실행에만 쓴다.
    Kept(SettingsProblem),
    /// 설정 폴더가 없거나 파일 일을 할 스레드가 없다. 바꾼 설정은 이 실행에만 쓴다.
    Unavailable,
}

/// 지금 쓰는 설정과 파일 상태. 창 전체에 하나다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AppSettings {
    pub settings: Settings,
    pub file: SettingsFile,
}

impl Global for AppSettings {}

impl AppSettings {
    /// 지금 값. 아직 넣지 않았으면 기본값이다.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// 자동완성 설정.
    pub fn completion(cx: &App) -> CompletionSettings {
        Self::get(cx).settings.completion
    }

    /// 읽은 파일을 넣는다. 그사이 사용자가 설정을 바꿨으면(상태가 이미 정해졌으면) 값은 두고 상태만 넣는다.
    fn loaded(loaded: LoadedSettings, cx: &mut App) {
        let current = Self::get(cx);
        let file = match loaded.problem {
            None => SettingsFile::Writable,
            Some(problem) => SettingsFile::Kept(problem),
        };
        let settings = if current.file == SettingsFile::Unread {
            loaded.settings
        } else {
            current.settings
        };
        cx.set_global(Self { settings, file });
    }
}

/// 설정 파일을 읽을 곳. 설정 폴더와 `dadb-io` 스레드다.
#[derive(Clone)]
pub struct SettingsStore {
    dir: PathBuf,
    io: Arc<IoWorker>,
}

impl SettingsStore {
    pub fn new(dir: PathBuf, io: Arc<IoWorker>) -> Self {
        Self { dir, io }
    }
}

/// 앱이 뜰 때 설정 파일을 읽어 전역 설정에 넣는다. 읽을 곳이 없으면 기본값으로 두고 이 실행에만 쓴다.
pub fn load_settings(store: Option<&SettingsStore>, cx: &mut App) -> Task<()> {
    let Some(store) = store else {
        cx.set_global(AppSettings {
            settings: Settings::default(),
            file: SettingsFile::Unavailable,
        });
        return Task::ready(());
    };
    let dir = store.dir.clone();
    let job = store.io.run(move || read_settings(&dir));
    cx.spawn(async move |cx| {
        let loaded = job.await.unwrap_or(LoadedSettings {
            settings: Settings::default(),
            problem: Some(SettingsProblem::Unreadable),
        });
        cx.update(|cx| AppSettings::loaded(loaded, cx));
    })
}
