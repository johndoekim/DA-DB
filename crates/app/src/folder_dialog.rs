//! 연결 폴더(#73)의 이름 대화상자(새 폴더, 이름 바꾸기)와 지우기 확인.
//!
//! 이름 대화상자는 칸이 하나다. Enter와 저장 버튼이 저장한다(연결 대화상자와 같다). 한국어 IME가 조합을 확정하며
//! 넘기는 Enter에도 마지막 글자가 들어간 뒤 저장한다(IME 확인 C3). 이름이 비었거나 같은 곳에 같은 이름이 있으면
//! 까닭을 보이고 닫지 않는다. 바깥을 눌러도 닫지 않는다(친 이름이 사라진다).

use std::rc::Rc;

use dadb_config::FolderContents;
use dadb_core::{Text, plural, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::InputState;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, TestSupportExt as _, Window, div, px,
};

use crate::confirm_dialog::{FocusOnDialog, close_finished, confirm_footer};
use crate::connection_dialog::OnConfirm;
use crate::dialog_style::{dialog_body, main_action, open_dialog};
use crate::language::width_by_language;
use crate::single_line::single_line_input;

/// 폴더 이름 칸의 접근성 이름. IME 확인 스크립트가 이 이름으로 칸을 찾는다.
pub const FOLDER_NAME_LABEL: Text = Text::new("폴더 이름", "Folder name");
/// 맨 위의 위치 글.
pub const TOP_PLACE: Text = Text::new("맨 위", "Top level");

/// 저장을 눌렀다. 친 이름을 받아 저장하고, 실패하면 화면 글을 돌려준다.
pub type OnFolderSave = Rc<dyn Fn(&str, &mut App) -> Result<(), String>>;

/// 이름 대화상자 하나의 내용.
pub struct FolderRequest {
    /// 창 제목(`새 폴더`, `폴더 이름 바꾸기`).
    pub title: &'static str,
    /// 처음 이름. 이름 바꾸기는 지금 이름이다.
    pub name: String,
    /// 폴더가 있는(있을) 곳의 글. 폴더 경로이고, 맨 위면 [`TOP_PLACE`]다.
    pub place: String,
}

/// 폴더 이름 칸과 저장하지 못한 까닭.
pub struct FolderForm {
    name: Entity<InputState>,
    place: SharedString,
    error: Option<SharedString>,
}

impl FolderForm {
    fn new(request: &FolderRequest, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let value = SharedString::from(request.name.clone());
        Self {
            name: cx.new(|cx| InputState::new(window, cx).default_value(value)),
            place: SharedString::from(request.place.clone()),
            error: None,
        }
    }

    fn value(&self, cx: &App) -> String {
        self.name.read(cx).value().to_string()
    }

    fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error = error.map(SharedString::from);
        cx.notify();
    }

    /// 이름 칸을 채운다.
    #[cfg(test)]
    pub fn fill(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = SharedString::from(name.to_owned());
        self.name
            .update(cx, |state, cx| state.set_value(value, window, cx));
    }

    /// 보이는 오류 글.
    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl Render for FolderForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        v_flex()
            .gap_2()
            .child(
                Label::new(tr_format!("위치: {}", "Location: {}", self.place))
                    .id("folder-form-place")
                    .text_color(muted),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(width_by_language(80., 88.))
                            .flex_none()
                            .child(FOLDER_NAME_LABEL.get()),
                    )
                    .child(
                        div()
                            .id("folder-form-name")
                            .flex_1()
                            .child(
                                single_line_input(&self.name).aria_label(FOLDER_NAME_LABEL.get()),
                            )
                            .test_support(),
                    ),
            )
            .when_some(self.error.clone(), |form, error| {
                form.child(Label::new(error).id("folder-form-error").text_color(danger))
            })
    }
}

/// 이름 대화상자를 열고 그 폼을 돌려준다. 저장(Enter 포함)을 누르면 `on_save`를 부르고, 성공하면 닫는다.
pub fn open_folder_dialog(
    window: &mut Window,
    cx: &mut App,
    request: &FolderRequest,
    on_save: OnFolderSave,
) -> Entity<FolderForm> {
    let form = cx.new(|cx| FolderForm::new(request, window, cx));
    let title = request.title;
    let content = form.clone();
    let dialog_form = form.clone();
    open_dialog(window, cx, move |dialog, _, _| {
        let form = dialog_form.clone();
        let on_save = Rc::clone(&on_save);
        dialog
            .title(title)
            .overlay_closable(false)
            .w(px(400.))
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("folder-form-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(main_action(
                        Button::new("folder-form-save")
                            .primary()
                            .label(tr!("저장", "Save")),
                    )),
            )
            .on_ok(move |_, window, cx| {
                let name = form.read(cx).value(cx);
                match on_save(&name, cx) {
                    Ok(()) => close_finished(window, cx),
                    Err(error) => {
                        form.update(cx, |form, cx| form.set_error(Some(error), cx));
                        false
                    }
                }
            })
    });
    let name = form.read(cx).name.clone();
    name.update(cx, |state, cx| state.focus(window, cx));
    form
}

/// 지울 폴더 안에 든 것을 어디에 두는지 알리는 글. 비었으면 `None`이다.
pub fn folder_delete_text(contents: FolderContents, place: &str) -> Option<String> {
    let FolderContents {
        folders,
        connections,
    } = contents;
    let folders_en = plural(folders, "folder", "folders");
    let connections_en = plural(connections, "connection", "connections");
    Some(match (folders > 0, connections > 0) {
        (false, false) => return None,
        (true, false) => tr_format!(
            "안의 폴더 {folders}개는 지우지 않고 '{place}'로 옮깁니다",
            "{folders} {folders_en} inside will be moved to '{place}', not deleted"
        ),
        (false, true) => tr_format!(
            "안의 연결 {connections}개는 지우지 않고 '{place}'로 옮깁니다",
            "{connections} {connections_en} inside will be moved to '{place}', not deleted"
        ),
        (true, true) => tr_format!(
            "안의 폴더 {folders}개와 연결 {connections}개는 지우지 않고 '{place}'로 옮깁니다",
            "{folders} {folders_en} and {connections} {connections_en} inside will be moved to \
             '{place}', not deleted"
        ),
    })
}

/// 폴더 지우기 확인 창을 연다. 삭제(Enter 포함)를 누르면 `on_confirm`을 부른다. 연결은 지우지 않으므로 잃는 것이
/// 없어 Enter로 지운다(연결 삭제의 잃는 작업이 없을 때와 같다).
pub fn open_folder_delete_confirm(
    window: &mut Window,
    cx: &mut App,
    name: &str,
    detail: Option<String>,
    on_confirm: OnConfirm,
) {
    let question = SharedString::from(tr_format!(
        "'{name}' 폴더를 삭제할까요?",
        "Delete the folder '{name}'?"
    ));
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let muted = cx.theme().muted_foreground;
        let on_confirm = Rc::clone(&on_confirm);
        dialog
            .title(tr!("폴더 삭제", "Delete folder"))
            .w(px(400.))
            .child(
                dialog_body()
                    .child(Label::new(question.clone()).id("folder-delete-question"))
                    .children(detail.clone().map(|text| {
                        Label::new(text)
                            .id("folder-delete-detail")
                            .text_color(muted)
                    })),
            )
            .footer(confirm_footer(
                DialogFooter::new()
                    .child(
                        Button::new("folder-delete-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("folder-delete-confirm")
                            .danger()
                            .label(tr!("삭제", "Delete"))
                            .on_click({
                                let on_confirm = Rc::clone(&on_confirm);
                                move |_, window, cx| {
                                    window.close_dialog(cx);
                                    on_confirm(window, cx);
                                }
                            }),
                    ),
            ))
            .on_ok(move |_, window, cx| {
                let closed = close_finished(window, cx);
                on_confirm(window, cx);
                closed
            })
    });
}

#[cfg(test)]
mod tests {
    use dadb_config::FolderContents;
    use dadb_core::{Language, with_language};

    use super::folder_delete_text;

    #[test]
    fn delete_text_names_what_moves_and_where() {
        let contents = |folders, connections| FolderContents {
            folders,
            connections,
        };

        assert_eq!(folder_delete_text(contents(0, 0), "맨 위"), None);
        assert_eq!(
            folder_delete_text(contents(1, 2), "운영 / 서울").as_deref(),
            Some("안의 폴더 1개와 연결 2개는 지우지 않고 '운영 / 서울'로 옮깁니다")
        );
        assert_eq!(
            folder_delete_text(contents(0, 3), "맨 위").as_deref(),
            Some("안의 연결 3개는 지우지 않고 '맨 위'로 옮깁니다")
        );
        assert_eq!(
            folder_delete_text(contents(2, 0), "맨 위").as_deref(),
            Some("안의 폴더 2개는 지우지 않고 '맨 위'로 옮깁니다")
        );
    }
    #[test]
    fn delete_text_counts_in_english() {
        let text = |folders, connections| {
            let contents = FolderContents {
                folders,
                connections,
            };
            with_language(Language::English, || {
                folder_delete_text(contents, "Top level")
            })
        };

        assert_eq!(
            text(1, 2).as_deref(),
            Some("1 folder and 2 connections inside will be moved to 'Top level', not deleted")
        );
        assert_eq!(
            text(0, 1).as_deref(),
            Some("1 connection inside will be moved to 'Top level', not deleted")
        );
    }
}
