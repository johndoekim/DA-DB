//! 저장한 작업(#179)이 실행할 때마다 만들 파일: 폴더, 이름, 이름을 짓는 방법을 고르는 칸들과, 실행할 때 그 경로를 정하는 일.

use std::io;
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use dadb_config::{FileNaming, OutputFile};
use dadb_core::{Text, tr, tr_format};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, Styled as _, Subscription, TestSupportExt as _,
    Window, div,
};

use crate::choice::{LabelSelect, choice_select, form_label, select_row, value_line};
use crate::export::check_target;
use crate::single_line::single_line_input;

const FOLDER_PROMPT: Text = Text::new("파일을 만들 폴더 선택", "Choose the folder for the files");
const NO_FILE_NAME_TEXT: Text = Text::new("파일 이름을 입력하세요", "Enter a file name");
const BAD_FILE_NAME_TEXT: Text = Text::new(
    "파일 이름으로 쓸 수 없습니다. \\ / : * ? \" < > |를 빼고 입력하세요",
    "This cannot be used as a file name. Leave out \\ / : * ? \" < > |",
);
/// 같은 이름의 파일이 있을 때 뒤에 붙여 볼 번호의 끝. 같은 초에 이만큼 실행하는 일은 없다.
const MAX_SAME_NAMES: u32 = 100;
/// Windows가 확장자가 있어도 장치로 여기는 이름.
const DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

/// 파일 이름에 쓸 수 없는 글자.
fn is_unsafe(letter: char) -> bool {
    letter.is_control() || r#"<>:"/\|?*"#.contains(letter)
}

/// 파일 이름에 쓸 수 없는 글자를 `_`로 바꾼 이름.
pub fn safe_file_name(name: &str) -> String {
    name.replace(is_unsafe, "_")
}

/// 확장자를 뺀 이름으로 쓸 수 없는 까닭.
fn name_problem(name: &str) -> Option<Text> {
    let device = |name: &str| {
        let upper = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
        let port = upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            .is_some_and(|number| number.len() == 1 && number.bytes().all(|b| b.is_ascii_digit()));
        port || DEVICE_NAMES.contains(&upper.as_str())
    };
    if name.is_empty() {
        Some(NO_FILE_NAME_TEXT)
    } else {
        (name.contains(is_unsafe) || device(name)).then_some(BAD_FILE_NAME_TEXT)
    }
}

/// `at`에 실행한 작업이 만들 파일의 경로. 날짜와 시각을 붙이는 이름은 늘 없는 파일이다. 파일 I/O라 백그라운드에서 부른다.
///
/// # Errors
///
/// 폴더가 없거나 쓸 수 없는 파일이면 보일 글이다.
pub fn target_path(
    output: &OutputFile,
    at: NaiveDateTime,
    extension: &str,
) -> Result<PathBuf, String> {
    if !output.folder.is_dir() {
        let folder = output.folder.display();
        return Err(tr_format!(
            "파일을 만들 폴더를 찾을 수 없습니다: {folder}",
            "The folder for the file was not found: {folder}"
        ));
    }
    let stamp = at.format("%Y%m%d_%H%M%S");
    let path = output.path(&stamp, extension);
    let path = match output.naming {
        FileNaming::Same => path,
        FileNaming::Dated if !path.exists() => path,
        FileNaming::Dated => (2..MAX_SAME_NAMES)
            .map(|number| output.path(format_args!("{stamp}_{number}"), extension))
            .find(|path| !path.exists())
            .unwrap_or(path),
    };
    match check_target(&path) {
        Ok(()) => Ok(path),
        Err(error) => Err(unwritable_text(&path, &error)),
    }
}

/// 만들 파일의 경로를 보일 때의 꼴. 날짜와 시각은 자리만 보인다.
pub fn example_path(output: &OutputFile, extension: &str) -> PathBuf {
    output.path(tr!("날짜_시각", "date_time"), extension)
}

fn unwritable_text(path: &Path, error: &io::Error) -> String {
    let path = path.display();
    tr_format!(
        "파일에 쓸 수 없습니다: {path}\n{error}",
        "Could not write to the file: {path}\n{error}"
    )
}

fn naming_label(naming: FileNaming) -> &'static str {
    match naming {
        FileNaming::Dated => tr!(
            "날짜와 시각을 붙인 새 파일",
            "New file with the date and time"
        ),
        FileNaming::Same => tr!("같은 파일에 덮어쓰기", "Overwrite the same file"),
    }
}

/// 만들 파일을 고르는 칸들.
pub struct OutputFields {
    folder: PathBuf,
    name: Entity<InputState>,
    naming: FileNaming,
    naming_select: Entity<LabelSelect>,
    extension: &'static str,
    _subscriptions: [Subscription; 2],
}

impl OutputFields {
    pub fn new(
        output: OutputFile,
        extension: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let OutputFile {
            folder,
            name,
            naming,
        } = output;
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
        // 만들 파일의 이름을 아래에 보인다.
        let typed = cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let (naming_select, chosen) = choice_select(
            &FileNaming::ALL,
            Some(naming),
            naming_label,
            |fields: &mut Self, naming, _, _| fields.naming = naming,
            window,
            cx,
        );
        Self {
            folder,
            name,
            naming,
            naming_select,
            extension,
            _subscriptions: [typed, chosen],
        }
    }

    /// 칸에 있는 대로의 파일. 만들 수 없는 이름이면 까닭이다.
    pub fn output(&self, cx: &App) -> Result<OutputFile, Text> {
        let name = self.name.read(cx).value().trim().to_owned();
        match name_problem(&name) {
            Some(problem) => Err(problem),
            None => Ok(OutputFile {
                folder: self.folder.clone(),
                name,
                naming: self.naming,
            }),
        }
    }

    fn pick_folder(cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(FOLDER_PROMPT.get().into()),
        });
        cx.spawn(async move |fields, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            fields
                .update(cx, |fields, cx| {
                    fields.folder = folder;
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// 만들 파일의 이름. 날짜와 시각은 자리만 보인다.
    fn example(&self, cx: &App) -> Option<String> {
        let output = self.output(cx).ok()?;
        let path = example_path(&output, self.extension);
        let name = path.file_name()?.to_string_lossy().into_owned();
        Some(tr_format!("만들 파일: {name}", "File to create: {name}"))
    }
}

impl Render for OutputFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let folder = self.folder.display().to_string();
        let name_label = tr!("파일 이름", "File name");
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(form_label(tr!("폴더", "Folder")))
                    .child(value_line(
                        "output-folder",
                        folder.clone().into(),
                        folder.into(),
                    ))
                    .child(
                        Button::new("output-pick-folder")
                            .small()
                            .label(tr!("폴더 고르기…", "Choose folder…"))
                            .on_click(cx.listener(|_, _, _, cx| Self::pick_folder(cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(form_label(name_label))
                    .child(
                        div()
                            .id("output-name")
                            .test_support()
                            .flex_1()
                            .child(single_line_input(&self.name).aria_label(name_label)),
                    ),
            )
            .child(select_row(
                tr!("실행마다", "Each run"),
                "output-naming",
                &self.naming_select,
            ))
            .children(self.example(cx).map(|text| {
                Label::new(text)
                    .id("output-example")
                    .text_xs()
                    .text_color(muted)
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use chrono::NaiveDate;
    use dadb_config::{FileNaming, OutputFile};

    use super::{BAD_FILE_NAME_TEXT, NO_FILE_NAME_TEXT, name_problem, safe_file_name, target_path};

    fn output(folder: &Path, naming: FileNaming) -> OutputFile {
        OutputFile {
            folder: folder.to_owned(),
            name: "주문".into(),
            naming,
        }
    }

    #[test]
    fn names_that_cannot_be_files_are_refused() {
        assert_eq!(name_problem(""), Some(NO_FILE_NAME_TEXT));
        for bad in [
            "a/b", "a\\b", "a:b", "a*", "a?", "\"a", "<a>", "a|b", "a\tb", "con", "NUL.old",
            "com1", "LPT9",
        ] {
            assert_eq!(name_problem(bad), Some(BAD_FILE_NAME_TEXT), "{bad}");
        }
        for good in [
            "주문 내역",
            "a.b",
            "console",
            "com",
            "com10",
            "public.orders",
        ] {
            assert_eq!(name_problem(good), None, "{good}");
        }
        assert_eq!(safe_file_name("a/b:c\n"), "a_b_c_");
    }

    /// 날짜를 붙이면 같은 초에 다시 실행해도 있는 파일을 덮지 않는다. 덮어쓰기를 고르면 늘 같은 파일이다.
    #[test]
    fn dated_files_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let at = NaiveDate::from_ymd_opt(2026, 12, 27)
            .and_then(|day| day.and_hms_opt(9, 5, 3))
            .unwrap();
        let make = |naming| {
            let path = target_path(&output(dir.path(), naming), at, "csv").unwrap();
            std::fs::write(&path, "x").unwrap();
            path.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(make(FileNaming::Dated), "주문_20261227_090503.csv");
        assert_eq!(make(FileNaming::Dated), "주문_20261227_090503_2.csv");
        assert_eq!(make(FileNaming::Dated), "주문_20261227_090503_3.csv");
        assert_eq!(make(FileNaming::Same), "주문.csv");
        assert_eq!(make(FileNaming::Same), "주문.csv");
    }

    #[test]
    fn a_missing_folder_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("없음");
        let at = NaiveDate::from_ymd_opt(2026, 12, 27)
            .and_then(|day| day.and_hms_opt(9, 5, 3))
            .unwrap();
        let problem = target_path(&output(&gone, FileNaming::Same), at, "csv").unwrap_err();
        assert!(
            problem.starts_with("파일을 만들 폴더를 찾을 수 없습니다"),
            "{problem}"
        );
    }
}
