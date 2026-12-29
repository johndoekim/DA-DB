//! 설정 창(#84). 왼쪽은 묶음 목록, 오른쪽은 고른 묶음의 항목이다. 묶음은 `일반`(#152),
//! `화면`(#189), `자동완성`, `SQL 템플릿`(#178), `단축키`(#188), `정보`(#116)다. 묶음을 더하려면
//! [`SettingsSection`]에 하나를 더하고 [`SettingsForm::render_section`]에 그 내용을 더한다.
//!
//! 창은 열 때의 설정을 처음 값으로 고친 것(`draft`)을 들고, [저장]을 누를 때만 전역 설정과 파일에 쓴다. [취소]와
//! Esc는 아무것도 바꾸지 않는다. 앱이 뜰 때 설정 파일을 다 읽기 전에 열면 [저장]을 막아 두고, 다 읽으면 읽은 값으로
//! 바꾼다(기본값을 저장해 파일의 값을 덮지 않게). Enter는 창을 닫지 않는다(고르는 상자와 템플릿 내용의 Enter).

use std::rc::Rc;

use dadb_config::{LanguageSetting, Settings, SettingsProblem};
use dadb_core::{KeywordCaseMode, Text, tr, tr_format};
use gpui_kit::base::Link;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Selectable as _, Sizable as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription,
    TestSupportExt as _, Window, div, px, transparent_black,
};

use crate::build_info;
use crate::diagnostics::OsVersion;
use crate::dialog_style::open_dialog;
use crate::fonts::FontNames;
use crate::language::width_by_language;
use crate::settings::{AppSettings, SettingsFile};
use crate::update::{NewVersion, Source};

pub mod display;
mod shortcuts;
mod snippets;

use display::DisplayForm;
use shortcuts::ShortcutForm;
use snippets::SnippetForm;

/// 창의 너비와 왼쪽 묶음 목록의 너비.
const DIALOG_WIDTH: Pixels = px(760.);
const SECTION_WIDTH: Pixels = px(140.);
/// `정보`에서 이름(버전, 빌드, OS)의 너비.
fn about_label_width() -> Pixels {
    width_by_language(48., 56.)
}

type LabelSelect = SelectState<SearchableVec<&'static str>>;
type LabelSelectEvent = SelectEvent<SearchableVec<&'static str>>;

/// 설정 묶음. 왼쪽 목록의 한 줄이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Display,
    Completion,
    Snippets,
    Shortcuts,
    About,
}

impl SettingsSection {
    /// 목록 순서.
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Display,
        Self::Completion,
        Self::Snippets,
        Self::Shortcuts,
        Self::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => tr!("일반", "General"),
            Self::Display => tr!("화면", "Appearance"),
            Self::Completion => tr!("자동완성", "Autocomplete"),
            Self::Snippets => tr!("SQL 템플릿", "SQL snippets"),
            Self::Shortcuts => tr!("단축키", "Shortcuts"),
            Self::About => tr!("정보", "About"),
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::General => "settings-section-general",
            Self::Display => "settings-section-display",
            Self::Completion => "settings-section-completion",
            Self::Snippets => "settings-section-snippets",
            Self::Shortcuts => "settings-section-shortcuts",
            Self::About => "settings-section-about",
        }
    }
}

/// 켜고 끄는 항목 하나.
struct Toggle {
    id: &'static str,
    label: Text,
    help: Text,
    get: fn(&Settings) -> bool,
    set: fn(&mut Settings, bool),
}

/// 키워드 대소문자 앞의 항목(저절로 띄우기, 하나면 바로 넣기).
const TOGGLES_BEFORE_CASE: [Toggle; 2] = [
    Toggle {
        id: "settings-auto-popup",
        label: Text::new("입력할 때 자동으로 표시", "Show suggestions as you type"),
        help: Text::new(
            "끄면 자동완성 단축키로만 띄웁니다. 띄운 메뉴는 이어 치는 글자로 좁힙니다",
            "When off, suggestions open only with the autocomplete shortcut. Keep typing to narrow the list",
        ),
        get: |settings| settings.completion.auto_popup,
        set: |settings, on| settings.completion.auto_popup = on,
    },
    Toggle {
        id: "settings-single-insert",
        label: Text::new(
            "후보가 하나면 단축키로 바로 넣기",
            "Insert a single match with the shortcut",
        ),
        help: Text::new(
            "끄면 후보가 하나여도 메뉴를 띄웁니다",
            "When off, the list opens even for a single match",
        ),
        get: |settings| settings.completion.single_insert,
        set: |settings, on| settings.completion.single_insert = on,
    },
];

/// 키워드 대소문자 뒤의 항목(별칭, 공백, 함수·타입).
const TOGGLES_AFTER_CASE: [Toggle; 3] = [
    Toggle {
        id: "settings-table-alias",
        label: Text::new(
            "FROM·JOIN 관계에 별칭 붙이기",
            "Add an alias in FROM and JOIN",
        ),
        help: Text::new(
            "users를 고르면 users u로 넣습니다",
            "Choosing users inserts users u",
        ),
        get: |settings| settings.completion.table_alias,
        set: |settings, on| settings.completion.table_alias = on,
    },
    Toggle {
        id: "settings-space-after",
        label: Text::new("넣은 뒤 공백 붙이기", "Add a space after inserting"),
        help: Text::new(
            "켜 두어도 커서 뒤가 공백이나 닫는 글자면 붙이지 않습니다",
            "No space is added before another space or a closing character",
        ),
        get: |settings| settings.completion.space_after,
        set: |settings, on| settings.completion.space_after = on,
    },
    Toggle {
        id: "settings-functions",
        label: Text::new("함수·타입 후보", "Suggest functions and types"),
        help: Text::new(
            "식에는 내장·사용자 함수를, ::나 CAST(… AS 뒤와 열 정의에는 타입을 보여 줍니다. \
            끄면 키워드와 이름만 보여 줍니다",
            "Suggests built-in and user functions in expressions, and types after ::, after \
            CAST(… AS and in column definitions. When off, only keywords and names are suggested",
        ),
        get: |settings| settings.completion.functions,
        set: |settings, on| settings.completion.functions = on,
    },
];

/// `정보`의 새 버전 확인.
const UPDATE_TOGGLE: Toggle = Toggle {
    id: "settings-update-check",
    label: Text::new("새 버전 알리기", "Notify me about new versions"),
    help: Text::new(
        "앱을 켤 때 GitHub에서 한 번 확인합니다. 앱 이름과 버전만 보냅니다",
        "Checks GitHub once when the app starts. Only the app name and version are sent",
    ),
    get: |settings| settings.update.check,
    set: |settings, on| settings.update.check = on,
};

/// 키워드 대소문자 고르는 상자의 순서.
const KEYWORD_CASES: [KeywordCaseMode; 3] = [
    KeywordCaseMode::Auto,
    KeywordCaseMode::Upper,
    KeywordCaseMode::Lower,
];

fn keyword_case_label(mode: KeywordCaseMode) -> &'static str {
    match mode {
        KeywordCaseMode::Auto => tr!("자동", "Automatic"),
        KeywordCaseMode::Upper => tr!("대문자", "Uppercase"),
        KeywordCaseMode::Lower => tr!("소문자", "Lowercase"),
    }
}

const KEYWORD_CASE_HELP: Text = Text::new(
    "자동은 입력한 글자와 앞 키워드를 따릅니다. 내장 함수·타입 이름에도 적용합니다",
    "Automatic follows what you type and the preceding keyword. Also applies to built-in functions and types",
);

/// 언어 고르는 상자의 순서.
const LANGUAGES: [LanguageSetting; 3] = [
    LanguageSetting::System,
    LanguageSetting::Korean,
    LanguageSetting::English,
];

/// 고를 언어의 이름. 언어 이름은 화면의 언어와 관계없이 그 언어로 적는다.
fn language_label(language: LanguageSetting) -> &'static str {
    match language {
        LanguageSetting::System => tr!("시스템 설정 따르기", "Use system setting"),
        LanguageSetting::Korean => tr!("한국어", "한국어"),
        LanguageSetting::English => "English",
    }
}

/// 언어 항목의 이름. 화면을 읽지 못하는 사람도 찾게 두 언어로 적는다.
const LANGUAGE_NAME: Text = Text::new("언어 (Language)", "Language (언어)");

const LANGUAGE_HELP: Text = Text::new(
    "DA-DB를 다시 켜면 적용됩니다",
    "Takes effect the next time you start DA-DB",
);

/// 브라우저로 여는 바깥 링크. `component::link::Link`는 포커스를 받지 않아 키보드로 열 수 없으므로 바탕 `Link`에 모양을 준다.
fn external_link(
    id: &'static str,
    label: &'static str,
    url: String,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (color, hover, ring) = (theme.link, theme.link.opacity(0.8), theme.ring);
    div().id(id).test_support().child(
        Link::new((id, 0usize))
            .href(url)
            .open_with(|url, _, _, cx| cx.open_url(url))
            .accessibility_label(label)
            .border_1()
            .border_color(transparent_black())
            .rounded(theme.radius)
            .text_sm()
            .text_color(color)
            .underline()
            .cursor_pointer()
            .hover(move |style| style.text_color(hover))
            .focus_visible(move |style| style.border_color(ring))
            .child(label),
    )
}

/// `정보`의 줄: 이름, 값의 id, 값.
fn about_rows() -> [(&'static str, &'static str, String); 3] {
    [
        (
            tr!("버전", "Version"),
            "settings-about-version",
            build_info::VERSION.to_owned(),
        ),
        (
            tr!("빌드", "Build"),
            "settings-about-build",
            build_info::build_label().to_owned(),
        ),
        ("OS", "settings-about-os", OsVersion::current().label()),
    ]
}

/// 문제를 알릴 때 붙여 넣을 글.
fn about_text() -> String {
    tr_format!(
        "DA-DB {}\n빌드: {}\nOS: {}\n",
        "DA-DB {}\nBuild: {}\nOS: {}\n",
        build_info::VERSION,
        build_info::build_label(),
        OsVersion::current().label()
    )
}

/// 언어 고르는 상자에서 `language`의 자리.
fn language_index(language: LanguageSetting) -> Option<IndexPath> {
    LANGUAGES
        .iter()
        .position(|item| *item == language)
        .map(IndexPath::new)
}

/// 이 빌드가 고쳐 쓸 수 없는 설정 파일이면 그 안내. 저장해도 이번 실행에만 쓴다.
fn file_notice(file: SettingsFile) -> Option<String> {
    let only_this_run = tr!(
        "저장한 설정은 이번 실행에만 쓰고 파일은 그대로 둡니다",
        "Saved settings apply only until you close the app, and the file is left as it is"
    );
    match file {
        SettingsFile::Unread => {
            Some(tr!("설정 파일을 읽는 중입니다", "Reading the settings file").to_owned())
        }
        SettingsFile::Writable => None,
        SettingsFile::Kept(SettingsProblem::NewerVersion { found }) => Some(tr_format!(
            "설정 파일이 이 버전보다 새 형식({found})이라 읽지 않았습니다. {only_this_run}",
            "The settings file uses a newer format ({found}) than this version supports, so it was not read. {only_this_run}"
        )),
        SettingsFile::Kept(SettingsProblem::Invalid) => Some(tr_format!(
            "설정 파일에 알 수 없는 항목이나 잘못된 값이 있어 기본값을 씁니다. {only_this_run}",
            "The settings file has unknown items or invalid values, so the defaults are used. {only_this_run}"
        )),
        SettingsFile::Kept(SettingsProblem::Unreadable) => Some(tr_format!(
            "설정 파일을 읽지 못해 기본값을 씁니다. {only_this_run}",
            "Could not read the settings file, so the defaults are used. {only_this_run}"
        )),
        SettingsFile::Unavailable => {
            Some(
                tr!(
                    "설정 폴더를 쓸 수 없어 저장한 설정은 이번 실행에만 씁니다",
                    "The settings folder is not available, so saved settings apply only until you close the app"
                )
                .to_owned(),
            )
        }
    }
}

/// 설정 창의 내용.
pub struct SettingsForm {
    /// 고친 설정. [저장]을 누를 때 쓴다.
    draft: Settings,
    /// 설정 파일 상태. 열 때 읽는 중이었으면 다 읽을 때 바꾼다. 저장하는 사이 쓰면 안 되는 파일이 되면 바꾼다.
    file: SettingsFile,
    section: SettingsSection,
    keyword_case: Entity<LabelSelect>,
    language: Entity<LabelSelect>,
    display: Entity<DisplayForm>,
    snippets: Entity<SnippetForm>,
    shortcuts: Entity<ShortcutForm>,
    /// 템플릿을 저장할 수 없는 이유. 다른 묶음을 보고 있어도 창 아래에 보인다.
    snippet_problem: Option<String>,
    /// 배포 위치. 없는 빌드에서는 새 버전 확인과 바깥 링크를 보이지 않는다.
    source: Option<Source>,
    /// 저장하는 중이다. [저장]을 막는다.
    saving: bool,
    /// 파일에 쓰지 못한 까닭. 다시 [저장]할 수 있다.
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsForm {
    /// 지금 설정 `settings`와 파일 상태 `file`로 창을 만든다.
    pub fn new(
        settings: Settings,
        file: SettingsFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let labels: Vec<&'static str> = KEYWORD_CASES
            .iter()
            .map(|mode| keyword_case_label(*mode))
            .collect();
        let index = KEYWORD_CASES
            .iter()
            .position(|mode| *mode == settings.completion.keyword_case);
        let keyword_case = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(labels),
                index.map(IndexPath::new),
                window,
                cx,
            )
        });
        let on_case = cx.subscribe_in(
            &keyword_case,
            window,
            |form, _, event: &LabelSelectEvent, _, cx| {
                if let SelectEvent::Confirm(Some(chosen)) = event
                    && let Some(mode) = KEYWORD_CASES
                        .iter()
                        .copied()
                        .find(|mode| keyword_case_label(*mode) == *chosen)
                {
                    form.draft.completion.keyword_case = mode;
                    cx.notify();
                }
            },
        );
        let language = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(LANGUAGES.map(language_label).to_vec()),
                language_index(settings.language),
                window,
                cx,
            )
        });
        let on_language = cx.subscribe_in(
            &language,
            window,
            |form, _, event: &LabelSelectEvent, _, cx| {
                if let SelectEvent::Confirm(Some(chosen)) = event
                    && let Some(language) = LANGUAGES
                        .into_iter()
                        .find(|language| language_label(*language) == *chosen)
                {
                    form.draft.language = language;
                    cx.notify();
                }
            },
        );
        let display = cx.new(|cx| DisplayForm::new(settings.display.clone(), window, cx));
        let on_display = cx.observe(&display, |form, display, cx| {
            form.draft.display.clone_from(display.read(cx).settings());
            cx.notify();
        });
        let snippets = cx.new(|cx| SnippetForm::new(settings.snippets.clone(), window, cx));
        let on_snippets = cx.observe(&snippets, |form, snippets, cx| {
            let snippets = snippets.read(cx);
            form.draft.snippets = snippets.snippets();
            form.snippet_problem = snippets.problem();
            cx.notify();
        });
        let snippet_problem = snippets.read(cx).problem();
        let shortcuts = cx.new(|cx| ShortcutForm::new(settings.shortcuts.clone(), window, cx));
        let on_shortcuts = cx.observe(&shortcuts, |form, shortcuts, cx| {
            form.draft.shortcuts.clone_from(shortcuts.read(cx).chosen());
            cx.notify();
        });
        let on_load = cx.observe_global_in::<AppSettings>(window, |form, window, cx| {
            let current = AppSettings::get(cx);
            if form.file == SettingsFile::Unread && current.file != SettingsFile::Unread {
                form.loaded(current.settings, current.file, window, cx);
            }
        });
        // 창을 연 채로 새 버전을 찾으면 `정보`에 바로 보인다.
        let on_version = cx.observe_global::<NewVersion>(|_, cx| cx.notify());
        Self {
            draft: settings,
            file,
            section: SettingsSection::default(),
            keyword_case,
            language,
            display,
            snippets,
            shortcuts,
            snippet_problem,
            source: Source::configured(),
            saving: false,
            error: None,
            _subscriptions: vec![
                on_case,
                on_language,
                on_display,
                on_snippets,
                on_shortcuts,
                on_load,
                on_version,
            ],
        }
    }

    /// 열 때 읽는 중이던 설정 파일을 다 읽었다. 읽은 값으로 바꾼다(읽기 전에는 저장할 수 없어 고친 것은 버린다).
    fn loaded(
        &mut self,
        settings: Settings,
        file: SettingsFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file = file;
        let index = KEYWORD_CASES
            .iter()
            .position(|mode| *mode == settings.completion.keyword_case);
        self.keyword_case.update(cx, |select, cx| {
            select.set_selected_index(index.map(IndexPath::new), window, cx);
        });
        self.language.update(cx, |select, cx| {
            select.set_selected_index(language_index(settings.language), window, cx);
        });
        self.display.update(cx, |form, cx| {
            form.set(settings.display.clone(), window, cx);
        });
        self.snippets.update(cx, |form, cx| {
            form.set(settings.snippets.clone(), window, cx);
        });
        self.shortcuts
            .update(cx, |form, cx| form.set(settings.shortcuts.clone(), cx));
        self.draft = settings;
        cx.notify();
    }

    /// 고친 설정.
    pub fn settings(&self) -> Settings {
        self.draft.clone()
    }

    /// 저장을 시작했다. 끝날 때까지 [저장]을 막는다.
    pub fn start_saving(&mut self, cx: &mut Context<Self>) {
        self.saving = true;
        self.error = None;
        cx.notify();
    }

    /// 저장하는 사이 설정 파일이 이 빌드가 쓰면 안 되는 파일이 되었다(더 새 앱이 썼다). 창에 알리고 열어 둔다. 바꾼
    /// 설정은 이미 이번 실행에 쓰고 있다.
    pub fn save_kept(&mut self, problem: SettingsProblem, cx: &mut Context<Self>) {
        self.saving = false;
        self.file = SettingsFile::Kept(problem);
        cx.notify();
    }

    /// 설정 파일 상태.
    pub fn file(&self) -> SettingsFile {
        self.file
    }

    /// 파일에 쓰지 못했다. 바꾼 설정은 이미 이번 실행에 쓰고 있다.
    pub fn save_failed(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.saving = false;
        self.error = Some(tr_format!(
            "설정 파일에 쓰지 못했습니다({reason}). 바꾼 설정은 이번 실행에만 씁니다",
            "Could not write the settings file ({reason}). Your changes apply only until you close the app"
        ));
        cx.notify();
    }

    /// [저장]을 누를 수 있는지. 저장하는 중이거나, 설정 파일을 아직 읽지 않았거나, 저장할 수 없는 템플릿이 있으면 막는다.
    pub fn can_save(&self) -> bool {
        !self.saving && self.file != SettingsFile::Unread && self.snippet_problem.is_none()
    }

    /// 키워드 대소문자 칸에서 `mode`를 고른 것처럼 한다. 고를 때처럼 `Confirm`을 보내 실제와 같은 구독으로 받는다.
    #[cfg(test)]
    pub fn choose_keyword_case(
        &mut self,
        mode: KeywordCaseMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = KEYWORD_CASES.iter().position(|item| *item == mode);
        self.keyword_case.update(cx, |select, cx| {
            select.set_selected_index(index.map(IndexPath::new), window, cx);
            cx.emit(SelectEvent::Confirm(Some(keyword_case_label(mode))));
        });
    }

    /// `화면`의 상자에서 `label`을 고른 것처럼 한다.
    #[cfg(test)]
    pub fn choose_display(
        &mut self,
        item: display::Item,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.display
            .update(cx, |form, cx| form.choose(item, label, window, cx));
    }

    /// 언어 칸에서 `language`를 고른 것처럼 한다. [`Self::choose_keyword_case`]와 같은 길이다.
    #[cfg(test)]
    pub fn choose_language(
        &mut self,
        language: LanguageSetting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.language.update(cx, |select, cx| {
            select.set_selected_index(language_index(language), window, cx);
            cx.emit(SelectEvent::Confirm(Some(language_label(language))));
        });
    }

    fn render_toggle(
        &self,
        toggle: &'static Toggle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_0p5()
            .child(
                Checkbox::new(toggle.id)
                    .label(toggle.label.get())
                    .checked((toggle.get)(&self.draft))
                    .on_click(cx.listener(move |form, checked: &bool, _, cx| {
                        (toggle.set)(&mut form.draft, *checked);
                        cx.notify();
                    })),
            )
            .child(
                Label::new(toggle.help.get())
                    .id((ElementId::from(toggle.id), "help"))
                    .text_xs()
                    .text_color(muted)
                    .pl(px(24.)),
            )
    }

    fn render_toggles(
        &self,
        toggles: &'static [Toggle],
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let mut rows = Vec::with_capacity(toggles.len());
        for toggle in toggles {
            rows.push(self.render_toggle(toggle, cx));
        }
        rows
    }

    /// 버전, 빌드, OS와 그것을 복사하는 단추. 배포 위치가 있는 빌드에는 새 버전 확인과 바깥 링크를 더한다.
    fn render_about(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let rows = about_rows().map(|(label, id, value)| {
            h_flex()
                .gap_2()
                .child(
                    div()
                        .w(about_label_width())
                        .flex_none()
                        .text_color(muted)
                        .child(label),
                )
                .child(Label::new(value).id(id))
        });
        let feedback = self.source.map(|source| {
            external_link(
                "settings-feedback",
                tr!("문제 알리기", "Report a problem"),
                source.feedback_url(),
                cx,
            )
        });
        let new_version = self
            .source
            .zip(NewVersion::get(cx))
            .map(|(source, version)| {
                h_flex()
                    .gap_2()
                    .child(
                        Label::new(tr_format!("새 버전 {version}", "New version {version}"))
                            .text_sm()
                            .id("settings-new-version"),
                    )
                    .child(external_link(
                        "settings-download",
                        tr!("내려받기", "Download"),
                        source.download_url(),
                        cx,
                    ))
            });
        let check = self.source.map(|_| self.render_toggle(&UPDATE_TOGGLE, cx));
        v_flex()
            .gap_3()
            .child(v_flex().gap_1().children(rows))
            .child(
                h_flex()
                    .gap_3()
                    // 단추의 안쪽 여백만큼 당겨 아이콘을 위 글자와 맞춘다.
                    .child(
                        div().ml_neg_2().child(
                            Clipboard::new("settings-about-copy")
                                .small()
                                .label(tr!("복사", "Copy"))
                                .accessibility_label(tr!(
                                    "버전 정보 복사",
                                    "Copy version information"
                                ))
                                .value(about_text()),
                        ),
                    )
                    .children(feedback),
            )
            .children(new_version)
            .children(check)
    }

    /// 배포 위치가 있는 빌드처럼 보이게 한다.
    #[cfg(test)]
    pub fn set_source(&mut self, source: Source, cx: &mut Context<Self>) {
        self.source = Some(source);
        cx.notify();
    }

    /// 고른 묶음의 항목.
    fn render_section(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let keyword_case_name = tr!("키워드 대소문자", "Keyword case");
        match self.section {
            SettingsSection::General => v_flex()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_none().child(LANGUAGE_NAME.get()))
                        .child(
                            div().w(px(200.)).child(
                                Select::new(&self.language)
                                    .id("settings-language")
                                    .accessibility_label(LANGUAGE_NAME.get()),
                            ),
                        ),
                )
                .child(Label::new(LANGUAGE_HELP.get()).text_xs().text_color(muted)),
            SettingsSection::Display => v_flex().child(self.display.clone()),
            SettingsSection::About => self.render_about(cx),
            SettingsSection::Snippets => v_flex().child(self.snippets.clone()),
            SettingsSection::Shortcuts => v_flex().child(self.shortcuts.clone()),
            SettingsSection::Completion => v_flex()
                .gap_3()
                .children(self.render_toggles(&TOGGLES_BEFORE_CASE, cx))
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().flex_none().child(keyword_case_name))
                                .child(
                                    div().w(px(160.)).child(
                                        Select::new(&self.keyword_case)
                                            .id("settings-keyword-case")
                                            .accessibility_label(keyword_case_name),
                                    ),
                                ),
                        )
                        .child(
                            Label::new(KEYWORD_CASE_HELP.get())
                                .text_xs()
                                .text_color(muted),
                        ),
                )
                .children(self.render_toggles(&TOGGLES_AFTER_CASE, cx)),
        }
    }
}

impl Render for SettingsForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let sections = v_flex().w(SECTION_WIDTH).flex_none().gap_1().children(
            SettingsSection::ALL.iter().map(|section| {
                let section = *section;
                Button::new(section.id())
                    .ghost()
                    .label(section.label())
                    .selected(section == self.section)
                    .on_click(cx.listener(move |form, _, _, cx| {
                        form.section = section;
                        if section == SettingsSection::Display {
                            FontNames::load(cx);
                        }
                        cx.notify();
                    }))
            }),
        );
        let notice = file_notice(self.file);
        let error = self.error.clone();
        let snippet_problem = self.snippet_problem.clone();
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(sections)
                    .child(div().flex_1().min_w_0().child(self.render_section(cx))),
            )
            .children(notice.map(|text| {
                Label::new(text)
                    .id("settings-file-notice")
                    .text_color(muted)
            }))
            .children(snippet_problem.map(|text| {
                Label::new(SharedString::from(text))
                    .id("settings-snippet-problem")
                    .text_color(danger)
            }))
            .children(error.map(|text| {
                Label::new(SharedString::from(text))
                    .id("settings-error")
                    .text_color(danger)
            }))
    }
}

/// [저장]을 눌렀다: 고친 설정. 창을 닫는 것은 저장이 끝난 뒤 부르는 쪽이 한다.
pub type OnSave = Rc<dyn Fn(Settings, &mut Window, &mut App)>;

/// 설정 창을 연다. [저장]을 누르면 `on_save`에 고친 설정을 넘긴다. [취소]와 Esc는 아무것도 하지 않는다.
pub fn open_settings_dialog(
    window: &mut Window,
    cx: &mut App,
    form: &Entity<SettingsForm>,
    on_save: OnSave,
) {
    let content = form.clone();
    open_dialog(window, cx, move |dialog, _, cx| {
        let form = content.clone();
        let can_save = form.read(cx).can_save();
        let on_save = Rc::clone(&on_save);
        dialog
            .title(tr!("설정", "Settings"))
            .w(DIALOG_WIDTH)
            .child(content.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("settings-cancel")
                            .label(tr!("취소", "Cancel"))
                            .accessibility_label(tr!("설정 취소", "Cancel settings"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        // 에디터 위 줄의 파일 `저장`과 읽는 이름을 가른다.
                        Button::new("settings-save")
                            .primary()
                            .label(tr!("저장", "Save"))
                            .accessibility_label(tr!("설정 저장", "Save settings"))
                            .disabled(!can_save)
                            .on_click(move |_, window, cx| {
                                let settings = form.update(cx, |form, cx| {
                                    form.start_saving(cx);
                                    form.settings()
                                });
                                on_save(settings, window, cx);
                            }),
                    ),
            )
            .on_ok(|_, _, _| false)
    });
}
