//! 설정 창의 `단축키`(#188). 명령마다 지금 키를 보이고, `바꾸기`를 누르면 다음에 누른 키를 그 명령의 키로 받는다.
//!
//! 고친 것은 창의 [저장]을 눌러야 쓴다. 바꾼 명령만 남기고, 기본 키와 같아지면 지운다.

use dadb_core::{tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, Keystroke, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    px,
};

use crate::shortcuts::{
    Chosen, Command, Group, Overlap, Refusal, SPECS, Spec, overlaps, refusal, stroke, stroke_label,
    strokes_of,
};
use crate::single_line::single_line_input;

const LIST_HEIGHT: Pixels = px(340.);
/// 키를 보이는 칸의 너비. `Ctrl+Shift+Page Down`이 들어간다.
const KEY_WIDTH: Pixels = px(160.);
/// 단추 칸의 너비. 키를 기다리는 동안 단추가 줄어도 키 칸이 움직이지 않게 고정한다.
const BUTTONS_WIDTH: Pixels = px(200.);

/// 고른 키에 대해 알릴 것.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    /// 받지 않았다. 다른 키를 기다린다.
    Refused(Option<Refusal>),
    /// 받았고, 같은 키를 쓰는 명령이 있다.
    Shared(Vec<Overlap>),
}

/// `단축키`의 내용.
pub struct ShortcutForm {
    chosen: Chosen,
    search: Entity<InputState>,
    /// 키를 기다리는 명령.
    waiting: Option<Command>,
    note: Option<(Command, Note)>,
    /// 키를 기다리는 동안 포커스를 둔다. 떠나면 그만 기다린다.
    focus: FocusHandle,
    /// 키를 기다리는 동안만 있다. 다른 무엇보다 먼저 키를 가로챈다.
    capture: Option<Subscription>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl ShortcutForm {
    pub fn new(chosen: Chosen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("이름이나 키로 찾기", "Find by name or key"))
        });
        let focus = cx.focus_handle();
        let subscriptions = [
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.on_blur(&focus, window, |form, _, cx| form.give_up(cx)),
        ];
        Self {
            chosen,
            search,
            waiting: None,
            note: None,
            focus,
            capture: None,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// 다 읽은 설정으로 바꾼다.
    pub fn set(&mut self, chosen: Chosen, cx: &mut Context<Self>) {
        self.chosen = chosen;
        self.note = None;
        self.stop_waiting(cx);
    }

    /// 저장할 단축키.
    pub fn chosen(&self) -> &Chosen {
        &self.chosen
    }

    fn wait_for(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting = Some(command);
        self.note = None;
        self.focus.focus(window, cx);
        let form = cx.entity().downgrade();
        self.capture = Some(cx.intercept_keystrokes(move |event, _, cx| {
            cx.stop_propagation();
            form.update(cx, |form, cx| form.typed(&event.keystroke, cx))
                .ok();
        }));
        cx.notify();
    }

    fn stop_waiting(&mut self, cx: &mut Context<Self>) {
        self.waiting = None;
        self.capture = None;
        cx.notify();
    }

    /// 받지 않고 그만둔다. 까닭을 알린 글도 치운다.
    fn give_up(&mut self, cx: &mut Context<Self>) {
        if matches!(self.note, Some((_, Note::Refused(_)))) {
            self.note = None;
        }
        self.stop_waiting(cx);
    }

    /// 기다리던 키가 왔다. 받을 수 없으면 까닭을 알리고 계속 기다린다. Esc는 그만두기다.
    fn typed(&mut self, typed: &Keystroke, cx: &mut Context<Self>) {
        let Some(command) = self.waiting else {
            return;
        };
        if typed.key == "escape" && !typed.modifiers.modified() {
            return self.give_up(cx);
        }
        let key = typed.unparse(cx.platform_info().os);
        let Some(found) = stroke(&key, cx) else {
            self.note = Some((command, Note::Refused(None)));
            return cx.notify();
        };
        if let Some(reason) = refusal(command, &found, typed.key_char.as_deref(), cx) {
            self.note = Some((command, Note::Refused(Some(reason))));
            return cx.notify();
        }
        let shared = overlaps(command, &found, &self.chosen, cx);
        for overlap in &shared {
            if let Overlap::Taken(other) = overlap {
                let kept = strokes_of(*other, &self.chosen, cx)
                    .into_iter()
                    .filter(|stroke| stroke.inner() != found.inner())
                    .map(|stroke| stroke.inner().unparse(cx.platform_info().os))
                    .collect();
                self.write(*other, kept, cx);
            }
        }
        self.write(command, vec![key], cx);
        self.note = (!shared.is_empty()).then_some((command, Note::Shared(shared)));
        self.stop_waiting(cx);
    }

    /// `command`의 키를 적는다. 기본 키와 같으면 적지 않는다.
    fn write(&mut self, command: Command, keys: Vec<String>, cx: &App) {
        let id = command.spec().id;
        self.chosen.insert(id.to_owned(), keys);
        if strokes_of(command, &self.chosen, cx) == strokes_of(command, &Chosen::new(), cx) {
            self.chosen.remove(id);
        }
    }

    fn clear(&mut self, command: Command, cx: &mut Context<Self>) {
        self.note = None;
        self.write(command, Vec::new(), cx);
        cx.notify();
    }

    /// 기본 키로 되돌린다. 그 키를 다른 명령이 쓰고 있으면 그 명령에서 뺀다.
    fn reset(&mut self, command: Command, cx: &mut Context<Self>) {
        self.chosen.remove(command.spec().id);
        let mut taken = Vec::new();
        for key in strokes_of(command, &self.chosen, cx) {
            for overlap in overlaps(command, &key, &self.chosen, cx) {
                if let Overlap::Taken(other) = overlap {
                    let kept = strokes_of(other, &self.chosen, cx)
                        .into_iter()
                        .filter(|stroke| stroke.inner() != key.inner())
                        .map(|stroke| stroke.inner().unparse(cx.platform_info().os))
                        .collect();
                    self.write(other, kept, cx);
                    taken.push(overlap);
                }
            }
        }
        self.note = (!taken.is_empty()).then_some((command, Note::Shared(taken)));
        cx.notify();
    }

    /// 모두 기본 키로 되돌린다. 이 빌드가 모르는 명령은 그대로 둔다.
    fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.chosen
            .retain(|id, _| SPECS.iter().all(|spec| spec.id != id));
        self.note = None;
        cx.notify();
    }

    fn is_changed(&self, spec: &Spec) -> bool {
        self.chosen.contains_key(spec.id)
    }

    fn key_text(&self, command: Command, cx: &App) -> String {
        strokes_of(command, &self.chosen, cx)
            .iter()
            .map(stroke_label)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn render_row(&self, ix: usize, spec: &'static Spec, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, warning, danger) = (theme.muted_foreground, theme.warning, theme.danger);
        let command = spec.command;
        let name = spec.label.get();
        let waiting = self.waiting == Some(command);
        let keys = self.key_text(command, cx);
        let shown: SharedString = if waiting {
            tr!("키를 누르세요", "Press a key").into()
        } else if keys.is_empty() {
            tr!("없음", "None").into()
        } else {
            keys.into()
        };
        let note = self
            .note
            .as_ref()
            .filter(|(about, _)| *about == command)
            .map(|(_, note)| {
                let color = match note {
                    Note::Refused(_) => danger,
                    Note::Shared(_) => warning,
                };
                Label::new(note_text(note))
                    .id("settings-shortcut-note")
                    .text_xs()
                    .text_color(color)
            });
        let buttons = self.render_buttons(ix, spec, cx);
        v_flex()
            .py_0p5()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Label::new(name)
                            .id(("settings-shortcut-name", ix))
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        Label::new(shown)
                            .id(("settings-shortcut-keys", ix))
                            .w(KEY_WIDTH)
                            .flex_none()
                            .when(!waiting && !self.is_changed(spec), |label| {
                                label.text_color(muted)
                            }),
                    )
                    .child(buttons.w(BUTTONS_WIDTH).flex_none().justify_end()),
            )
            .children(note)
            .into_any_element()
    }

    /// 명령 한 줄의 단추. 키를 기다리는 동안에는 `취소`만 있다.
    fn render_buttons(&self, ix: usize, spec: &'static Spec, cx: &mut Context<Self>) -> Div {
        let command = spec.command;
        let name = spec.label.get();
        if self.waiting == Some(command) {
            h_flex().child(
                Button::new(("settings-shortcut-stop", ix))
                    .small()
                    .ghost()
                    .label(tr!("취소", "Cancel"))
                    .accessibility_label(tr_format!(
                        "{name} 단축키 바꾸기 취소",
                        "Stop changing the shortcut for {name}"
                    ))
                    .on_click(cx.listener(|form, _, _, cx| form.give_up(cx))),
            )
        } else {
            h_flex()
                .gap_1()
                .child(
                    Button::new(("settings-shortcut-change", ix))
                        .small()
                        .label(tr!("바꾸기", "Change"))
                        .accessibility_label(tr_format!(
                            "{name} 단축키 바꾸기",
                            "Change the shortcut for {name}"
                        ))
                        .on_click(cx.listener(move |form, _, window, cx| {
                            form.wait_for(command, window, cx);
                        })),
                )
                .child(
                    Button::new(("settings-shortcut-clear", ix))
                        .small()
                        .ghost()
                        .label(tr!("지우기", "Clear"))
                        .accessibility_label(tr_format!(
                            "{name} 단축키 지우기",
                            "Clear the shortcut for {name}"
                        ))
                        .disabled(strokes_of(command, &self.chosen, cx).is_empty())
                        .on_click(cx.listener(move |form, _, _, cx| form.clear(command, cx))),
                )
                .child(
                    Button::new(("settings-shortcut-reset", ix))
                        .small()
                        .ghost()
                        .label(tr!("기본값", "Default"))
                        .accessibility_label(tr_format!(
                            "{name} 단축키를 기본값으로",
                            "Restore the default shortcut for {name}"
                        ))
                        .disabled(!self.is_changed(spec))
                        .on_click(cx.listener(move |form, _, _, cx| form.reset(command, cx))),
                )
        }
    }

    /// 찾는 글에 맞는 명령을 묶음마다 제목과 함께 놓는다.
    fn render_groups(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let wanted = self.search.read(cx).value().trim().to_lowercase();
        let muted = cx.theme().muted_foreground;
        let mut rows = Vec::new();
        for group in Group::ALL {
            let found: Vec<_> = SPECS
                .iter()
                .enumerate()
                .filter(|(_, spec)| spec.group == group)
                .filter(|(_, spec)| {
                    spec.label.get().to_lowercase().contains(&wanted)
                        || self
                            .key_text(spec.command, cx)
                            .to_lowercase()
                            .contains(&wanted)
                })
                .collect();
            if found.is_empty() {
                continue;
            }
            rows.push(
                Label::new(group.label())
                    .id(group.label())
                    .pt_2()
                    .text_xs()
                    .text_color(muted)
                    .into_any_element(),
            );
            for (ix, spec) in found {
                rows.push(self.render_row(ix, spec, cx));
            }
        }
        if rows.is_empty() {
            rows.push(
                Label::new(tr!("맞는 명령이 없습니다", "No matching commands"))
                    .id("settings-shortcut-none")
                    .text_color(muted)
                    .into_any_element(),
            );
        }
        rows
    }
}

fn note_text(note: &Note) -> String {
    match note {
        Note::Refused(None) => tr!(
            "읽을 수 없는 키입니다. 다른 키를 누르세요",
            "This key cannot be read. Press another key"
        )
        .to_owned(),
        Note::Refused(Some(Refusal::Typing)) => tr!(
            "글자를 넣거나 커서를 옮기는 키입니다. Ctrl이나 Alt와 함께 누르거나 F1~F24를 쓰세요",
            "This key types text or moves the cursor. Hold Ctrl or Alt with it, or use F1–F24"
        )
        .to_owned(),
        Note::Refused(Some(Refusal::Ime)) => tr!(
            "한글 입력기가 쓰는 키입니다. 다른 키를 누르세요",
            "The Korean input method uses this key. Press another key"
        )
        .to_owned(),
        Note::Refused(Some(Refusal::System)) => tr!(
            "운영체제가 쓰는 키입니다. 다른 키를 누르세요",
            "The operating system uses this key. Press another key"
        )
        .to_owned(),
        Note::Refused(Some(Refusal::Fixed)) => tr!(
            "텍스트 편집, 복사, 목록 이동에 쓰는 키라 바꿀 수 없습니다. 다른 키를 누르세요",
            "This key is reserved for editing text, copying, or moving in lists. Press another key"
        )
        .to_owned(),
        Note::Shared(overlaps) => overlaps
            .iter()
            .map(|overlap| overlap_text(*overlap))
            .collect::<Vec<_>>()
            .join(". "),
    }
}

fn overlap_text(overlap: Overlap) -> String {
    match overlap {
        Overlap::Taken(other) => tr_format!(
            "'{0}'에 쓰던 키라 그 명령에서는 뺐습니다",
            "Removed from '{0}', which used the same key",
            other.spec().label.get()
        ),
        Overlap::Nested { first, inner } => tr_format!(
            "{0}에서는 '{1}'이 먼저 실행됩니다",
            "In {0}, '{1}' runs first",
            inner.label(),
            first.spec().label.get()
        ),
    }
}

impl Render for ShortcutForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let changed = SPECS.iter().any(|spec| self.is_changed(spec));
        let rows = self.render_groups(cx);
        v_flex()
            .gap_2()
            .child(
                div().id("settings-shortcut-search").test_support().child(
                    single_line_input(&self.search)
                        .small()
                        .aria_label(tr!("단축키 찾기", "Find shortcuts")),
                ),
            )
            .child(
                v_flex()
                    .id("settings-shortcuts")
                    .test_support()
                    .track_focus(&self.focus)
                    .h(LIST_HEIGHT)
                    .px_2()
                    .pb_2()
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
            .child(
                h_flex().child(div().flex_1()).child(
                    Button::new("settings-shortcut-reset-all")
                        .small()
                        .ghost()
                        .label(tr!("모두 기본값으로 되돌리기", "Restore all defaults"))
                        .disabled(!changed)
                        .on_click(cx.listener(|form, _, _, cx| form.reset_all(cx))),
                ),
            )
    }
}
