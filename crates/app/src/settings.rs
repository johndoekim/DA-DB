//! 앱 설정의 전역 상태(#84).
//!
//! 앱이 뜰 때 `dadb-io`에서 설정 파일을 읽어 넣는다([`load_settings`]). 읽기 전에는 기본값이고, 기본값은 설정이
//! 생기기 전의 동작이라 그 몇 ms 동안의 차이는 보이지 않는다. 설정을 쓰는 곳(자동완성)은 쓸 때마다 전역 값을
//! 읽으므로, 바꾸면 열린 모든 에디터에 바로 쓰인다.
//!
//! 파일 쓰기([`save_settings`])는 같은 스레드에서 쓰기 바로 전에 파일을 다시 읽어, 이 빌드가 쓰면 안 되는
//! 파일(더 높은 버전, 모르는 칸, 깨진 파일)이면 쓰지 않는다. 앱이 뜰 때 읽은 결과가 오기 전에 저장해도 그 규칙을
//! 지킨다. 한 번 그런 파일이었으면 그 실행에서는 파일이 고쳐져도 쓰지 않는다(#118, `layout.toml`과 같은 규칙).
//! 화면의 설정은 그 파일을 읽지 못해 쓴 기본값에서 나온 것이라, 고쳐진 파일의 값을 덮기 때문이다.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dadb_config::{
    CompletionSettings, DisplaySettings, ExportSettings, LoadedSettings, Settings, SettingsProblem,
    read_settings, write_settings,
};
use dadb_core::{DisplayFormat, Snippet, builtin_snippets, tr};
use gpui_kit::{App, Global, Task};

use crate::diagnostics::{self, SavedFile};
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppSettings {
    pub settings: Settings,
    pub file: SettingsFile,
    /// 사용자가 이번 실행에서 설정을 바꿨다. 그 뒤에 온 처음 읽기 결과는 값을 덮지 않는다.
    edited: bool,
}

impl Global for AppSettings {}

impl AppSettings {
    /// 지금 값. 아직 넣지 않았으면 기본값이다.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// 자동완성 설정.
    pub fn completion(cx: &App) -> CompletionSettings {
        cx.try_global::<Self>()
            .map_or_else(Default::default, |current| current.settings.completion)
    }

    /// SQL 템플릿(#178).
    pub fn snippets(cx: &App) -> Cow<'_, [Snippet]> {
        cx.try_global::<Self>()
            .and_then(|current| current.settings.snippets.as_deref())
            .map_or_else(|| Cow::Owned(builtin_snippets()), Cow::Borrowed)
    }

    /// 사용자가 바꾼 단축키(#188).
    pub fn shortcuts(cx: &App) -> BTreeMap<String, Vec<String>> {
        cx.try_global::<Self>()
            .map_or_else(Default::default, |current| {
                current.settings.shortcuts.clone()
            })
    }

    /// 테마, 글자, 날짜와 숫자의 형식(#189).
    pub fn display(cx: &App) -> DisplaySettings {
        cx.try_global::<Self>()
            .map_or_else(Default::default, |current| current.settings.display.clone())
    }

    /// 날짜와 숫자를 보일 형식(#189). 셀을 그릴 때 부르므로 글꼴 이름을 복사하지 않게 따로 둔다.
    pub fn display_format(cx: &App) -> DisplayFormat {
        cx.try_global::<Self>()
            .map_or_else(Default::default, |current| current.settings.display.format)
    }

    /// 내보내기 창의 처음 값.
    pub fn export(cx: &App) -> ExportSettings {
        Self::get(cx).settings.export
    }

    /// 사용자가 바꾼 설정 값을 넣는다(파일은 쓰지 않는다).
    pub fn set(settings: Settings, cx: &mut App) {
        let current = Self::get(cx);
        cx.set_global(Self {
            settings,
            edited: true,
            ..current
        });
    }

    /// 파일 상태를 넣는다.
    fn set_file(file: SettingsFile, cx: &mut App) {
        let current = Self::get(cx);
        cx.set_global(Self { file, ..current });
    }

    /// 읽은 파일을 넣는다. 그사이 사용자가 설정을 바꿨으면 값은 두고 상태만 넣는다.
    fn loaded(loaded: LoadedSettings, cx: &mut App) {
        let current = Self::get(cx);
        let file = match loaded.problem {
            None => SettingsFile::Writable,
            Some(problem) => SettingsFile::Kept(problem),
        };
        let settings = if current.edited {
            current.settings
        } else {
            loaded.settings
        };
        cx.set_global(Self {
            settings,
            file,
            ..current
        });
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

    /// 설정 폴더의 다른 파일을 읽거나 쓰는 일을 같은 스레드에 보낸다. 스레드가 없어졌으면 `None`이다.
    pub fn run<R: Send + 'static, F: FnOnce(&Path) -> R + Send + 'static>(
        &self,
        job: F,
    ) -> impl Future<Output = Option<R>> + Send + 'static + use<R, F> {
        let dir = self.dir.clone();
        self.io.run(move || job(&dir))
    }
}

/// 앱이 뜰 때 설정 파일을 읽어 전역 설정에 넣는다. 읽을 곳이 없으면 기본값으로 두고 이 실행에만 쓴다.
pub fn load_settings(store: Option<&SettingsStore>, cx: &mut App) -> Task<()> {
    let Some(store) = store else {
        AppSettings::set_file(SettingsFile::Unavailable, cx);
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

/// 설정을 저장한 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// 파일에 썼다.
    Written,
    /// 이 빌드가 쓰면 안 되는 파일이라 쓰지 않았다. 바꾼 설정은 이 실행에만 쓴다.
    Kept(SettingsProblem),
    /// 쓰지 못했다(권한, 디스크). 바꾼 설정은 이 실행에만 쓴다.
    Failed(String),
    /// 설정 폴더가 없다. 바꾼 설정은 이 실행에만 쓴다.
    Unavailable,
}

/// 설정을 전역에 바로 넣고(열린 모든 에디터에 쓰인다), 파일은 `dadb-io`에서 쓴다. 쓰기 바로 전에 파일을 다시 읽어
/// 쓰면 안 되는 파일이면 두고, 그 상태를 전역에 넣는다. 이번 실행에서 이미 그런 파일이었으면 보지 않고 둔다.
/// 돌려준 작업을 떼어 둬도(`detach`) 전역 상태는 넣는다.
pub fn save_settings(
    store: Option<&SettingsStore>,
    settings: Settings,
    cx: &mut App,
) -> Task<Saved> {
    AppSettings::set(settings.clone(), cx);
    if let SettingsFile::Kept(problem) = AppSettings::get(cx).file {
        return Task::ready(Saved::Kept(problem));
    }
    let Some(store) = store else {
        return Task::ready(Saved::Unavailable);
    };
    let dir = store.dir.clone();
    let job = store.io.run(move || match read_settings(&dir).problem {
        Some(problem) => Saved::Kept(problem),
        None => match write_settings(&dir, &settings) {
            Ok(()) => Saved::Written,
            Err(err) => {
                diagnostics::record_save_failure(SavedFile::Settings, &err);
                Saved::Failed(err.to_string())
            }
        },
    });
    cx.spawn(async move |cx| {
        let saved = job.await.unwrap_or_else(|| {
            Saved::Failed(tr!("파일 작업이 멈췄습니다", "The file worker stopped").to_owned())
        });
        let file = match &saved {
            Saved::Written | Saved::Failed(_) => SettingsFile::Writable,
            Saved::Kept(problem) => SettingsFile::Kept(*problem),
            Saved::Unavailable => SettingsFile::Unavailable,
        };
        cx.update(|cx| AppSettings::set_file(file, cx));
        saved
    })
}

#[cfg(test)]
mod tests {
    use dadb_config::{LoadedSettings, Settings, SettingsProblem};
    use gpui_kit::TestAppContext;

    use super::{AppSettings, SettingsFile};

    fn settings(auto_popup: bool) -> Settings {
        let mut settings = Settings::default();
        settings.completion.auto_popup = auto_popup;
        settings
    }

    /// 처음 읽기 결과가 사용자가 바꾼 뒤에 오면 값은 두고 파일 상태만 넣는다. 바꾸기 전에 오면 읽은 값을 쓴다.
    #[gpui_kit::test]
    fn late_load_keeps_edited_values(cx: &mut TestAppContext) {
        cx.update(|cx| {
            AppSettings::loaded(
                LoadedSettings {
                    settings: settings(false),
                    problem: None,
                },
                cx,
            );
            assert!(!AppSettings::completion(cx).auto_popup);
            assert_eq!(AppSettings::get(cx).file, SettingsFile::Writable);
        });
        cx.update(|cx| {
            AppSettings::set(settings(true), cx);
            AppSettings::loaded(
                LoadedSettings {
                    settings: settings(false),
                    problem: Some(SettingsProblem::Invalid),
                },
                cx,
            );
            assert!(AppSettings::completion(cx).auto_popup);
            assert_eq!(
                AppSettings::get(cx).file,
                SettingsFile::Kept(SettingsProblem::Invalid)
            );
        });
    }

    /// 파일을 다 읽기 전에 연 설정 창은 [저장]을 막고, 다 읽으면 읽은 값과 파일 상태로 바뀐다. 기본값을 저장해 파일의
    /// 값을 덮지 않게 한다.
    #[gpui_kit::test]
    fn form_opened_before_load_takes_loaded_values(cx: &mut TestAppContext) {
        use crate::settings_dialog::SettingsForm;

        cx.update(gpui_kit::init);
        let current = cx.update(|cx| AppSettings::get(cx));
        assert_eq!(current.file, SettingsFile::Unread);
        let window = cx
            .add_window(|window, cx| SettingsForm::new(current.settings, current.file, window, cx));
        let form = window.root(cx).unwrap();
        form.read_with(cx, |form, _| assert!(!form.can_save()));

        cx.update(|cx| {
            AppSettings::loaded(
                LoadedSettings {
                    settings: settings(false),
                    problem: None,
                },
                cx,
            );
        });
        cx.run_until_parked();
        form.read_with(cx, |form, _| {
            assert_eq!(form.settings(), settings(false));
            assert_eq!(form.file(), SettingsFile::Writable);
            assert!(form.can_save());
        });
    }
}
