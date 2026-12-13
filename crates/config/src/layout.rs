//! 화면 배치 파일(`layout.toml`, #85).
//!
//! 사용자가 설정 창에서 고르는 값이 아니라 화면을 쓰며 저절로 바뀌는 상태(연결 패널의 너비와 접힘)를 둔다. 설정
//! 파일(`settings.toml`)과 나눈 것은, 끌 때마다 설정 파일을 다시 쓰지 않고 칸을 더해도 설정 파일의 형식을 올리지
//! 않으려는 것이다.
//!
//! 호환 규칙은 설정 파일과 같다. 칸을 더할 때마다 [`LAYOUT_VERSION`]을 올린다. 더 높은 버전이나 모르는 칸이 있는
//! 파일, 문법이 틀린 파일, 읽지 못한 파일은 처음 값으로 쓰고 덮어쓰지 않는다([`LoadedLayout::problem`]).

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::settings::SettingsProblem;
use crate::workspace::replace_file;

/// 화면 배치 파일 이름(설정 폴더 바로 아래).
pub const LAYOUT_FILE: &str = "layout.toml";
/// 이 빌드가 쓰는 화면 배치 파일 형식 버전.
pub const LAYOUT_VERSION: u32 = 1;

/// 화면 배치.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiLayout {
    /// 왼쪽 연결 패널
    pub connection_panel: PanelLayout,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
    #[serde(default)]
    connection_panel: PanelFile,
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
    match table.get("version") {
        Some(toml::Value::Integer(found)) if *found > i64::from(LAYOUT_VERSION) => {
            return Err(SettingsProblem::NewerVersion { found: *found });
        }
        Some(toml::Value::Integer(found)) if *found >= 1 => {}
        _ => return Err(SettingsProblem::Invalid),
    }
    let file: LayoutFile = toml::from_str(text).map_err(|_| SettingsProblem::Invalid)?;
    Ok(UiLayout {
        connection_panel: file.connection_panel.into(),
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
        connection_panel: layout.connection_panel.into(),
    })
    .map_err(io::Error::other)?;
    replace_file(&config_dir.join(LAYOUT_FILE), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        LAYOUT_FILE, LoadedLayout, PanelFold, PanelLayout, SettingsProblem, UiLayout, read_layout,
        write_layout,
    };

    fn layout(width: Option<u32>, fold: PanelFold) -> UiLayout {
        UiLayout {
            connection_panel: PanelLayout { width, fold },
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
        assert!(text.contains("version = 1"), "{text}");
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
        let loaded = read_text("version = 2\n[window]\nwidth = 1\n");
        assert_eq!(
            loaded.problem,
            Some(SettingsProblem::NewerVersion { found: 2 })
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
        ] {
            assert_eq!(
                read_text(text).problem,
                Some(SettingsProblem::Invalid),
                "{text}"
            );
        }
    }
}
