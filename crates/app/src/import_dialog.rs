//! DBeaver 연결 가져오기 대화상자(#74).
//!
//! 열면 DBeaver 데이터 폴더를 `dadb-io` 스레드에서 읽고([`ConnectionStore::read_dbeaver`]) 연결마다 고르기 칸이
//! 있는 목록을 보인다. 가져오지 못하는 연결은 까닭을 보이고 고를 수 없다. 같은 이름의 연결이 있는 행은 처음에
//! 고르지 않는다. `가져오기`(Enter 포함)를 누르면 고른 연결을 목록에 더하고 닫는다. 바깥을 눌러도 닫지 않는다(고른
//! 것이 사라진다).
//!
//! 읽은 목록(비밀번호 포함)은 이 폼만 든다. 대화상자를 닫으면 폼과 함께 버려진다(`Password`는 0으로 덮인다).

use std::rc::Rc;

use dadb_config::{
    ConnectionTag, DbeaverWorkspace, ImportItem, ImportPlan, ItemState, plan_import,
};
use dadb_core::{AccessMode, TargetForm, Text, tr, tr_format};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px,
};

use crate::confirm_dialog::{FocusOnDialog, close_finished};
use crate::connection_store::{ConnectionStore, DbeaverDir, Imported};
use crate::dialog_style::{main_action, open_dialog};

/// 창 제목.
const TITLE: Text = Text::new("DBeaver에서 가져오기", "Import from DBeaver");
const LOADING_TEXT: Text = Text::new("불러오는 중…", "Loading…");
const EMPTY_TEXT: Text = Text::new(
    "DBeaver에 저장된 연결이 없습니다",
    "DBeaver has no saved connections",
);
const PICK_LABEL: Text = Text::new("다른 폴더…", "Other folder…");
const PICK_PROMPT: Text = Text::new("DBeaver 작업 공간 폴더", "DBeaver workspace folder");
const ALL_LABEL: Text = Text::new("모두 고르기", "Select all");
const PRODUCTION_MARK: Text = Text::new("운영", "Production");
const READ_ONLY_MARK: Text = Text::new("읽기 전용", "Read-only");
/// 목록 칸의 높이. 연결이 많으면 이 안에서 스크롤한다.
const LIST_HEIGHT: f32 = 320.;

/// 가져온 뒤(닫기 전) 부른다. 화면이 알림을 띄우고 폴더를 펼친다.
pub type OnImported = Rc<dyn Fn(Imported, &mut Window, &mut App)>;

/// 대화상자를 여는 데 드는 것.
pub struct ImportRequest {
    pub store: Entity<ConnectionStore>,
    /// 이 빌드의 드라이버(id, 연결 설정 모양).
    pub drivers: Vec<(&'static str, TargetForm)>,
    /// 처음 읽을 폴더. 보통 이 OS의 DBeaver 데이터 폴더다.
    pub start: DbeaverDir,
}

/// 대화상자의 단계.
enum Stage {
    Loading,
    /// 읽지 못했다. 화면 글.
    Failed(SharedString),
    Loaded(Loaded),
}

/// 읽은 목록과 고른 행.
struct Loaded {
    plan: ImportPlan,
    /// 행마다 골랐는지. `plan.items`와 길이가 같다.
    chosen: Vec<bool>,
}

impl Loaded {
    fn new(plan: ImportPlan) -> Self {
        let mut chosen = vec![false; plan.items.len()];
        for index in plan.initially_chosen() {
            chosen[index] = true;
        }
        Self { plan, chosen }
    }

    fn count(&self) -> usize {
        self.chosen.iter().filter(|chosen| **chosen).count()
    }

    /// 고를 수 있는 행이 있고 모두 골랐는지.
    fn all_chosen(&self) -> bool {
        let mut importable = self.importable().peekable();
        importable.peek().is_some() && importable.all(|index| self.chosen[index])
    }

    fn importable(&self) -> impl Iterator<Item = usize> + '_ {
        self.plan
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.state.importable())
            .map(|(index, _)| index)
    }
}

/// 가져오기 대화상자의 내용.
pub struct ImportForm {
    store: Entity<ConnectionStore>,
    drivers: Vec<(&'static str, TargetForm)>,
    stage: Stage,
    /// 읽는 중인 작업. 다른 폴더를 고르면 앞의 것을 버린다(늦게 온 앞의 결과가 덮지 않는다).
    reading: Option<Task<()>>,
}

impl ImportForm {
    fn new(request: ImportRequest, cx: &mut Context<Self>) -> Self {
        let ImportRequest {
            store,
            drivers,
            start,
        } = request;
        let mut form = Self {
            store,
            drivers,
            stage: Stage::Loading,
            reading: None,
        };
        form.read(start, cx);
        form
    }

    /// `dir`을 읽는다. 읽는 동안은 `불러오는 중…`이다.
    fn read(&mut self, dir: DbeaverDir, cx: &mut Context<Self>) {
        self.stage = Stage::Loading;
        let read = self.store.read(cx).read_dbeaver(dir);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |form, cx| form.show(result, cx)).ok();
        }));
        cx.notify();
    }

    /// 읽은 작업 공간을 지금 목록과 맞춰 행으로 바꾼다.
    fn show(&mut self, result: Result<DbeaverWorkspace, String>, cx: &mut Context<Self>) {
        self.stage = match result {
            Ok(workspace) => {
                let store = self.store.read(cx);
                let plan = plan_import(
                    workspace,
                    &self.drivers,
                    store.list(),
                    store.keychain_supported(),
                );
                Stage::Loaded(Loaded::new(plan))
            }
            Err(error) => Stage::Failed(error.into()),
        };
        cx.notify();
    }

    /// OS 폴더 고르기 창을 띄우고 고른 폴더를 읽는다.
    fn pick(window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(PICK_PROMPT.get().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |form, cx| form.read(DbeaverDir::Given(dir), cx))
                .ok();
        })
        .detach();
    }

    fn set_chosen(&mut self, index: usize, chosen: bool, cx: &mut Context<Self>) {
        let Stage::Loaded(loaded) = &mut self.stage else {
            return;
        };
        let importable = loaded
            .plan
            .items
            .get(index)
            .is_some_and(|item| item.state.importable());
        if importable {
            loaded.chosen[index] = chosen;
            cx.notify();
        }
    }

    fn set_all(&mut self, chosen: bool, cx: &mut Context<Self>) {
        let Stage::Loaded(loaded) = &mut self.stage else {
            return;
        };
        let importable: Vec<usize> = loaded.importable().collect();
        for index in importable {
            loaded.chosen[index] = chosen;
        }
        cx.notify();
    }

    /// 고른 행 수.
    pub fn count(&self) -> usize {
        match &self.stage {
            Stage::Loaded(loaded) => loaded.count(),
            Stage::Loading | Stage::Failed(_) => 0,
        }
    }

    /// 고른 것이 있으면 목록을 꺼낸다(가져오기). 폼은 `불러오는 중…`으로 남는다(곧 닫힌다).
    fn take_chosen(&mut self) -> Option<(ImportPlan, Vec<usize>)> {
        if self.count() == 0 {
            return None;
        }
        let Stage::Loaded(Loaded { plan, chosen }) =
            std::mem::replace(&mut self.stage, Stage::Loading)
        else {
            return None;
        };
        let chosen = chosen
            .iter()
            .enumerate()
            .filter(|(_, chosen)| **chosen)
            .map(|(index, _)| index)
            .collect();
        Some((plan, chosen))
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.stage = Stage::Failed(error.into());
        cx.notify();
    }
}

/// 읽은 목록: 읽은 곳, 작업 공간 알림, `모두 고르기`, 행들.
fn render_loaded(loaded: &Loaded, cx: &mut Context<ImportForm>) -> AnyElement {
    let theme = cx.theme();
    let (muted, warning, border) = (theme.muted_foreground, theme.warning, theme.border);
    let notices = loaded
        .plan
        .notices
        .iter()
        .enumerate()
        .map(|(index, notice)| {
            Label::new(notice.clone())
                .id(("import-notice", index))
                .text_sm()
                .text_color(warning)
        });
    let body = if loaded.plan.items.is_empty() {
        Label::new(EMPTY_TEXT.get())
            .id("import-empty")
            .text_color(muted)
            .into_any_element()
    } else {
        let all = loaded.all_chosen();
        let rows = loaded
            .plan
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| render_item(index, item, loaded.chosen[index], cx))
            .collect::<Vec<_>>();
        v_flex()
            .gap_1()
            .child(
                Checkbox::new("import-all")
                    .label(ALL_LABEL.get())
                    .checked(all)
                    .disabled(loaded.importable().next().is_none())
                    .on_click(cx.listener(|form, checked: &bool, _, cx| {
                        form.set_all(*checked, cx);
                    })),
            )
            .child(
                div()
                    .id("import-list")
                    .h(px(LIST_HEIGHT))
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .p_1()
                    .child(v_flex().gap_1().children(rows)),
            )
            .into_any_element()
    };
    let source = Label::new(tr_format!(
        "읽은 곳: {}",
        "Read from: {}",
        loaded.plan.dir.display()
    ))
    .id("import-source")
    .text_sm()
    .text_color(muted);
    v_flex()
        .gap_2()
        .child(pick_row(source, cx))
        .children(notices)
        .child(body)
        .into_any_element()
}

/// 읽은 곳(또는 읽지 못한 까닭) 글과 `다른 폴더…`.
fn pick_row(text: impl IntoElement, cx: &mut Context<ImportForm>) -> AnyElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().flex_1().min_w_0().child(text))
        .child(
            Button::new("import-pick")
                .label(PICK_LABEL.get())
                .on_click(cx.listener(|_, _, window, cx| ImportForm::pick(window, cx))),
        )
        .into_any_element()
}

/// 행 하나: 고르기 칸, 이름과 표시, `DB · 폴더 경로`, 알림이나 까닭.
fn render_item(
    index: usize,
    item: &ImportItem,
    chosen: bool,
    cx: &mut Context<ImportForm>,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);
    let detail = if item.folder.is_empty() {
        item.db.clone()
    } else {
        format!("{} · {}", item.db, item.folder.join(" / "))
    };
    let (note, note_color) = match &item.state {
        ItemState::Blocked(reason) => (Some(reason.clone()), danger),
        ItemState::Ready | ItemState::Duplicate => (
            (!item.notes.is_empty()).then(|| item.notes.join("\n")),
            muted,
        ),
    };
    h_flex()
        .gap_2()
        .items_start()
        .child(
            Checkbox::new(("import-check", index))
                .checked(chosen)
                .disabled(!item.state.importable())
                .on_click(cx.listener(move |form, checked: &bool, _, cx| {
                    form.set_chosen(index, *checked, cx);
                })),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Label::new(item.name.clone()).id(("import-name", index)))
                        .when(item.tag == ConnectionTag::Production, |row| {
                            row.child(
                                Label::new(PRODUCTION_MARK.get())
                                    .id(("import-production", index))
                                    .text_xs()
                                    .text_color(danger),
                            )
                        })
                        .when(item.access == AccessMode::ReadOnly, |row| {
                            row.child(
                                Label::new(READ_ONLY_MARK.get())
                                    .id(("import-read-only", index))
                                    .text_xs()
                                    .text_color(muted),
                            )
                        }),
                )
                .child(
                    Label::new(detail)
                        .id(("import-detail", index))
                        .text_xs()
                        .text_color(muted),
                )
                .when_some(note, |column, note| {
                    column.child(
                        Label::new(note)
                            .id(("import-note", index))
                            .text_xs()
                            .text_color(note_color),
                    )
                }),
        )
        .into_any_element()
}

impl Render for ImportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        match &self.stage {
            Stage::Loading => Label::new(LOADING_TEXT.get())
                .id("import-loading")
                .into_any_element(),
            Stage::Failed(error) => {
                let error = Label::new(error.clone())
                    .id("import-error")
                    .text_color(danger);
                pick_row(error, cx)
            }
            Stage::Loaded(loaded) => render_loaded(loaded, cx),
        }
    }
}

/// 가져오기 대화상자를 열고 그 폼을 돌려준다. `가져오기`를 누르면 고른 연결을 더하고 `on_imported`를 부른 뒤
/// 닫는다.
pub fn open_import_dialog(
    window: &mut Window,
    cx: &mut App,
    request: ImportRequest,
    on_imported: OnImported,
) -> Entity<ImportForm> {
    let store = request.store.clone();
    let form = cx.new(|cx| ImportForm::new(request, cx));
    let dialog_form = form.clone();
    // 목록을 읽는 동안에는 누를 것이 `취소`뿐이라, 두면 포커스가 거기에 남아 Enter가 창을 닫는다.
    let focus = FocusOnDialog::new();
    open_dialog(window, cx, move |dialog, window, cx| {
        focus.keep(window, cx);
        let form = dialog_form.clone();
        let count = form.read(cx).count();
        let (store, on_imported) = (store.clone(), Rc::clone(&on_imported));
        dialog
            .title(TITLE.get())
            .overlay_closable(false)
            .w(px(640.))
            .child(form.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("import-cancel")
                            .label(tr!("취소", "Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(main_action(
                        Button::new("import-ok")
                            .primary()
                            .label(tr_format!("가져오기 ({count})", "Import ({count})"))
                            .disabled(count == 0),
                    )),
            )
            .on_ok(move |_, window, cx| {
                // `가져오기`를 꺼 두어도 Enter와 버튼을 감싼 칸은 여기로 온다.
                let Some((plan, chosen)) = form.update(cx, |form, _| form.take_chosen()) else {
                    return false;
                };
                match store.update(cx, |store, cx| store.import(plan, &chosen, cx)) {
                    Ok(imported) => {
                        let closed = close_finished(window, cx);
                        on_imported(imported, window, cx);
                        closed
                    }
                    Err(error) => {
                        form.update(cx, |form, cx| form.fail(error, cx));
                        false
                    }
                }
            })
    });
    form
}
