//! 화면 배치 파일(`layout.toml`, #85).
//!
//! 사용자가 설정 창에서 고르는 값이 아니라 화면을 쓰며 저절로 바뀌는 상태를 둔다. 연결 패널의 너비와 접힘(형식 1),
//! 값 패널의 너비와 열림, 객체 패널의 너비, 접은 연결 폴더(형식 2, #123), 창의 크기와 위치(형식 3, #147)다. 설정
//! 파일(`settings.toml`)과 나눈 것은, 끌 때마다 설정 파일을 다시 쓰지 않고 칸을 더해도 설정 파일의 형식을 올리지
//! 않으려는 것이다.
//!
//! 호환 규칙은 설정 파일과 같다. 칸을 더할 때마다 [`LAYOUT_VERSION`]을 올린다. 더 높은 버전이나 모르는 칸이 있는
//! 파일, 문법이 틀린 파일, 읽지 못한 파일은 처음 값으로 쓰고 덮어쓰지 않는다([`LoadedLayout::problem`]).

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::folder::FolderId;
use crate::settings::SettingsProblem;
use crate::workspace::replace_file;

/// 화면 배치 파일 이름(설정 폴더 바로 아래).
pub const LAYOUT_FILE: &str = "layout.toml";
/// 이 빌드가 쓰는 화면 배치 파일 형식 버전.
pub const LAYOUT_VERSION: u32 = 3;

/// 화면 배치.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiLayout {
    /// 왼쪽 연결 패널
    pub connection_panel: PanelLayout,
    /// 결과 오른쪽의 값 패널
    pub value_panel: ValuePanelLayout,
    /// 객체 패널의 너비(px). 없으면 앱의 처음 값이다. 열림은 남기지 않는다. 볼 객체가 연결한 뒤에야 있다.
    pub object_panel_width: Option<u32>,
    /// 연결 패널에서 접은 폴더. 없어진 폴더는 앱이 거른다.
    pub collapsed_folders: Vec<FolderId>,
    /// 창의 크기와 위치. 없으면 OS의 처음 자리다.
    pub window: Option<WindowLayout>,
}

/// 창의 크기와 위치(화면 배율을 뺀 px). 최대화한 창도 되돌아갈 크기와 위치를 담는다. 지금 있는 모니터에 맞는지는 앱이
/// 본다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WindowLayout {
    /// 왼쪽
    pub x: i32,
    /// 위쪽
    pub y: i32,
    /// 너비
    pub width: u32,
    /// 높이
    pub height: u32,
    /// 최대화했는지
    pub state: WindowState,
}

/// 창이 보통인지 최대화했는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowState {
    /// 보통 창
    Normal,
    /// 최대화한 창
    Maximized,
}

/// 값 패널의 배치.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ValuePanelLayout {
    /// 너비(px). 없으면 앱의 처음 값이다. 범위는 앱이 자른다.
    pub width: Option<u32>,
    /// 보이는 탭. 닫았으면 없다.
    pub open: Option<ValuePanelTab>,
}

/// 값 패널의 탭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ValuePanelTab {
    /// 고른 셀의 값
    Value,
    /// 고른 행의 열 목록(레코드 보기)
    Record,
}

/// 패널 하나의 배치.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PanelLayout {
    /// 너비(px). 없으면 앱의 처음 값이다. 범위는 앱이 자른다.
    pub width: Option<u32>,
    /// 접혔는지
    pub fold: PanelFold,
}

/// 패널이 펼쳐졌는지 접혔는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelFold {
    /// 펼쳤다(처음 값).
    #[default]
    Open,
    /// 접었다. 패널을 그리지 않는다.
    Collapsed,
}

/// 읽은 화면 배치.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadedLayout {
    /// 쓸 배치. 문제가 있으면 처음 값이다.
    pub layout: UiLayout,
    /// 파일을 쓰지 않는 까닭. 없으면 이 빌드가 고쳐 써도 된다.
    pub problem: Option<SettingsProblem>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LayoutFile {
    version: u32,
    // 표가 아닌 칸을 표 앞에 둔다(TOML).
    #[serde(skip_serializing_if = "Option::is_none")]
    collapsed_folders: Option<Vec<FolderId>>,
    #[serde(default)]
    connection_panel: PanelFile,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_panel: Option<ValuePanelFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    object_panel: Option<ObjectPanelFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<WindowLayout>,
}

impl LayoutFile {
    /// 형식 2에 생긴 칸이 있는지.
    fn has_version_2_fields(&self) -> bool {
        self.collapsed_folders.is_some()
            || self.value_panel.is_some()
            || self.object_panel.is_some()
    }

    /// 형식 `version`의 파일에 그보다 나중에 생긴 칸이 있는지.
    fn has_later_fields(&self, version: i64) -> bool {
        (version < 2 && self.has_version_2_fields()) || (version < 3 && self.window.is_some())
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ValuePanelFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    open: Option<ValuePanelTab>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ObjectPanelFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct PanelFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    collapsed: bool,
}

impl From<PanelLayout> for PanelFile {
    fn from(panel: PanelLayout) -> Self {
        Self {
            width: panel.width,
            collapsed: panel.fold == PanelFold::Collapsed,
        }
    }
}

impl From<PanelFile> for PanelLayout {
    fn from(file: PanelFile) -> Self {
        Self {
            width: file.width,
            fold: if file.collapsed {
                PanelFold::Collapsed
            } else {
                PanelFold::Open
            },
        }
    }
}

/// 화면 배치 파일 글을 읽는다. 버전을 먼저 본다. 더 높은 버전은 모르는 칸이 있어도 그 까닭으로 알린다.
fn parse_layout(text: &str) -> Result<UiLayout, SettingsProblem> {
    let table: toml::Table = toml::from_str(text).map_err(|_| SettingsProblem::Invalid)?;
    let version = match table.get("version") {
        Some(toml::Value::Integer(found)) if *found > i64::from(LAYOUT_VERSION) => {
            return Err(SettingsProblem::NewerVersion { found: *found });
        }
        Some(toml::Value::Integer(found)) if *found >= 1 => *found,
        _ => return Err(SettingsProblem::Invalid),
    };
    let file: LayoutFile = toml::from_str(text).map_err(|_| SettingsProblem::Invalid)?;
    if file.has_later_fields(version) {
        return Err(SettingsProblem::Invalid);
    }
    let value_panel = file.value_panel.unwrap_or_default();
    Ok(UiLayout {
        connection_panel: file.connection_panel.into(),
        value_panel: ValuePanelLayout {
            width: value_panel.width,
            open: value_panel.open,
        },
        object_panel_width: file.object_panel.and_then(|panel| panel.width),
        collapsed_folders: file.collapsed_folders.unwrap_or_default(),
        window: file.window,
    })
}

/// `config_dir`의 화면 배치 파일을 읽는다. 없으면 처음 값이다(고쳐 써도 된다).
#[must_use]
pub fn read_layout(config_dir: &Path) -> LoadedLayout {
    let text = match fs::read_to_string(config_dir.join(LAYOUT_FILE)) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return LoadedLayout::default(),
        Err(_) => {
            return LoadedLayout {
                layout: UiLayout::default(),
                problem: Some(SettingsProblem::Unreadable),
            };
        }
    };
    match parse_layout(&text) {
        Ok(layout) => LoadedLayout {
            layout,
            problem: None,
        },
        Err(problem) => LoadedLayout {
            layout: UiLayout::default(),
            problem: Some(problem),
        },
    }
}

/// `config_dir`에 화면 배치 파일을 쓴다(임시 파일에 쓰고 이름 바꾸기).
///
/// # Errors
///
/// 폴더를 만들거나 파일을 쓰지 못하면 그 에러.
pub fn write_layout(config_dir: &Path, layout: &UiLayout) -> io::Result<()> {
    fs::create_dir_all(config_dir)?;
    let text = toml::to_string(&LayoutFile {
        version: LAYOUT_VERSION,
        collapsed_folders: (!layout.collapsed_folders.is_empty())
            .then(|| layout.collapsed_folders.clone()),
        connection_panel: layout.connection_panel.into(),
        value_panel: Some(ValuePanelFile {
            width: layout.value_panel.width,
            open: layout.value_panel.open,
        }),
        object_panel: Some(ObjectPanelFile {
            width: layout.object_panel_width,
        }),
        window: layout.window,
    })
    .map_err(io::Error::other)?;
    replace_file(&config_dir.join(LAYOUT_FILE), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        LAYOUT_FILE, LoadedLayout, PanelFold, PanelLayout, SettingsProblem, UiLayout,
        ValuePanelLayout, ValuePanelTab, WindowLayout, WindowState, read_layout, write_layout,
    };
    use crate::folder::FolderId;

    fn layout(width: Option<u32>, fold: PanelFold) -> UiLayout {
        UiLayout {
            connection_panel: PanelLayout { width, fold },
            ..UiLayout::default()
        }
    }

    fn read_text(text: &str) -> LoadedLayout {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(LAYOUT_FILE), text).unwrap();
        read_layout(dir.path())
    }

    #[test]
    fn missing_file_is_default() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = read_layout(dir.path());
        assert_eq!(loaded, LoadedLayout::default());
        assert_eq!(loaded.layout.connection_panel.width, None);
        assert_eq!(loaded.layout.connection_panel.fold, PanelFold::Open);
    }

    #[test]
    fn round_trip_keeps_width_and_fold() {
        let dir = tempfile::tempdir().unwrap();
        let saved = layout(Some(420), PanelFold::Collapsed);
        write_layout(dir.path(), &saved).unwrap();
        let text = fs::read_to_string(dir.path().join(LAYOUT_FILE)).unwrap();
        assert!(text.contains("version = 3"), "{text}");
        assert!(text.contains("[connection_panel]"), "{text}");
        assert!(text.contains("width = 420"), "{text}");
        assert!(text.contains("collapsed = true"), "{text}");
        assert_eq!(
            read_layout(dir.path()),
            LoadedLayout {
                layout: saved,
                problem: None
            }
        );
    }

    #[test]
    fn round_trip_keeps_side_panels_and_folders() {
        for open in [
            None,
            Some(ValuePanelTab::Value),
            Some(ValuePanelTab::Record),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let saved = UiLayout {
                value_panel: ValuePanelLayout {
                    width: Some(410),
                    open,
                },
                object_panel_width: Some(500),
                collapsed_folders: vec![FolderId(7), FolderId(u64::MAX)],
                ..layout(Some(300), PanelFold::Open)
            };
            write_layout(dir.path(), &saved).unwrap();
            let loaded = read_layout(dir.path());
            assert_eq!(loaded.problem, None);
            assert_eq!(loaded.layout, saved);
        }
    }

    #[test]
    fn round_trip_keeps_window() {
        for state in [WindowState::Normal, WindowState::Maximized] {
            let dir = tempfile::tempdir().unwrap();
            let saved = UiLayout {
                window: Some(WindowLayout {
                    x: -1500,
                    y: 40,
                    width: 1200,
                    height: 800,
                    state,
                }),
                ..layout(Some(300), PanelFold::Open)
            };
            write_layout(dir.path(), &saved).unwrap();
            let loaded = read_layout(dir.path());
            assert_eq!(loaded.problem, None);
            assert_eq!(loaded.layout, saved);
        }
    }

    #[test]
    fn version_2_file_has_no_window() {
        let loaded = read_text("version = 2\n[value_panel]\nwidth = 410\n");
        assert_eq!(loaded.problem, None);
        assert_eq!(loaded.layout.value_panel.width, Some(410));
        assert_eq!(loaded.layout.window, None);

        let loaded = read_text(
            "version = 2\n[window]\nx = 0\ny = 0\nwidth = 800\nheight = 600\nstate = \"normal\"\n",
        );
        assert_eq!(loaded.problem, Some(SettingsProblem::Invalid));
    }

    #[test]
    fn version_1_file_keeps_connection_panel() {
        let loaded = read_text("version = 1\n[connection_panel]\nwidth = 420\ncollapsed = true\n");
        assert_eq!(loaded.problem, None);
        assert_eq!(loaded.layout, layout(Some(420), PanelFold::Collapsed));
    }

    #[test]
    fn version_1_file_with_later_fields_is_invalid() {
        for field in [
            "collapsed_folders = [\"1\"]\n",
            "[value_panel]\nopen = \"value\"\n",
            "[object_panel]\nwidth = 400\n",
        ] {
            let loaded = read_text(&format!("version = 1\n{field}"));
            assert_eq!(loaded.problem, Some(SettingsProblem::Invalid), "{field}");
        }
    }

    #[test]
    fn width_absent_is_none() {
        let loaded = read_text("version = 1\n[connection_panel]\ncollapsed = true\n");
        assert_eq!(loaded.problem, None);
        assert_eq!(loaded.layout, layout(None, PanelFold::Collapsed));
        let dir = tempfile::tempdir().unwrap();
        write_layout(dir.path(), &layout(None, PanelFold::Open)).unwrap();
        let text = fs::read_to_string(dir.path().join(LAYOUT_FILE)).unwrap();
        assert!(!text.contains("width"), "{text}");
    }

    #[test]
    fn version_only_file_is_default() {
        let loaded = read_text("version = 1\n");
        assert_eq!(loaded, LoadedLayout::default());
    }

    #[test]
    fn newer_version_is_kept() {
        let loaded = read_text("version = 4\n[later]\nwidth = 1\n");
        assert_eq!(
            loaded.problem,
            Some(SettingsProblem::NewerVersion { found: 4 })
        );
        assert_eq!(loaded.layout, UiLayout::default());
    }

    #[test]
    fn unknown_field_is_invalid() {
        let loaded = read_text("version = 1\n[connection_panel]\nwidth = 300\nheight = 2\n");
        assert_eq!(loaded.problem, Some(SettingsProblem::Invalid));
        assert_eq!(loaded.layout, UiLayout::default());
    }

    #[test]
    fn bad_syntax_is_invalid() {
        for text in [
            "version = 1\n[connection_panel\n",
            "[connection_panel]\nwidth = 300\n",
            "version = 0\n",
            "version = 1\n[connection_panel]\nwidth = -5\n",
            "version = 2\n[value_panel]\nopen = \"both\"\n",
            "version = 2\ncollapsed_folders = [1]\n",
        ] {
            assert_eq!(
                read_text(text).problem,
                Some(SettingsProblem::Invalid),
                "{text}"
            );
        }
    }
}
