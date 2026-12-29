//! 바꿀 수 있는 단축키(#188).
//!
//! 명령마다 기본 키, 듣는 자리, GPUI 액션을 [`SPECS`] 하나에 적는다. 화면에 보이는 키 글자(단추 도움말, 안내 글)도 여기서
//! 읽는다([`with_key`]). 메뉴는 GPUI Kit이 키맵에서 찾아 보인다.
//!
//! 목록과 창을 움직이는 키(화살표, Enter, Esc, Tab), 복사와 붙여넣기, 글자를 고치는 키는 고정이고 저마다의 화면이 묶는다.
//!
//! 여기서 묶는 키에는 표시([`CHANGEABLE`])를 단다. 설정이 바뀌면 키맵에서 표시가 있는 것만 빼고 다시 넣는다. 고정한 키와
//! GPUI Kit의 키는 그대로다.

use std::collections::BTreeMap;

use dadb_core::{Text, tr};
use gpui_kit::component::input::{Enter, GoToDefinition};
use gpui_kit::{
    Action, App, Global, KeyBinding, KeyBindingMetaIndex, KeybindingKeystroke, NoAction,
};

use crate::settings::AppSettings;
use crate::{fonts, main_view as view, result_panel as results, sql_editor as editor};

mod keys;

pub use keys::{Overlap, Refusal, overlaps, refusal, stroke_label};

/// 사용자가 고른 키. 명령의 이름([`Spec::id`])마다 키 목록이다. 바꾼 명령만 있다.
pub type Chosen = BTreeMap<String, Vec<String>>;

/// 여기서 묶은 키의 표시.
///
/// 0이어야 한다. GPUI는 키를 막는 [`NoAction`]보다 표시가 작은 키를 막지 않고, 표시가 없는 GPUI Kit의 키를 0으로 본다.
const CHANGEABLE: KeyBindingMetaIndex = KeyBindingMetaIndex(0);

/// GPUI Kit의 에디터가 "제출"로 받는 키. 에디터의 실행이 이것이라 우리가 또 묶으면 두 번 실행된다. 실행에서 이 키를 뺐으면
/// 막아야 한다.
const SUBMIT_KEY: &str = "secondary-enter";

/// 바꿀 수 있는 명령.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    NewTab,
    OpenFile,
    SaveFile,
    SaveFileAs,
    CloseTab,
    NextTab,
    PreviousTab,
    MoveTabRight,
    MoveTabLeft,
    Run,
    RunAll,
    ShowPlan,
    MeasurePlan,
    Commit,
    Rollback,
    Complete,
    ToggleComment,
    Format,
    Definition,
    Filter,
    EditCell,
    LinkedRows,
    AddRow,
    DuplicateRows,
    DeleteRows,
    SaveEdits,
    HideColumns,
    PreviousRow,
    NextRow,
    FindOnServer,
    History,
    ValuePanel,
    RecordView,
    ConnectionPanel,
    Settings,
    LargerText,
    SmallerText,
    ResetTextSize,
}

/// 설정 창에서 명령을 묶는 제목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Files,
    Run,
    Editor,
    Results,
    Window,
}

impl Group {
    /// 화면에 보이는 순서.
    pub const ALL: [Self; 5] = [
        Self::Files,
        Self::Run,
        Self::Editor,
        Self::Results,
        Self::Window,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Files => tr!("탭과 파일", "Tabs and files"),
            Self::Run => tr!("실행", "Run"),
            Self::Editor => tr!("에디터", "Editor"),
            Self::Results => tr!("결과 표", "Results"),
            Self::Window => tr!("창", "Window"),
        }
    }
}

/// 키를 듣는 자리. 안쪽 자리(에디터, 결과 표)가 창 전체보다 먼저 받는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// 창의 화면 전체. 대화상자 안에서는 듣지 않는다.
    Window,
    /// SQL 에디터.
    Editor,
    /// 결과 표.
    Results,
}

impl Place {
    /// GPUI의 키 문맥.
    const fn context(self) -> &'static str {
        match self {
            Self::Window => view::KEY_CONTEXT,
            Self::Editor => editor::KEY_CONTEXT,
            Self::Results => results::KEY_CONTEXT,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Window => tr!("창 전체", "The whole window"),
            Self::Editor => tr!("SQL 에디터", "The SQL editor"),
            Self::Results => tr!("결과 표", "The results"),
        }
    }
}

type MakeAction = fn() -> Box<dyn Action>;

/// 명령 하나.
pub struct Spec {
    pub command: Command,
    /// 설정 파일에 적는 이름. 한번 정하면 바꾸지 않는다.
    pub id: &'static str,
    pub group: Group,
    pub label: Text,
    /// 기본 키. `secondary-`는 macOS에서 Cmd, 그 밖에서 Ctrl이다. 여럿이면 화면에는 마지막 것을 보인다.
    defaults: &'static [&'static str],
    /// 듣는 자리와 그 자리에서 돌릴 액션.
    targets: &'static [(Place, MakeAction)],
}

impl Spec {
    /// 듣는 자리.
    pub fn places(&self) -> impl Iterator<Item = Place> + '_ {
        self.targets.iter().map(|(place, _)| *place)
    }
}

macro_rules! spec {
    ($command:ident, $id:literal, $group:ident, $label:expr, [$($key:literal),*], [$($place:ident => $action:expr),+ $(,)?]) => {
        Spec {
            command: Command::$command,
            id: $id,
            group: Group::$group,
            label: $label,
            defaults: &[$($key),*],
            targets: &[$((Place::$place, || Box::new($action))),+],
        }
    };
}

/// 바꿀 수 있는 명령 전부. 묶음 안의 순서가 설정 창의 순서다.
///
/// 기본 키는 `DBeaver`를 따른다. 자동완성(Ctrl+Space)과 SQL 정리는 macOS에서도 Ctrl이다. Cmd+Space는 Spotlight,
/// Cmd+Shift+F는 GPUI Kit의 바꾸기다. 탭 사이 이동도 다른 편집기처럼 모든 OS에서 Ctrl이다.
pub const SPECS: [Spec; 38] = [
    spec!(NewTab, "tab.new", Files, Text::new("새 탭", "New tab"), ["secondary-n", "secondary-t"], [Window => view::NewSql]),
    spec!(OpenFile, "file.open", Files, Text::new("SQL 파일 열기", "Open SQL file"), ["secondary-o"], [Window => view::OpenSql]),
    spec!(SaveFile, "file.save", Files, Text::new("SQL 파일 저장", "Save SQL file"), ["secondary-s"], [Window => view::SaveSql]),
    spec!(SaveFileAs, "file.save_as", Files, Text::new("다른 이름으로 저장", "Save as"), ["secondary-shift-s"], [Window => view::SaveSqlAs]),
    spec!(CloseTab, "tab.close", Files, Text::new("탭 닫기", "Close tab"), ["secondary-w"], [Window => view::CloseTab]),
    spec!(NextTab, "tab.next", Files, Text::new("다음 탭", "Next tab"), ["ctrl-pagedown", "ctrl-tab"], [Window => view::NextTab]),
    spec!(PreviousTab, "tab.previous", Files, Text::new("이전 탭", "Previous tab"), ["ctrl-pageup", "ctrl-shift-tab"], [Window => view::PrevTab]),
    spec!(MoveTabRight, "tab.move_right", Files, Text::new("탭을 오른쪽으로 옮기기", "Move tab right"), ["ctrl-shift-pagedown"], [Window => view::MoveTabRight]),
    spec!(MoveTabLeft, "tab.move_left", Files, Text::new("탭을 왼쪽으로 옮기기", "Move tab left"), ["ctrl-shift-pageup"], [Window => view::MoveTabLeft]),
    spec!(Run, "sql.run", Run, Text::new("문장 실행", "Run statement"), ["secondary-enter"], [
        // GPUI Kit의 에디터가 Ctrl+Enter로 받는 액션과 같다. 한글 조합을 확정하는 길이 그대로다.
        Editor => Enter { secondary: true, shift: false },
        Results => results::RunFromResults,
    ]),
    spec!(RunAll, "sql.run_all", Run, Text::new("전체 실행", "Run all"), ["alt-x"], [Window => view::RunScript]),
    spec!(ShowPlan, "sql.plan", Run, Text::new("실행 계획 보기", "Show query plan"), ["secondary-shift-e"], [Window => editor::ShowPlan]),
    spec!(MeasurePlan, "sql.plan_measured", Run, Text::new("실제로 실행해 계획 보기", "Run and show measured plan"), [], [Window => editor::MeasurePlan]),
    spec!(Commit, "transaction.commit", Run, Text::new("커밋", "Commit"), ["secondary-shift-c"], [Window => view::CommitTransaction]),
    spec!(Rollback, "transaction.rollback", Run, Text::new("롤백", "Roll back"), ["secondary-shift-r"], [Window => view::RollbackTransaction]),
    spec!(Complete, "editor.complete", Editor, Text::new("자동완성", "Autocomplete"), ["ctrl-space"], [Editor => editor::TriggerCompletion]),
    spec!(ToggleComment, "editor.comment", Editor, Text::new("줄 주석", "Toggle line comment"), ["secondary-/"], [Editor => editor::ToggleLineComment]),
    spec!(Format, "editor.format", Editor, Text::new("SQL 정리", "Format SQL"), ["ctrl-shift-f"], [Editor => editor::FormatSql]),
    spec!(Definition, "editor.definition", Editor, Text::new("정의 열기", "Open definition"), ["f4"], [Editor => GoToDefinition]),
    spec!(Filter, "results.filter", Results, Text::new("필터", "Filter"), ["secondary-f"], [Results => results::OpenFilter]),
    spec!(EditCell, "results.edit", Results, Text::new("셀 편집", "Edit cell"), ["f2"], [Results => results::EditCell]),
    spec!(LinkedRows, "results.linked", Results, Text::new("연결된 행 열기", "Open linked rows"), ["f4"], [Results => results::OpenLinkedRows]),
    spec!(AddRow, "results.add_row", Results, Text::new("행 추가", "Add row"), ["alt-insert"], [Results => results::AddRow]),
    spec!(DuplicateRows, "results.duplicate_rows", Results, Text::new("행 복제", "Duplicate rows"), ["ctrl-alt-insert"], [Results => results::DuplicateRows]),
    spec!(DeleteRows, "results.delete_rows", Results, Text::new("행 삭제 표시", "Mark rows for deletion"), ["delete"], [Results => results::MarkRowsDeleted]),
    spec!(SaveEdits, "results.save", Results, Text::new("변경 저장", "Save changes"), ["secondary-s"], [Results => results::SaveEdits]),
    spec!(HideColumns, "results.hide_columns", Results, Text::new("열 숨기기", "Hide columns"), ["alt-shift-h"], [Results => results::HideColumns]),
    spec!(PreviousRow, "results.previous_row", Results, Text::new("값 패널에서 이전 행", "Previous row in value panel"), ["alt-up"], [Results => results::PreviousRow]),
    spec!(NextRow, "results.next_row", Results, Text::new("값 패널에서 다음 행", "Next row in value panel"), ["alt-down"], [Results => results::NextRow]),
    spec!(FindOnServer, "window.find", Window, Text::new("서버에서 찾기", "Find on server"), ["secondary-p"], [Window => view::FindOnServer]),
    spec!(History, "window.history", Window, Text::new("실행 기록", "History"), ["secondary-shift-h"], [Window => view::OpenHistory]),
    spec!(ValuePanel, "window.value_panel", Window, Text::new("값 보기", "Value panel"), ["f7"], [Window => view::ToggleValuePanel]),
    spec!(RecordView, "window.record_view", Window, Text::new("행 보기", "Record view"), ["shift-f7"], [Window => view::ToggleRecordView]),
    spec!(ConnectionPanel, "window.connections", Window, Text::new("연결 패널 접기와 펴기", "Collapse or expand connection panel"), ["secondary-b"], [Window => view::TogglePanel]),
    spec!(Settings, "window.settings", Window, Text::new("설정", "Settings"), ["secondary-,"], [Window => view::OpenSettings]),
    // 포커스가 있는 쪽의 글자만 바꾼다.
    spec!(LargerText, "view.larger", Window, Text::new("글자 크게", "Larger text"), ["secondary-="], [
        Editor => fonts::EnlargeEditor,
        Results => fonts::EnlargeResults,
    ]),
    spec!(SmallerText, "view.smaller", Window, Text::new("글자 작게", "Smaller text"), ["secondary--"], [
        Editor => fonts::ShrinkEditor,
        Results => fonts::ShrinkResults,
    ]),
    spec!(ResetTextSize, "view.reset_size", Window, Text::new("글자를 기본 크기로", "Default text size"), ["secondary-0"], [
        Editor => fonts::ResetEditorSize,
        Results => fonts::ResetResultsSize,
    ]),
];

impl Command {
    pub fn spec(self) -> &'static Spec {
        SPECS
            .iter()
            .find(|spec| spec.command == self)
            .expect("명령마다 표에 한 줄이 있다(시험으로 확인한다)")
    }
}

/// 묶어 둔 키의 원본. 같으면 다시 묶지 않는다.
struct Installed(Chosen);

impl Global for Installed {}

/// 단축키를 묶고, 설정이 바뀔 때마다 다시 묶는다. 화면마다 불러도 한 번만 한다.
pub fn install(cx: &mut App) {
    if cx.has_global::<Installed>() {
        return;
    }
    rebind(&AppSettings::shortcuts(cx), cx);
    cx.observe_global::<AppSettings>(|cx| {
        let chosen = AppSettings::shortcuts(cx);
        if cx.global::<Installed>().0 != chosen {
            rebind(&chosen, cx);
        }
    })
    .detach();
}

/// 키맵에서 바꿀 수 있는 키만 빼고 `chosen`대로 다시 넣는다.
fn rebind(chosen: &Chosen, cx: &mut App) {
    let bindings = bindings(chosen, cx);
    if cx.has_global::<Installed>() {
        let fixed: Vec<KeyBinding> = cx
            .key_bindings()
            .borrow()
            .bindings()
            .filter(|binding| binding.meta() != Some(CHANGEABLE))
            .cloned()
            .collect();
        cx.clear_key_bindings();
        cx.bind_keys(fixed);
    }
    cx.bind_keys(bindings);
    cx.set_global(Installed(chosen.clone()));
}

fn bindings(chosen: &Chosen, cx: &App) -> Vec<KeyBinding> {
    let submit = stroke(SUBMIT_KEY, cx);
    let bound_by_kit = |spec: &Spec, key: &str, place: Place| {
        spec.command == Command::Run && place == Place::Editor && stroke(key, cx) == submit
    };
    let mut bindings: Vec<KeyBinding> = SPECS
        .iter()
        .flat_map(|spec| {
            keys_of(spec, chosen, cx).into_iter().flat_map(|key| {
                spec.targets
                    .iter()
                    .filter(|(place, _)| !bound_by_kit(spec, &key, *place))
                    .filter_map(|(place, action)| bind(&key, action(), *place, cx))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    // 실행 키를 바꿨으면 GPUI Kit이 묶은 키로도 실행되지 않게 막는다.
    let run = strokes_of(Command::Run, chosen, cx);
    if submit.is_some_and(|submit| !run.contains(&submit)) {
        bindings.extend(bind(SUBMIT_KEY, Box::new(NoAction), Place::Editor, cx));
    }
    bindings
}

fn bind(key: &str, action: Box<dyn Action>, place: Place, cx: &App) -> Option<KeyBinding> {
    let context = keys::predicate(place.context());
    KeyBinding::load(key, action, Some(context), false, None, cx)
        .ok()
        .map(|binding| binding.with_meta(CHANGEABLE))
}

/// 명령의 키. 고른 것이 없거나, 적힌 키를 하나도 읽을 수 없으면 기본 키다. 빈 목록은 키를 지운 것이다.
fn keys_of(spec: &Spec, chosen: &Chosen, cx: &App) -> Vec<String> {
    let defaults = || spec.defaults.iter().map(|key| (*key).to_owned()).collect();
    let Some(keys) = chosen.get(spec.id) else {
        return defaults();
    };
    let known: Vec<String> = keys
        .iter()
        .filter(|key| stroke(key, cx).is_some())
        .cloned()
        .collect();
    if known.is_empty() && !keys.is_empty() {
        return defaults();
    }
    known
}

/// 명령의 키를 견줄 수 있는 꼴로.
pub fn strokes_of(command: Command, chosen: &Chosen, cx: &App) -> Vec<KeybindingKeystroke> {
    keys_of(command.spec(), chosen, cx)
        .iter()
        .filter_map(|key| stroke(key, cx))
        .collect()
}

/// 설정 파일에 적힌 키 하나. 읽을 수 없거나 두 번 눌러 쓰는 키면 `None`이다.
pub fn stroke(key: &str, cx: &App) -> Option<KeybindingKeystroke> {
    let binding = KeyBinding::load(key, Box::new(NoAction), None, false, None, cx).ok()?;
    match binding.keystrokes() {
        [stroke] if !stroke.key().is_empty() => Some(stroke.clone()),
        _ => None,
    }
}

/// 명령의 기본 키인지.
pub fn is_default(command: Command, stroke_: &KeybindingKeystroke, cx: &App) -> bool {
    command
        .spec()
        .defaults
        .iter()
        .any(|key| stroke(key, cx).as_ref() == Some(stroke_))
}

/// 화면에 보일 키(`Ctrl+Shift+H`). 키를 지웠으면 `None`이다.
pub fn shown(command: Command, cx: &App) -> Option<String> {
    strokes_of(command, &AppSettings::shortcuts(cx), cx)
        .last()
        .map(stroke_label)
}

/// 도움말 글 뒤에 명령의 키를 붙인다. 키가 없으면 글 그대로다.
pub fn with_key(text: &str, command: Command, cx: &App) -> String {
    match shown(command, cx) {
        Some(key) => format!("{text}{}{key})", tr!("(", " (")),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests;
