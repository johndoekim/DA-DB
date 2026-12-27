//! SSH 탭의 점프 서버(#183): SSH 서버에 닿기 전에 거칠 서버들의 목록과, 하나를 추가하거나 편집하는 창.

use dadb_config::{
    FieldError, JumpServers, JumpSlot, MAX_JUMPS, PasswordStorage, SecretKind, Shift, SshAuthKind,
    SshServerProfile, TypedJump, check_ssh_server,
};
use dadb_core::{Password, Text, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};

use crate::confirm_dialog::close_finished;
use crate::dialog_style::{footer_gap, main_action, open_dialog};

use super::ssh::SshForm;
use super::ssh_server::{JUMP_IDS, SshServerFields, kept_secret};
use super::{form_label_width, help};

const ORDER_HELP: Text = Text::new(
    "SSH 서버에 닿기 전에 위에서부터 차례로 거칩니다",
    "Passed through from top to bottom before the SSH server",
);

/// 거칠 순서대로 놓은 점프 서버와 이 창에서 친 비밀값.
pub struct JumpList {
    servers: JumpServers,
    /// 저장된 점프 서버. 비워 둔 칸의 비밀값이 키체인에 있는지 본다.
    saved: JumpServers,
    /// 이 창에서 추가하거나 편집한 것.
    typed: Vec<JumpSecrets>,
    /// 고른 줄.
    selected: Option<JumpSlot>,
}

/// 점프 서버 하나에 친 비밀값.
struct JumpSecrets {
    slot: JumpSlot,
    /// 이 창에서 새로 추가한 것인지. 지운 점프 서버의 번호를 이어받았을 수 있다.
    added: bool,
    password: Password,
    passphrase: Password,
}

impl JumpList {
    pub fn new(saved: JumpServers) -> Self {
        Self {
            servers: saved.clone(),
            saved,
            typed: Vec::new(),
            selected: None,
        }
    }

    pub fn servers(&self) -> &JumpServers {
        &self.servers
    }

    /// 저장할 때 넘길 비밀값.
    pub fn typed(&self) -> Vec<TypedJump<'_>> {
        self.typed
            .iter()
            .map(|typed| TypedJump {
                slot: typed.slot,
                added: typed.added,
                password: typed.password.expose(),
                passphrase: typed.passphrase.expose(),
            })
            .collect()
    }

    /// 연결할 때 묻는 비밀값. 거칠 순서대로다.
    pub fn asked_kinds(&self) -> impl Iterator<Item = SecretKind> + '_ {
        self.servers.iter().filter_map(|jump| {
            let kind = jump.server.auth.jump_secret(jump.slot)?;
            (jump.server.secret == PasswordStorage::Ask).then_some(kind)
        })
    }

    fn typed_of(&self, slot: JumpSlot) -> Option<&JumpSecrets> {
        self.typed.iter().find(|typed| typed.slot == slot)
    }

    /// 키체인에 이미 있는 `slot`의 비밀값의 방식. 이 창에서 추가한 것은 같은 번호의 옛 값을 이어받지 않는다.
    fn kept(&self, slot: JumpSlot) -> Option<SshAuthKind> {
        if self.typed_of(slot).is_some_and(|typed| typed.added) {
            return None;
        }
        self.saved.get(slot).and_then(kept_secret)
    }

    /// 창에서 받은 서버를 놓는다. `slot`이 없으면 맨 뒤에 추가한다.
    fn apply(
        &mut self,
        slot: Option<JumpSlot>,
        server: SshServerProfile,
        password: Password,
        passphrase: Password,
    ) {
        let (slot, added) = if let Some(slot) = slot {
            self.servers.replace(slot, server);
            (slot, self.typed_of(slot).is_some_and(|typed| typed.added))
        } else {
            let Some(slot) = self.servers.add(server) else {
                return;
            };
            (slot, true)
        };
        self.typed.retain(|typed| typed.slot != slot);
        self.typed.push(JumpSecrets {
            slot,
            added,
            password,
            passphrase,
        });
        self.selected = Some(slot);
    }

    fn remove(&mut self, slot: JumpSlot) {
        self.servers.remove(slot);
        self.typed.retain(|typed| typed.slot != slot);
        self.selected = None;
    }

    /// 고른 줄의 번호와 자리.
    fn selected(&self) -> Option<(JumpSlot, usize)> {
        let slot = self.selected?;
        let at = self.servers.iter().position(|jump| jump.slot == slot)?;
        Some((slot, at))
    }
}

impl SshForm {
    /// 점프 서버의 목록과 단추, 안내.
    pub(super) fn render_jumps(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let off = self.is_off();
        let rows: Vec<AnyElement> = (self.jumps.servers().iter().enumerate())
            .map(|(ix, jump)| self.render_jump(ix, jump.slot, &jump.server, cx))
            .collect();
        let full = rows.len() == MAX_JUMPS;
        let list = (!rows.is_empty()).then(|| {
            v_flex()
                .border_1()
                .border_color(border)
                .rounded_sm()
                .children(rows)
        });
        let note = if full {
            SharedString::from(tr_format!(
                "점프 서버는 {MAX_JUMPS}개까지 추가할 수 있습니다",
                "You can add up to {MAX_JUMPS} jump servers"
            ))
        } else {
            ORDER_HELP.get().into()
        };
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        div()
                            .w(form_label_width())
                            .flex_none()
                            .child(tr!("점프 서버", "Jump servers")),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .children(list)
                            .child(self.render_jump_tools(off, full, cx)),
                    ),
            )
            .child(help("conn-jumps-help", note, muted))
    }

    fn render_jump(
        &self,
        ix: usize,
        slot: JumpSlot,
        server: &SshServerProfile,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let place = SharedString::from(format!("{}@{}", server.user, server.address()));
        let auth = SshAuthKind::of(&server.auth).label();
        Button::new(("conn-jump-item", ix))
            .ghost()
            .small()
            .w_full()
            .px_3()
            .selected(self.jumps.selected == Some(slot))
            .disabled(self.is_off())
            .accessibility_label(format!("{place} {auth}"))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        Label::new(place)
                            .id(("conn-jump-place", ix))
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        Label::new(auth)
                            .id(("conn-jump-auth-kind", ix))
                            .flex_none()
                            .text_color(muted),
                    ),
            )
            .on_click(cx.listener(move |form, _, _, cx| {
                form.jumps.selected = Some(slot);
                cx.notify();
            }))
            .into_any_element()
    }

    /// 추가, 편집, 순서 바꾸기, 삭제. 점프 서버가 없으면 추가만 보인다.
    fn render_jump_tools(
        &self,
        off: bool,
        full: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let selected = self.jumps.selected().filter(|_| !off);
        let last = self.jumps.servers().len().saturating_sub(1);
        let shift = |id, label, shift, enabled: bool, cx: &mut Context<Self>| {
            Button::new(id)
                .small()
                .label(label)
                .disabled(!enabled)
                .on_click(cx.listener(move |form, _, _, cx| {
                    if let Some((slot, _)) = form.jumps.selected() {
                        form.jumps.servers.shift(slot, shift);
                        cx.notify();
                    }
                }))
        };
        h_flex()
            .gap_2()
            .child(
                Button::new("conn-jumps-add")
                    .small()
                    .label(tr!("점프 서버 추가…", "Add jump server…"))
                    .disabled(off || full)
                    .on_click(cx.listener(|form, _, window, cx| {
                        form.open_jump(None, window, cx);
                    })),
            )
            .when(!self.jumps.servers().is_empty(), |row| {
                row.child(
                    Button::new("conn-jumps-edit")
                        .small()
                        .label(tr!("편집…", "Edit…"))
                        .disabled(selected.is_none())
                        .on_click(cx.listener(|form, _, window, cx| {
                            if let Some((slot, _)) = form.jumps.selected() {
                                form.open_jump(Some(slot), window, cx);
                            }
                        })),
                )
                .child(shift(
                    "conn-jumps-up",
                    tr!("위로", "Up"),
                    Shift::Earlier,
                    selected.is_some_and(|(_, at)| at > 0),
                    cx,
                ))
                .child(shift(
                    "conn-jumps-down",
                    tr!("아래로", "Down"),
                    Shift::Later,
                    selected.is_some_and(|(_, at)| at < last),
                    cx,
                ))
                .child(footer_gap())
                .child(
                    Button::new("conn-jumps-remove")
                        .small()
                        .label(tr!("삭제", "Delete"))
                        .disabled(selected.is_none())
                        .on_click(cx.listener(|form, _, _, cx| {
                            if let Some((slot, _)) = form.jumps.selected() {
                                form.jumps.remove(slot);
                                cx.notify();
                            }
                        })),
                )
            })
    }

    /// 점프 서버 하나를 추가하거나(`slot`이 없을 때) 편집하는 창을 연다. 연결을 저장할 때까지는 파일과 키체인을 바꾸지 않는다.
    fn open_jump(&mut self, slot: Option<JumpSlot>, window: &mut Window, cx: &mut Context<Self>) {
        let server = slot.and_then(|slot| self.jumps.servers.get(slot));
        let kept = slot.and_then(|slot| self.jumps.kept(slot));
        let typed = slot.and_then(|slot| self.jumps.typed_of(slot));
        let supported = self.keychain_supported();
        let fields = cx.new(|cx| {
            let fields = SshServerFields::new(&JUMP_IDS, server, kept, supported, window, cx);
            if let Some(typed) = typed {
                let (password, passphrase) = (&typed.password, &typed.passphrase);
                fields.restore_secrets(password.expose(), passphrase.expose(), window, cx);
            }
            fields
        });
        let form = cx.new(|_| JumpForm {
            fields: fields.clone(),
            error: None,
        });
        let owner = cx.weak_entity();
        let (title, done) = if slot.is_some() {
            (
                tr!("점프 서버 편집", "Edit jump server"),
                tr!("적용", "Apply"),
            )
        } else {
            (tr!("점프 서버 추가", "Add jump server"), tr!("추가", "Add"))
        };
        open_dialog(window, cx, move |dialog, _, _| {
            let (form, owner) = (form.clone(), owner.clone());
            dialog
                .title(title)
                .overlay_closable(false)
                .w(px(480.))
                .child(form.clone())
                .footer(
                    DialogFooter::new()
                        .child(footer_gap())
                        .child(
                            Button::new("conn-jump-cancel")
                                .label(tr!("취소", "Cancel"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(main_action(
                            Button::new("conn-jump-apply").primary().label(done),
                        )),
                )
                .on_ok(move |_, window, cx| {
                    let Some((server, password, passphrase)) = form.update(cx, JumpForm::check)
                    else {
                        return false;
                    };
                    owner
                        .update(cx, |owner, cx| {
                            owner.jumps.apply(slot, server, password, passphrase);
                            cx.notify();
                        })
                        .ok();
                    close_finished(window, cx)
                })
        });
        fields.update(cx, |fields, cx| fields.focus(window, cx));
    }
}

/// 점프 서버 창의 내용.
struct JumpForm {
    fields: Entity<SshServerFields>,
    error: Option<FieldError>,
}

impl JumpForm {
    /// 저장할 값과 친 비밀번호, 친 키 암호. 틀린 칸이 있으면 창에 오류를 보인다.
    fn check(&mut self, cx: &mut Context<Self>) -> Option<(SshServerProfile, Password, Password)> {
        let fields = self.fields.read(cx);
        match check_ssh_server(&fields.input(cx)) {
            Ok(server) => {
                let typed = |text: SharedString| Password::new(text.to_string());
                let password = typed(fields.typed_password(cx));
                Some((server, password, typed(fields.typed_passphrase(cx))))
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                None
            }
        }
    }
}

impl Render for JumpForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_2()
            .child(self.fields.clone())
            .children(self.error.map(|error| {
                Label::new(error.text())
                    .id("conn-jump-error")
                    .text_color(cx.theme().danger)
            }))
    }
}
