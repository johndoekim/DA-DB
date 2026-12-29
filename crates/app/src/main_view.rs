use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use dadb_config::{
    ConnectionId, ConnectionProfile, ConnectionTag, ExportSettings, FolderId, Keychain,
    LoadedLayout, PanelFold, PasswordStorage, SavedTask, SecretKind, Secrets, Settings,
    ThemeSetting, UiLayout, WindowLayout, connection_label,
};
use dadb_core::{
    AccessMode, CommandOutcome, CommitMode, ConnectError, ConnectionConfig, Driver, HostKey,
    MessageTail, QueryError, SqlDialect, SshFailure, Text, TransactionStatus, TunnelConfig,
    changes_session, plural, statements_to_run, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants, DropdownButton};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::Enter;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::resizable::{
    ResizablePanelEvent, ResizableState, h_resizable, resizable_panel,
};
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, Theme, ThemeMode, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, Anchor, AnyElement, App, AppContext as _, Context, Div, Entity, ExternalPaths,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity,
    Window, WindowAppearance, WindowVisibility, div, px, relative,
};

use crate::cancel_probe::CancelProbe;
use crate::catalog_model::{CatalogModel, DatabaseFolder};
use crate::cell_edit::{Mine, SaveSql as EditSaveSql, save_script};
use crate::confirm_dialog::{
    OverwriteChoices, RunningAction, SavePreview, open_losing_work_confirm,
    open_losing_works_confirm, open_overwrite_confirm, open_risk_confirm, open_save_confirm,
    open_unsaved_confirm,
};
use crate::conflict_dialog::{ConflictChoices, open_conflict_dialog};
use crate::connection_dialog::{
    ConnectionForm, FormTools, MissingSecret, OnConfirm, SecretPrompt, open_connection_dialog,
    open_delete_confirm, open_secret_prompt,
};
use crate::connection_panel::{
    ConnectionPanel, ConnectionStatus, MENU_IMPORT, PANEL_DEFAULT_WIDTH, PANEL_MAX_WIDTH,
    PanelEvent, connect_error_text, panel_min_width, production_band_text,
};
use crate::connection_store::{ConnectionStore, DbeaverDir, Duplicated, Imported, StoreState};
use crate::diagnostics::{self, ErrorKind, Event, RunLog, Via};
use crate::dialog_style::{footer_gap, main_action, open_dialog};
use crate::driver_choice::DriverChoice;
use crate::fonts::{self, Zoom, Zoomed};
use crate::history_recorder::{HistoryRecorder, RunInfo};
use crate::history_view::{HistoryEvent, HistoryView, MASKED_SQL_NOTE, has_masked_value};
use crate::history_writer::HistoryWriter;
use crate::host_key_dialog::open_host_key_confirm;
use crate::import_dialog::{ImportRequest, OnImported, open_import_dialog};
use crate::io_worker::{FILES_THREAD, IoWorker};
use crate::live::{
    ConnectLabel, ConnectPlan, LastRun, LiveConnection, LiveKey, RerunExport, RerunExportRequested,
    RunOrigin, SaveCommand, ServerRun, ServerRunRequested, SessionSettings, TransactionCommand,
    TransferRole, TreeState, connect_plan, tab_counts,
};
use crate::note::{note, push_note};
use crate::object_panel::{
    InspectRequest, OBJECT_PANEL_MAX_WIDTH, OBJECT_PANEL_MIN_WIDTH, OBJECT_PANEL_WIDTH,
    ObjectPanel, ObjectPanelEvent,
};
use crate::panel_layout::{LayoutSaved, LayoutStore, panel_width, save_layout, saved_width};
use crate::query_state::{
    CANCEL_ROLLED_BACK_TEXT, CLOSE_WAIT, EDIT_CHANGED_TEXT, EDIT_COMMAND_BUSY_TEXT,
    EDIT_NO_CATALOG_TEXT, EDIT_NOT_CONNECTED_TEXT, EDIT_READ_ONLY_TEXT, EDIT_RUN_BUSY_TEXT,
    EDIT_SAVING_TEXT, QueryState, SESSION_ENDED_TEXT, cancel_report_text, commit_mode_text,
    finish_text, line_col,
};
use crate::result_panel::{EditAccess, FetchMode, ResultPanel, SavePlan, Tone};
use crate::run_guard::{
    LosingWork, RiskLine, RunCheck, cancel_loses_transaction, check_run, losing_work,
    statements_to_check,
};
use crate::run_text::RunText;
use crate::server_search::ServerSearch;
use crate::session::{
    self, ESTIMATE_AS_READ, FinishKind, Opened, RunId, Session, SessionEvent, SessionHandle,
    SessionOptions, SetModeError,
};
use crate::settings::{
    AppSettings, Saved, SettingsFile, SettingsStore, load_settings, save_settings,
};
use crate::settings_dialog::{OnSave, SettingsForm, open_settings_dialog};
use crate::shortcuts::{self, Command, with_key};
use crate::sql_editor::{MeasurePlan, ShowPlan, SqlEditor};
use crate::sql_file::FileStamp;
use crate::sql_tab::{ExternalChange, FileNote, TabKey};
use crate::sql_workspace::{
    FLUSH_WAIT, SaveOutcome, SqlWorkspace, TabView, WorkspaceEvent, window_title,
};
use crate::startup_probe::record_ready;
use crate::tab_item::tab_item;
use crate::theme::{danger_text, fix_danger_button, fix_text_colors, theme_mode};
use crate::tunnel::{ConnectPath, TunnelOpener, TunnelRequest};
use crate::update::Source;
use crate::value_panel::ValuePanelState;
use crate::view_reuse::reuse_unchanged;
use crate::window_place::saved_place;

mod alter;
mod backup;
mod copy;
mod crash_note;
mod csv_import;
mod definition;
mod header;
mod linked;
mod maintenance;
mod make_sql;
mod parameters;
mod plan;
mod server_search;
mod tasks;
mod tool_tabs;
mod total;
mod transfer;
mod update_note;

use header::{HeaderContent, WorkHeader};
use tool_tabs::{ToolTabView, ToolTabs};

/// 창을 옮기거나 크기를 바꾸는 것이 이만큼 멈추면 화면 배치 파일에 남긴다(#147).
const WINDOW_SAVE_DELAY: Duration = Duration::from_millis(500);

gpui_kit::actions!(
    main_view,
    [
        /// 빈 `새 SQL` 탭을 연다.
        NewSql,
        /// 열기 창에서 고른 SQL 파일을 새 탭에 연다(이미 열린 파일이면 그 탭을 고른다).
        OpenSql,
        /// 고른 탭을 연결된 파일에 저장한다. 파일이 없으면 저장 창을 띄운다.
        SaveSql,
        /// 저장 창에서 고른 파일에 고른 탭을 저장하고 그 파일로 연결한다.
        SaveSqlAs,
        /// 고른 탭을 닫는다. 사라질 글이 있으면 먼저 묻는다.
        CloseTab,
        /// 오른쪽 탭을 고른다(끝이면 처음으로).
        NextTab,
        /// 왼쪽 탭을 고른다(처음이면 끝으로).
        PrevTab,
        /// 고른 탭을 오른쪽으로 한 칸 옮긴다.
        MoveTabRight,
        /// 고른 탭을 왼쪽으로 한 칸 옮긴다.
        MoveTabLeft,
        /// 고른 탭이 쓰는 연결의 트랜잭션을 커밋한다(#63).
        CommitTransaction,
        /// 고른 탭이 쓰는 연결의 트랜잭션을 롤백한다(#63).
        RollbackTransaction,
        /// 실행 기록 창을 연다(#64).
        OpenHistory,
        /// 고른 탭의 에디터 글 전체를 실행한다(#81, DBeaver "스크립트 실행"과 같은 Alt+X).
        RunScript,
        /// 서버에서 찾기 창을 연다(#168).
        FindOnServer,
        /// 설정 창을 연다(#84).
        OpenSettings,
        /// 결과 표 오른쪽의 값 패널을 열고 닫는다(#66, DBeaver 기본 키와 같은 F7).
        ToggleValuePanel,
        /// 값 패널의 `행` 탭(레코드 보기)을 열고 닫는다(#66, Shift+F7).
        ToggleRecordView,
        /// 왼쪽 연결 패널을 접고 편다(#85).
        TogglePanel,
    ]
);

/// 창 전체의 단축키가 듣는 문맥. 창의 화면 전체(에디터, 결과 표, 연결 패널)다. 대화상자는 창 위 층이라 이 문맥
/// 밖이고, 그 안에서는 듣지 않는다.
pub const KEY_CONTEXT: &str = "MainView";

/// 접은 연결 패널 자리에 남는 띠의 너비.
const RAIL_WIDTH: Pixels = px(32.);
/// 펴기 단추의 접근성 이름. 아이콘만 있는 단추라 따로 준다.
const EXPAND_LABEL: Text = Text::new("연결 패널 펴기", "Expand connection panel");

/// 확인 창과 고르는 목록의 고정한 키, 사용자가 바꿀 수 있는 단축키를 묶는다.
pub fn bind_keys(cx: &mut App) {
    crate::confirm_dialog::bind_keys(cx);
    crate::pick_list::bind_keys(cx);
    shortcuts::install(cx);
}

/// 다른 탭이 열어 둔 결과를 새 실행이 닫았을 때 그 탭 알림 줄의 문구.
const CLOSED_BY_OTHER_TAB_TEXT: Text = Text::new(
    "다른 탭에서 실행하느라 열려 있던 결과를 닫았습니다. 받은 행은 남습니다(탭끼리 연결 하나를 \
     나눠 씁니다)",
    "The open result was closed because another tab ran a statement. Rows already fetched are \
     kept (tabs share one connection)",
);
/// 연결이 없는 탭의 연결 선택 상자 문구.
const NO_CONNECTION_TEXT: Text = Text::new("연결 없음", "No connection");
/// 비밀값을 얻는 사이 다른 대화상자가 떠 있어 묻는 창을 띄우지 않았을 때(18-14)의 연결 실패 문구.
const PROMPT_BLOCKED_TEXT: Text = Text::new(
    "다른 창이 떠 있어 비밀번호를 묻지 못했습니다. 그 창을 닫고 다시 연결하세요",
    "Could not ask for the password because another dialog is open. Close that dialog and connect \
     again",
);
/// 연결 결과가 온 사이 다른 대화상자가 떠 있어 호스트 키 창을 띄우지 않았을 때(29-5)의 연결 실패 문구.
const HOST_KEY_BLOCKED_TEXT: Text = Text::new(
    "다른 창이 떠 있어 처음 보는 SSH 서버를 신뢰할지 묻지 못했습니다. 그 창을 닫고 다시 연결하세요",
    "Could not ask whether to trust an unknown SSH server because another dialog is open. Close \
     that dialog and connect again",
);

/// 에디터 위 줄 연결 선택 상자의 가장 넓은 폭. 이름이 겹쳐 대상을 붙이면 길어지는데(#124), 넘으면 글의 가운데를 줄인다.
/// 줄이지 않으면 오른쪽 단추들이 창 밖으로 밀린다.
const SELECTOR_MAX_WIDTH: Pixels = px(320.);
/// 창이 좁을 때 연결 선택 상자가 줄어드는 끝. `연결 없음`이 줄지 않는 폭이다.
const SELECTOR_MIN_WIDTH: Pixels = px(104.);
/// 연결 선택 메뉴 글의 가장 넓은 폭. 메뉴의 기본 최대 폭(500px)에서 체크 자리와 안쪽 여백을 뺀 것이다.
const SELECTOR_MENU_TEXT_WIDTH: Pixels = px(440.);

/// 넘치면 가운데를 줄이는 한 줄. 연결은 이름이 앞에, 가르는 데 쓰는 DB나 파일 이름이 끝에 있다.
fn middle_ellipsis(text: SharedString) -> Div {
    div()
        .min_w_0()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(text)
}

/// 연결 선택 메뉴의 한 줄. 이름이 겹친 연결을 긴 대상으로 가를 때도 끝이 보인다. 화면을 읽는 프로그램에는 전체를 준다.
fn connection_menu_item(name: impl Into<SharedString>) -> PopupMenuItem {
    let name = name.into();
    PopupMenuItem::element({
        let name = name.clone();
        move |_, _| middle_ellipsis(name.clone()).max_w(SELECTOR_MENU_TEXT_WIDTH)
    })
    .accessibility_label(name)
}

/// 다른 대화상자가 떠 있어 창을 닫지 않았을 때의 알림(#124).
const CLOSE_BLOCKED_TEXT: Text = Text::new(
    "열려 있는 창을 먼저 닫아야 앱을 닫을 수 있습니다",
    "Close the open dialog before you close the app",
);

/// 닫기를 여러 번 눌러도 [`CLOSE_BLOCKED_TEXT`] 알림을 하나만 띄우는 이름표.
struct CloseBlockedNote;

/// 같은 연결을 쓰는 다른 탭이 연결에서 일하는 중이라 실행하지 않았을 때의 문구.
fn busy_elsewhere_text(label: &str) -> String {
    tr_format!(
        "{label} 탭이 실행 중이라 실행하지 않았습니다. 그 탭의 실행이 끝나거나 취소된 뒤 \
         실행하세요(탭끼리 연결 하나를 나눠 씁니다)",
        "Not run because the {label} tab is running. Run it after that tab finishes or is \
         canceled (tabs share one connection)"
    )
}

/// 같은 연결을 쓰는 다른 탭이 연결에서 일하는 중이라 셀 편집을 저장하지 않았을 때의 문구(#71).
fn save_busy_elsewhere_text(label: &str) -> String {
    tr_format!(
        "{label} 탭이 실행 중이라 저장하지 않았습니다. 그 탭의 실행이 끝나거나 취소된 뒤 \
         저장하세요(탭끼리 연결 하나를 나눠 씁니다)",
        "Not saved because the {label} tab is running. Save after that tab finishes or is \
         canceled (tabs share one connection)"
    )
}

/// 끌고 있는 에디터 탭. 다른 탭 위에 놓으면 그 자리로 옮긴다.
#[derive(Clone)]
struct DraggedTab {
    key: TabKey,
    label: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(self.label.clone())
    }
}

/// 저장한 뒤 이어서 할 일. 저장이 다른 프로그램의 변경을 만나면 물은 뒤에 다시 부를 수 있게 둔다(#118).
type AfterSave = Rc<dyn Fn(&mut MainView, &mut Window, &mut Context<MainView>)>;

/// 창을 닫기 전에 차례로 거치는 확인. 앞의 확인을 지나면 다음으로 간다. #35가 트랜잭션 확인을 더한다.
#[derive(Debug, Clone, Copy)]
enum CloseStep {
    /// 파일에 연결된 글이 바뀐 탭마다 저장할지 묻는다.
    UnsavedFile,
    /// 연결들을 버리면 잃는 작업(실행 중인 쓰기, 커밋하지 않은 트랜잭션)이 있으면 받아들일지 묻는다.
    LosingWork,
    /// 백업이나 복원이 도는 중이면 멈춰도 되는지 묻는다(#171).
    RunningBackup,
}

/// 연결 한 번에 필요한 것. 처음 보는 SSH 서버를 믿은 뒤 같은 값으로 다시 연결할 때까지 든다.
#[derive(Clone)]
struct ConnectRequest {
    driver: Arc<dyn Driver>,
    config: ConnectionConfig,
    /// SSH 터널이나 프록시를 쓰면 그 설정.
    tunnel: Option<TunnelConfig>,
    label: ConnectLabel,
    key: LiveKey,
    /// 연결을 시작하면 이 연결을 쓰게 할 탭(연결을 누를 때 고른 탭).
    tab: Option<TabKey>,
    /// 연결하면 이어서 실행할 저장한 작업(#179). 화면이 아니라 이 요청에 담는다. 비밀번호 창에서 취소하면 함께 버려져, 나중에
    /// 그 연결을 따로 연결해도 실행되지 않는다.
    task: Option<Rc<SavedTask>>,
}

impl ConnectRequest {
    /// `profile`은 `key`가 가리키는 DB로 바꾼 저장된 연결의 설정이다([`MainView::profile_of`]).
    fn saved(
        key: LiveKey,
        profile: &ConnectionProfile,
        driver: Arc<dyn Driver>,
        secrets: &Secrets,
    ) -> Self {
        Self {
            driver,
            config: profile.config(secrets),
            tunnel: profile.tunnel_config(secrets),
            label: ConnectLabel::of(key, profile),
            key,
            tab: None,
            task: None,
        }
    }

    /// 연결을 시작하면 `tab`이 이 연결을 쓴다.
    fn for_tab(mut self, tab: Option<TabKey>) -> Self {
        self.tab = tab;
        self
    }

    fn path(&self) -> ConnectPath {
        ConnectPath::of(self.tunnel.as_ref())
    }
}

/// 저장된 연결의 비밀값을 얻는 까닭.
#[derive(Debug, Clone, Copy)]
enum Waiting {
    /// 연결한다.
    Connect(LiveKey),
    /// 열린 연결에서 백업하거나 복원한다(#171). 도구가 따로 연결하고, 앱은 연결한 뒤 비밀번호를 들고 있지 않다.
    Backup(LiveKey),
}

impl Waiting {
    fn key(self) -> LiveKey {
        match self {
            Self::Connect(key) | Self::Backup(key) => key,
        }
    }

    /// 묻는 창에 덧붙일 글.
    fn note(self) -> Option<&'static str> {
        match self {
            Self::Connect(_) => None,
            Self::Backup(_) => Some(tr!(
                "백업 도구가 따로 연결하므로 비밀번호를 다시 입력해야 합니다",
                "The backup tool makes its own connection, so enter the password again"
            )),
        }
    }
}

/// 연결 설정과 비밀값을 모은 결과.
enum Prepared {
    Ready(ConnectRequest),
    /// 설정의 파일 경로를 쓸 수 없다.
    BadPath(ConnectRequest, String),
    /// 다른 대화상자가 떠 있어 비밀값을 묻지 못했다.
    DialogOpen(ConnectRequest),
}

/// 비밀값을 얻은 뒤 할 일.
type OnPrepared = Rc<dyn Fn(&mut MainView, Prepared, &mut Window, &mut Context<MainView>)>;

/// 측정·화면 확인용 설정(환경 변수에서 읽는다). 측정이 아니면 모두 `None`이다.
#[derive(Default)]
pub struct Probes {
    /// 콜드 스타트 측정(`DADB_STARTUP_PROBE`).
    pub startup: Option<PathBuf>,
    /// 측정 모드 연결(`DADB_PROBE_CONNECT`, `DADB_PROBE_PASSWORD`). 있으면 띄우자마자 대상마다 연결한다.
    /// 저장된 연결 목록과 키체인을 거치지 않는다.
    pub connect: Vec<ConnectionConfig>,
    /// 측정 모드 연결의 드라이버 id(`DADB_PROBE_DRIVER`). 없으면 첫 드라이버다.
    pub driver: Option<String>,
    /// 측정 모드 연결 뒤 스키마 트리에서 펼칠 스키마(`DADB_PROBE_EXPAND`).
    pub expand: Option<String>,
    /// 쿼리 취소 측정(`DADB_CANCEL_PROBE`).
    pub cancel: Option<CancelProbe>,
    /// 화면 확인용 테마 고정(`DADB_PROBE_THEME`). 있으면 OS 설정을 따르지 않는다.
    pub theme: Option<ThemeMode>,
    /// 스크롤 프레임 측정(`DADB_SCROLL_PROBE`)의 결과 파일, 창 크기, 시나리오.
    #[cfg(feature = "frame-probe")]
    pub scroll: Option<crate::scroll_probe::ScrollProbe>,
}

/// 연결 목록 파일을 두는 폴더, 비밀값을 두는 키체인, 그 폴더의 호스트 키로 SSH 터널을 여는 쪽.
pub struct Storage {
    /// 설정 폴더. 찾지 못했으면 `None`이고 연결 목록을 읽지도 쓰지도 않는다.
    pub config_dir: Option<PathBuf>,
    pub keychain: Arc<Keychain>,
    pub tunnels: Arc<dyn TunnelOpener>,
    /// 사용자 폴더. 저장된 경로의 앞 `~`를 풀 때 쓴다(#72). 찾지 못했으면 `None`이고 `~` 경로로 연결하지 않는다.
    pub home: Option<PathBuf>,
    /// DBeaver 가져오기(#74)가 처음 읽을 폴더. 앱은 OS 폴더([`DbeaverDir::Os`])를 준다. 테스트는 임시 폴더를 주어
    /// 사용자의 DBeaver 파일을 읽지 않는다.
    pub dbeaver: DbeaverDir,
    /// 시작할 때 읽은 화면 배치(#85). 앱은 설정 폴더를 찾는 시작 스레드에서 읽는다.
    pub layout: LoadedLayout,
    /// 시작할 때 읽은 테마 설정(#189). 첫 프레임부터 맞는 테마로 그리려고 설정 파일의 나머지보다 먼저 읽는다.
    pub theme: ThemeSetting,
}

/// 창 하나의 루트 뷰. 왼쪽에 연결 패널, 오른쪽에 위아래로 SQL 에디터와 결과 표다.
pub struct MainView {
    panel: Entity<ConnectionPanel>,
    store: Entity<ConnectionStore>,
    /// 에디터 탭들과 그 보존(#50, #61). 탭마다 에디터, 결과 패널, 쓰는 연결(#62)이 있다.
    workspace: Entity<SqlWorkspace>,
    /// 에디터 위의 탭 줄과 도구 줄.
    header: Entity<WorkHeader>,
    /// 이 빌드의 드라이버. 저장된 연결의 드라이버 id로 찾는다.
    drivers: Vec<Arc<dyn Driver>>,
    /// SSH 터널을 여는 쪽.
    tunnels: Arc<dyn TunnelOpener>,
    /// 열린 연결들(#62). 연 순서다.
    lives: Vec<LiveConnection>,
    /// 연결을 맺기 시작한 횟수. 연결마다 [`LiveConnection::generation`]으로 준다.
    connects: u64,
    /// 마지막으로 준 실행 번호. 모든 연결에 걸쳐 늘기만 해서, 연결이 달라도 실행 번호가 겹치지 않는다. 늦게 온
    /// 세션 이벤트는 그 실행을 든 결과 패널로만 간다.
    runs: u64,
    /// 연결마다 연결하기 전에 비밀값을 얻거나 호스트 키를 저장하는 중인 작업(18-13). 같은 연결의 새 요청이 오거나
    /// 그 연결을 끊거나 지우면 버려서 멈춘다. 다른 연결의 일로는 버리지 않는다.
    pending: HashMap<LiveKey, Task<()>>,
    /// 마지막으로 연 편집 대화상자의 폼. 화면 테스트가 값을 채운다. 대화상자를 닫으면 폼과 친 비밀번호가
    /// 버려지게 약한 참조로 둔다(#72).
    dialog_form: Option<gpui_kit::WeakEntity<ConnectionForm>>,
    /// 마지막으로 연 비밀값 묻기 폼. 화면 테스트가 값을 채운다. 위와 같이 약한 참조다.
    prompt: Option<gpui_kit::WeakEntity<SecretPrompt>>,
    /// 창을 닫으려고 실행 중인 쿼리에 취소를 보내고 기다리는 중이다.
    closing: bool,
    /// 닫은 탭의 결과에서 아직 쓰는 중일 수 있는 CSV `.part`들. 탭이 없어도 끝까지 쓰지만, 그 전에 창을 닫으면
    /// 지운다(23-1). 다 쓴 것은 이미 이름이 바뀌어 지울 것이 없다.
    left_parts: Vec<PathBuf>,
    /// 마지막으로 정한 창 제목. 탭이 바뀌어 제목이 달라질 때만 창에 다시 넣는다.
    title: String,
    /// 측정 모드에서 연결되면 실행할 쿼리.
    probe_query: Option<(String, FetchMode)>,
    /// 콜드 스타트 측정 중이면 준비 시각을 쓸 파일. 첫 렌더에서 꺼내 한 번만 쓴다.
    startup_probe: Option<PathBuf>,
    /// 고정한 테마. 있으면 OS의 밝게·어둡게가 바뀌어도 따르지 않는다.
    fixed_theme: Option<ThemeMode>,
    /// 설정에서 고른 테마(#189).
    theme_setting: ThemeSetting,
    /// 실행의 시작과 끝을 로그에 남기려고 세는 쪽(#115).
    run_log: RunLog,
    /// 실행 기록 상태 기계(#64). 연결마다 지금 실행의 문장별 결과를 모은다.
    history: HistoryRecorder,
    /// 실행 기록을 설정 폴더에 덧붙이는 쪽. 설정 폴더가 없거나 `dadb-io` 스레드를 띄우지 못했으면 없다.
    history_writer: Option<HistoryWriter>,
    /// 열린 기록 창. 창을 닫으면 대화상자가 본문을 버리므로 약한 참조만 든다(기록을 대기 메모리에 들지 않는다).
    history_view: Option<(gpui_kit::WeakEntity<HistoryView>, Subscription)>,
    /// 연결된 행 열기(#158).
    linked: linked::Linked,
    /// 마지막으로 연 서버에서 찾기 창(#168). 닫아도 남아, 다시 열면 앞에서 찾은 것이 보인다.
    server_search: Option<Entity<ServerSearch>>,
    /// SQL의 이름에서 정의를 여는 일(#167).
    definition: definition::Definitions,
    /// 백업과 복원(#171).
    backups: backup::Backups,
    /// 열을 묻는 중인 틀(#164).
    templates: Vec<make_sql::Template>,
    /// ER 다이어그램 탭(#173). 닫으면 버린다.
    tools: ToolTabs,
    /// 객체 패널(#69). 처음 열 때 만들고, 닫으면 버린다(닫힌 패널은 메모리를 들지 않는다).
    object_panel: Option<(Entity<ObjectPanel>, Subscription)>,
    /// 설정 파일을 읽고 쓸 곳(#84). 설정 폴더나 파일 스레드가 없으면 `None`이고, 설정은 이 실행에만 쓴다.
    settings_store: Option<SettingsStore>,
    /// 떠 있는 설정 창. 창을 닫으면 버려진다.
    settings_form: Option<gpui_kit::WeakEntity<SettingsForm>>,
    /// 매개변수에 넣었던 값(#165). 앱을 끄면 사라진다.
    parameters: parameters::RememberedValues,
    /// 사용자 폴더. 저장된 경로의 앞 `~`를 풀 때 쓴다(#72).
    home: Option<PathBuf>,
    /// DBeaver 가져오기가 처음 읽을 폴더(#74).
    dbeaver: DbeaverDir,
    /// 연결 패널의 너비 상태(#85). 뷰가 들어, 접은 동안 패널을 그리지 않아도 너비가 남는다.
    panel_split: Entity<ResizableState>,
    /// 화면 배치(패널의 너비와 열림, 접은 폴더). 바뀌면 파일에 쓴다.
    layout: UiLayout,
    /// 화면 배치 파일을 쓸 곳. 설정 폴더나 파일 스레드가 없으면 `None`이고 이 실행에만 쓴다.
    layout_store: Option<LayoutStore>,
    /// 마지막으로 보낸 화면 배치 저장. 앱을 끝낼 때 기다린다. 버려도 저장은 된다.
    layout_saving: Option<Task<LayoutSaved>>,
    /// 마지막으로 본 창의 크기와 위치(#147).
    window_place: WindowLayout,
    /// 창을 옮기거나 크기를 바꾸는 것이 멈추기를 기다린다.
    window_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl MainView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        probes: Probes,
        drivers: Vec<Arc<dyn Driver>>,
        storage: Storage,
    ) -> Self {
        let themes = Self::start_theme(probes.theme, storage.theme, window, cx);
        // 연결 목록과 에디터 작업 공간이 파일 일을 한 스레드에서 받은 순서대로 한다.
        let io = IoWorker::start().ok();
        let config_files = io.clone().zip(storage.config_dir.clone());
        let history_writer = config_files
            .clone()
            .map(|(io, dir)| HistoryWriter::new(io, dir));
        let settings_store = config_files
            .clone()
            .map(|(io, dir)| SettingsStore::new(dir, io));
        let layout_store = config_files
            .clone()
            .and_then(|(io, dir)| LayoutStore::open(dir, io, &storage.layout));
        let store = cx.new(|cx| {
            ConnectionStore::new(storage.config_dir.clone(), storage.keychain, io.clone(), cx)
        });
        let panel =
            cx.new(|cx| ConnectionPanel::new(store.clone(), driver_choices(&drivers), window, cx));
        let layout = storage.layout.layout;
        let (panel_split, layout_watchers) = Self::restore_layout(&layout, &panel, cx);
        bind_keys(cx);
        // 이전 SQL을 되살릴 때까지 에디터를 잠그고, 끝나면 풀어 포커스를 준다. 콜드 스타트의 끝점("입력할 수
        // 있을 때")은 이 뒤다.
        // 사용자 SQL 파일은 막힐 수 있어 다른 스레드에서 읽고 쓴다.
        let files = IoWorker::start_named(FILES_THREAD).ok();
        let workspace = cx.new(|cx| SqlWorkspace::new(storage.config_dir, io, files, window, cx));
        // 설정은 되살리기 뒤에 읽는다. 기본값이 설정이 생기기 전의 동작이라 그사이의 차이는 보이지 않는다(#84).
        load_settings(settings_store.as_ref(), cx).detach();
        Self::show_start_notes(config_files, window, cx);
        let (title, watchers) = Self::watch_window(&workspace, &store, window, cx);
        // 측정은 처음 탭의 결과 패널에서 한다. 측정 스크립트는 빈 설정 폴더로 띄워 되살릴 탭이 없다.
        let results = workspace.read(cx).active_results().clone();
        let panel_events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| {
            this.on_panel_event(event, window, cx);
        });
        // 에디터나 결과 표에서 누른 Ctrl+Enter는 그 탭 에디터의 커서·선택 영역으로 실행한다. 포커스는 옮기지 않는다.
        let run = cx.subscribe_in(&workspace, window, |this, _, event, window, cx| {
            this.on_workspace_event(event, window, cx);
        });
        let mut probe_query = None;
        if let Some(probe) = probes.cancel {
            crate::cancel_probe::start(probe.path, results.clone(), window);
            probe_query = Some((probe.sql, FetchMode::OnScroll));
        }
        #[cfg(feature = "frame-probe")]
        if let Some(probe) = probes.scroll {
            probe_query = Some((probe.sql.clone(), FetchMode::All));
            crate::scroll_probe::start(probe, results.clone(), panel.clone(), window);
        }
        let quit = Self::install_close_hooks(window, cx);
        let moved = cx.observe_window_bounds(window, Self::window_moved);
        let mut view = Self {
            panel,
            store,
            workspace,
            header: WorkHeader::build(cx),
            drivers,
            tunnels: storage.tunnels,
            lives: Vec::new(),
            connects: 0,
            runs: 0,
            pending: HashMap::new(),
            dialog_form: None,
            prompt: None,
            closing: false,
            left_parts: Vec::new(),
            title,
            probe_query,
            startup_probe: probes.startup,
            fixed_theme: probes.theme,
            theme_setting: storage.theme,
            run_log: RunLog::default(),
            history: HistoryRecorder::default(),
            history_writer,
            history_view: None,
            linked: linked::Linked::default(),
            server_search: None,
            definition: definition::Definitions::default(),
            backups: backup::Backups::default(),
            templates: Vec::new(),
            tools: ToolTabs::default(),
            object_panel: None,
            settings_store,
            settings_form: None,
            parameters: parameters::RememberedValues::default(),
            home: storage.home,
            dbeaver: storage.dbeaver,
            panel_split,
            layout,
            layout_store,
            layout_saving: None,
            window_place: saved_place(window.window_bounds()),
            window_timer: None,
            _subscriptions: [panel_events, run, quit, moved]
                .into_iter()
                .chain(themes)
                .chain(watchers)
                .chain(layout_watchers)
                .collect(),
        };
        let driver = probes.driver.as_deref();
        if let Some(driver) = crate::probe_connect::probe_driver(&view.drivers, driver) {
            let expand = probes.expand.as_deref();
            view.start_probe_connections(probes.connect, expand, &driver, window, cx);
        }
        view
    }

    /// 앞 실행이 남긴 배치로 시작하고, 바뀌면 남기게 지켜본다(#85, #123). 연결 패널의 너비 상태를 돌려준다. 결과
    /// 패널들이 값 패널의 배치를 보기 전에 부른다.
    fn restore_layout(
        layout: &UiLayout,
        panel: &Entity<ConnectionPanel>,
        cx: &mut Context<Self>,
    ) -> (Entity<ResizableState>, [Subscription; 2]) {
        panel.update(cx, |panel, cx| {
            panel.restore_collapsed(&layout.collapsed_folders, cx);
        });
        ValuePanelState::restore(layout.value_panel, cx);
        let value_panel = cx.observe_global::<ValuePanelState>(Self::value_panel_changed);
        let split = cx.new(|_| ResizableState::default());
        // 끌기를 끝낼 때 한 번 온다(끄는 동안에는 오지 않는다).
        let resized = cx.subscribe(&split, |this, _, _: &ResizablePanelEvent, cx| {
            this.panel_resized(cx);
        });
        (split, [value_panel, resized])
    }

    /// 에디터 탭의 요청을 처리한다.
    fn on_workspace_event(
        &mut self,
        event: &WorkspaceEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorkspaceEvent::Run(tab) => self.run_from_editor(*tab, window, cx),
            WorkspaceEvent::ServerRun(tab, request) => {
                self.run_on_server(*tab, request.clone(), window, cx);
            }
            WorkspaceEvent::RerunExport(tab, request) => {
                self.run_rerun_export(*tab, request.clone(), window, cx);
            }
            WorkspaceEvent::SaveExport(tab, request) => {
                self.save_export_task(*tab, request, window, cx);
            }
            WorkspaceEvent::EditTarget(tab) => self.edit_target(*tab, window, cx),
            WorkspaceEvent::LinkedRows(tab, request) => {
                self.find_linked(*tab, request.clone(), window, cx);
            }
            WorkspaceEvent::CopyKey(tab) => self.copy_key(*tab, window, cx),
            WorkspaceEvent::CopyResult(tab, request) => {
                self.copy_result(*tab, request, window, cx);
            }
            WorkspaceEvent::Definition(tab, offset) => {
                self.open_definition(*tab, *offset, window, cx);
            }
            WorkspaceEvent::Total(tab) => self.count_total(*tab, cx),
            WorkspaceEvent::SaveEdits(tab) => self.save_edits(*tab, window, cx),
            WorkspaceEvent::ExportChosen(export) => self.keep_export(*export, cx),
        }
    }

    /// 연결 패널의 요청을 처리한다.
    fn on_panel_event(&mut self, event: &PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PanelEvent::New(folder) => self.open_editor(None, *folder, window, cx),
            PanelEvent::Edit(id) => self.open_editor(Some(*id), None, window, cx),
            PanelEvent::Duplicate(id) => self.duplicate_saved(*id, window, cx),
            PanelEvent::Delete(id) => self.confirm_delete(*id, window, cx),
            PanelEvent::Connect(key) => self.connect_saved(*key, window, cx),
            PanelEvent::Disconnect(key) => self.confirm_disconnect(*key, window, cx),
            PanelEvent::OpenData { live, name, sql } => {
                self.open_data(*live, name, sql, None, window, cx);
            }
            PanelEvent::InsertName(text) => self.insert_into_editor(text, window, cx),
            PanelEvent::InsertSelect { sql, dialect } => {
                self.insert_statement(sql, *dialect, window, cx);
            }
            PanelEvent::InsertTemplate(request) => self.insert_template(request, window, cx),
            PanelEvent::ImportCsv(request) => Self::ask_csv(request, window, cx),
            PanelEvent::CopyTo(request) => self.copy_table(request, window, cx),
            PanelEvent::Backup(request) => self.ask_backup(request, window, cx),
            PanelEvent::AlterObject(request) => self.ask_object(request, window, cx),
            PanelEvent::Maintain(request) => self.ask_maintenance(request, window, cx),
            PanelEvent::DesignTable(request) => self.ask_table(request, window, cx),
            PanelEvent::Diagram(request) => self.open_diagram(request, window, cx),
            PanelEvent::Compare(request) => self.open_compare(request, window, cx),
            PanelEvent::Sessions(key) => self.open_sessions(*key, window, cx),
            PanelEvent::ServerStatus(key) => self.open_status(*key, window, cx),
            PanelEvent::Inspect(request) => self.inspect(request.clone(), window, cx),
            PanelEvent::FindOnServer(key) => self.open_server_search(Some(*key), None, window, cx),
            PanelEvent::FindData { live, start } => {
                self.open_server_search(Some(*live), Some(start.clone()), window, cx);
            }
            PanelEvent::Import => self.open_import(window, cx),
            PanelEvent::Collapse => self.set_panel_fold(PanelFold::Collapsed, cx),
            PanelEvent::FoldersChanged => self.folders_changed(cx),
        }
    }

    fn toggle_panel(&mut self, _: &TogglePanel, _: &mut Window, cx: &mut Context<Self>) {
        let fold = match self.layout.connection_panel.fold {
            PanelFold::Open => PanelFold::Collapsed,
            PanelFold::Collapsed => PanelFold::Open,
        };
        self.set_panel_fold(fold, cx);
    }

    /// 연결 패널을 접거나 편다. 패널의 열린 연결과 트리 펼침은 그대로 남는다. 접을 때 포커스가 패널 안이었으면 그
    /// 요소가 그려지지 않아 포커스를 잃고, 창의 `on_focus_lost`가 에디터로 돌려준다(창 단축키를 계속 듣는다).
    fn set_panel_fold(&mut self, fold: PanelFold, cx: &mut Context<Self>) {
        if self.layout.connection_panel.fold == fold {
            return;
        }
        self.layout.connection_panel.fold = fold;
        if fold == PanelFold::Open {
            // GPUI Kit 1.1.0은 접힌 채로 시작한 패널의 처음 너비를 모른다. 그대로 펴면 최소 너비로 열린다. 잰 너비를
            // 비워 남긴 너비(`with_connection_panel`의 `size`)로 다시 나누게 한다(#129).
            self.panel_split.update(cx, |split, _| split.clear());
        }
        self.save_layout(cx);
        cx.notify();
    }

    /// 패널 경계 끌기를 끝냈다. 너비가 바뀌었으면 남긴다. 접은 동안에는 남기지 않는다(숨은 패널의 크기다).
    fn panel_resized(&mut self, cx: &mut Context<Self>) {
        if self.layout.connection_panel.fold == PanelFold::Collapsed {
            return;
        }
        let Some(width) = self.panel_split.read(cx).sizes().first().copied() else {
            return;
        };
        let width = Some(saved_width(width));
        if self.layout.connection_panel.width != width {
            self.layout.connection_panel.width = width;
            self.save_layout(cx);
        }
    }

    /// 객체 패널의 경계 끌기를 끝냈다. 너비가 바뀌었으면 남긴다.
    fn object_panel_resized(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = Some(saved_width(width));
        if self.layout.object_panel_width != width {
            self.layout.object_panel_width = width;
            self.save_layout(cx);
        }
    }

    /// 값 패널을 열고 닫거나 너비를 바꿨다. 바뀐 것이 있으면 남긴다.
    fn value_panel_changed(&mut self, cx: &mut Context<Self>) {
        let value_panel = ValuePanelState::layout(cx);
        if self.layout.value_panel != value_panel {
            self.layout.value_panel = value_panel;
            self.save_layout(cx);
        }
    }

    /// 연결 폴더를 접거나 폈다. 바뀐 것이 있으면 남긴다.
    fn folders_changed(&mut self, cx: &mut Context<Self>) {
        let collapsed = self.panel.read(cx).collapsed_folders();
        if self.layout.collapsed_folders != collapsed {
            self.layout.collapsed_folders = collapsed;
            self.save_layout(cx);
        }
    }

    /// 창의 크기나 위치가 바뀌었다(#147). 끄는 동안 이어서 오므로 [`WINDOW_SAVE_DELAY`] 동안 멈춘 뒤에 남긴다.
    fn window_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(WINDOW_SAVE_DELAY);
        self.window_timer = Some(cx.spawn_in(window, async move |view, cx| {
            timer.await;
            view.update_in(cx, Self::keep_window_place).ok();
        }));
    }

    /// 기다리던 창의 크기와 위치를 남긴다. 최소화한 동안에는 남기지 않는다. 그때는 최대화했던 창도 보통 창으로 보인다.
    fn keep_window_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.window_timer.take().is_none() || window.visibility() == WindowVisibility::Hidden {
            return;
        }
        let place = saved_place(window.window_bounds());
        if self.window_place != place {
            self.window_place = place;
            self.layout.window = Some(place);
            self.save_layout(cx);
        }
    }

    fn save_layout(&mut self, cx: &mut Context<Self>) {
        let saving = save_layout(self.layout_store.as_ref(), self.layout.clone(), cx);
        self.layout_saving = Some(saving);
    }

    /// 왼쪽에 연결 패널을 둔다. 패널의 오른쪽 경계를 끌어 너비를 바꾼다. 끌기를 끝내면 너비를, 접고 펴면 접힘을 화면
    /// 배치 파일에 남긴다(#85).
    ///
    /// 접은 동안에도 같은 나누기를 그리고 패널만 숨긴다. 요소 경로가 그대로라 객체 패널 너비 같은 안쪽 상태가 남는다.
    /// 띠는 오른쪽 패널 안에 둔다. 나누기 밖에 두면 나누기의 폭이 띠만큼 바뀌어 GPUI Kit이 두 패널 너비를 비율로 다시
    /// 나누고, 펼 때 연결 패널 너비가 남긴 값과 달라진다.
    fn with_connection_panel(
        &self,
        work: impl IntoElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = self.layout.connection_panel.fold == PanelFold::Collapsed;
        let work = h_flex()
            .size_full()
            .when(collapsed, |row| row.child(Self::render_panel_rail(cx)))
            .child(div().flex_1().min_w_0().h_full().child(work));
        let split = h_resizable("main-split")
            .with_state(&self.panel_split)
            .child(
                resizable_panel()
                    .visible(!collapsed)
                    .size(panel_width(
                        self.layout.connection_panel.width,
                        PANEL_DEFAULT_WIDTH,
                        panel_min_width()..PANEL_MAX_WIDTH,
                    ))
                    .size_range(panel_min_width()..PANEL_MAX_WIDTH)
                    .child(reuse_unchanged(self.panel.clone(), window)),
            )
            .child(resizable_panel().child(work))
            .into_any_element();
        self.with_backup_bar(split, cx)
    }

    /// 접은 연결 패널 자리의 띠. 펴기 단추가 있다.
    fn render_panel_rail(cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .h_full()
            .w(RAIL_WIDTH)
            .flex_none()
            .items_center()
            .pt_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("conn-panel-expand")
                    .icon(IconName::PanelLeftOpen)
                    .accessibility_label(EXPAND_LABEL.get())
                    .ghost()
                    .tooltip(with_key(EXPAND_LABEL.get(), Command::ConnectionPanel, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_panel_fold(PanelFold::Open, cx);
                    })),
            )
    }

    /// 측정 모드 연결들을 맺는다(#62). 첫 연결은 처음 탭이 쓰고 측정 쿼리를 실행한다. 나머지는 열기만 한다(연결
    /// 수에 따른 대기 메모리를 잰다).
    fn start_probe_connections(
        &mut self,
        configs: Vec<ConnectionConfig>,
        expand: Option<&str>,
        driver: &Arc<dyn Driver>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.workspace.read(cx).active_key();
        for (index, config) in configs.into_iter().enumerate() {
            let label = ConnectLabel {
                name: connection_label(&config),
                target: connection_label(&config),
                tag: ConnectionTag::Untagged,
                database: None,
            };
            let (target, expand) = (label.name.clone(), expand.map(str::to_owned));
            self.panel
                .update(cx, |panel, cx| panel.set_probe(index, target, expand, cx));
            let request = ConnectRequest {
                driver: Arc::clone(driver),
                config,
                tunnel: None,
                label,
                key: LiveKey::Probe(index),
                tab: (index == 0).then_some(tab),
                task: None,
            };
            self.start_connect(request, window, cx);
        }
    }

    /// 첫 프레임을 그리기 전에 테마를 정하고, OS의 밝게·어둡게와 설정이 바뀌면 따르도록 구독한다. 창의 모양은
    /// GPUI가 창을 만들 때 OS에서 읽어 둔 값이라 OS를 다시 읽지 않는다.
    fn start_theme(
        fixed: Option<ThemeMode>,
        setting: ThemeSetting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        apply_theme(theme_mode(fixed, setting, window.appearance()), window, cx);
        [
            cx.observe_window_appearance(window, |view, window, cx| {
                view.follow_appearance(window.appearance(), window, cx);
            }),
            cx.observe_global_in::<AppSettings>(window, |view, window, cx| {
                let current = AppSettings::get(cx);
                // 읽기 전의 값은 기본값이라, 시작할 때 읽은 테마를 되돌리지 않게 넘긴다.
                if current.file == SettingsFile::Unread {
                    return;
                }
                if view.theme_setting != current.settings.display.theme {
                    view.theme_setting = current.settings.display.theme;
                    view.follow_appearance(window.appearance(), window, cx);
                }
                fonts::check_chosen(cx);
            }),
        ]
    }

    /// OS의 밝게·어둡게나 설정이 바뀌면 테마를 따라 바꾼다. 테마를 고정했으면 그대로 둔다. 앱의 색은 그릴 때마다
    /// 테마에서 읽으므로 따로 알릴 것이 없다.
    fn follow_appearance(
        &mut self,
        appearance: WindowAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = theme_mode(self.fixed_theme, self.theme_setting, appearance);
        apply_theme(mode, window, cx);
    }

    /// 트리에서 고른 이름을 에디터 커서 자리에 넣고 에디터로 포커스를 옮긴다. 실행하지 않는다.
    fn insert_into_editor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_tool(window, cx);
        self.editor(cx).update(cx, |editor, cx| {
            editor.insert_text(text, window, cx);
            editor.focus(window, cx);
        });
    }

    /// 미리 보기 문장을 커서가 있는 문장 뒤에 넣고 에디터로 포커스를 옮긴다. 바로 Ctrl+Enter로 실행할 수
    /// 있지만 실행하지는 않는다. 문장 경계는 고른 탭의 연결 방언으로 찾는다(연결이 없으면 트리의 방언).
    fn insert_statement(
        &mut self,
        sql: &str,
        tree_dialect: SqlDialect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_tool(window, cx);
        let tab = self.workspace.read(cx).active_key();
        self.insert_statement_into(tab, sql, tree_dialect, window, cx);
    }

    /// `tab` 에디터의 글과 커서·선택 영역으로 실행을 요청한다(에디터나 결과 표의 Ctrl+Enter).
    fn run_from_editor(&mut self, tab: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.workspace.read(cx).editor_of(tab).cloned() else {
            return;
        };
        let (source, selection) = {
            let editor = editor.read(cx);
            (editor.text(cx).to_string(), editor.selection(cx))
        };
        self.request_run(tab, source, selection, RunOrigin::Editor, window, cx);
    }

    /// 결과의 `서버에서 정렬`(#82)과 `서버에서 필터`(#159): 원래 문장을 감싼 글을 에디터 실행과 같은 확인을 거쳐 실행한다. 에디터 글과
    /// 커서는 그대로 둔다.
    fn run_on_server(
        &mut self,
        tab: TabKey,
        request: ServerRunRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ServerRunRequested { sql, run } = request;
        let all = 0..sql.len();
        self.request_run(tab, sql, all, RunOrigin::Server(run), window, cx);
    }

    /// 결과의 `다시 실행해 모든 행` 내보내기(#83): 마지막 결과를 낸 글을 에디터 실행과 같은 확인을 거쳐 다시 실행한다.
    /// 결과 패널이 열 정보를 받으면 표 대신 파일에 쓴다. 에디터 글과 커서는 그대로 둔다.
    fn run_rerun_export(
        &mut self,
        tab: TabKey,
        request: RerunExportRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let RerunExportRequested { sql, export } = request;
        let all = 0..sql.len();
        self.request_run(tab, sql, all, RunOrigin::Export(export), window, cx);
    }

    /// 결과 패널이 고칠 대상을 물어 달라고 했다(#71). 읽기 전용이거나 연결·트리 연결이 없으면 까닭으로 답하고, 아니면
    /// 그 연결의 트리 연결을 준다. 판별은 트리 연결 작업에서 한다(UI 스레드에서 DB를 읽지 않는다).
    fn edit_target(&mut self, tab: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(results) = self.results_of(tab, cx) else {
            return;
        };
        let live = self
            .workspace
            .read(cx)
            .connection_of(tab)
            .and_then(|key| self.live(key));
        let access = match live {
            Some(LiveConnection {
                session: Some(session),
                catalog,
                ..
            }) => {
                if session.access() == AccessMode::ReadOnly {
                    EditAccess::Refused(EDIT_READ_ONLY_TEXT.get())
                } else if let Some(model) = catalog {
                    EditAccess::Catalog(model.clone())
                } else {
                    EditAccess::Refused(EDIT_NO_CATALOG_TEXT.get())
                }
            }
            Some(_) | None => EditAccess::Refused(EDIT_NOT_CONNECTED_TEXT.get()),
        };
        results.update(cx, |results, cx| {
            results.edit_target_access(access, window, cx);
        });
    }

    /// 고른 탭의 에디터 글 전체를 실행한다(Alt+X, #81). 선택과 커서는 보지 않는다. 실행 전 확인은 Ctrl+Enter와
    /// 같다(`request_run`).
    fn run_script(&mut self, _: &RunScript, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.workspace.read(cx).active_key();
        let Some(editor) = self.workspace.read(cx).editor_of(tab).cloned() else {
            return;
        };
        let source = editor.read(cx).text(cx).to_string();
        let all = 0..source.len();
        self.request_run(tab, source, all, RunOrigin::Editor, window, cx);
    }

    /// 창에 끌어다 놓은 파일들을 차례로 연다(#81). 폴더는 파일 스레드가 "폴더는 열 수 없다"로 알린다.
    fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths.paths() {
            self.open_path(path.clone(), window, cx);
        }
    }

    /// 관계나 객체를 객체 패널에 연다(#69). 패널이 닫혀 있으면 만든다. 조회는 그 연결의 트리 작업에 보낸다.
    fn inspect(&mut self, request: InspectRequest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.panel.read(cx).catalog(request.live).cloned() else {
            return;
        };
        let panel = if let Some((panel, _)) = &self.object_panel {
            panel.clone()
        } else {
            let panel = cx.new(|cx| ObjectPanel::new(window, cx));
            let events = cx.subscribe_in(
                &panel,
                window,
                |this, _, event: &ObjectPanelEvent, window, cx| match event {
                    ObjectPanelEvent::OpenInTab { text, live } => {
                        this.open_ddl_tab(text, *live, window, cx);
                    }
                    ObjectPanelEvent::Close => this.close_object_panel(cx),
                },
            );
            self.object_panel = Some((panel.clone(), events));
            panel
        };
        panel.update(cx, |panel, cx| panel.open(request, &model, cx));
        cx.notify();
    }

    /// 객체 패널을 닫는다. 기다리던 조회를 거두고 패널을 버린다.
    fn close_object_panel(&mut self, cx: &mut Context<Self>) {
        if let Some((panel, _)) = self.object_panel.take() {
            panel.update(cx, ObjectPanel::clear);
            cx.notify();
        }
    }

    /// DDL을 새 편집 탭에 연다. 그 객체의 연결이 열려 있으면 그 연결을 쓰고, 아니면 연결이 없다. 실행하지 않는다.
    /// 저장해 둔 글을 아직 읽는 중이면 열지 않고 `None`이다.
    fn open_ddl_tab(
        &mut self,
        text: &str,
        live: LiveKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabKey> {
        if !self.files_ready(cx) {
            return None;
        }
        let connection = self
            .live(live)
            .filter(|live| live.is_open())
            .map(|live| live.key);
        let tab = self.workspace.update(cx, |workspace, cx| {
            workspace.new_tab_with_text(text, connection, window, cx)
        });
        self.editor(cx)
            .update(cx, |editor, cx| editor.focus(window, cx));
        Some(tab)
    }

    /// 관계의 데이터를 새 편집 탭에 열고 실행한다(#154). 쓰던 탭의 글과 결과는 그대로다. 실행은 에디터의 실행과 같은
    /// 확인을 거친다.
    ///
    /// 같은 연결에서 같은 문장으로 연 뒤 고치지 않은 탭이 있으면 새로 열지 않고 그 탭을 고른다. 그 탭에 결과가
    /// 있으면 다시 실행하지 않는다(보던 자리와 저장하지 않은 셀 편집이 그대로 남는다). 없으면(앱을 다시 열었거나 앞
    /// 실행이 실패함) 실행한다.
    ///
    /// `from`은 이 탭을 연 탭이다(연결된 행 열기, #158). 연 탭을 닫으면 그 탭으로 돌아간다.
    fn open_data(
        &mut self,
        live: LiveKey,
        name: &str,
        sql: &str,
        from: Option<TabKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.files_ready(cx) {
            return;
        }
        self.hide_tool(window, cx);
        let connection = self.live(live).map(|live| live.key);
        let opened = self.workspace.read(cx).untouched_table_tab(live, sql, cx);
        let tab = self.workspace.update(cx, |workspace, cx| match opened {
            Some(tab) => {
                workspace.activate(tab, window, cx);
                tab
            }
            None => workspace.new_table_tab(name, sql, connection, window, cx),
        });
        if let Some(from) = from {
            self.workspace
                .update(cx, |workspace, _| workspace.set_opened_from(tab, from));
        }
        self.editor(cx)
            .update(cx, |editor, cx| editor.focus(window, cx));
        let shown = opened.is_some()
            && self
                .results_of(tab, cx)
                .is_some_and(|results| results.read(cx).state(cx).holds_result());
        if !shown {
            let all = 0..sql.len();
            self.request_run(tab, sql.to_owned(), all, RunOrigin::Editor, window, cx);
        }
    }

    /// 고른 탭의 에디터.
    fn editor(&self, cx: &App) -> Entity<SqlEditor> {
        self.workspace.read(cx).active_editor().clone()
    }

    /// 고른 탭의 결과 패널.
    #[cfg(test)]
    fn results(&self, cx: &App) -> Entity<ResultPanel> {
        self.workspace.read(cx).active_results().clone()
    }

    /// `tab`의 결과 패널. 탭이 닫혔거나 아직 열지 않았으면 없다.
    fn results_of(&self, tab: TabKey, cx: &App) -> Option<Entity<ResultPanel>> {
        self.workspace.read(cx).results_of(tab).cloned()
    }

    /// `key` 연결을 쓰는 탭들의 결과 패널.
    fn results_on(&self, key: LiveKey, cx: &App) -> Vec<Entity<ResultPanel>> {
        let workspace = self.workspace.read(cx);
        workspace
            .tabs_on(key)
            .into_iter()
            .filter_map(|tab| workspace.results_of(tab).cloned())
            .collect()
    }

    fn live(&self, key: LiveKey) -> Option<&LiveConnection> {
        self.lives.iter().find(|live| live.key == key)
    }

    fn live_mut(&mut self, key: LiveKey) -> Option<&mut LiveConnection> {
        self.lives.iter_mut().find(|live| live.key == key)
    }

    /// `tab`이 쓰는 연결의 세션. 연결이 없거나 연결되지 않았으면 없다.
    fn tab_session(&self, tab: TabKey, cx: &App) -> Option<&Session> {
        let key = self.workspace.read(cx).connection_of(tab)?;
        self.live(key)?.session.as_ref()
    }

    /// `key` 연결의 마지막 실행과, 그 실행을 아직 들고 있는 결과 패널. 그 탭이 닫혔거나 그 뒤에 다른 실행(다른
    /// 연결 포함)을 했으면 없다.
    fn last_run_results(&self, key: LiveKey, cx: &App) -> Option<(&LastRun, Entity<ResultPanel>)> {
        let last = self.live(key)?.last_run.as_ref()?;
        let results = self.results_of(last.tab, cx)?;
        (results.read(cx).state(cx).active_run() == Some(last.run)).then_some((last, results))
    }

    /// 에디터가 있는 모든 탭의 결과 패널에 `apply`를 한다. 패널은 저마다 자기 실행 상태를 보고 판단한다.
    fn each_results(
        &self,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut ResultPanel, &mut Context<ResultPanel>),
    ) {
        let panels: Vec<Entity<ResultPanel>> = self
            .workspace
            .read(cx)
            .open_results()
            .map(|(_, results)| results.clone())
            .collect();
        for panel in panels {
            panel.update(cx, |panel, cx| apply(panel, cx));
        }
    }

    /// 켤 때 볼 것이 있으면 알린다: 지난번에 비정상으로 끝난 기록과 새 버전.
    fn show_start_notes(
        crash_records: Option<(Arc<IoWorker>, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((io, dir)) = crash_records {
            crash_note::show_new_records(&io, dir, window, cx);
        }
        if let Some(source) = Source::configured() {
            update_note::check_later(source, window, cx);
        }
    }

    /// Ctrl+Enter로 실행을 요청했다. `selection`(에디터 바이트 범위)이 있으면 그 안의 문장들을, 없으면
    /// 커서가 있는 문장을 고른다. 고른 문장에 매개변수(#165)가 있으면 값을 묻고, 실행 전 확인을 거쳐
    /// 보낸다([`Self::check_and_run`]). 창이 떠 있는 동안에는 창이 포커스를 쥐고 있어 이 요청이 오지 않는다.
    fn request_run(
        &mut self,
        tab: TabKey,
        source: String,
        selection: Range<usize>,
        origin: RunOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((key, dialect)) = self.connected_tab(tab, cx) else {
            return;
        };
        let ranges = statements_to_run(&source, selection, dialect);
        if ranges.is_empty() {
            if let Some(results) = self.results_of(tab, cx) {
                results.update(cx, ResultPanel::show_nothing_to_run);
            }
            return;
        }
        if !self.free_to_run(tab, key, cx) {
            return;
        }
        let text = RunText::new(source, ranges);
        match origin {
            RunOrigin::Editor | RunOrigin::File(_) | RunOrigin::Plan(_) => {
                self.ask_values((tab, key), dialect, text, origin, window, cx);
            }
            // 결과를 낸 글은 값을 이미 끼운 것이다.
            RunOrigin::Server(ServerRun { ref recorded, .. })
            | RunOrigin::Export(RerunExport {
                source: ServerRun { ref recorded, .. },
                ..
            }) => {
                let text = text.recorded_as(recorded.clone());
                self.check_and_run((tab, key), text, origin, window, cx);
            }
        }
    }

    /// `tab`이 쓰는 연결과 그 방언. 연결되지 않았으면 먼저 연결하라고 결과 자리에 보인다.
    fn connected_tab(&self, tab: TabKey, cx: &mut Context<Self>) -> Option<(LiveKey, SqlDialect)> {
        let key = self.workspace.read(cx).connection_of(tab);
        let connected =
            key.and_then(|key| Some((key, self.live(key)?.session.as_ref()?.dialect())));
        if connected.is_none()
            && let Some(results) = self.results_of(tab, cx)
        {
            let name = key.and_then(|key| self.connection_name(key, cx));
            results.update(cx, |results, cx| results.show_not_connected(name, cx));
        }
        connected
    }

    /// `tab`에서 `key` 연결로 지금 실행할 수 있는지. 할 수 없으면 까닭을 그 탭에 알린다.
    fn free_to_run(&self, tab: TabKey, key: LiveKey, cx: &mut Context<Self>) -> bool {
        let Some(results) = self.results_of(tab, cx) else {
            return false;
        };
        // 이 탭이 셀 편집을 저장하는 중이면 답이 올 때까지 실행하지 않는다(#71).
        if self.saving_on(key).is_some_and(|saving| saving.tab == tab) {
            results.update(cx, |results, cx| {
                results.set_notice(EDIT_SAVING_TEXT.get(), cx);
            });
            return false;
        }
        if let Some(busy) = self.transfer_on(key).map(|transfer| transfer.busy) {
            results.update(cx, |results, cx| results.set_problem(busy.get(), cx));
            return false;
        }
        // 연결 하나를 탭들이 나눠 쓴다. 같은 연결의 다른 탭이 연결에서 일하는 중이면 그 실행을 멈추지 않고
        // 이 탭에 알린다. 다른 연결의 탭은 따로 돈다.
        if let Some(label) = self.busy_elsewhere(key, tab, cx) {
            results.update(cx, |results, cx| {
                results.set_problem(busy_elsewhere_text(&label), cx);
            });
            return false;
        }
        true
    }

    /// `text`의 문장들에 실행 전 확인(읽기 전용을 푸는 문장, 실행 중인 쓰기, 위험한 SQL)을 거쳐 보낸다. 확인은 탭이 쓰는
    /// 연결로 한다. 부르기 전에 [`Self::free_to_run`]으로 본다.
    fn check_and_run(
        &mut self,
        (tab, key): (TabKey, LiveKey),
        text: RunText,
        origin: RunOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(results) = self.results_of(tab, cx) else {
            return;
        };
        let Some(session) = self.live(key).and_then(|live| live.session.as_ref()) else {
            return;
        };
        let (dialect, access) = (session.dialect(), session.access());
        let (check, losing_transaction) = {
            // 예상 계획은 문장을 실행하지 않으므로 위험한 문장인지 묻지 않는다. 읽기 전용 연결에서는 읽기 전용을 푸는
            // 문장인지 그대로 본다. 계획을 짜며 함수를 부르는 서버가 있다.
            let statements = if origin.only_estimates() && access == AccessMode::ReadWrite {
                Vec::new()
            } else {
                statements_to_check(&text)
            };
            let busy = self.busy_sql(key, cx);
            // 다시 실행은 실행 중인 문장을 취소한다. 되돌리지 못하는 문장이면 트랜잭션도 잃는다(#63 최종 검토,
            // #122).
            let losing = cancel_loses_transaction(
                access,
                busy,
                session.transaction(),
                busy.is_some_and(|sql| session.cancel_keeps_transaction(sql)),
            );
            (check_run(&statements, dialect, access, busy), losing)
        };
        // 다시 실행하면 이 탭의 저장하지 않은 셀 편집을 버린다(#71).
        let edits = results.read(cx).edit_count(cx);
        let losing = |running_write: Option<String>| {
            let work =
                (running_write.is_some() || losing_transaction.is_some()).then_some(LosingWork {
                    running_write,
                    transaction: losing_transaction,
                    unsaved_edits: 0,
                });
            LosingWork::with_edits(work, edits)
        };
        match check {
            RunCheck::Go if losing_transaction.is_none() && edits == 0 => {
                self.run_as(tab, text, FetchMode::OnScroll, origin, cx);
            }
            RunCheck::Go => {
                let work = losing(None);
                let run = (text, origin);
                self.confirm_then_run((tab, key), run, work, Vec::new(), window, cx);
            }
            RunCheck::Blocked => results.update(cx, ResultPanel::show_read_only_blocked),
            RunCheck::Ask {
                running_write,
                risks,
            } => {
                let work = losing(running_write);
                let run = (text, origin);
                self.confirm_then_run((tab, key), run, work, risks, window, cx);
            }
        }
    }

    /// 확인 창을 차례로 띄우고(실행 중인 쓰기, 그다음 위험한 SQL) 마지막 확인에서만 보낸다. 중간에 멈추면
    /// 아무것도 보내지 않고 실행 중인 문장도 취소하지 않는다. 취소는 `run`이 새 실행을 보내며 한다. 창이 떠
    /// 있는 동안 탭의 연결이 바뀌었거나 그 연결을 다시 맺었으면 보내지 않는다(창에는 처음 연결의 이름이
    /// 보였다).
    fn confirm_then_run(
        &mut self,
        (tab, key): (TabKey, LiveKey),
        (text, origin): (RunText, RunOrigin),
        losing: Option<LosingWork>,
        risks: Vec<RiskLine>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self.live(key) else {
            return;
        };
        let (name, tag, generation) = (live.shown_name(), live.label.tag, live.generation);
        let view = cx.entity().downgrade();
        let run: OnConfirm = Rc::new(move |_, cx| {
            view.update(cx, |view, cx| {
                let same = view.workspace.read(cx).connection_of(tab) == Some(key)
                    && view
                        .live(key)
                        .is_some_and(|live| live.generation == generation);
                if same {
                    let (text, origin) = (text.clone(), origin.clone());
                    view.run_as(tab, text, FetchMode::OnScroll, origin, cx);
                }
            })
            .ok();
        });
        let ask_risks: OnConfirm = if risks.is_empty() {
            run
        } else {
            Rc::new(move |window, cx| {
                open_risk_confirm(window, cx, &name, tag, &risks, Rc::clone(&run));
            })
        };
        match losing {
            // 다시 실행은 같은 연결이라 트랜잭션은 남는다. 실행 중인 쓰기와, 그 문장을 취소해 트랜잭션이 실패하는
            // 경우(PostgreSQL)만 묻는다.
            Some(work) => {
                open_losing_work_confirm(window, cx, &work, RunningAction::Run, ask_risks);
            }
            None => ask_risks(window, cx),
        }
    }

    /// `key` 연결의 마지막 실행을 시작한 탭이 `tab`이 아니고 그 탭이 연결에서 일하는 중(첫 응답 대기, 취소 중,
    /// CSV로 이어 받기)이면 그 탭의 이름. 세션은 실행을 차례로 하므로 연결에서 일하는 것은 마지막 실행뿐이다.
    /// 다른 탭이 앞서 닫힌 결과의 취소를 기다리는 중(`Cancelling`)이어도 그 실행은 이미 끝난 것으로 본다.
    ///
    /// 다른 탭이 셀 편집을 저장하는 중이어도 그 탭의 이름이다(#71). 그 탭이 닫혔으면 저장은 취소되는 중이고 세션이
    /// 차례로 하므로 막지 않는다.
    fn busy_elsewhere(&self, key: LiveKey, tab: TabKey, cx: &App) -> Option<String> {
        if let Some(saving) = self.saving_on(key)
            && saving.tab != tab
            && let Some(name) = self.workspace.read(cx).name_of(saving.tab)
        {
            return Some(name);
        }
        let (last, results) = self.last_run_results(key, cx)?;
        if last.tab == tab || !results.read(cx).state(cx).is_busy() {
            return None;
        }
        self.workspace.read(cx).name_of(last.tab)
    }

    /// `tab`에서 `key` 연결로 새로 실행하기 전에, 같은 연결의 다른 탭이 열어 둔 결과(더 받을 행이 남은 결과)를
    /// 닫는다. 같은 탭에서 다시 실행할 때 열린 결과를 닫는 것과 같다. 받은 행은 남고 그 탭 알림 줄에 이유를
    /// 보인다.
    fn close_results_elsewhere(&self, key: LiveKey, tab: TabKey, cx: &mut Context<Self>) {
        let open: Vec<Entity<ResultPanel>> = {
            let workspace = self.workspace.read(cx);
            workspace
                .tabs_on(key)
                .into_iter()
                .filter(|other| *other != tab)
                .filter_map(|other| workspace.results_of(other).cloned())
                .filter(|results| results.read(cx).state(cx).can_cancel())
                .collect()
        };
        for results in open {
            results.update(cx, |results, cx| {
                results.close_open(cx);
                results.set_notice(CLOSED_BY_OTHER_TAB_TEXT.get(), cx);
            });
        }
    }

    /// `key` 연결에서 취소 버튼이 보이는 동안(실행 중이거나 다 받지 않은 결과가 열려 있음) 지금 실행 중인 문장.
    /// 여러 문장이면 세션이 지금 보낸 문장이다. 아직 보내지 않은 문장은 취소하면 보내지 않으므로 넣지 않는다.
    fn running_sql(&self, key: LiveKey, cx: &App) -> Option<&str> {
        self.last_sql_when(key, cx, QueryState::can_cancel)
    }

    /// `key` 연결에서 실행 중인(첫 응답 대기, 취소 중, CSV로 이어 받는 중) 문장. 다시 실행과 탭 닫기·옮기기가
    /// 취소하는 것은 이것뿐이다. 더 받을 행이 남은 결과는 닫기 규칙으로 닫아 쓰기를 취소하지 않는다(#63, 22-1).
    fn busy_sql(&self, key: LiveKey, cx: &App) -> Option<&str> {
        self.last_sql_when(key, cx, QueryState::is_busy)
    }

    /// `key` 연결의 마지막 실행이 `state`를 만족하면 지금 실행 중인 문장. 예상 실행 계획을 묻는 중이면 취소해도 잃을 것이
    /// 없어 읽기 문장([`ESTIMATE_AS_READ`])으로 답한다.
    fn last_sql_when(
        &self,
        key: LiveKey,
        cx: &App,
        state: impl Fn(&QueryState) -> bool,
    ) -> Option<&str> {
        let (last, results) = self.last_run_results(key, cx)?;
        if !state(&results.read(cx).state(cx)) {
            return None;
        }
        if last.origin.only_estimates() {
            return Some(ESTIMATE_AS_READ);
        }
        last.text.statement(last.current)
    }

    /// `key` 연결에서 취소 버튼이 보이는 실행과 그 세션의 손잡이.
    fn active_run(&self, key: LiveKey, cx: &App) -> Option<(SessionHandle, RunId)> {
        let session = self.live(key)?.session.as_ref()?;
        let (last, results) = self.last_run_results(key, cx)?;
        results
            .read(cx)
            .state(cx)
            .can_cancel()
            .then(|| (session.handle(), last.run))
    }

    /// 모든 연결에서 취소 버튼이 보이는 실행들과 답을 기다리는 셀 편집 저장(#71), 행 옮기기(#169, #170).
    fn active_runs(&self, cx: &App) -> Vec<(SessionHandle, RunId)> {
        self.lives
            .iter()
            .flat_map(|live| {
                let saving = live.saving.as_ref().map(|saving| saving.run);
                let transfer = live.transfer.as_ref().map(|transfer| transfer.run);
                let waiting = live.session.as_ref().into_iter().flat_map(move |session| {
                    [saving, transfer]
                        .into_iter()
                        .flatten()
                        .map(|run| (session.handle(), run))
                });
                self.active_run(live.key, cx).into_iter().chain(waiting)
            })
            .collect()
    }

    /// `key` 연결에서 답을 기다리는 셀 편집 저장(#71).
    fn saving_on(&self, key: LiveKey) -> Option<&SaveCommand> {
        self.live(key)?.saving.as_ref()
    }

    /// 창 제목과 포커스, 탭과 연결을 지켜본다. 처음 창 제목과 구독을 돌려준다.
    /// - 창 제목은 작업 공간의 탭이 바뀌어 제목이 달라질 때만 다시 넣는다.
    /// - 고른 탭이나 탭의 연결이 바뀌면 연결 패널의 상태 줄과 연결마다의 탭 수를 맞춘다(#62).
    /// - 포커스가 있던 요소가 사라지면(예: 포커스가 있던 결과 탭이 다시 실행으로 바뀜) 아무 데도 포커스가
    ///   없어 창 전체 단축키(Ctrl+S 등)가 듣지 않는다. 에디터로 돌려준다.
    fn watch_window(
        workspace: &Entity<SqlWorkspace>,
        store: &Entity<ConnectionStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (String, Vec<Subscription>) {
        let title = window_title(workspace.read(cx).active_file(), crate::WINDOW_TITLE);
        window.set_window_title(&title);
        let retitle = cx.observe_in(workspace, window, |view, _, window, cx| {
            view.retitle(window, cx);
            view.sync_tabs(cx);
        });
        let refocus = cx.on_focus_lost(window, |view, window, cx| {
            if !view.closing && view.workspace.read(cx).is_settled() {
                view.focus_work(window, cx);
            }
        });
        // 다른 프로그램에서 돌아오면 열린 파일이 바뀌었는지 본다(#81).
        let reactivated = cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() && !view.closing {
                view.workspace
                    .update(cx, |workspace, cx| workspace.check_files(None, window, cx));
            }
        });
        // 열려 있지 않은 연결의 이름은 연결 목록에서 찾는다(#123). 목록이 작업 공간보다 늦게 와도 이름이 보인다.
        let renamed = cx.observe(store, |_, _, cx| cx.notify());
        (title, vec![retitle, refocus, reactivated, renamed])
    }

    /// 연결 패널에 고른 탭의 연결과 연결마다 쓰는 탭 수를 알린다.
    fn sync_tabs(&self, cx: &mut Context<Self>) {
        let (shown, counts) = {
            let workspace = self.workspace.read(cx);
            (
                workspace.active_connection(),
                tab_counts(workspace.connections()),
            )
        };
        self.panel
            .update(cx, |panel, cx| panel.set_tabs(shown, &counts, cx));
    }

    /// 창 닫기와 앱 끝내기를 받는다.
    /// - 창을 닫을 때 실행 중인 쿼리와 보존할 에디터 변경을 다룬다([`Self::should_close`]).
    /// - 창 닫기가 아닌 길로 앱이 끝날 때(로그오프 등)는 GPUI가 200 ms까지만 기다린다. 에디터 내용도 그 안에
    ///   저장한다(입력이 멈출 때 이미 저장하므로 잃는 것은 마지막 1초 몫까지다).
    fn install_close_hooks(window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        let closer = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            closer
                .update(cx, |view, cx| view.should_close(window, cx))
                .unwrap_or(true)
        });
        cx.on_app_quit(|view, cx| {
            let waits: Vec<_> = if view.closing {
                Vec::new()
            } else {
                view.record_open_history();
                view.active_runs(cx)
                    .into_iter()
                    .map(|(handle, run)| handle.cancel_and_wait(run, CLOSE_WAIT))
                    .collect()
            };
            let flush = view.workspace.update(cx, SqlWorkspace::flush);
            let layout = view.layout_saving.take();
            let stopping = view.stop_backup(cx);
            async move {
                flush.await;
                if let Some(layout) = layout {
                    layout.await;
                }
                // 기다림은 저마다 이미 돌고 있어 차례로 기다려도 가장 긴 것만큼 걸린다.
                for wait in waits {
                    wait.await;
                }
                stopping.await;
            }
        })
    }

    /// 사용자가 창을 닫으려 한다. 물을 것도, 기다릴 것도 없으면 바로 닫는다(`true`). 아니면 확인을 차례로
    /// 거친 뒤 코드로 닫는다(`false`, [`Self::close_from`]).
    /// - 파일에 연결된 글이 바뀐 탭마다 저장할지 차례로 묻는다(#50, #61).
    /// - 연결들의 잃는 작업(실행 중인 쓰기, 커밋하지 않은 트랜잭션, #35)이 있으면 한 창에서 받아들일지 묻는다.
    ///   실행 중이면 취소가 서버에 닿을 때까지(최대 [`CLOSE_WAIT`]) 기다린다.
    /// - 보존할 에디터 변경이 있으면 작업 공간 저장이 끝난 뒤 닫는다(#50).
    /// - 결과가 정해지지 않은 문장(열린 결과 등)이 있으면 받은 만큼의 실행 기록을 쓴 뒤 닫는다(#64).
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing {
            return false;
        }
        self.keep_window_place(window, cx);
        let workspace = self.workspace.read(cx);
        // 결과가 정해지지 않은 문장이 있으면 그 기록을 쓴 뒤 닫는다(#64, 최종 검토).
        let quiet = workspace.asks_before_close(cx).is_empty()
            && !workspace.has_unsaved()
            && self.active_runs(cx).is_empty()
            && self.losing_works(cx).is_empty()
            && self.running_backup(cx).is_none()
            && !self.history.has_open_statement();
        if quiet {
            // 서버 쪽 실행은 없어도 파일을 끝내는 중인 내보내기나 닫힌 결과를 쓰는 작업이 있을 수 있다. 그
            // `.part`를 모두 지운다(23-1).
            self.discard_all_exports(cx);
            return true;
        }
        // 묻는 창이 떠 있으면(앞서 누른 닫기의 확인 등) 창을 더 띄우지 않고 까닭을 알린다(22-5, 50-13, #124). 떠 있는
        // 창을 대신 닫으면 그 창에 치던 내용을 잃는다.
        if window.has_active_dialog(cx) {
            let blocked = note(
                NotificationType::Warning,
                "close-blocked",
                CLOSE_BLOCKED_TEXT.get().into(),
            );
            window.push_notification(blocked.id::<CloseBlockedNote>(), cx);
        } else {
            self.close_from(CloseStep::UnsavedFile, Vec::new(), window, cx);
        }
        false
    }

    /// 닫기 확인을 `step`부터 거친다. 묻는 창에서 취소하면 멈추고 창은 남는다. 마지막 확인을 지나면
    /// [`Self::begin_close`]로 닫는다. 확인할 때마다 그때의 상태를 다시 본다(창이 떠 있는 사이 실행이
    /// 끝났을 수 있다). `discards`는 [저장 안 함]을 고른 탭들이다.
    fn close_from(
        &mut self,
        step: CloseStep,
        discards: Vec<TabKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match step {
            CloseStep::UnsavedFile => {
                let workspace = self.workspace.read(cx);
                let next = workspace
                    .asks_before_close(cx)
                    .into_iter()
                    .find(|key| !discards.contains(key));
                let Some(tab) = next else {
                    self.close_from(CloseStep::LosingWork, discards, window, cx);
                    return;
                };
                let name = workspace.name_of(tab).unwrap_or_default();
                // 무엇을 저장할지 묻는지 보이게 그 탭을 고른다(#124).
                if workspace.active_key() != tab {
                    self.workspace
                        .update(cx, |workspace, cx| workspace.activate(tab, window, cx));
                }
                let view = cx.entity().downgrade();
                let kept = discards.clone();
                let on_save: OnConfirm = Rc::new(move |window, cx| {
                    let discards = kept.clone();
                    view.update(cx, |view, cx| {
                        let next: AfterSave = Rc::new(move |view, window, cx| {
                            view.close_from(CloseStep::UnsavedFile, discards.clone(), window, cx);
                        });
                        view.save_then(tab, next, window, cx);
                    })
                    .ok();
                });
                let view = cx.entity().downgrade();
                let on_discard: OnConfirm = Rc::new(move |window, cx| {
                    let mut discards = discards.clone();
                    discards.push(tab);
                    view.update(cx, |view, cx| {
                        view.close_from(CloseStep::UnsavedFile, discards, window, cx);
                    })
                    .ok();
                });
                open_unsaved_confirm(window, cx, &name, on_save, on_discard);
            }
            CloseStep::LosingWork => {
                let works = self.losing_works(cx);
                if works.is_empty() {
                    self.close_from(CloseStep::RunningBackup, discards, window, cx);
                    return;
                }
                let view = cx.entity().downgrade();
                let close: OnConfirm = Rc::new(move |window, cx| {
                    let discards = discards.clone();
                    view.update(cx, |view, cx| {
                        view.close_from(CloseStep::RunningBackup, discards, window, cx);
                    })
                    .ok();
                });
                // 연결이 여럿이면 하나만 잃는 작업이 있어도 어느 연결인지 이름을 보인다.
                let named = self.lives.len() > 1;
                open_losing_works_confirm(window, cx, &works, named, RunningAction::Close, close);
            }
            CloseStep::RunningBackup => self.close_past_backup(discards, window, cx),
        }
    }

    /// 실행 중인 쿼리들에 취소를 보내고, 서버에 닿으면(또는 [`CLOSE_WAIT`]이 지나면) 창을 닫는다. 그사이
    /// 실행이 끝났으면 바로 닫는다. 에디터 내용 저장이 끝나기 전에는 닫지 않는다. `discards` 탭은 파일의 바뀐
    /// 내용을 버리고 작업 공간에 쓴다.
    fn begin_close(&mut self, discards: &[TabKey], window: &mut Window, cx: &mut Context<Self>) {
        self.closing = true;
        // 열린 결과와 실행 중인 문장은 받은 만큼으로 남긴다(#64). 닫는 동안 오는 세션 이벤트는 기록하지 않는다.
        self.record_open_history();
        self.workspace.update(cx, |workspace, cx| {
            for tab in discards {
                workspace.forget_file_changes(*tab, cx);
            }
        });
        let waits: Vec<_> = self
            .active_runs(cx)
            .into_iter()
            .map(|(handle, run)| handle.cancel_and_wait(run, CLOSE_WAIT))
            .collect();
        // 서버 쪽 실행이 없어도 파일을 끝내는 중인 내보내기나 닫힌 결과를 쓰는 작업이 있을 수 있다. 그
        // `.part`를 모두 지운다(23-1). 결과 패널의 것은 아래 `show_closing`이 지운다.
        self.discard_left_parts();
        self.each_results(cx, ResultPanel::show_closing);
        // 저장을 기다리되 한도를 둔다. 설정 폴더나 파일이 응답하지 않아도 창은 닫힌다.
        let flush = self.workspace.update(cx, SqlWorkspace::flush);
        let limit = cx.background_executor().timer(FLUSH_WAIT);
        let stopping = self.stop_backup(cx);
        cx.spawn_in(window, async move |_, cx| {
            stopping.await;
            for wait in waits {
                wait.await;
            }
            first_of(flush, limit).await;
            cx.update(|window, _| window.remove_window()).ok();
        })
        .detach();
    }

    /// 창이 닫힌다. 모든 탭과 닫은 탭에서 쓰는 중인 CSV `.part`를 쓰는 작업을 기다리지 않고 지운다(23-1).
    fn discard_all_exports(&mut self, cx: &mut Context<Self>) {
        self.each_results(cx, |panel, _| panel.discard_all_exports());
        self.discard_left_parts();
    }

    /// 닫은 탭에서 쓰는 중이던 CSV `.part`를 지운다. 다 쓴 것은 이름이 바뀌어 지울 것이 없다.
    fn discard_left_parts(&mut self) {
        for part in self.left_parts.drain(..) {
            let _ = std::fs::remove_file(part);
        }
    }

    /// 파일 동작을 받을 수 있는지. 되살리기가 끝나기 전과 창을 닫는 중에는 받지 않는다.
    fn files_ready(&self, cx: &App) -> bool {
        !self.closing && self.workspace.read(cx).is_settled()
    }

    /// 새 탭을 연다(#61). 지금 글은 그대로 둔다. 새 탭은 고른 탭의 연결을 쓴다(#62).
    fn new_sql(&mut self, _: &NewSql, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_ready(cx) {
            self.workspace.update(cx, |workspace, cx| {
                workspace.new_tab(window, cx);
            });
        }
    }

    /// 열기 창에서 고른 파일을 연다. 새 탭에 열리므로 지금 글을 버리지 않는다(#61).
    fn open_sql(&mut self, _: &OpenSql, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_ready(cx) {
            self.workspace
                .update(cx, |_, cx| SqlWorkspace::prompt_open(window, cx));
        }
    }

    /// `path`를 연다(최근 파일 메뉴, 끌어다 놓기, #81). 이미 열린 파일이면 그 탭을 고른다.
    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_ready(cx) {
            // 열지 못한 까닭도 에디터 위 줄에 보인다.
            self.hide_tool(window, cx);
            self.workspace
                .update(cx, |workspace, cx| workspace.open(path, window, cx));
        }
    }

    fn save_sql(&mut self, _: &SaveSql, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_ready(cx) {
            let tab = self.workspace.read(cx).active_key();
            self.save_then(tab, Rc::new(|_, _, _| {}), window, cx);
        }
    }

    fn save_sql_as(&mut self, _: &SaveSqlAs, _: &mut Window, cx: &mut Context<Self>) {
        if self.files_ready(cx) {
            let tab = self.workspace.read(cx).active_key();
            self.workspace
                .update(cx, |workspace, cx| workspace.save_as(tab, cx))
                .detach();
        }
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.close_shown_tool(window, cx) && self.files_ready(cx) {
            let tab = self.workspace.read(cx).active_key();
            self.close_tab_after_asking(tab, window, cx);
        }
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(1, window, cx);
    }

    fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(-1, window, cx);
    }

    fn step_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_ready(cx) && !self.step_past_tools(step, window, cx) {
            self.workspace.update(cx, |workspace, cx| {
                workspace.activate_next(step, window, cx);
            });
        }
    }

    fn move_tab_right(&mut self, _: &MoveTabRight, _: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.move_active(1, cx));
    }

    fn move_tab_left(&mut self, _: &MoveTabLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.move_active(-1, cx));
    }

    /// `tab`을 닫는다. 사라질 글(바뀐 파일, 비지 않은 `새 SQL`)이 있으면 먼저 묻는다: [저장]은 저장이 끝나면
    /// 닫고, [저장 안 함]은 바로 닫고, [취소]는 그대로 둔다.
    fn close_tab_after_asking(&mut self, tab: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        // 되살리는 동안과 창을 닫는 중에는 받지 않는다(단축키뿐 아니라 탭의 닫기 단추로도 온다).
        if !self.files_ready(cx) || window.has_active_dialog(cx) {
            return;
        }
        let workspace = self.workspace.read(cx);
        if !workspace.asks_before_discard(tab, cx) {
            self.close_tab_checked(tab, window, cx);
            return;
        }
        let name = workspace.name_of(tab).unwrap_or_default();
        let view = cx.entity().downgrade();
        let on_save: OnConfirm = Rc::new(move |window, cx| {
            view.update(cx, |view, cx| {
                let close: AfterSave = Rc::new(move |view, window, cx| {
                    view.close_tab_checked(tab, window, cx);
                });
                view.save_then(tab, close, window, cx);
            })
            .ok();
        });
        let view = cx.entity().downgrade();
        let on_discard: OnConfirm = Rc::new(move |window, cx| {
            view.update(cx, |view, cx| view.close_tab_checked(tab, window, cx))
                .ok();
        });
        open_unsaved_confirm(window, cx, &name, on_save, on_discard);
    }

    /// `tab`이 실행 중인 쓰기나 저장하지 않은 셀 편집을 들고 있으면 버릴지 묻고 닫는다. 연결은 그대로라 트랜잭션은
    /// 묻지 않는다.
    fn close_tab_checked(&mut self, tab: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(work) = self.tab_losing_work(tab, cx) else {
            self.close_tab_now(tab, window, cx);
            return;
        };
        let view = cx.entity().downgrade();
        let close: OnConfirm = Rc::new(move |window, cx| {
            view.update(cx, |view, cx| view.close_tab_now(tab, window, cx))
                .ok();
        });
        open_losing_work_confirm(window, cx, &work, RunningAction::CloseTab, close);
    }

    /// `tab`을 묻지 않고 닫는다. 결과 패널을 버리기 전에 그 탭의 결과가 실행 중이면 취소하고, 열려 있으면 닫기
    /// 규칙으로 닫는다(#63). 셀 편집은 버리고, 저장 중이면 취소한다(#71).
    fn close_tab_now(&mut self, tab: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(results) = self.results_of(tab, cx) {
            let left = results.update(cx, |results, cx| {
                results.discard_edits(cx);
                results.close_open(cx);
                results.discard_export(cx)
            });
            self.left_parts.extend(left);
        }
        self.workspace
            .update(cx, |workspace, cx| workspace.close_tab(tab, window, cx));
    }

    /// 탭 줄: 탭마다 이름(바뀐 파일은 ●)과 닫기 단추, 끝에 새 탭 단추. 탭을 누르면 고르고, 끌어 다른 탭 위에
    /// 놓으면 그 자리로 옮긴다.
    fn render_tab_bar(
        tabs: Vec<TabView>,
        tools: Vec<ToolTabView>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = match tools.iter().position(|tool| tool.shown) {
            Some(tool) => tabs.len() + tool,
            None => tabs.iter().position(|tab| tab.active).unwrap_or(0),
        };
        // 도구 탭은 편집 탭들 다음에 두고 끌어 옮기지 않는다.
        let tools = tools.into_iter().map(|ToolTabView { kind, label, .. }| {
            tab_item().label(label).suffix(
                Button::new(kind.close_id())
                    .ghost()
                    .xsmall()
                    .label("×")
                    .accessibility_label(kind.close_label())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        view.close_tool(kind, window, cx);
                    })),
            )
        });
        let tools: Vec<_> = tools.collect();
        let items = tabs.into_iter().enumerate().map(|(index, tab)| {
            let key = tab.key;
            let dragged = DraggedTab {
                key,
                label: tab.label.clone().into(),
            };
            tab_item()
                .label(tab.label)
                .suffix(
                    Button::new(("tab-close", index))
                        .ghost()
                        .xsmall()
                        .label("×")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            cx.stop_propagation();
                            view.close_tab_after_asking(key, window, cx);
                        })),
                )
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                .on_drop(cx.listener(move |view, dragged: &DraggedTab, _, cx| {
                    let moved = dragged.key;
                    view.workspace
                        .update(cx, |workspace, cx| workspace.move_tab(moved, index, cx));
                }))
        });
        TabBar::new("editor-tabs")
            .selected_index(selected)
            .children(items.chain(tools))
            .suffix(
                Button::new("tab-new")
                    .ghost()
                    .small()
                    .label("+")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.new_sql(&NewSql, window, cx);
                    })),
            )
            .on_click(cx.listener(|view, index: &usize, window, cx| {
                view.go_to_tab(*index, window, cx);
            }))
    }

    /// `tab` 파일을 저장하고, 저장했으면 `then`을 한다. 저장 창을 닫았거나 쓰지 못했으면 멈춘다(이유는 에디터
    /// 위 줄에 보인다). 다른 프로그램이 파일을 바꿨으면 어떻게 할지 묻는다(#118).
    fn save_then(
        &mut self,
        tab: TabKey,
        then: AfterSave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self
            .workspace
            .update(cx, |workspace, cx| workspace.save(tab, cx));
        Self::after_saving(tab, saved, then, window, cx);
    }

    /// 저장 `saved`가 끝나면 `then`을 하거나, 다른 프로그램이 바꾼 파일이면 묻는다.
    fn after_saving(
        tab: TabKey,
        saved: Task<SaveOutcome>,
        then: AfterSave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |view, cx| {
            let outcome = saved.await;
            view.update_in(cx, |view, window, cx| match outcome {
                SaveOutcome::Saved => then(view, window, cx),
                SaveOutcome::ChangedOnDisk(seen) => {
                    view.ask_overwrite(tab, seen, then, window, cx);
                }
                SaveOutcome::NotSaved => {}
            })
            .ok();
        })
        .detach();
    }

    /// 다른 프로그램이 바꾼 `tab` 파일을 어떻게 할지 묻는다(#118). [덮어쓰기]와 [다른 이름으로]는 저장했으면 하던
    /// 일(`then`, 탭이나 창 닫기)을 잇고, [다시 읽기]는 다시 읽은 글을 보게 그 탭을 고르고 멈춘다. 다른 창이 떠 있으면
    /// 겹쳐 묻지 않는다. 저장하지 않았다는 알림이 에디터 위 줄에 남는다.
    fn ask_overwrite(
        &mut self,
        tab: TabKey,
        seen: FileStamp,
        then: AfterSave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing || window.has_active_dialog(cx) {
            return;
        }
        let Some(name) = self.workspace.read(cx).name_of(tab) else {
            return;
        };
        let view = cx.entity().downgrade();
        let reload: OnConfirm = Rc::new(move |window, cx| {
            view.update(cx, |view, cx| {
                view.workspace.update(cx, |workspace, cx| {
                    workspace.activate(tab, window, cx);
                    workspace.reload(tab, window, cx);
                });
            })
            .ok();
        });
        let view = cx.entity().downgrade();
        let next = Rc::clone(&then);
        let save_as: OnConfirm = Rc::new(move |window, cx| {
            view.update(cx, |view, cx| {
                let saved = view
                    .workspace
                    .update(cx, |workspace, cx| workspace.save_as(tab, cx));
                Self::after_saving(tab, saved, Rc::clone(&next), window, cx);
            })
            .ok();
        });
        let view = cx.entity().downgrade();
        let overwrite: OnConfirm = Rc::new(move |window, cx| {
            view.update(cx, |view, cx| {
                let saved = view
                    .workspace
                    .update(cx, |workspace, cx| workspace.overwrite(tab, seen, cx));
                Self::after_saving(tab, saved, Rc::clone(&then), window, cx);
            })
            .ok();
        });
        let choices = OverwriteChoices {
            reload,
            save_as,
            overwrite,
        };
        open_overwrite_confirm(window, cx, &name, choices);
    }

    /// `key` 연결을 버리면(다시 연결, 끊기, 삭제, 창 닫기) 잃는 작업. 실행 중인 쓰기(답을 기다리는 셀 편집 저장
    /// 포함)와 행 옮기기는 취소되고, 커밋하지 않은 트랜잭션은 서버가 롤백한다. 트랜잭션 상태는 이 순간 드라이버가 본 값이다. 그
    /// 연결을 쓰는 탭들의 저장하지 않은 셀 편집도 버린다(#71). 연결이 끊긴 뒤에도 남은 편집이라 세션이 없어도 센다.
    fn losing_work(&self, key: LiveKey, cx: &App) -> Option<LosingWork> {
        let live = self.live(key)?;
        let work = live.session.as_ref().and_then(|session| {
            // 취소하지 않고 받아서 버리는 중인 쓰기도 연결을 버리면 취소된다(22-1).
            let draining = session.draining();
            losing_work(
                session.dialect(),
                session.access(),
                self.running_sql(key, cx)
                    .into_iter()
                    .chain(draining.as_deref())
                    .chain(live.saving.as_ref().map(|saving| saving.first.as_str()))
                    .chain(live.transfer.as_ref().map(|transfer| transfer.sql.as_str())),
                session.transaction(),
            )
        });
        let edits = self
            .results_on(key, cx)
            .iter()
            .map(|results| results.read(cx).edit_count(cx))
            .sum();
        LosingWork::with_edits(work, edits)
    }

    /// 모든 연결의 잃는 작업과 그 연결 이름(창 닫기).
    fn losing_works(&self, cx: &App) -> Vec<(String, LosingWork)> {
        self.lives
            .iter()
            .filter_map(|live| {
                let work = self.losing_work(live.key, cx)?;
                Some((self.live_name(live, cx), work))
            })
            .collect()
    }

    /// `tab`의 결과 패널이 들고 있는 실행 중인 쓰기. 탭을 닫거나 탭의 연결을 바꾸면 취소된다. 연결은 그대로라
    /// 트랜잭션은 넣지 않는다. 다만 그 문장을 취소해 트랜잭션이 실패하면(PostgreSQL) 넣는다(#63 최종 검토). 더 받을 행이
    /// 남은 쓰기 결과는 닫기 규칙이 취소하지 않으므로 넣지 않는다(#63).
    ///
    /// 이 탭이 답을 기다리는 셀 편집 저장도 취소되므로 넣는다(#71). 저장은 저장점이나 저장용 트랜잭션 안에서 하므로
    /// 취소해도 앞서 열린 트랜잭션은 남는다.
    fn tab_running_write(&self, tab: TabKey, cx: &App) -> Option<LosingWork> {
        let key = self.workspace.read(cx).connection_of(tab)?;
        let live = self.live(key)?;
        let session = live.session.as_ref()?;
        let busy = self
            .last_run_results(key, cx)
            .is_some_and(|(last, _)| last.tab == tab)
            .then(|| self.busy_sql(key, cx))
            .flatten();
        let saving = live
            .saving
            .as_ref()
            .filter(|saving| saving.tab == tab)
            .map(|saving| saving.first.as_str());
        let transaction = cancel_loses_transaction(
            session.access(),
            busy,
            session.transaction(),
            busy.is_some_and(|sql| session.cancel_keeps_transaction(sql)),
        );
        losing_work(
            session.dialect(),
            session.access(),
            busy.into_iter().chain(saving),
            transaction.unwrap_or(TransactionStatus::Idle),
        )
    }

    /// `tab`을 닫거나 탭의 연결을 바꾸면 잃는 작업: [`Self::tab_running_write`]와 그 탭의 저장하지 않은 셀
    /// 편집(#71).
    fn tab_losing_work(&self, tab: TabKey, cx: &App) -> Option<LosingWork> {
        let edits = self
            .results_of(tab, cx)
            .map_or(0, |results| results.read(cx).edit_count(cx));
        LosingWork::with_edits(self.tab_running_write(tab, cx), edits)
    }

    /// `key` 연결의 트랜잭션 표시와 지금 DB의 이름(#161)을 드라이버가 본 값에 맞춘다. 세션 이벤트를 받을 때마다 부른다.
    /// 드라이버는 응답을 받으며 칸을 바꾸므로 이벤트가 올 때는 그 문장까지의 상태다. 탭의 연결 선택 상자는 그릴 때마다
    /// 이름을 읽는다.
    /// 구조를 바꾼 트랜잭션이 끝났으면 트리도 새로 읽는다(#172).
    fn sync_session(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        let Some(live) = self.live(key) else {
            return;
        };
        let Some(session) = live.session.as_ref() else {
            return;
        };
        let (status, name) = (session.transaction(), live.shown_name());
        self.panel
            .update(cx, |panel, cx| panel.set_session(key, &name, status, cx));
        self.catch_up_tree(key, cx);
    }

    /// `tab`에서 `source` 안의 `ranges` 문장들을 순서대로 실행한다. 탭이 쓰는 연결로 보내고 결과는 그 탭의 결과
    /// 패널에 온다. 연결이 없으면 먼저 연결하라고 보여 준다.
    pub fn run(
        &mut self,
        tab: TabKey,
        source: String,
        ranges: Vec<Range<usize>>,
        mode: FetchMode,
        cx: &mut Context<Self>,
    ) {
        let text = RunText::new(source, ranges);
        self.run_as(tab, text, mode, RunOrigin::Editor, cx);
    }

    /// [`Self::run`]과 같고, 글이 어디서 왔는지(`origin`)를 마지막 실행과 결과 패널에 남긴다.
    fn run_as(
        &mut self,
        tab: TabKey,
        text: RunText,
        mode: FetchMode,
        origin: RunOrigin,
        cx: &mut Context<Self>,
    ) {
        let Some(results) = self.results_of(tab, cx) else {
            return;
        };
        let statements: Vec<String> = text.statements().map(str::to_owned).collect();
        // 보낼 문장이 없으면 시작하지 않는다. 시작하면 끝을 알릴 문장이 없어 "실행 중"에 머문다(22-7).
        if statements.is_empty() {
            return;
        }
        let key = self.workspace.read(cx).connection_of(tab);
        let Some((key, handle)) =
            key.and_then(|key| Some((key, self.live(key)?.session.as_ref()?.handle())))
        else {
            let name = key.and_then(|key| self.connection_name(key, cx));
            results.update(cx, |results, cx| results.show_not_connected(name, cx));
            return;
        };
        self.runs += 1;
        let run = RunId(self.runs);
        self.close_results_elsewhere(key, tab, cx);
        let before_statement = self
            .shown_transaction(key, cx)
            .unwrap_or(TransactionStatus::Idle);
        // 계획을 보려고 보낸 것은 사용자가 실행한 문장이 아니라 기록하지 않는다.
        if !matches!(origin, RunOrigin::Plan(_))
            && let Some(info) = self.history_info(key, run)
        {
            let ended = self.history.start(key, info, &text);
            self.record_history(ended);
        }
        let recorded = text
            .recorded(statements.len().saturating_sub(1))
            .map(str::to_owned);
        let mut connection = SharedString::default();
        if let Some(live) = self.live_mut(key) {
            connection = live.shown_name().into();
            // 실패하거나 취소할 수도 있지만, 문장의 어디까지 했는지는 알 수 없다.
            if live.settings == SessionSettings::AsConnected
                && !origin.only_estimates()
                && let Some(dialect) = live.session.as_ref().map(Session::dialect)
                && statements.iter().any(|sql| changes_session(sql, dialect))
            {
                live.settings = SessionSettings::Changed;
            }
            live.last_run = Some(LastRun {
                run,
                tab,
                text,
                current: 0,
                before_statement,
                origin: origin.clone(),
            });
        }
        results.update(cx, |results, cx| {
            results.set_run_connection(connection);
            results.run(run, statements, handle, mode, origin, cx);
            results.record_reruns_as(recorded);
        });
    }

    /// DBeaver 가져오기 대화상자를 연다(#74). 목록을 고칠 수 없으면 열지 않는다(패널도 버튼을 꺼 둔다). 가져오면
    /// 알림을 띄우고 가져온 연결이 든 폴더를 펼친다.
    fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if *self.store.read(cx).state() != StoreState::Ready {
            return;
        }
        let drivers = self
            .drivers
            .iter()
            .map(|driver| (driver.id(), driver.target_form()))
            .collect();
        let request = ImportRequest {
            store: self.store.clone(),
            drivers,
            start: self.dbeaver.clone(),
        };
        let panel = self.panel.clone();
        let on_imported: OnImported = Rc::new(move |imported: Imported, window, cx| {
            panel.update(cx, |panel, cx| {
                for folder in &imported.folders {
                    panel.reveal_folder(*folder, cx);
                }
            });
            let text = imported_text(imported.count);
            push_note(NotificationType::Success, "import-done", text, window, cx);
        });
        open_import_dialog(window, cx, request, on_imported);
    }

    /// 연결을 복제한다(#85). 끝나면 새 행을 고르고, 옮기지 못한 비밀값이나 실패를 알린다.
    fn duplicate_saved(&mut self, id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        let done = self.store.update(cx, |store, cx| store.duplicate(id, cx));
        let panel = self.panel.downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let done = done.await;
            cx.update(|window, cx| match done {
                Ok(Duplicated { id, missed }) => {
                    panel
                        .update(cx, |panel, cx| panel.reveal_connection(id, cx))
                        .ok();
                    if !missed.is_empty() {
                        let text = missed_secrets_text(&missed);
                        push_note(
                            NotificationType::Warning,
                            "duplicate-missed",
                            text,
                            window,
                            cx,
                        );
                    }
                }
                Err(text) => {
                    push_note(
                        NotificationType::Error,
                        "duplicate-failed",
                        text,
                        window,
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// 새 연결(`id`가 `None`)이나 연결 편집 대화상자를 연다. 새 연결은 `folder`에 두고 그 폴더를 펼친다(#73).
    /// 편집하는 연결은 있던 폴더에 그대로 둔다.
    fn open_editor(
        &mut self,
        id: Option<ConnectionId>,
        folder: Option<FolderId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.read(cx);
        let profile = id.and_then(|id| store.profile(id).cloned());
        if id.is_some() && profile.is_none() {
            return;
        }
        let keychain_supported = store.keychain_supported();
        // 새 연결은 DB 칸에서 고른 드라이버로 만든다. 처음 값은 목록의 첫 드라이버다.
        if profile.is_none() && self.drivers.is_empty() {
            return;
        }
        let id = profile
            .as_ref()
            .map_or_else(|| store.new_id(), |profile| profile.id);
        let tools = FormTools {
            engines: self.drivers.clone(),
            store: self.store.clone(),
            tunnels: Arc::clone(&self.tunnels),
            home: self.home.clone(),
        };
        let form = cx
            .new(|cx| ConnectionForm::new(profile.as_ref(), tools, keychain_supported, window, cx));
        self.dialog_form = Some(form.downgrade());
        let store = self.store.clone();
        let panel = self.panel.downgrade();
        open_connection_dialog(
            window,
            cx,
            &form,
            id,
            Rc::new(move |profile, secrets, cx| {
                store.update(cx, |store, cx| {
                    store.upsert_in(profile, folder, secrets, cx);
                });
                if let Some(folder) = folder {
                    panel
                        .update(cx, |panel, cx| panel.reveal_folder(folder, cx))
                        .ok();
                }
            }),
        );
    }

    /// 삭제를 확인받고 지운다. 열린 항목이면 먼저 그 연결을 끊는다(실행 중이면 취소한다).
    fn confirm_delete(&mut self, id: ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.store.read(cx).profile(id).map(|p| p.name.clone()) else {
            return;
        };
        let losing = LosingWork::merge(
            self.losing_works_on(LiveKey::Saved(id), cx)
                .into_iter()
                .map(|(_, work)| work),
        );
        let view = cx.entity().downgrade();
        open_delete_confirm(
            window,
            cx,
            &name,
            losing.as_ref(),
            Rc::new(move |_, cx| {
                view.update(cx, |view, cx| view.delete_saved(id, cx)).ok();
            }),
        );
    }

    fn delete_saved(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        self.disconnect(LiveKey::Saved(id), cx);
        self.store.update(cx, |store, cx| store.remove(id, cx));
    }

    /// 연결을 끊을지 확인받고 끊는다(#62). 저장된 연결이면 거기서 연 다른 DB도 함께 끊는다(#161). 잃는 작업(그 연결들의
    /// 실행 중인 쓰기, 커밋하지 않은 트랜잭션)이 없으면 묻지 않는다. 그 연결을 쓰던 탭은 연결이 없어진다.
    fn confirm_disconnect(&mut self, key: LiveKey, window: &mut Window, cx: &mut Context<Self>) {
        let closing = self.live_keys_of(key);
        if closing.is_empty() {
            return;
        }
        let works = self.losing_works_on(key, cx);
        if works.is_empty() {
            self.disconnect(key, cx);
            return;
        }
        let view = cx.entity().downgrade();
        open_losing_works_confirm(
            window,
            cx,
            &works,
            // 함께 끊는 DB가 여럿이면 어느 DB에서 잃는지 이름을 보인다.
            closing.len() > 1,
            RunningAction::Disconnect,
            Rc::new(move |_, cx| {
                view.update(cx, |view, cx| view.disconnect(key, cx)).ok();
            }),
        );
    }

    /// `key`를 끊을 때 함께 끊는 열린 연결: 자신과, 저장된 연결이면 거기서 연 다른 DB들(#161).
    fn live_keys_of(&self, key: LiveKey) -> Vec<LiveKey> {
        self.lives
            .iter()
            .map(|live| live.key)
            .filter(|live| closes_with(key, *live))
            .collect()
    }

    /// `key`를 끊으면 잃는 작업과 그 연결 이름([`Self::live_keys_of`]).
    fn losing_works_on(&self, key: LiveKey, cx: &App) -> Vec<(String, LosingWork)> {
        self.lives
            .iter()
            .filter(|live| closes_with(key, live.key))
            .filter_map(|live| Some((self.live_name(live, cx), self.losing_work(live.key, cx)?)))
            .collect()
    }

    /// `key`와 함께 끊을 연결을 모두 끊는다([`Self::remove_live`]). 아직 열리지 않은 것도 넣는다: 되살린 탭이 가리키는
    /// DB(#123)와, 비밀값을 읽느라 기다리는 연결 요청의 DB.
    fn disconnect(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        let mut closing = self.live_keys_of(key);
        closing.extend(self.workspace.read(cx).connections().flatten());
        closing.extend(self.pending.keys());
        closing.retain(|other| closes_with(key, *other));
        self.remove_live(key, cx);
        for other in closing {
            self.remove_live(other, cx);
        }
    }

    /// 저장된 연결이나 그 서버의 다른 DB(#161)로 연결한다(연결 버튼, 행 두 번 누르기). 고른 탭이 그 연결을 쓰게 한다.
    /// - 다른 탭이 쓰는 열린 연결이면 다시 연결하지 않고 고른 탭만 붙인다([`connect_plan`]).
    /// - 아니면 연결을 맺는다. 고른 탭이 이미 쓰는 연결이면 다시 연결한다.
    ///
    /// 잃는 작업이 있으면 비밀값을 얻기 전에 받아들일지 묻는다: 다시 연결이면 그 연결의 실행 중인 쓰기와 커밋하지
    /// 않은 트랜잭션, 탭의 연결을 바꾸면 그 탭이 들고 있는 실행 중인 쓰기(다른 연결은 그대로라 트랜잭션은 남는다).
    fn connect_saved(&mut self, key: LiveKey, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.workspace.read(cx).active_key();
        let tab_uses = self.workspace.read(cx).connection_of(tab) == Some(key);
        let losing = if tab_uses {
            self.losing_work(key, cx)
        } else {
            self.tab_losing_work(tab, cx)
        };
        // 할 일은 확인 창을 지난 뒤의 상태로 정한다. 창이 떠 있는 사이 그 연결이 끊겼거나(다시 맺어야 한다) 기다리던
        // 요청이 그 연결을 열었을 수 있다(탭만 붙이면 된다).
        let proceed = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let tab_uses = view.workspace.read(cx).connection_of(tab) == Some(key);
            let open = view.live(key).is_some_and(LiveConnection::is_open);
            match connect_plan(open, tab_uses) {
                ConnectPlan::Attach => view.attach_tab(tab, Some(key), window, cx),
                ConnectPlan::Connect => view.connect_saved_now(key, tab, window, cx),
            }
        };
        let Some(work) = losing else {
            proceed(self, window, cx);
            return;
        };
        let view = cx.entity().downgrade();
        open_losing_work_confirm(
            window,
            cx,
            &work,
            RunningAction::Connect,
            Rc::new(move |window, cx| {
                view.update(cx, |view, cx| proceed(view, window, cx)).ok();
            }),
        );
    }

    /// 탭 연결 선택 상자에서 `tab`의 연결을 `key`로 바꾼다(#62). 그 탭이 실행 중인 쓰기를 들고 있으면 취소할지
    /// 먼저 묻는다.
    fn choose_tab_connection(
        &mut self,
        tab: TabKey,
        key: Option<LiveKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.read(cx).connection_of(tab) == key {
            return;
        }
        let Some(work) = self.tab_losing_work(tab, cx) else {
            self.attach_tab(tab, key, window, cx);
            return;
        };
        let view = cx.entity().downgrade();
        open_losing_work_confirm(
            window,
            cx,
            &work,
            RunningAction::Connect,
            Rc::new(move |window, cx| {
                view.update(cx, |view, cx| view.attach_tab(tab, key, window, cx))
                    .ok();
            }),
        );
    }

    /// `tab`이 `key` 연결을 쓰게 한다. 탭의 결과 패널은 이전 연결의 것이므로 비운다(실행 중이면 취소한다).
    fn attach_tab(
        &mut self,
        tab: TabKey,
        key: Option<LiveKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = {
            let workspace = self.workspace.read(cx);
            if workspace.name_of(tab).is_none() {
                return;
            }
            workspace.connection_of(tab)
        };
        if current == key {
            return;
        }
        let previous = current
            .and_then(|current| self.connection_name(current, cx))
            .unwrap_or_default();
        if let Some(results) = self.results_of(tab, cx) {
            results.update(cx, |results, cx| results.switch_connection(&previous, cx));
        }
        self.workspace.update(cx, |workspace, cx| {
            workspace.set_connection(tab, key, window, cx);
        });
    }

    /// `key`에 연결할 때 쓸 저장된 설정. 서버의 다른 DB면 DB 이름만 바꾼다(#161). 지운 연결이거나 목록을 읽지 못했으면 없다.
    fn profile_of(&self, key: LiveKey, cx: &App) -> Option<ConnectionProfile> {
        let profile = self.store.read(cx).profile(key.saved()?)?.clone();
        Some(match key.database() {
            Some(database) => profile.with_database(&database.name()),
            None => profile,
        })
    }

    /// `profile`에 쓸 드라이버. 패널이 연결 버튼을 끄는 경우(없는 드라이버, 모양이 다른 연결 설정)와 같은 판단이다.
    fn driver_of(&self, profile: &ConnectionProfile) -> Option<&Arc<dyn Driver>> {
        self.drivers
            .iter()
            .find(|driver| driver.id() == profile.driver)
            .filter(|driver| driver.target_form().kind() == profile.target.kind())
    }

    /// 저장된 연결로 연결을 맺는다. 비밀값을 모두 얻은 뒤에 그 연결의 지금 세션을 닫는다. 연결을 시작하면
    /// `tab`이 그 연결을 쓴다.
    fn connect_saved_now(
        &mut self,
        key: LiveKey,
        tab: TabKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connect: OnPrepared = Rc::new(move |view, prepared, window, cx| {
            let (request, blocked) = match prepared {
                Prepared::Ready(request) => (request, None),
                Prepared::BadPath(request, reason) => (request, Some(reason)),
                Prepared::DialogOpen(request) => {
                    (request, Some(PROMPT_BLOCKED_TEXT.get().to_owned()))
                }
            };
            let request = request.for_tab(Some(tab));
            match blocked {
                None => view.start_connect(request, window, cx),
                Some(reason) => view.request_blocked(&request, &reason, window, cx),
            }
        });
        self.prepare_request(Waiting::Connect(key), connect, window, cx);
    }

    /// 저장된 연결의 설정과 비밀값을 모아 `then`에 넘긴다. 비밀값은 키체인에서 읽고, 없는 것은 묻는다. 묻는 창에서 취소하면
    /// `then`을 부르지 않는다. 저장된 연결이나 드라이버가 없으면 아무것도 하지 않는다.
    fn prepare_request(
        &mut self,
        waiting: Waiting,
        then: OnPrepared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = waiting.key();
        let Some(profile) = self.profile_of(key, cx) else {
            return;
        };
        let Some(driver) = self.driver_of(&profile).cloned() else {
            return;
        };
        // 앞서 기다리던 같은 요청이 있으면 버린다. 나중에 누른 요청만 한다.
        self.set_waiting(waiting, None);
        // 경로의 `~`를 풀고, 손으로 고친 상대 CA·키 경로는 비밀값을 읽거나 SSH에 로그인하기 전에 거절한다(#72).
        let profile = match profile.with_home(self.home.as_deref()) {
            Ok(resolved) => resolved,
            Err(err) => {
                let request = ConnectRequest::saved(key, &profile, driver, &Secrets::default());
                then(
                    self,
                    Prepared::BadPath(request, err.to_string()),
                    window,
                    cx,
                );
                return;
            }
        };
        let stored_in = |storage| {
            (profile.secret_kinds().into_iter())
                .filter(|kind| profile.secret_storage(*kind) == Some(storage))
                .collect::<Vec<_>>()
        };
        let asked = stored_in(PasswordStorage::Ask)
            .into_iter()
            .map(|kind| MissingSecret::new(kind, &profile, None))
            .collect();
        let kept = stored_in(PasswordStorage::Keychain);
        if kept.is_empty() {
            let secrets = (Secrets::default(), asked);
            self.request_or_ask(waiting, (profile, driver), secrets, then, window, cx);
            return;
        }
        let read = self.store.read(cx).read_secrets(profile.id, kept);
        let job = cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |view, window, cx| {
                view.set_waiting(waiting, None);
                let mut found = Secrets::default();
                let mut missing: Vec<MissingSecret> = asked;
                for (kind, result) in read {
                    match result {
                        Ok(Some(secret)) => found.set(kind, secret),
                        Ok(None) => missing.push(MissingSecret::new(kind, &profile, None)),
                        Err(err) => {
                            let reason = tr_format!(
                                "키체인에서 {}를 읽지 못했습니다: {err}",
                                "Could not read the {} from the keychain: {err}",
                                kind.label()
                            );
                            missing.push(MissingSecret::new(kind, &profile, Some(reason)));
                        }
                    }
                }
                let secrets = (found, missing);
                view.request_or_ask(waiting, (profile, driver), secrets, then, window, cx);
            })
            .ok();
        });
        self.set_waiting(waiting, Some(job));
    }

    /// `waiting`의 비밀값을 얻는 작업을 바꾼다. 앞의 것은 버려서 멈춘다.
    fn set_waiting(&mut self, waiting: Waiting, job: Option<Task<()>>) {
        match (waiting, job) {
            (Waiting::Connect(key), Some(job)) => {
                self.pending.insert(key, job);
            }
            (Waiting::Connect(key), None) => {
                self.pending.remove(&key);
            }
            (Waiting::Backup(_), job) => self.backups.preparing = job,
        }
    }

    /// 비밀값이 모두 있으면 바로 `then`에 넘기고, 없는 것이 있으면 한 대화상자에서 묻는다. 연결을 누르면 그 값으로
    /// 넘기고, 취소하면 지금 연결을 그대로 둔다. 묻는 동안 연결 상태는 바꾸지 않는다(아직 연결을 시도하지
    /// 않았다). `found`는 얻은 비밀값, `missing`은 없는 비밀값이다.
    fn request_or_ask(
        &mut self,
        waiting: Waiting,
        (profile, driver): (ConnectionProfile, Arc<dyn Driver>),
        (found, mut missing): (Secrets, Vec<MissingSecret>),
        then: OnPrepared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = waiting.key();
        if missing.is_empty() {
            let request = ConnectRequest::saved(key, &profile, driver, &found);
            then(self, Prepared::Ready(request), window, cx);
            return;
        }
        // 비밀값을 얻는 사이 다른 대화상자(연결 편집 등)가 떴으면 그 위에 묻는 창을 띄우지 않는다(18-14).
        if window.has_active_dialog(cx) {
            let request = ConnectRequest::saved(key, &profile, driver, &found);
            then(self, Prepared::DialogOpen(request), window, cx);
            return;
        }
        let order = profile.secret_kinds();
        missing.sort_by_key(|missing| order.iter().position(|kind| *kind == missing.kind));
        let name = ConnectLabel::of(key, &profile).shown(None);
        let prompt = cx.new(|cx| SecretPrompt::new((name, waiting.note()), missing, window, cx));
        self.prompt = Some(prompt.downgrade());
        let view = cx.entity().downgrade();
        open_secret_prompt(
            window,
            cx,
            &prompt,
            Rc::new(move |typed, window, cx| {
                let secrets = found.clone().merged(typed);
                let request = ConnectRequest::saved(key, &profile, Arc::clone(&driver), &secrets);
                view.update(cx, |view, cx| {
                    then(view, Prepared::Ready(request), window, cx);
                })
                .ok();
            }),
        );
    }

    /// `request.key` 연결을 새로 맺는다. 그 연결의 지금 세션은 버린다(실행 중이면 세션이 먼저 취소한다). 그
    /// 연결을 쓰던 탭의 결과는 새 연결의 것으로 보이지 않게 비운다. 연결에 실패해도 비운 채다. `request.tab`은
    /// 이 연결을 쓰게 된다. 다른 연결은 그대로다(#62).
    fn start_connect(
        &mut self,
        request: ConnectRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = request.key;
        // 세션을 버리기 전에 비운다. 버린 뒤에는 끊은 실행도 "취소됨"이 되어 알릴 것을 가릴 수 없다.
        let previous = self
            .live(key)
            .map_or_else(String::new, LiveConnection::shown_name);
        for results in self.results_on(key, cx) {
            results.update(cx, |results, cx| {
                results.clear_for_new_connection(&previous, cx);
            });
        }
        self.drop_session(key, cx);
        self.connects += 1;
        let generation = self.connects;
        match self.live_mut(key) {
            Some(live) => {
                live.label = request.label.clone();
                live.generation = generation;
                live.last_run = None;
            }
            None => self
                .lives
                .push(LiveConnection::new(key, request.label.clone(), generation)),
        }
        let status = ConnectionStatus::Connecting {
            name: request.label.shown(None),
        };
        self.panel
            .update(cx, |panel, cx| panel.set_status(key, status, cx));
        if let Some(tab) = request.tab {
            self.attach_tab(tab, Some(key), window, cx);
        }
        self.sync_tabs(cx);
        let tunnel = request.tunnel.clone().map(|config| TunnelRequest {
            opener: Arc::clone(&self.tunnels),
            config,
        });
        diagnostics::record(Event::Connecting {
            connection: generation,
            driver: request.driver.id(),
            via: match request.path() {
                ConnectPath::Direct => Via::Direct,
                ConnectPath::Proxy => Via::Proxy,
                ConnectPath::Ssh => Via::SshTunnel,
            },
        });
        let connecting = cx.spawn_in(window, async move |this, cx| {
            let started = Instant::now();
            let result = session::open(
                Arc::clone(&request.driver),
                request.config.clone(),
                tunnel,
                SessionOptions::default(),
            )
            .await;
            diagnostics::record(connect_event(generation, &result, started.elapsed()));
            this.update_in(cx, |view, window, cx| {
                view.on_connected(generation, result, request, window, cx);
            })
            .ok();
        });
        if let Some(live) = self.live_mut(key) {
            live.connecting = Some(connecting);
        }
    }

    /// 처음 보는 SSH 서버다. 지문을 보이고 묻는다. 믿겠다고 하면 호스트 키를 저장하고 같은 비밀값으로 다시
    /// 연결한다. 취소하면 아무것도 저장하지 않는다.
    fn ask_host_key(
        key: HostKey,
        request: ConnectRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().downgrade();
        let shown = key.clone();
        open_host_key_confirm(
            window,
            cx,
            &shown,
            Rc::new(move |window, cx| {
                let (key, request) = (key.clone(), request.clone());
                view.update(cx, |view, cx| {
                    view.trust_and_connect(key, request, window, cx);
                })
                .ok();
            }),
        );
    }

    fn trust_and_connect(
        &mut self,
        key: HostKey,
        request: ConnectRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self.store.read(cx).trust_host(key);
        let live = request.key;
        let job = cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            this.update_in(cx, |view, window, cx| {
                view.pending.remove(&live);
                match saved {
                    Ok(()) => view.start_connect(request, window, cx),
                    // 저장하지 못한 키로 연결하면 다음에 바뀐 것을 알 수 없다.
                    Err(message) => {
                        view.lose_session(request.key, ConnectionStatus::Failed { message }, cx);
                    }
                }
            })
            .ok();
        });
        self.pending.insert(live, job);
    }

    /// 연결 시도가 끝났다. 그사이 그 연결을 다시 맺기 시작했거나 끊었으면(`generation`이 다르다) 결과를
    /// 버린다(세션을 버리면 연결을 닫는다).
    fn on_connected(
        &mut self,
        generation: u64,
        result: Result<Opened, ConnectError>,
        request: ConnectRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = request.key;
        let Some(live) = self
            .live_mut(key)
            .filter(|live| live.generation == generation)
        else {
            return;
        };
        live.connecting = None;
        let unknown_host = match &result {
            Err(ConnectError::Ssh(SshFailure::UnknownHostKey(host))) => Some(HostKey::clone(host)),
            _ => None,
        };
        // 연결하는 사이 다른 대화상자가 떴으면 그 위에 호스트 키 창을 띄우지 않고 실패로 둔다(29-5).
        let blocked = unknown_host.is_some() && window.has_active_dialog(cx);
        let (status, catalog) = match result {
            Ok(Opened {
                session,
                mut events,
                catalog,
            }) => {
                let (transport, access) = (session.transport(), session.access());
                let (dialect, commit) = (session.dialect(), session.commit_mode());
                let name = request.label.shown(session.database().as_deref());
                let folder = match key {
                    LiveKey::Saved(_) => DatabaseFolder::Shown,
                    LiveKey::Database(..) | LiveKey::Probe(_) => DatabaseFolder::Hidden,
                };
                let model = cx.new(|cx| CatalogModel::new(catalog, dialect, folder, cx));
                live.settings = SessionSettings::AsConnected;
                live.catalog_database = session.database();
                live.session = Some(session);
                live.catalog = Some(model.clone());
                live.events = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Some(event) = events.recv().await {
                        if this
                            .update_in(cx, |view, window, cx| {
                                view.on_session_event(key, event, window, cx);
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    // 세션 작업이 끝나 이벤트 채널이 닫혔다. 화면이 세션을 버렸으면 이 작업도 이미 멈췄다.
                    this.update(cx, |view, cx| view.on_session_ended(key, generation, cx))
                        .ok();
                }));
                let status = ConnectionStatus::Connected {
                    name,
                    transport,
                    access,
                    tag: request.label.tag,
                    path: request.path(),
                    transaction: TransactionStatus::Idle,
                    commit,
                };
                (status, Some(model))
            }
            Err(_) if blocked => (
                ConnectionStatus::Failed {
                    message: HOST_KEY_BLOCKED_TEXT.get().to_owned(),
                },
                None,
            ),
            Err(err) => (
                ConnectionStatus::Failed {
                    message: connect_error_text(&err),
                },
                None,
            ),
        };
        let connected = catalog.is_some();
        let failure = match &status {
            ConnectionStatus::Failed { message } => Some(message.clone()),
            _ => None,
        };
        if let Some(catalog) = &catalog {
            self.workspace.update(cx, |workspace, cx| {
                workspace.set_catalog(key, catalog, window, cx);
            });
        }
        self.panel.update(cx, |panel, cx| {
            panel.set_status(key, status, cx);
            panel.set_catalog(key, catalog, cx);
        });
        if connected
            && key == LiveKey::Probe(0)
            && let (Some(tab), Some((sql, mode))) = (request.tab, self.probe_query.take())
        {
            // 측정 쿼리는 나누지 않고 한 문장으로 보낸다.
            let whole = std::iter::once(0..sql.len()).collect();
            self.run(tab, sql, whole, mode, cx);
        }
        if let Some(host) = unknown_host.filter(|_| !blocked) {
            Self::ask_host_key(host, request, window, cx);
        } else if let Some(task) = request.task {
            self.connected_for_task(key, &task, failure, window, cx);
        }
    }

    /// 묻는 창을 띄울 수 없어(다른 대화상자가 떠 있다) 연결 요청을 멈췄다(18-14). 그 연결이 열려 있으면(다시
    /// 연결 요청) 세션은 그대로 두고 요청한 탭의 알림 줄에 알린다. 아니면 그 연결을 `message`로 실패시키고 요청한
    /// 탭이 그 연결을 쓰게 해 아래 상태 줄에 보인다.
    fn request_blocked(
        &mut self,
        request: &ConnectRequest,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = request.key;
        if self.live(key).is_some_and(LiveConnection::is_open) {
            if let Some(results) = request.tab.and_then(|tab| self.results_of(tab, cx)) {
                let message = message.to_owned();
                results.update(cx, |results, cx| results.set_problem(message, cx));
            }
            return;
        }
        if self.live(key).is_none() {
            self.connects += 1;
            self.lives.push(LiveConnection::new(
                key,
                request.label.clone(),
                self.connects,
            ));
        }
        let status = ConnectionStatus::Failed {
            message: message.to_owned(),
        };
        self.panel
            .update(cx, |panel, cx| panel.set_status(key, status, cx));
        if let Some(tab) = request.tab {
            self.attach_tab(tab, Some(key), window, cx);
        }
        self.sync_tabs(cx);
    }

    /// 메시지를 그 실행을 시작한 결과 패널에 준다(#155). 셀 편집 저장의 메시지도 그 패널이 받는다. 그 뒤에 다른 실행을
    /// 시작했으면 버린다.
    fn show_messages(&self, run: RunId, messages: MessageTail, cx: &mut Context<Self>) {
        let panel = self
            .workspace
            .read(cx)
            .open_results()
            .map(|(_, results)| results)
            .find(|results| results.read(cx).started_run(run))
            .cloned();
        if let Some(results) = panel {
            results.update(cx, |results, cx| results.add_messages(messages, cx));
        }
    }

    fn on_session_event(
        &mut self,
        key: LiveKey,
        event: SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connection = self.live(key).map_or(0, |live| live.generation);
        if let Some(event) = self.run_log.on_event(connection, &event) {
            diagnostics::record(event);
        }
        let entries = self.history.on_event(key, &event, now_ms());
        self.record_history(entries);
        // 취소 요청의 보고는 실행이 끝난 뒤에도 온다. 그 실행을 시작한 결과 패널이 다른 실행을 하지 않았으면 알림
        // 줄에 더한다(#75, 22-14).
        if let SessionEvent::CancelNotice { run, report } = &event {
            let text = cancel_report_text(report);
            let panels: Vec<Entity<ResultPanel>> = self
                .workspace
                .read(cx)
                .open_results()
                .map(|(_, results)| results.clone())
                .collect();
            for results in panels {
                if results.update(cx, |results, cx| results.add_run_notice(*run, &text, cx)) {
                    break;
                }
            }
            return;
        }
        if let SessionEvent::Messages { run, messages } = event {
            self.show_messages(run, messages, cx);
            return;
        }
        if self.answer_command(key, &event, window, cx) {
            return;
        }
        if let (
            SessionEvent::Statement {
                run,
                index,
                transaction,
                ..
            },
            Some(last),
        ) = (
            &event,
            self.live_mut(key).and_then(|live| live.last_run.as_mut()),
        ) && last.run == *run
        {
            last.current = *index;
            last.before_statement = *transaction;
        }
        let lost = matches!(
            &event,
            SessionEvent::Failed {
                error: QueryError::ConnectionLost(_),
                ..
            }
        );
        // 에러를 먼저 보이고 세션을 버린다. 반대로 하면 실행이 취소됨으로 끝나 에러가 묻힌다. 이벤트는 그 실행을
        // 들고 있는 탭의 결과 패널로 간다(실행 번호는 연결이 달라도 겹치지 않는다). 그 탭이 닫혔거나 그 실행을 놓았으면
        // 버린다. 서버 에러 위치로 커서를 옮기는 것도 그 실행을 든 결과 패널이 있을 때만이다(탭이 다른 연결로 옮겨
        // 갔으면 그 탭의 글은 이 실행의 글이 아니다).
        let run = event.run();
        let target = self
            .workspace
            .read(cx)
            .open_results()
            .find(|(_, results)| results.read(cx).state(cx).active_run() == Some(run))
            .map(|(_, results)| results.clone());
        if let Some(results) = target {
            if let SessionEvent::Failed {
                run,
                error: QueryError::Server(server),
            } = &event
            {
                self.move_cursor_to_error(key, *run, server.position, window, cx);
            }
            let cancelled = matches!(
                &event,
                SessionEvent::Failed {
                    error: QueryError::Cancelled,
                    ..
                }
            );
            results.update(cx, |results, cx| results.handle_event(event, window, cx));
            // 취소로 끝난 실행이 트랜잭션 전체를 되돌렸으면 알린다(28-1). 트랜잭션 안에 있던 앞의 변경도 사라졌다.
            let live = self.live(key);
            let before = live
                .and_then(|live| live.last_run.as_ref())
                .filter(|last| last.run == run)
                .map(|last| last.before_statement);
            let after = live
                .and_then(|live| live.session.as_ref())
                .map(Session::transaction);
            if cancelled
                && before.is_some_and(|before| before != TransactionStatus::Idle)
                && after == Some(TransactionStatus::Idle)
            {
                results.update(cx, |results, cx| {
                    results.set_problem(CANCEL_ROLLED_BACK_TEXT.get(), cx);
                });
            }
        }
        self.sync_session(key, cx);
        if lost {
            self.lose_session(key, ConnectionStatus::Disconnected, cx);
        }
    }

    /// 실행 기록 창을 연다(#64). 기록은 `dadb-io` 스레드에서 읽고, 창을 닫으면 버린다. 다른 대화상자가 떠 있거나 설정
    /// 폴더가 없으면 열지 않는다.
    fn open_history(&mut self, _: &OpenHistory, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(writer) = &self.history_writer else {
            return;
        };
        let loading = writer.load();
        // 대화상자는 닫힌 뒤 열 때 포커스가 있던 곳으로 돌려준다(GPUI Kit). 단추로 열어도 에디터로 돌아가게 먼저 에디터에
        // 포커스를 준다. 에디터에 넣은 뒤 바로 Ctrl+Enter로 실행할 수 있다.
        self.focus_work(window, cx);
        let view = cx.new(|cx| HistoryView::new(window, cx));
        let events = cx.subscribe_in(&view, window, Self::on_history_event);
        self.history_view = Some((view.downgrade(), events));
        let target = view.downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let loaded = match loading.await {
                Some(Ok(loaded)) => Ok((loaded.entries, loaded.enabled)),
                Some(Err(err)) => Err(err.to_string()),
                None => Err(tr!("기록 작업이 멈췄습니다", "The history task stopped").to_owned()),
            };
            target
                .update_in(cx, |view, window, cx| {
                    view.set_loaded(loaded, now_ms(), window, cx);
                })
                .ok();
        })
        .detach();
        let main = cx.entity().downgrade();
        open_dialog(window, cx, move |dialog, _, cx| {
            let (insert_view, main) = (view.clone(), main.clone());
            dialog
                .title(tr!("실행 기록", "History"))
                .w(px(900.))
                .child(view.clone())
                .footer(history_footer(&view, cx))
                .on_ok(move |_, window, cx| {
                    let Some(sql) = insert_view.read(cx).selected_sql() else {
                        return false;
                    };
                    main.update(cx, |main, cx| main.insert_history(&sql, window, cx))
                        .is_ok()
                })
        });
    }

    /// 설정 창을 연다(#84). 다른 대화상자가 떠 있으면 열지 않는다. 창은 지금 설정과 파일 상태로 연다.
    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        // 닫힌 뒤 포커스가 에디터로 돌아가게 한다(기록 창과 같다).
        self.focus_work(window, cx);
        let current = AppSettings::get(cx);
        let form = cx.new(|cx| SettingsForm::new(current.settings, current.file, window, cx));
        self.settings_form = Some(form.downgrade());
        let main = cx.entity().downgrade();
        let on_save: OnSave = Rc::new(move |settings, window, cx| {
            main.update(cx, |main, cx| main.save_settings(settings, window, cx))
                .ok();
        });
        open_settings_dialog(window, cx, &form, on_save);
    }

    /// 내보내기 창에서 고른 것을 설정에 남긴다(#123). 같은 것을 다시 고르면 쓰지 않는다. 설정 파일을 아직 읽지 않았으면
    /// 남기지 않는다. 파일의 다른 설정을 처음 값으로 덮기 때문이다. 파일에 쓰지 못해도 이 실행에는 쓴다.
    fn keep_export(&mut self, export: ExportSettings, cx: &mut Context<Self>) {
        let AppSettings { settings, file, .. } = AppSettings::get(cx);
        if settings.export == export || file == SettingsFile::Unread {
            return;
        }
        let settings = Settings { export, ..settings };
        save_settings(self.settings_store.as_ref(), settings, cx).detach();
    }

    /// 글자 크기를 바꾸고 설정에 남긴다(#189). 설정 파일을 아직 읽지 않았으면 하지 않는다([`Self::keep_export`]와 같은
    /// 까닭).
    fn zoom(&mut self, target: Zoomed, zoom: Zoom, cx: &mut Context<Self>) {
        let AppSettings {
            mut settings, file, ..
        } = AppSettings::get(cx);
        let font = fonts::font_of_mut(&mut settings.display, target);
        let size = fonts::zoomed(font.size, target, zoom);
        if font.size == size || file == SettingsFile::Unread {
            return;
        }
        font.size = size;
        save_settings(self.settings_store.as_ref(), settings, cx).detach();
    }

    /// 글자 크기 단축키를 받는다. 에디터와 결과 표가 저마다의 액션을 보낸다.
    fn with_zoom_actions(root: Div, cx: &mut Context<Self>) -> Div {
        use Zoom::{Larger, Reset, Smaller};
        use Zoomed::{Editor, Results};
        use fonts::{
            EnlargeEditor, EnlargeResults, ResetEditorSize, ResetResultsSize, ShrinkEditor,
            ShrinkResults,
        };
        root.on_action(cx.listener(|view, _: &EnlargeEditor, _, cx| view.zoom(Editor, Larger, cx)))
            .on_action(cx.listener(|view, _: &ShrinkEditor, _, cx| view.zoom(Editor, Smaller, cx)))
            .on_action(cx.listener(|view, _: &ResetEditorSize, _, cx| view.zoom(Editor, Reset, cx)))
            .on_action(
                cx.listener(|view, _: &EnlargeResults, _, cx| view.zoom(Results, Larger, cx)),
            )
            .on_action(
                cx.listener(|view, _: &ShrinkResults, _, cx| view.zoom(Results, Smaller, cx)),
            )
            .on_action(
                cx.listener(|view, _: &ResetResultsSize, _, cx| view.zoom(Results, Reset, cx)),
            )
    }

    /// 설정 창의 [저장]. 설정은 바로 모든 에디터에 쓰고, 파일은 `dadb-io`에서 쓴다. 끝나면 창을 닫는다. 쓰지 못했으면
    /// 창에 알리고 열어 둔다(다시 저장할 수 있다). 창을 연 뒤 파일이 쓰면 안 되는 파일이 되었으면(더 새 앱이 씀) 그
    /// 안내를 보이고 열어 둔다.
    fn save_settings(
        &mut self,
        mut settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 창에 없는 설정은 지금 값을 지킨다.
        let current = AppSettings::get(cx).settings;
        settings.export = current.export;
        settings.tool_folders = current.tool_folders;
        let saving = save_settings(self.settings_store.as_ref(), settings, cx);
        let form = self.settings_form.clone();
        cx.spawn_in(window, async move |_, cx| {
            let saved = saving.await;
            cx.update(|window, cx| {
                // 그사이 창을 닫았으면(Esc) 할 일이 없다. 설정은 이미 썼다.
                let Some(form) = form.and_then(|form| form.upgrade()) else {
                    return;
                };
                match saved {
                    Saved::Failed(reason) => {
                        form.update(cx, |form, cx| form.save_failed(&reason, cx));
                    }
                    Saved::Kept(problem) if form.read(cx).file() != SettingsFile::Kept(problem) => {
                        form.update(cx, |form, cx| form.save_kept(problem, cx));
                    }
                    Saved::Written | Saved::Kept(_) | Saved::Unavailable => {
                        window.close_dialog(cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// 기록 창이 넘긴 일을 한다.
    fn on_history_event(
        &mut self,
        view: &Entity<HistoryView>,
        event: &HistoryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(writer) = &self.history_writer else {
            return;
        };
        let target = view.downgrade();
        match event {
            HistoryEvent::Insert(sql) => {
                self.insert_history(sql, window, cx);
                window.close_dialog(cx);
            }
            HistoryEvent::SetEnabled(enabled) => {
                let (enabled, done) = (*enabled, writer.set_enabled(*enabled));
                cx.spawn_in(window, async move |_, cx| {
                    let result =
                        match done.await {
                            Some(Ok(())) => Ok(enabled),
                            Some(Err(err)) => Err(err.to_string()),
                            None => Err(tr!("기록 작업이 멈췄습니다", "The history task stopped")
                                .to_owned()),
                        };
                    target
                        .update(cx, |view, cx| view.enabled_changed(result, cx))
                        .ok();
                })
                .detach();
            }
            HistoryEvent::Clear => {
                let done = writer.clear();
                cx.spawn_in(window, async move |_, cx| {
                    let result =
                        match done.await {
                            Some(Ok(())) => Ok(()),
                            Some(Err(err)) => Err(err.to_string()),
                            None => Err(tr!("기록 작업이 멈췄습니다", "The history task stopped")
                                .to_owned()),
                        };
                    target.update(cx, |view, cx| view.cleared(result, cx)).ok();
                })
                .detach();
            }
        }
    }

    /// 기록의 SQL을 고른 탭 에디터의 커서가 있는 문장 뒤에 새 줄로 넣는다. 실행은 사용자가 한다. 가린 값이 든
    /// 문장이면 그 탭의 알림 줄에 고치라고 보인다. `'***'`는 그대로 실행되는 값이라 뜻이 달라진다(최종 검토).
    fn insert_history(&mut self, sql: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_statement(sql, SqlDialect::Postgres, window, cx);
        if has_masked_value(sql) {
            let tab = self.workspace.read(cx).active_key();
            if let Some(results) = self.results_of(tab, cx) {
                results.update(cx, |results, cx| {
                    results.set_notice(MASKED_SQL_NOTE.get(), cx);
                });
            }
        }
    }

    /// 결과가 정해진 문장들의 실행 기록을 덧붙인다(#64). 기록을 껐거나 설정 폴더가 없으면 버린다.
    fn record_history(&self, entries: impl IntoIterator<Item = dadb_config::HistoryEntry>) {
        if let Some(writer) = &self.history_writer {
            writer.append(entries);
        }
    }

    /// `key` 연결에서 `run` 실행을 기록할 정보. 세션이 없으면 없다.
    fn history_info(&self, key: LiveKey, run: RunId) -> Option<RunInfo> {
        let live = self.live(key)?;
        Some(RunInfo {
            run,
            connection: live.shown_name(),
            connection_id: key.saved(),
            dialect: live.session.as_ref()?.dialect(),
        })
    }

    /// 모든 연결의 끝나지 않은 문장을 받은 만큼으로 기록한다(창 닫기, 앱 끝내기). `dadb-io`는 받은 순서대로 일하므로
    /// 뒤에 넣는 작업 공간 저장 장벽보다 먼저 쓴다.
    fn record_open_history(&mut self) {
        let ended = self.history.abandon_all();
        self.record_history(ended);
    }

    /// 연결 행이 보이는 `key` 연결의 트랜잭션 상태(마지막으로 맞춘 값). 연결되지 않았으면 없다.
    fn shown_transaction(&self, key: LiveKey, cx: &App) -> Option<TransactionStatus> {
        match self.panel.read(cx).status_of(key) {
            Some(ConnectionStatus::Connected { transaction, .. }) => Some(*transaction),
            _ => None,
        }
    }

    /// 결과 패널의 실행이 아닌 일의 답(셀 편집 저장, 행 옮기기, 커밋·롤백, 커밋 방식 바꾸기)이면 받아 처리하고 `true`.
    fn answer_command(
        &mut self,
        key: LiveKey,
        event: &SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let SessionEvent::Saved { run, result } = event {
            self.answer_save(key, *run, result, window, cx);
            return true;
        }
        if let SessionEvent::Altered { run, result } = event {
            self.alter_ended(key, *run, result, window, cx);
            return true;
        }
        if self.answer_transfer(key, event, cx) {
            return true;
        }
        // 커밋·롤백과 커밋 방식 바꾸기의 답은 결과 패널의 실행이 아니다. 단추를 누른 탭의 알림 줄에 보인다(#63).
        // 트랜잭션이 끝났으면 그 연결의 결과들에 알린다(저장한 셀 편집이 든 트랜잭션의 롤백, #71).
        let mut rolled_back = None;
        let answer = match event {
            SessionEvent::Finished { run, kind, result } => {
                if let Ok(outcome) = result {
                    rolled_back = Some(
                        *kind == FinishKind::Rollback
                            || *outcome == CommandOutcome::CommitRolledBack,
                    );
                }
                // 커밋하려다 롤백으로 끝난 것도 시킨 일이 되지 않은 것이다.
                let done = match kind {
                    FinishKind::Commit => rolled_back == Some(false),
                    FinishKind::Rollback => result.is_ok(),
                };
                Some((
                    *run,
                    finish_text(*kind, result),
                    done,
                    result.as_ref().err(),
                ))
            }
            SessionEvent::CommitModeSet { run, mode, result } => {
                if result.is_ok() {
                    self.panel
                        .update(cx, |panel, cx| panel.set_commit_mode(key, *mode, cx));
                }
                let error = match result {
                    Err(SetModeError::Query(error)) => Some(error),
                    Ok(()) | Err(SetModeError::TransactionOpen) => None,
                };
                Some((*run, commit_mode_text(*mode, result), result.is_ok(), error))
            }
            _ => None,
        };
        let Some((run, text, done, error)) = answer else {
            return false;
        };
        let lost = matches!(error, Some(QueryError::ConnectionLost(_)));
        let tone = if done { Tone::Plain } else { Tone::Problem };
        self.answer_transaction_command(key, run, text, tone, cx);
        if let Some(rolled_back) = rolled_back {
            for results in self.results_on(key, cx) {
                results.update(cx, |results, cx| {
                    results.transaction_finished(rolled_back, cx);
                });
            }
        }
        self.sync_session(key, cx);
        if lost {
            self.lose_session(key, ConnectionStatus::Disconnected, cx);
        }
        true
    }

    /// 셀 편집 저장의 답이 왔다(#71). 기다리던 저장이면 그 탭의 결과 패널에 넘긴다. 기다리는 동안 그 탭이 다른 연결로
    /// 옮겼으면 넘기지 않는다(옮길 때 편집을 버렸다). 연결이 끊겼으면 세션을 버린다. 다른 곳에서 바뀐 값이 있어 되돌렸으면
    /// 어떻게 할지 묻는다(#121).
    fn answer_save(
        &mut self,
        key: LiveKey,
        run: RunId,
        result: &Result<session::Saved, Box<session::SaveError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saving = self
            .live_mut(key)
            .and_then(|live| {
                live.saving
                    .as_ref()
                    .is_some_and(|saving| saving.run == run)
                    .then(|| live.saving.take())
            })
            .flatten();
        if let Some(saving) = saving
            && self.workspace.read(cx).connection_of(saving.tab) == Some(key)
            && let Some(results) = self.results_of(saving.tab, cx)
        {
            results.update(cx, |results, cx| results.save_finished(run, result, cx));
            // 이번 저장만 되돌렸을 때 묻는다. 되돌리지 못했거나 앞서 한 일까지 되돌려졌으면 그 알림부터 봐야 한다.
            if let Err(error) = result
                && matches!(
                    error.undo,
                    session::Undo::RolledBack | session::Undo::ToSavepoint
                )
            {
                self.ask_conflict(saving.tab, key, run, window, cx);
            }
        }
        self.sync_session(key, cx);
        let lost = result
            .as_ref()
            .err()
            .is_some_and(|error| error.connection_lost());
        if lost {
            self.lose_session(key, ConnectionStatus::Disconnected, cx);
        }
        cx.notify();
    }

    /// `tab`의 결과 패널이 셀 편집 저장을 요청했다(#71). 연결과 바쁨을 본 뒤 저장할 SQL을 보여 확인받고 보낸다. 창이
    /// 떠 있는 사이 탭의 연결이 바뀌었거나 그 연결을 다시 맺었으면 보내지 않는다.
    fn save_edits(&mut self, tab: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(results) = self.results_of(tab, cx) else {
            return;
        };
        let (key, plan) = match self.save_check(tab, cx) {
            Ok(checked) => checked,
            Err(text) => {
                results.update(cx, |results, cx| results.set_problem(text, cx));
                return;
            }
        };
        let Some(preview) = self.save_preview(key, &plan, cx) else {
            return;
        };
        let Some(generation) = self.live(key).map(|live| live.generation) else {
            return;
        };
        let shown = Rc::new(plan.job.statements);
        let view = cx.entity().downgrade();
        open_save_confirm(
            window,
            cx,
            &preview,
            Rc::new(move |_, cx| {
                let shown = Rc::clone(&shown);
                view.update(cx, |view, cx| {
                    view.send_save(tab, (key, generation), &shown, cx);
                })
                .ok();
            }),
        );
    }

    /// `run`번 저장이 다른 곳에서 바뀐 값 때문에 멈췄으면(#121) 어떻게 할지 묻는다. 다른 창이 떠 있거나 다른 탭을 보고
    /// 있으면 묻지 않는다. 변경은 남아 있어 다시 저장하면 다시 견준다.
    fn ask_conflict(
        &mut self,
        tab: TabKey,
        key: LiveKey,
        run: RunId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing
            || window.has_active_dialog(cx)
            || self.workspace.read(cx).active_key() != tab
        {
            return;
        }
        let Some(conflict) = self
            .results_of(tab, cx)
            .and_then(|results| results.read(cx).conflict_view(run, cx))
        else {
            return;
        };
        let Some(live) = self.live(key) else {
            return;
        };
        let (name, tag, generation) = (live.shown_name(), live.label.tag, live.generation);
        let choice = |mine: Mine| -> OnConfirm {
            let view = cx.entity().downgrade();
            Rc::new(move |_, cx| {
                view.update(cx, |view, cx| {
                    view.settle_conflict(tab, (key, generation), run, mine, cx);
                })
                .ok();
            })
        };
        let choices = ConflictChoices {
            take: choice(Mine::Drop),
            overwrite: choice(Mine::Keep),
        };
        open_conflict_dialog(window, cx, (&name, tag), conflict, choices);
    }

    /// 묻는 창에서 골랐다(#121). 결과를 지금 값에 맞추고, 덮어쓰기면 남은 변경을 바로 저장한다. 그사이 또 바뀌었으면 저장이
    /// 다시 묻는다.
    fn settle_conflict(
        &mut self,
        tab: TabKey,
        connection: (LiveKey, u64),
        run: RunId,
        mine: Mine,
        cx: &mut Context<Self>,
    ) {
        let Some(results) = self.results_on_connection(tab, connection, cx) else {
            return;
        };
        let settled = results.update(cx, |results, cx| results.settle_conflict(run, mine, cx));
        if !settled || mine == Mine::Drop || results.read(cx).edit_count(cx) == 0 {
            return;
        }
        match self.save_check(tab, cx) {
            Ok((key, plan)) => self.send_plan(tab, key, plan, &results, cx),
            Err(text) => results.update(cx, |results, cx| results.set_problem(text, cx)),
        }
    }

    /// `tab`의 결과 패널. 창이 떠 있는 사이 탭의 연결이 바뀌었거나 그 연결을 다시 맺었으면 `None`.
    fn results_on_connection(
        &self,
        tab: TabKey,
        (key, generation): (LiveKey, u64),
        cx: &App,
    ) -> Option<Entity<ResultPanel>> {
        let same = self.workspace.read(cx).connection_of(tab) == Some(key)
            && self
                .live(key)
                .is_some_and(|live| live.generation == generation);
        self.results_of(tab, cx).filter(|_| same)
    }

    /// 저장할 수 있는지 본다(#71). 되면 연결과 저장할 문장, 아니면 알림 줄에 보일 까닭.
    fn save_check(&self, tab: TabKey, cx: &App) -> Result<(LiveKey, SavePlan), SharedString> {
        let not_connected = || SharedString::from(EDIT_NOT_CONNECTED_TEXT.get());
        let results = self.results_of(tab, cx).ok_or_else(not_connected)?;
        let key = self
            .workspace
            .read(cx)
            .connection_of(tab)
            .ok_or_else(not_connected)?;
        let live = self.live(key).ok_or_else(not_connected)?;
        let session = live.session.as_ref().ok_or_else(not_connected)?;
        if session.access() == AccessMode::ReadOnly {
            return Err(EDIT_READ_ONLY_TEXT.get().into());
        }
        if live.saving.as_ref().is_some_and(|saving| saving.tab == tab) {
            return Err(EDIT_SAVING_TEXT.get().into());
        }
        if let Some(transfer) = &live.transfer {
            return Err(transfer.busy.get().into());
        }
        if let Some(label) = self.busy_elsewhere(key, tab, cx) {
            return Err(save_busy_elsewhere_text(&label).into());
        }
        if live.transaction_command.is_some() {
            return Err(EDIT_COMMAND_BUSY_TEXT.get().into());
        }
        if results.read(cx).state(cx).is_busy() {
            return Err(EDIT_RUN_BUSY_TEXT.get().into());
        }
        let plan = results.read(cx).save_plan(cx)?;
        Ok((key, plan))
    }

    /// 저장 확인 창에 보일 것(#71).
    fn save_preview(&self, key: LiveKey, plan: &SavePlan, cx: &App) -> Option<SavePreview> {
        let live = self.live(key)?;
        let session = live.session.as_ref()?;
        let closes_open = plan.closes_open
            || self
                .results_on(key, cx)
                .iter()
                .any(|results| results.read(cx).state(cx).can_cancel());
        let stays_open = session.commit_mode() == CommitMode::Manual
            || session.transaction() != TransactionStatus::Idle;
        Some(SavePreview {
            connection: live.shown_name(),
            tag: live.label.tag,
            count: plan.count,
            sql: save_script(&plan.job.statements),
            compares: !plan.job.checks.is_empty(),
            unseen: plan.unseen,
            closes_open,
            stays_open,
        })
    }

    /// 확인 창에서 [저장]을 눌렀다(#71). 그사이 상태를 다시 보고, 저장할 문장이 창에 보인 것과 같을 때만 보낸다.
    fn send_save(
        &mut self,
        tab: TabKey,
        connection: (LiveKey, u64),
        shown: &[EditSaveSql],
        cx: &mut Context<Self>,
    ) {
        let Some(results) = self.results_on_connection(tab, connection, cx) else {
            return;
        };
        match self.save_check(tab, cx) {
            Ok((key, plan)) if plan.job.statements == shown => {
                self.send_plan(tab, key, plan, &results, cx);
            }
            Ok(_) => {
                results.update(cx, |results, cx| {
                    results.set_problem(EDIT_CHANGED_TEXT.get(), cx);
                });
            }
            Err(text) => results.update(cx, |results, cx| results.set_problem(text, cx)),
        }
    }

    /// 저장을 세션에 보낸다(#71). 그 연결의 열린 결과는 먼저 닫기 규칙으로 닫는다.
    fn send_plan(
        &mut self,
        tab: TabKey,
        key: LiveKey,
        plan: SavePlan,
        results: &Entity<ResultPanel>,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self
            .live(key)
            .and_then(|live| live.session.as_ref())
            .map(Session::handle)
        else {
            return;
        };
        self.close_results_elsewhere(key, tab, cx);
        results.update(cx, ResultPanel::close_open);
        self.runs += 1;
        let run = RunId(self.runs);
        let first = plan
            .job
            .statements
            .first()
            .map_or_else(String::new, |statement| statement.sql.clone());
        if let Some(live) = self.live_mut(key) {
            live.saving = Some(SaveCommand { run, tab, first });
        }
        if let Some(info) = self.history_info(key, run) {
            let ended = self
                .history
                .start_save(key, info, &plan.job.statements, now_ms());
            self.record_history(ended);
        }
        results.update(cx, |results, cx| {
            results.begin_save(run, handle.clone(), plan.new_rows, cx);
        });
        handle.save(run, plan.job);
        cx.notify();
    }

    /// 커밋·롤백이나 커밋 방식 바꾸기의 답이 왔다. 기다리던 명령이면 그 탭의 알림 줄에 `text`를 보인다(#63).
    fn answer_transaction_command(
        &mut self,
        key: LiveKey,
        run: RunId,
        text: String,
        tone: Tone,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = self.live_mut(key) else {
            return;
        };
        if live
            .transaction_command
            .as_ref()
            .is_none_or(|command| command.run != run)
        {
            return;
        }
        let Some(command) = live.transaction_command.take() else {
            return;
        };
        // 기다리는 동안 그 탭이 다른 연결로 옮겼으면 그 탭에 보이지 않는다(그 연결의 일이 아니다).
        let same = self.workspace.read(cx).connection_of(command.tab) == Some(key);
        if same && let Some(results) = self.results_of(command.tab, cx) {
            results.update(cx, |results, cx| results.set_toned_notice(text, tone, cx));
        }
        cx.notify();
    }

    /// 고른 탭이 쓰는 연결의 트랜잭션 단추들(#63). 연결되지 않았거나 트랜잭션이 없는 DB(#185)면 없다.
    fn transaction_bar(&self, cx: &App) -> Option<TransactionBar> {
        let key = self.workspace.read(cx).active_connection()?;
        let live = self.live(key)?;
        let dialect = live.session.as_ref()?.dialect();
        if !dialect.has_transactions() {
            return None;
        }
        let Some(ConnectionStatus::Connected {
            transaction,
            commit,
            access,
            ..
        }) = self.panel.read(cx).status_of(key)
        else {
            return None;
        };
        // 실행 중(첫 응답 대기, 취소 중, CSV로 이어 받는 중)이거나 앞 명령, 셀 편집 저장(#71), 행 옮기기(#169, #170)의 답을
        // 기다리면 누를 수 없다.
        let working = live.transaction_command.is_some()
            || live.saving.is_some()
            || live.transfer.is_some()
            || self
                .results_on(key, cx)
                .iter()
                .any(|results| results.read(cx).state(cx).is_busy());
        Some(TransactionBar::of(
            *commit,
            *transaction,
            working,
            *access == AccessMode::ReadOnly,
        ))
    }

    fn commit_transaction(
        &mut self,
        _: &CommitTransaction,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_transaction(FinishKind::Commit, cx);
    }

    fn rollback_transaction(
        &mut self,
        _: &RollbackTransaction,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_transaction(FinishKind::Rollback, cx);
    }

    /// 고른 탭이 쓰는 연결의 트랜잭션을 끝낸다(#63). 트랜잭션이 없거나 연결이 일하는 중이면 하지 않는다. 그 연결의
    /// 열린 결과는 먼저 끝낸다: 커밋은 닫기 규칙으로 닫고(PostgreSQL 트랜잭션 안의 결과는 취소하면 커밋이 롤백되므로
    /// 받아서 버린다), 롤백은 버릴 트랜잭션이라 취소한다.
    fn finish_transaction(&mut self, kind: FinishKind, cx: &mut Context<Self>) {
        if !self
            .transaction_bar(cx)
            .is_some_and(|bar| bar.finish == FinishButtons::Ready)
        {
            return;
        }
        let Some((tab, key, handle)) = self.active_session_handle(cx) else {
            return;
        };
        for results in self.results_on(key, cx) {
            results.update(cx, |results, cx| match kind {
                FinishKind::Commit => results.close_open(cx),
                FinishKind::Rollback => results.cancel(cx),
            });
        }
        let run = self.next_transaction_command(key, tab);
        if let Some(info) = self.history_info(key, run) {
            let ended = self.history.start_command(key, info, kind.sql(), now_ms());
            self.record_history(ended);
        }
        handle.finish(run, kind);
        cx.notify();
    }

    /// 고른 탭이 쓰는 연결의 커밋 방식을 바꾼다(#63). 트랜잭션이 열려 있거나 연결이 일하는 중이면 하지 않는다.
    /// 자동으로 바꾸면 MySQL 서버는 열린 트랜잭션을 커밋해 버린다. 열린 결과는 닫기 규칙으로 닫는다.
    fn toggle_commit_mode(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = self.transaction_bar(cx).filter(|bar| bar.can_switch) else {
            return;
        };
        let Some((tab, key, handle)) = self.active_session_handle(cx) else {
            return;
        };
        for results in self.results_on(key, cx) {
            results.update(cx, ResultPanel::close_open);
        }
        let mode = match bar.commit {
            CommitMode::Auto => CommitMode::Manual,
            CommitMode::Manual => CommitMode::Auto,
        };
        let run = self.next_transaction_command(key, tab);
        handle.set_commit_mode(run, mode);
        cx.notify();
    }

    /// 고른 탭과 그 탭이 쓰는 연결, 그 연결의 세션 손잡이. 연결되지 않았으면 없다.
    fn active_session_handle(&self, cx: &App) -> Option<(TabKey, LiveKey, SessionHandle)> {
        let workspace = self.workspace.read(cx);
        let tab = workspace.active_key();
        let key = workspace.connection_of(tab)?;
        let handle = self.live(key)?.session.as_ref()?.handle();
        Some((tab, key, handle))
    }

    /// 커밋·롤백이나 커밋 방식 바꾸기에 새 실행 번호를 주고, 답을 기다린다고 적는다.
    fn next_transaction_command(&mut self, key: LiveKey, tab: TabKey) -> RunId {
        self.runs += 1;
        let run = RunId(self.runs);
        if let Some(live) = self.live_mut(key) {
            live.transaction_command = Some(TransactionCommand { run, tab });
        }
        run
    }

    /// `key` 연결의 세션 작업이 끝났다(패닉 포함). `generation`번째 연결을 아직 쥐고 있을 때만 세션을 버리고
    /// 실패로 보인다. 화면이 먼저 버린 세션이면 할 일이 없다.
    fn on_session_ended(&mut self, key: LiveKey, generation: u64, cx: &mut Context<Self>) {
        let current = self
            .live(key)
            .is_some_and(|live| live.generation == generation && live.session.is_some());
        if !current {
            return;
        }
        for results in self.results_on(key, cx) {
            results.update(cx, |results, cx| {
                results.session_failed(SESSION_ENDED_TEXT.get(), cx);
            });
        }
        self.lose_session(
            key,
            ConnectionStatus::Failed {
                message: SESSION_ENDED_TEXT.get().to_owned(),
            },
            cx,
        );
    }

    /// 서버 에러 위치로 에디터 커서를 옮긴다. 그 실행의 SQL로 위치를 센다.
    fn move_cursor_to_error(
        &mut self,
        key: LiveKey,
        run: RunId,
        position: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.live(key).and_then(|live| live.last_run.as_ref()) else {
            return;
        };
        // 서버에서 정렬·필터하거나 다시 실행해 내보낸 실행의 글은 에디터 글이 아니다(#82, #83).
        if last.run != run || !last.origin.is_editor_text() {
            return;
        }
        // 서버는 보낸 문장 안의 글자 위치를 준다. 에디터 글 전체의 위치로 바꾼다.
        let position =
            position.and_then(|position| last.text.source_position(last.current, position));
        if let Some((line, column)) =
            position.and_then(|position| line_col(last.text.source(), position))
            && let Some(editor) = self.workspace.read(cx).editor_of(last.tab).cloned()
        {
            editor.update(cx, |editor, cx| {
                editor.move_cursor_to(line, column, window, cx);
            });
        }
    }

    /// `key` 연결의 세션과 트리, 진행 중인 연결 시도를 버린다. 연결 행은 남는다(상태는 부르는 쪽이 정한다). 그
    /// 연결을 쓰는 탭의 결과 패널은 세션을 놓는다(실행 중에 머물지 않는다).
    fn drop_session(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        // 결과를 다 받지 않은 문장은 받은 만큼으로 남긴다(#64).
        let ended = self.history.abandon(key);
        self.record_history(ended);
        let Some(live) = self.live_mut(key) else {
            return;
        };
        if live.is_open() {
            diagnostics::record(Event::Disconnected {
                connection: live.generation,
            });
        }
        live.connecting = None;
        live.events = None;
        live.session = None;
        live.catalog = None;
        live.transaction_command = None;
        live.saving = None;
        live.tree = TreeState::Current;
        // 넣던 연결이면 답이 오지 않는다. 창에 그렇게 보인다. 읽던 연결이면 넣는 연결이 결과를 알린다.
        match live.transfer.take().map(|transfer| transfer.role) {
            Some(TransferRole::Into(shown)) => shown.lose(cx),
            Some(TransferRole::Alter(shown)) => shown.lose(cx),
            Some(TransferRole::From) | None => {}
        }
        self.workspace
            .update(cx, |workspace, cx| workspace.clear_catalog(key, cx));
        // 버린 세션의 실행에는 이벤트가 더 오지 않는다. 결과 패널이 실행 중에 머물지 않게 끝낸다.
        for results in self.results_on(key, cx) {
            results.update(cx, ResultPanel::detach_session);
        }
        self.panel
            .update(cx, |panel, cx| panel.set_catalog(key, None, cx));
    }

    /// `key` 연결의 세션을 잃었다(연결 끊김, 세션 종료, 호스트 키 저장 실패). 세션을 버리고 상태를 `status`로
    /// 바꾼다. 그 연결을 쓰던 탭은 계속 그 연결을 가리킨다(다시 연결하면 그대로 쓴다).
    fn lose_session(&mut self, key: LiveKey, status: ConnectionStatus, cx: &mut Context<Self>) {
        if self.live(key).is_none() {
            return;
        }
        self.drop_session(key, cx);
        self.panel
            .update(cx, |panel, cx| panel.set_status(key, status, cx));
    }

    /// `key` 연결을 끊고 목록에서 뺀다(끊기, 삭제). 그 연결을 쓰던 탭은 연결이 없어진다. 그 연결을 기다리던
    /// 연결 요청(비밀값 읽기, 호스트 키 저장)도 버린다. 다른 연결의 요청은 그대로다(18-13).
    ///
    /// 그 연결을 쓰던 탭의 저장하지 않은 셀 편집은 버린다(끊기·삭제 확인에서 받아들였다, #71).
    fn remove_live(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        self.pending.remove(&key);
        if self.live(key).is_none() {
            // 열지 않은 연결도 되살린 탭이 가리킬 수 있다(#123).
            self.workspace
                .update(cx, |workspace, cx| workspace.forget_connection(key, cx));
            return;
        }
        for results in self.results_on(key, cx) {
            results.update(cx, ResultPanel::discard_edits);
        }
        self.drop_session(key, cx);
        self.lives.retain(|live| live.key != key);
        self.workspace
            .update(cx, |workspace, cx| workspace.forget_connection(key, cx));
        self.panel.update(cx, |panel, cx| panel.remove(key, cx));
        self.sync_tabs(cx);
    }

    /// `key` 연결의 이름([`Self::told_apart`]). 이번 실행에서 연 적이 없으면 연결 목록에서 찾는다(#123). 지운 연결이거나
    /// 목록을 읽지 못했으면 없다.
    fn connection_name(&self, key: LiveKey, cx: &App) -> Option<String> {
        if let Some(live) = self.live(key) {
            return Some(self.live_name(live, cx));
        }
        let profile = self.profile_of(key, cx)?;
        Some(self.told_apart(key, &ConnectLabel::of(key, &profile), None, cx))
    }

    /// 열린 연결의 이름([`Self::told_apart`]).
    fn live_name(&self, live: &LiveConnection, cx: &App) -> String {
        self.told_apart(live.key, &live.label, live.database().as_deref(), cx)
    }

    /// `key` 연결을 다른 연결과 가려 부르는 이름. 지금 DB(`now`, #161)를 알면 붙이고, 열린 연결이나 연결 목록에 이름이 같은
    /// 다른 저장된 연결이 있으면 대상을 붙인다(#124). 늘 붙이면 선택 상자가 길어진다.
    fn told_apart(
        &self,
        key: LiveKey,
        label: &ConnectLabel,
        now: Option<&str>,
        cx: &App,
    ) -> String {
        let shown = label.shown(now);
        let shared = self
            .lives
            .iter()
            .filter(|live| live.key.saved().is_none() || live.key.saved() != key.saved())
            .any(|live| live.key != key && live.label.name == label.name)
            || self
                .store
                .read(cx)
                .profiles()
                .iter()
                .any(|profile| key.saved() != Some(profile.id) && profile.name == label.name);
        if shared {
            format!("{shown} ({})", label.target)
        } else {
            shown
        }
    }

    /// 에디터 위 줄 연결 선택 상자의 문구와 고를 것: 고른 탭의 연결 이름(없으면 "연결 없음")과, "연결 없음"과
    /// 열린 연결들(연결됨, 연결 중). 고른 탭의 연결이 열려 있지 않으면 그렇게 알리고 연결하기를 더한다(#123).
    fn connection_choices(&self, cx: &App) -> ConnectionChoices {
        let used = self.workspace.read(cx).active_connection();
        let name = used.and_then(|key| self.connection_name(key, cx));
        // 이름을 찾지 못한 연결은 상자에서 `연결 없음`이다. 탭이 가리키는 값은 그대로 둔다.
        let current = used.filter(|_| name.is_some());
        let open = current
            .and_then(|key| self.live(key))
            .is_some_and(LiveConnection::is_open);
        let label = match name {
            None => NO_CONNECTION_TEXT.get().to_owned(),
            Some(name) if open => name,
            Some(name) => tr_format!("{name} (연결 안 됨)", "{name} (not connected)"),
        };
        let connect = current
            .filter(|_| !open)
            .and_then(|key| Some((key, self.profile_of(key, cx)?)))
            .filter(|(_, profile)| self.driver_of(profile).is_some())
            .map(|(key, profile)| {
                let name = self.told_apart(key, &ConnectLabel::of(key, &profile), None, cx);
                ConnectionChoice::Connect(key, name)
            });
        let choices = std::iter::once(ConnectionChoice::Use(
            None,
            NO_CONNECTION_TEXT.get().to_owned(),
        ))
        .chain(
            self.lives
                .iter()
                .filter(|live| live.is_open())
                .map(|live| ConnectionChoice::Use(Some(live.key), self.live_name(live, cx))),
        )
        .chain(connect)
        .collect();
        ConnectionChoices {
            label,
            current,
            choices,
        }
    }
}

impl MainView {
    /// 작업 영역 오른쪽에 객체 패널(#69)을 둔 나눔. 패널이 닫혀 있으면 작업 영역 한 칸이다.
    ///
    /// GPUI Kit의 나눔은 칸 수가 바뀌면 모든 칸의 크기를 비율대로 다시 나누므로, `main-split`의 세 번째 칸으로
    /// 두면 패널을 열 때 연결 패널이 줄어든다. 작업 영역은 크기를 정하지 않은 칸이라 다시 나눠도 괜찮다.
    fn with_object_panel(
        &self,
        work: impl IntoElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity().downgrade();
        h_resizable("work-split")
            .on_resize(move |split, _, cx| {
                // 둘째 칸이 객체 패널이다. 닫혀 있으면 없다.
                if let Some(width) = split.read(cx).sizes().get(1).copied() {
                    view.update(cx, |view, cx| view.object_panel_resized(width, cx))
                        .ok();
                }
            })
            .child(resizable_panel().child(work))
            .when_some(self.object_panel.as_ref(), |split, (panel, _)| {
                split.child(
                    // 크기를 정한 칸 옆에 늘어나는 칸이 있으면 `flex_none`이다(GPUI Kit 안내). 아니면 작업 영역의
                    // 잰 너비에 밀려 패널이 가장 작은 너비로 줄어든다.
                    resizable_panel()
                        .size(panel_width(
                            self.layout.object_panel_width,
                            OBJECT_PANEL_WIDTH,
                            OBJECT_PANEL_MIN_WIDTH..OBJECT_PANEL_MAX_WIDTH,
                        ))
                        .size_range(OBJECT_PANEL_MIN_WIDTH..OBJECT_PANEL_MAX_WIDTH)
                        .flex_none()
                        .child(reuse_unchanged(panel.clone(), window)),
                )
            })
            .into_any_element()
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(path) = self.startup_probe.take() {
            schedule_ready_record(window, self.workspace.clone(), path);
        }
        let workspace = self.workspace.read(cx);
        let notice = workspace.notice();
        let (file_note, encoding) = (
            workspace.active_file_note().cloned(),
            workspace.active_encoding(),
        );
        let reload = matches!(workspace.active_external(), ExternalChange::Waiting(_));
        let recent = workspace.recent_files().to_vec();
        let (editor, results) = (
            workspace.active_editor().clone(),
            workspace.active_results().clone(),
        );
        let tool = self.shown_tool(cx).cloned();
        let tab = workspace.active_key();
        // 고른 탭이 운영 연결에 연결된 동안 에디터 위에 띠를 둔다. 연결할 때의 표시를 따른다.
        let panel = self.panel.read(cx);
        let band = self
            .shown_lives(cx)
            .into_iter()
            .find_map(|key| match panel.status_of(key)? {
                ConnectionStatus::Connected {
                    name,
                    access,
                    tag: ConnectionTag::Production,
                    ..
                } => Some(production_band_text(name, *access)),
                _ => None,
            });
        let content = HeaderContent {
            tabs: workspace.tab_views(),
            tools: self.tool_tabs(cx),
            bar: tool.is_none().then(|| FileBar {
                encoding,
                recent,
                file_note,
                reload,
                tab,
                connection: self.connection_choices(cx),
                transaction: self.transaction_bar(cx),
            }),
        };
        let editing = tool.is_none();
        let header = WorkHeader::show(&self.header, content, window, cx);
        let body = match tool {
            Some(tool) => vec![div().flex_1().min_h_0().child(tool.element(window))],
            None => self.render_editing(editor, results, window, cx),
        };
        let theme = cx.theme();
        let (danger, on_danger) = (theme.danger, danger_text(theme));
        let muted = theme.muted_foreground;
        let work = v_flex()
            .size_full()
            .min_w_0()
            .when_some(band, |column, text| {
                column.child(
                    h_flex()
                        .flex_none()
                        .px_2()
                        .py_1()
                        .bg(danger)
                        .child(Label::new(text).id("prod-band").text_color(on_danger)),
                )
            })
            .when_some(notice, |column, text| {
                column.child(
                    h_flex()
                        .flex_none()
                        .px_2()
                        .py_1()
                        .child(Label::new(text).id("editor-notice").text_color(muted)),
                )
            })
            .child(header)
            .children(body);
        let work = self.with_object_panel(work, window, cx);
        let split = self.with_connection_panel(work, window, cx);
        div()
            .size_full()
            // 앱의 보통 글자 크기. 단추, 입력란, 표와 같다. 보조 글만 `text_xs`로 줄인다(#147).
            .text_sm()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::toggle_panel))
            .on_action(cx.listener(Self::new_sql))
            .on_action(cx.listener(Self::open_sql))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::prev_tab))
            .on_action(cx.listener(Self::open_history))
            .on_action(cx.listener(Self::find_on_server))
            .on_action(cx.listener(Self::open_settings))
            .when(editing, |root| Self::with_editor_actions(root, cx))
            .when(editing, |root| Self::with_zoom_actions(root, cx))
            .on_drop(cx.listener(Self::drop_files))
            .child(split)
    }
}

/// 에디터 위 줄의 알림(열기·저장 실패, 인코딩, 다른 프로그램의 변경). 길면 단추를 밀어내지 않고 끝을 줄인다.
/// 다 읽으려면 올려 둔다(툴팁).
fn file_notice(text: String, color: gpui_kit::Hsla) -> impl IntoElement {
    let tip = SharedString::from(text.clone());
    div()
        .id("editor-file-error-tip")
        .min_w_0()
        .overflow_hidden()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(
            Label::new(text)
                .id("editor-file-error")
                .text_color(color)
                .truncate(),
        )
}

/// 최근 파일 메뉴에 보일 폴더 경로의 최대 글자 수. 넘으면 가운데를 줄인다([`short_folder`]).
const RECENT_FOLDER_CHARS: usize = 40;

/// 최근 파일 메뉴 한 줄: 파일 이름과 폴더.
fn recent_label(path: &Path) -> String {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    match path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        Some(folder) => format!("{name} — {}", short_folder(folder, RECENT_FOLDER_CHARS)),
        None => name,
    }
}

/// `folder`가 `max`자를 넘으면 맨 앞 마디(드라이브)와 들어가는 만큼의 뒤 폴더만 두고 가운데를 `…`로 줄인다.
/// 마지막 폴더는 길어도 둔다. 긴 경로가 메뉴를 창 밖으로 밀어내지 않게 하려는 것이다(#81).
fn short_folder(folder: &Path, max: usize) -> String {
    let full = folder.display().to_string();
    if full.chars().count() <= max {
        return full;
    }
    let parts: Vec<&str> = full.split(['\\', '/']).collect();
    let (Some((head, rest)), sep) = (parts.split_first(), std::path::MAIN_SEPARATOR) else {
        return full;
    };
    // 앞 마디, 구분자, `…`, 구분자를 뺀 만큼 뒤 폴더를 넣는다.
    let mut budget = max.saturating_sub(head.chars().count() + 3);
    let mut tail = Vec::new();
    for part in rest.iter().rev() {
        let len = part.chars().count() + 1;
        if !tail.is_empty() && len > budget {
            break;
        }
        budget = budget.saturating_sub(len);
        tail.push(*part);
    }
    // 뺀 폴더가 없으면(앞 마디 뒤 긴 폴더 하나) 줄이지 않는다.
    if tail.len() == rest.len() {
        return full;
    }
    tail.reverse();
    format!("{head}{sep}…{sep}{}", tail.join(&sep.to_string()))
}

/// 에디터 위 줄에 보일 것.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileBar {
    /// 파일의 인코딩. UTF-8이면 없다(#81).
    encoding: Option<&'static str>,
    /// 최근 연 파일. 최근 것부터다(#81).
    recent: Vec<PathBuf>,
    /// 마지막 열기·저장 실패.
    file_note: Option<FileNote>,
    /// 다른 프로그램이 바꾼 파일의 `다시 읽기` 단추를 보인다(#81).
    reload: bool,
    tab: TabKey,
    connection: ConnectionChoices,
    /// 고른 탭이 쓰는 연결의 트랜잭션 단추들. 연결되지 않았으면 없다.
    transaction: Option<TransactionBar>,
}

/// 에디터 위 줄의 커밋 방식 단추와 커밋·롤백 버튼(#63, [`MainView::transaction_bar`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TransactionBar {
    commit: CommitMode,
    /// 읽기 전용 연결이다. 늘 자동 커밋이고 바꿀 수 없다(#63 최종 검토).
    read_only: bool,
    /// 커밋 방식을 바꿀 수 있다: 쓰기 연결이고, 트랜잭션 밖이고, 연결이 일하지 않는다.
    can_switch: bool,
    finish: FinishButtons,
}

/// 커밋·롤백 단추의 상태(#146).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinishButtons {
    /// 보이지 않는다: 자동 커밋이고 직접 연 트랜잭션도 없어 끝낼 것이 없다.
    Hidden,
    /// 보이지만 꺼져 있다: 수동 커밋인데 트랜잭션이 아직 없거나, 연결이 일하는 중이다.
    Disabled,
    /// 누를 수 있다: 트랜잭션이 열려 있고(실패 포함) 연결이 일하지 않는다.
    Ready,
}

impl TransactionBar {
    /// `working`: 연결이 실행 중이거나(첫 응답 대기, 취소 중, CSV로 이어 받는 중) 앞 커밋·롤백의 답을 기다린다.
    /// `read_only`: 읽기 전용 연결이다. 수동 커밋이면 조회 한 번에 트랜잭션이 열려 잠금을 쥔 채 남으므로 늘 자동이다.
    fn of(
        commit: CommitMode,
        transaction: TransactionStatus,
        working: bool,
        read_only: bool,
    ) -> Self {
        let open = transaction != TransactionStatus::Idle;
        Self {
            commit,
            read_only,
            can_switch: !working && !open && !read_only,
            finish: match (open, commit) {
                (true, _) if !working => FinishButtons::Ready,
                (true, _) | (false, CommitMode::Manual) => FinishButtons::Disabled,
                (false, CommitMode::Auto) => FinishButtons::Hidden,
            },
        }
    }
}

#[cfg(test)]
mod transaction_bar_tests {
    use dadb_core::{CommitMode, TransactionStatus};

    use super::{FinishButtons, TransactionBar};

    /// 트랜잭션 밖이면 커밋 방식만, 안(실패 포함)이면 커밋·롤백만 누를 수 있다. 연결이 일하는 중이면 다 꺼진다.
    #[test]
    fn buttons_follow_transaction_and_work() {
        use TransactionStatus::{Failed, Idle, InTransaction};
        let bar = |transaction, working| {
            let bar = TransactionBar::of(CommitMode::Manual, transaction, working, false);
            (bar.can_switch, bar.finish == FinishButtons::Ready)
        };

        assert_eq!(bar(Idle, false), (true, false));
        assert_eq!(bar(InTransaction, false), (false, true));
        assert_eq!(bar(Failed, false), (false, true));
        for transaction in [Idle, InTransaction, Failed] {
            assert_eq!(bar(transaction, true), (false, false));
        }
    }

    /// 자동 커밋이고 트랜잭션 밖이면 끝낼 것이 없어 커밋·롤백을 보이지 않는다(#146). 직접 연 트랜잭션은 끝낼 수 있어야 한다.
    #[test]
    fn finish_buttons_show_only_when_needed() {
        use TransactionStatus::{Failed, Idle, InTransaction};
        let shows = |commit, transaction| {
            TransactionBar::of(commit, transaction, false, false).finish != FinishButtons::Hidden
        };

        assert!(!shows(CommitMode::Auto, Idle));
        assert!(shows(CommitMode::Auto, InTransaction));
        assert!(shows(CommitMode::Auto, Failed));
        assert!(shows(CommitMode::Manual, Idle));
    }

    /// 읽기 전용 연결은 커밋 방식을 바꿀 수 없다. 직접 연 트랜잭션은 끝낼 수 있다(#63 최종 검토).
    #[test]
    fn read_only_cannot_switch() {
        let idle = TransactionBar::of(CommitMode::Auto, TransactionStatus::Idle, false, true);
        assert!(!idle.can_switch);
        let open = TransactionBar::of(
            CommitMode::Auto,
            TransactionStatus::InTransaction,
            false,
            true,
        );
        assert_eq!(open.finish, FinishButtons::Ready);
    }
}

#[cfg(test)]
mod recent_label_tests {
    use std::path::{MAIN_SEPARATOR as S, PathBuf};

    use super::short_folder;

    fn folder(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn short_folder_is_kept() {
        let path = folder(&["/", "work", "sql"]);
        assert_eq!(short_folder(&path, 40), path.display().to_string());
    }

    /// 긴 경로는 맨 앞 마디와 뒤 폴더만 둔다.
    #[test]
    fn long_folder_keeps_head_and_tail() {
        let path = folder(&["/", "aaaaaaaaaa", "bbbbbbbbbb", "cccccccccc", "dd", "ee"]);
        assert_eq!(
            short_folder(&path, 20),
            format!("{S}…{S}cccccccccc{S}dd{S}ee")
        );
    }

    /// 마지막 폴더는 한도보다 길어도 둔다. 뺀 폴더가 없으면 `…`를 넣지 않는다.
    #[test]
    fn last_folder_is_kept_even_if_long() {
        let last = "x".repeat(50);
        let path = folder(&["/", "a", "b", &last]);
        assert_eq!(short_folder(&path, 20), format!("{S}…{S}{last}"));
        let alone = folder(&["/", &last]);
        assert_eq!(short_folder(&alone, 20), alone.display().to_string());
    }
}

/// 에디터 위 줄 연결 선택 상자([`MainView::connection_choices`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConnectionChoices {
    /// 상자에 보일 문구: 고른 탭의 연결 이름(열려 있지 않으면 그 뒤에 `(연결 안 됨)`), 없으면 `연결 없음`.
    label: String,
    /// 고른 탭의 연결.
    current: Option<LiveKey>,
    /// 고를 것: `연결 없음`, 열린 연결들(연결됨, 연결 중), 고른 탭의 연결이 열려 있지 않으면 연결하기.
    choices: Vec<ConnectionChoice>,
}

/// `key`를 끊으면 `other`도 끊는지: 자신이거나, `key`가 저장된 연결이고 `other`가 거기서 연 다른 DB다(#161).
fn closes_with(key: LiveKey, other: LiveKey) -> bool {
    match (key, other) {
        (LiveKey::Saved(id), LiveKey::Database(from, _)) => id == from,
        _ => key == other,
    }
}

/// 탭 연결 선택 상자의 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConnectionChoice {
    /// 탭이 이 연결을 쓰게 한다. 없으면 `연결 없음`이다.
    Use(Option<LiveKey>, String),
    /// 탭이 이미 가리키는, 열려 있지 않은 연결로 연결한다(#123). 값은 연결과 그 이름이다.
    Connect(LiveKey, String),
}

impl MainView {
    /// 탭 연결 선택 상자(#62)와 그 메뉴.
    fn connection_selector(
        tab: TabKey,
        ConnectionChoices {
            label,
            current,
            choices,
        }: ConnectionChoices,
        view: WeakEntity<Self>,
    ) -> impl IntoElement {
        let choices = Rc::new(choices);
        let label = SharedString::from(label);
        Button::new("tab-connection")
            .accessibility_label(label.clone())
            .tooltip(tr_format!(
                "이 탭이 쓰는 연결: {label}",
                "Connection used by this tab: {label}"
            ))
            .child(middle_ellipsis(label))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                choices.iter().fold(menu, |menu, choice| {
                    let view = view.clone();
                    menu.item(match choice {
                        ConnectionChoice::Use(key, name) => {
                            let key = *key;
                            connection_menu_item(name.clone())
                                .checked(key == current)
                                .on_click(move |_, window, cx| {
                                    view.update(cx, |view, cx| {
                                        view.choose_tab_connection(tab, key, window, cx);
                                    })
                                    .ok();
                                })
                        }
                        ConnectionChoice::Connect(key, name) => {
                            let key = *key;
                            connection_menu_item(tr_format!(
                                "\"{name}\"에 연결",
                                "Connect to \"{name}\""
                            ))
                            .on_click(move |_, window, cx| {
                                view.update(cx, |view, cx| view.connect_saved(key, window, cx))
                                    .ok();
                            })
                        }
                    })
                })
            })
    }

    /// 에디터 위 줄(#146). 왼쪽은 실행과 실행에 영향을 주는 것(탭의 연결 #62, 커밋 방식과 커밋·롤백 #63), 오른쪽은 파일
    /// 메뉴와 창을 여는 단추다. 가운데에 파일의 인코딩과 마지막 열기·저장 실패를 보인다. 파일 이름은 탭에 있다.
    fn render_file_bar(bar: FileBar, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let FileBar {
            encoding,
            file_note,
            reload,
            recent,
            tab,
            connection,
            transaction,
        } = bar;
        let view = cx.entity().downgrade();
        // 폭은 바깥 상자에 준다. 메뉴를 여는 단추는 팝오버가 한 겹 더 감싸, 단추에 주면 창이 좁아도 줄지 않는다.
        let selector = div()
            .flex_shrink_1()
            .min_w(SELECTOR_MIN_WIDTH)
            .max_w(SELECTOR_MAX_WIDTH)
            .child(Self::connection_selector(tab, connection, view));
        let file_state = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .when_some(encoding, |bar, encoding| {
                bar.child(
                    Label::new(encoding)
                        .id("editor-encoding")
                        .flex_none()
                        .text_xs()
                        .text_color(muted),
                )
            })
            .when_some(file_note, |bar, note| {
                let color = match note.tone {
                    Tone::Plain => muted,
                    Tone::Problem => danger,
                };
                bar.child(file_notice(note.text, color))
            })
            .when(reload, |bar| bar.child(Self::render_reload_button(cx)));
        h_flex()
            .flex_none()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            // 트랜잭션 단추는 연결된 탭에만 있다. 연결되지 않은 탭의 실행은 강조하지 않는다.
            .child(Self::render_run_button(transaction.is_some(), cx))
            .child(selector)
            .when_some(transaction, |row, bar| {
                row.children(Self::render_transaction_buttons(bar, cx))
            })
            .child(file_state)
            .child(Self::render_file_menu(recent, cx))
            .child(
                Button::new("history-open")
                    .label(tr!("기록", "History"))
                    .tooltip(with_key(tr!("실행 기록", "History"), Command::History, cx))
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.open_history(&OpenHistory, window, cx);
                    })),
            )
            .child(
                Button::new("settings-open")
                    .label(tr!("설정", "Settings"))
                    .tooltip(with_key(tr!("설정", "Settings"), Command::Settings, cx))
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.open_settings(&OpenSettings, window, cx);
                    })),
            )
    }

    /// 고른 편집 탭의 에디터와 그 아래 결과.
    fn render_editing(
        &self,
        editor: Entity<SqlEditor>,
        results: Entity<ResultPanel>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let lower = self.render_lower(results, cx);
        vec![
            div()
                .h(relative(0.35))
                .child(reuse_unchanged(editor, window)),
            div().flex_1().min_h_0().child(lower),
        ]
    }

    /// 에디터 아래: 결과 패널. 저장된 연결이 없으면 무엇부터 할지 알린다(#146). 실행해 알릴 것이 생기면 결과 패널로 바뀐다.
    fn render_lower(&self, results: Entity<ResultPanel>, cx: &mut Context<Self>) -> AnyElement {
        let first_use = self.workspace.read(cx).active_connection().is_none()
            && self.store.read(cx).is_blank()
            && results.read(cx).is_untouched(cx);
        if first_use {
            Self::render_welcome(cx).into_any_element()
        } else {
            results.into_any_element()
        }
    }

    /// 저장된 연결이 없을 때 결과 자리에 두는 안내(#146). 처음 할 일 둘을 단추로 둔다.
    fn render_welcome(cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .p_6()
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Label::new(tr!(
                            "먼저 데이터베이스에 연결하세요",
                            "Connect to a database first"
                        ))
                        .id("welcome")
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        Label::new(tr!(
                            "연결은 왼쪽 목록에 저장되고, 쿼리 결과는 여기에 나옵니다",
                            "Connections are saved in the list on the left, and query results \
                             appear here"
                        ))
                        .text_sm()
                        .text_center()
                        .text_color(muted),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_2()
                    .child(
                        Button::new("welcome-new")
                            .primary()
                            .label(tr!("새 연결…", "New connection…"))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.open_editor(None, None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("welcome-import")
                            .label(MENU_IMPORT.get())
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.open_import(window, cx);
                            })),
                    ),
            )
    }

    /// `실행` 단추와 그 메뉴(#146). 단추는 Ctrl+Enter, 메뉴의 `전체 실행`은 Alt+X와 같다. 메뉴에서 실행 계획(#163)도 본다.
    /// `ready`면 강조한다.
    fn render_run_button(ready: bool, cx: &mut Context<Self>) -> DropdownButton {
        let run = Button::new("run")
            .icon(IconName::Play)
            .label(tr!("실행", "Run"))
            .tooltip(with_key(
                tr!(
                    "커서가 있는 문장이나 선택한 부분을 실행합니다",
                    "Runs the statement at the cursor or the selection"
                ),
                Command::Run,
                cx,
            ))
            .on_click(cx.listener(|view, _, _, cx| view.run_shown(cx)));
        let view = cx.entity().downgrade();
        DropdownButton::new("run-split")
            .flex_none()
            .button(run)
            .when(ready, ButtonVariants::primary)
            .menu_accessibility_label(tr!("실행 메뉴", "Run menu"))
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| {
                let (statement, script) = (view.clone(), view.clone());
                let (estimate, measure) = (view.clone(), view.clone());
                let (tasks, save) = (view.clone(), view.clone());
                // 에디터에 포커스가 있을 때의 단축키를 항목에 보인다.
                let menu = match view.upgrade() {
                    Some(view) => {
                        menu.action_context(view.read(cx).editor(cx).read(cx).focus_handle(cx))
                    }
                    None => menu,
                };
                menu.item(
                    PopupMenuItem::new(tr!("문장 실행", "Run statement"))
                        .action(Box::new(Enter {
                            secondary: true,
                            shift: false,
                        }))
                        .on_click(move |_, _, cx| {
                            statement.update(cx, Self::run_shown).ok();
                        }),
                )
                .item(
                    PopupMenuItem::new(tr!("전체 실행", "Run all"))
                        .action(Box::new(RunScript))
                        .on_click(move |_, window, cx| {
                            script
                                .update(cx, |view, cx| view.run_script(&RunScript, window, cx))
                                .ok();
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(tr!("실행 계획 보기", "Show query plan"))
                        .action(Box::new(ShowPlan))
                        .on_click(move |_, window, cx| {
                            estimate
                                .update(cx, |view, cx| view.show_plan(&ShowPlan, window, cx))
                                .ok();
                        }),
                )
                .item(
                    PopupMenuItem::new(tr!(
                        "실제로 실행해 계획 보기",
                        "Run and show measured plan"
                    ))
                    .action(Box::new(MeasurePlan))
                    .on_click(move |_, window, cx| {
                        measure
                            .update(cx, |view, cx| view.measure_plan(&MeasurePlan, window, cx))
                            .ok();
                    }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(tr!("저장한 작업…", "Saved tasks…")).on_click(
                        move |_, window, cx| {
                            tasks
                                .update(cx, |view, cx| view.open_tasks(window, cx))
                                .ok();
                        },
                    ),
                )
                .item(
                    PopupMenuItem::new(tr!("작업으로 저장…", "Save as task…")).on_click(
                        move |_, window, cx| {
                            save.update(cx, |view, cx| view.save_script_task(window, cx))
                                .ok();
                        },
                    ),
                )
            })
    }

    /// 고른 탭에서 Ctrl+Enter와 같은 일을 한다.
    fn run_shown(&mut self, cx: &mut Context<Self>) {
        self.editor(cx).update(cx, SqlEditor::request_run);
    }

    /// `파일` 메뉴(#146): 새 탭, 열기, 최근 파일(#81), 저장. 접근성 이름은 `파일 메뉴`다. 연결 창의 `파일` 칸과 가린다.
    fn render_file_menu(recent: Vec<PathBuf>, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let recent = Rc::new(recent);
        div().flex_none().child(
            Button::new("file-menu")
                .label(tr!("파일", "File"))
                .accessibility_label(tr!("파일 메뉴", "File menu"))
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                    let item = |label: &'static str, action: Box<dyn Action>, run: FileCommand| {
                        let view = view.clone();
                        PopupMenuItem::new(label)
                            .action(action)
                            .on_click(move |_, window, cx| {
                                view.update(cx, |view, cx| run(view, window, cx)).ok();
                            })
                    };
                    let menu = menu
                        .item(item(
                            tr!("새 SQL", "New SQL"),
                            Box::new(NewSql),
                            |view, window, cx| {
                                view.new_sql(&NewSql, window, cx);
                            },
                        ))
                        .item(item(
                            tr!("열기…", "Open…"),
                            Box::new(OpenSql),
                            |view, window, cx| {
                                view.open_sql(&OpenSql, window, cx);
                            },
                        ));
                    let menu = if recent.is_empty() {
                        menu.item(
                            PopupMenuItem::new(tr!("최근 파일 없음", "No recent files"))
                                .disabled(true),
                        )
                    } else {
                        let (view, recent) = (view.clone(), recent.clone());
                        menu.submenu(
                            tr!("최근 파일", "Recent files"),
                            window,
                            cx,
                            move |menu, _, _| {
                                recent.iter().fold(menu, |menu, path| {
                                    menu.item(recent_item(path.clone(), view.clone()))
                                })
                            },
                        )
                    };
                    menu.separator()
                        .item(item(
                            tr!("저장", "Save"),
                            Box::new(SaveSql),
                            |view, window, cx| {
                                view.save_sql(&SaveSql, window, cx);
                            },
                        ))
                        .item(item(
                            tr!("다른 이름으로 저장…", "Save as…"),
                            Box::new(SaveSqlAs),
                            |view, window, cx| view.save_sql_as(&SaveSqlAs, window, cx),
                        ))
                }),
        )
    }
}

/// `파일` 메뉴의 항목이 하는 일.
type FileCommand = fn(&mut MainView, &mut Window, &mut Context<MainView>);

/// 최근 파일 하나. 고르면 연다(#81).
fn recent_item(path: PathBuf, view: WeakEntity<MainView>) -> PopupMenuItem {
    PopupMenuItem::new(recent_label(&path)).on_click(move |_, window, cx| {
        let path = path.clone();
        view.update(cx, |view, cx| view.open_path(path, window, cx))
            .ok();
    })
}

impl MainView {
    /// 다른 프로그램이 바꾼 파일을 다시 읽는 단추(#81). 고친 내용이 있어 다시 읽지 않은 탭에서만 보인다.
    fn render_reload_button(cx: &mut Context<Self>) -> Button {
        Button::new("file-reload")
            .label(tr!("다시 읽기", "Reload"))
            .tooltip(tr!(
                "편집한 내용을 버리고 파일을 다시 읽습니다",
                "Discards your edits and reads the file again"
            ))
            .on_click(cx.listener(|view, _, window, cx| {
                view.workspace.update(cx, |workspace, cx| {
                    workspace.reload(workspace.active_key(), window, cx);
                });
            }))
    }

    /// 커밋 방식 단추(누르면 바꾼다)와 커밋·롤백 버튼(#63). 누를 수 없을 때는 꺼 두고, 끝낼 트랜잭션이 생길 일이 없으면
    /// 커밋·롤백은 두지 않는다(#146).
    fn render_transaction_buttons(bar: TransactionBar, cx: &mut Context<Self>) -> Vec<Button> {
        let (mode_label, mode_tip) = match bar.commit {
            CommitMode::Auto if bar.read_only => (
                tr!("자동 커밋", "Auto-commit"),
                tr!(
                    "읽기 전용 연결은 늘 자동 커밋입니다(조회로 열린 트랜잭션이 잠금을 쥔 채 남지 \
                     않게)",
                    "Read-only connections always use auto-commit (so a transaction opened by a \
                     query does not keep holding locks)"
                ),
            ),
            CommitMode::Auto => (
                tr!("자동 커밋", "Auto-commit"),
                tr!(
                    "문장마다 바로 커밋합니다. 누르면 수동 커밋으로 바꿉니다(트랜잭션이 열려 \
                     있거나 실행 중이면 바꿀 수 없습니다)",
                    "Commits after each statement. Click to switch to manual commit (not \
                     available while a transaction is open or a statement is running)"
                ),
            ),
            CommitMode::Manual => (
                tr!("수동 커밋", "Manual commit"),
                tr!(
                    "커밋하거나 롤백할 때까지 변경이 트랜잭션에 남습니다. 누르면 자동 커밋으로 \
                     바꿉니다(트랜잭션이 열려 있거나 실행 중이면 바꿀 수 없습니다)",
                    "Changes stay in the transaction until you commit or roll back. Click to \
                     switch to auto-commit (not available while a transaction is open or a \
                     statement is running)"
                ),
            ),
        };
        let mode = Button::new("commit-mode")
            .label(mode_label)
            .tooltip(mode_tip)
            .disabled(!bar.can_switch)
            .on_click(cx.listener(|view, _, _, cx| view.toggle_commit_mode(cx)));
        if bar.finish == FinishButtons::Hidden {
            return vec![mode];
        }
        let off = bar.finish == FinishButtons::Disabled;
        vec![
            mode,
            Button::new("tx-commit")
                .label(tr!("커밋", "Commit"))
                .tooltip(with_key(
                    tr!("트랜잭션을 커밋합니다", "Commits the transaction"),
                    Command::Commit,
                    cx,
                ))
                .disabled(off)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.finish_transaction(FinishKind::Commit, cx);
                })),
            Button::new("tx-rollback")
                .label(tr!("롤백", "Roll back"))
                .tooltip(with_key(
                    tr!("트랜잭션을 롤백합니다", "Rolls back the transaction"),
                    Command::Rollback,
                    cx,
                ))
                .disabled(off)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.finish_transaction(FinishKind::Rollback, cx);
                })),
        ]
    }
}

/// 기록 창 아래 줄. 지우기 확인을 기다리면 확인 줄을, 아니면 켜고 끄기·지우기·닫기·에디터에 넣기를 둔다.
fn history_footer(view: &Entity<HistoryView>, cx: &App) -> DialogFooter {
    let (enabled, confirming) = {
        let view = view.read(cx);
        (view.enabled(), view.confirming_clear())
    };
    if confirming {
        let (confirm_view, cancel_view) = (view.clone(), view.clone());
        return DialogFooter::new()
            .child(Label::new(tr!(
                "기록을 모두 지웁니다. 되돌릴 수 없습니다",
                "This clears all history. It cannot be undone"
            )))
            .child(
                Button::new("history-clear-cancel")
                    .label(tr!("취소", "Cancel"))
                    .on_click(move |_, _, cx| {
                        cancel_view.update(cx, HistoryView::cancel_clear);
                    }),
            )
            .child(
                Button::new("history-clear-confirm")
                    .danger()
                    .label(tr!("지우기", "Clear"))
                    .on_click(move |_, _, cx| {
                        confirm_view.update(cx, HistoryView::confirm_clear);
                    }),
            );
    }
    let toggle_label = if enabled == Some(false) {
        tr!("기록 켜기", "Turn on history")
    } else {
        tr!("기록 끄기", "Turn off history")
    };
    let (toggle_view, clear_view) = (view.clone(), view.clone());
    DialogFooter::new()
        .child(
            Button::new("history-toggle")
                .label(toggle_label)
                .disabled(enabled.is_none())
                .on_click(move |_, _, cx| {
                    toggle_view.update(cx, HistoryView::toggle_enabled);
                }),
        )
        .child(
            Button::new("history-clear")
                .label(tr!("모두 지우기", "Clear all"))
                .disabled(enabled.is_none())
                .on_click(move |_, _, cx| {
                    clear_view.update(cx, HistoryView::ask_clear);
                }),
        )
        .child(footer_gap())
        .child(
            Button::new("history-close")
                .label(tr!("닫기", "Close"))
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(main_action(
            Button::new("history-insert")
                .primary()
                .label(tr!("에디터에 넣기", "Insert into editor")),
        ))
}

/// 지금 시각(유닉스 밀리초). 실행 기록의 시각이다.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// 두 future 가운데 먼저 끝나는 쪽을 기다린다.
async fn first_of(first: impl Future<Output = ()>, second: impl Future<Output = ()>) {
    let (mut first, mut second) = (std::pin::pin!(first), std::pin::pin!(second));
    std::future::poll_fn(|cx| {
        if first.as_mut().poll(cx).is_ready() || second.as_mut().poll(cx).is_ready() {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
}

/// 대화상자와 패널에 넘기는 드라이버 목록. 순서는 `drivers`의 순서다.
fn driver_choices(drivers: &[Arc<dyn Driver>]) -> Vec<DriverChoice> {
    drivers
        .iter()
        .map(|driver| DriverChoice::of(driver.as_ref()))
        .collect()
}

/// 친 글자가 에디터에 들어가는 상태인지: 이전 SQL 되살리기가 끝났고(#50) 에디터에 포커스가 있다.
fn takes_typing(workspace: &SqlWorkspace, window: &Window, cx: &App) -> bool {
    workspace.is_settled() && workspace.active_editor().read(cx).is_focused(window, cx)
}

/// 이번 프레임을 그린 직후 입력할 수 있으면([`takes_typing`]) 준비 시각을 쓰고 앱을 끝낸다. 아직이면 다음 프레임으로
/// 미룬다. 입력할 수 없는 프레임을 준비 시각으로 잡으면 실제보다 짧게 나온다.
fn schedule_ready_record(window: &Window, workspace: Entity<SqlWorkspace>, path: PathBuf) {
    window.on_next_frame(move |window, cx| {
        if takes_typing(workspace.read(cx), window, cx) {
            // 쓰기에 실패해도 끝낸다. 스크립트가 결과 파일이 없는 것으로 실패를 알아챈다.
            let _ = record_ready(&path, SystemTime::now());
            cx.quit();
        } else {
            schedule_ready_record(window, workspace, path);
        }
    });
}

/// 연결 시도의 결과를 로그에 남길 사건(#115).
fn connect_event(
    connection: u64,
    result: &Result<Opened, ConnectError>,
    elapsed: Duration,
) -> Event {
    match result {
        Ok(_) => Event::Connected {
            connection,
            elapsed,
        },
        Err(error) => Event::ConnectFailed {
            connection,
            elapsed,
            error: ErrorKind::of_connect(error),
        },
    }
}

/// 복제할 때 옮기지 못한 비밀값의 알림 글(#85). 종류만 쓰고 값은 쓰지 않는다.
fn missed_secrets_text(missed: &[SecretKind]) -> String {
    let mut labels: Vec<&str> = missed.iter().map(|kind| kind.label()).collect();
    // 점프 서버가 여럿이면 이름이 같다.
    labels.dedup();
    tr_format!(
        "{}를 키체인에서 읽지 못해 복제본에 넣지 못했습니다. 편집에서 다시 입력하세요",
        "Could not read these from the keychain, so they are not in the copy: {}. Edit the \
         connection to enter them again",
        labels.join(", ")
    )
}

/// DBeaver 가져오기를 마친 알림 글(#74).
fn imported_text(count: usize) -> String {
    let connections_en = plural(count, "connection", "connections");
    tr_format!(
        "DBeaver에서 연결 {count}개를 가져왔습니다",
        "Imported {count} {connections_en} from DBeaver"
    )
}

/// 테마를 `mode`로 바꾼다. 이미 그 모드면 하지 않는다. GPUI Kit `Theme::change`는 모드가 같아도 테마를 다시
/// 읽어 적용하고 모든 창을 다시 그린다. 읽기 어려운 글자색은 모드가 같아도 고친다(처음 띄울 때 이미 그 모드일 수 있다).
fn apply_theme(mode: ThemeMode, window: &mut Window, cx: &mut App) {
    if cx.theme().mode != mode {
        Theme::change(mode, Some(window), cx);
    }
    fix_text_colors(cx);
    fix_danger_button(cx);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use dadb_config::{
        CONNECTIONS_FILE, ConnectionId, ConnectionProfile, ConnectionTag, FORMAT_VERSION,
        InjectedFailure, Keychain, NetworkProfile, PasswordStorage, ProfileTarget, SecretChange,
        SecretChanges, SecretKind, TlsKind,
    };
    use dadb_core::{
        AccessMode, ColumnKey, ConnectionConfig, Driver, HostForm, LoginMethod, NetworkDefaults,
        NetworkTarget, Nullability, Password, Route, Target, TargetForm, TlsMode,
        TransactionStatus, Transport,
    };
    use gpui_kit::component::table::TableState;
    use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, Focusable as _,
        TestAppContext, VisualTestContext, Window, WindowAppearance, px,
    };
    use tempfile::TempDir;

    use super::{CLOSE_WAIT, MainView, Probes, Storage};
    use crate::catalog_model::{CatalogModel, CatalogStatus};
    use crate::catalog_tree::{LoadState, NodeId, Parent};
    use crate::completion::LATE_OPEN_LIMIT;
    use crate::connection_dialog::{ConnectionForm, FormField};
    use crate::connection_panel::{ConnectionStatus, status_text};
    use crate::connection_store::{DbeaverDir, StoreState};
    use crate::export::has_part;
    use crate::fake_driver::{FakeCatalog, FakeDriver, FakeState};
    use crate::fake_result::FAKE_ROWS;
    use crate::fake_tunnel::FakeOpener;
    use crate::live::LiveKey;
    use crate::query_state::{CHUNK_ROWS, COMMIT_ROLLED_BACK_TEXT, QueryState, SESSION_ENDED_TEXT};
    use crate::result_panel::{
        CopyWithHeaders, FetchMode, ResultPanel, ResultTableDelegate, ShownTab,
    };
    use crate::session::SessionEvent;
    use crate::test_window::{attach_screen_reader, cell_id, open_window};
    use crate::theme::fix_danger_button;
    use crate::tunnel::{ConnectPath, TunnelOpener};

    mod add_row;
    mod add_row_save;
    mod alter;
    mod backup;
    mod client_cert;
    mod commit;
    mod compare;
    mod confirm_keys;
    mod connection_test;
    mod copy;
    mod crash_note;
    mod csv_import;
    mod databases;
    mod definition;
    mod diagram;
    mod dialogs;
    mod display;
    mod duplicate;
    mod edit;
    mod edit_conflict;
    mod edit_panel;
    mod edit_save;
    mod export;
    mod file;
    mod fill;
    mod filter;
    mod find_data;
    mod first_use;
    mod focus_return;
    mod folders;
    mod format;
    mod hide_columns;
    mod history;
    mod import;
    mod jump;
    mod jump_servers;
    mod layout;
    mod linked;
    mod log_events;
    mod login;
    mod maintenance;
    mod make_sql;
    mod messages;
    mod multi;
    mod new_file;
    mod no_transactions;
    mod object_panel;
    mod open_data;
    mod panel_actions;
    mod panel_search;
    mod parameters;
    mod paste;
    mod pinned;
    mod plan;
    mod proxy;
    mod range;
    mod release;
    mod reuse;
    mod selection_stats;
    mod server_filter;
    mod server_messages;
    mod server_search;
    mod server_sort;
    mod server_status;
    mod sessions;
    mod settings;
    mod several_results;
    mod shortcuts;
    mod skim;
    mod ssh;
    mod ssh_form;
    mod switch;
    mod table_design;
    mod tabs;
    mod task_export;
    mod tasks;
    mod toolbar;
    mod total_rows;
    mod tree_gaps;
    mod tree_objects;
    mod update_note;
    mod value_panel;
    mod workspace;

    /// 테스트의 설정 폴더와 메모리 키체인. 테스트가 끝날 때까지 들고 있어야 폴더가 남는다.
    struct Fixture {
        dir: TempDir,
        keychain: Arc<Keychain>,
        tunnels: Arc<FakeOpener>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().unwrap(),
                keychain: Arc::new(Keychain::in_memory()),
                tunnels: Arc::default(),
            }
        }

        /// 테스트의 사용자 폴더(`~`). 만들지는 않는다.
        fn home(&self) -> PathBuf {
            self.dir.path().join("home")
        }

        /// 테스트의 DBeaver 데이터 폴더(#74). 만들지는 않는다. 사용자의 DBeaver 파일을 읽지 않게 늘 준다.
        fn dbeaver(&self) -> PathBuf {
            self.dir.path().join("DBeaverData")
        }

        /// 연결 목록 파일 내용. 없으면 빈 문자열.
        fn file(&self) -> String {
            std::fs::read_to_string(self.dir.path().join(CONNECTIONS_FILE)).unwrap_or_default()
        }

        fn password(&self, id: ConnectionId) -> Option<String> {
            self.keychain
                .get_secret(id, SecretKind::Password)
                .unwrap()
                .map(|password| password.expose().to_owned())
        }
    }

    /// 이 OS의 절대 경로 글. Windows에서 `C:\dadb\{name}`, 그 밖에서 `/dadb/{name}`이다. 폼은 상대 경로의
    /// CA·키 파일을 받지 않는데(#72), Linux에서 `C:\…`는 상대 경로다.
    fn abs(name: &str) -> String {
        if cfg!(windows) {
            format!(r"C:\dadb\{name}")
        } else {
            format!("/dadb/{name}")
        }
    }

    /// [`open_raw`]로 창을 열고 에디터 되살리기(#50)가 끝날 때까지 기다린다. 그 전에는 에디터가 잠겨
    /// 입력을 받지 않는다.
    fn open_with(
        cx: &mut TestAppContext,
        fixture: &Fixture,
        probes: Probes,
    ) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>) {
        let opened = open_raw(cx, fixture, probes);
        wait_workspace(cx, &opened.1);
        attach_screen_reader(cx, opened.0);
        opened
    }

    /// 창을 열고 되살리기를 기다리지 않는다.
    fn open_unsettled(
        cx: &mut TestAppContext,
        fixture: &Fixture,
    ) -> (AnyWindowHandle, Entity<MainView>) {
        let (handle, view, _) = open_raw(cx, fixture, Probes::default());
        (handle, view)
    }

    /// 에디터 되살리기가 끝날 때까지 기다린다.
    fn wait_workspace(cx: &mut TestAppContext, view: &Entity<MainView>) {
        settle(cx, |cx| {
            cx.update(|cx| view.read(cx).workspace.read(cx).is_settled())
        });
    }

    /// 실제 앱처럼 `Root`로 감싼 1280×800 창을 연다. 드라이버는 가짜다.
    fn open_raw(
        cx: &mut TestAppContext,
        fixture: &Fixture,
        probes: Probes,
    ) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>) {
        let driver = FakeDriver::default();
        let state = Arc::clone(&driver.state);
        let storage = Storage {
            config_dir: Some(fixture.dir.path().to_owned()),
            keychain: Arc::clone(&fixture.keychain),
            tunnels: Arc::clone(&fixture.tunnels) as Arc<dyn TunnelOpener>,
            home: Some(fixture.home()),
            dbeaver: DbeaverDir::Given(fixture.dbeaver()),
            layout: dadb_config::read_layout(fixture.dir.path()),
            theme: dadb_config::read_settings(fixture.dir.path())
                .settings
                .display
                .theme,
        };
        let (handle, view) = open_window(cx, |window, cx| {
            cx.new(|cx| MainView::new(window, cx, probes, vec![Arc::new(driver)], storage))
        });
        (handle, view, state)
    }

    /// 여러 가짜 드라이버로 창을 연다. 드라이버 순서가 목록 순서다.
    fn open_with_drivers(
        cx: &mut TestAppContext,
        fixture: &Fixture,
        probes: Probes,
        drivers: Vec<FakeDriver>,
    ) -> (AnyWindowHandle, Entity<MainView>) {
        let drivers = drivers
            .into_iter()
            .map(|driver| Arc::new(driver) as Arc<dyn Driver>)
            .collect();
        open_with_engines(cx, fixture, probes, drivers)
    }

    /// 어떤 드라이버로든 창을 연다.
    fn open_with_engines(
        cx: &mut TestAppContext,
        fixture: &Fixture,
        probes: Probes,
        drivers: Vec<Arc<dyn Driver>>,
    ) -> (AnyWindowHandle, Entity<MainView>) {
        let storage = Storage {
            config_dir: Some(fixture.dir.path().to_owned()),
            keychain: Arc::clone(&fixture.keychain),
            tunnels: Arc::clone(&fixture.tunnels) as Arc<dyn TunnelOpener>,
            home: Some(fixture.home()),
            dbeaver: DbeaverDir::Given(fixture.dbeaver()),
            layout: dadb_config::read_layout(fixture.dir.path()),
            theme: dadb_config::read_settings(fixture.dir.path())
                .settings
                .display
                .theme,
        };
        let opened = open_window(cx, |window, cx| {
            cx.new(|cx| MainView::new(window, cx, probes, drivers, storage))
        });
        wait_workspace(cx, &opened.1);
        attach_screen_reader(cx, opened.0);
        opened
    }

    fn open_main_view(
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
        // 세션 작업은 tokio 스레드, 파일·키체인은 dadb-io 스레드에서 돈다. GPUI 테스트 실행기가 바깥
        // 스레드의 깨우기를 기다리게 한다.
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fixture = Fixture::new();
        let (handle, view, state) = open_with(cx, &fixture, Probes::default());
        (handle, view, state, fixture)
    }

    /// `done`이 참이 될 때까지 GPUI 작업을 돌린다. 다른 스레드의 일은 `run_until_parked`가 기다리지
    /// 않으므로 실제 시간으로 잠깐씩 쉬며 되풀이한다(최대 20초). 빠른지 보는 제한이 아니라 멈춘 시험을
    /// 끝내는 제한이다. 진짜 프로세스를 띄우는 시험은 PC가 바쁘면 5초를 넘는다(#224).
    fn settle(cx: &mut TestAppContext, done: impl FnMut(&mut TestAppContext) -> bool) {
        settle_within(cx, Duration::from_secs(20), done);
    }

    /// [`settle`]과 같고 최대 `limit`까지 기다린다. 일이 큰 경우(10만 행을 끝까지 받기)에 쓴다.
    fn settle_within(
        cx: &mut TestAppContext,
        limit: Duration,
        mut done: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(start.elapsed() < limit, "{limit:?} 안에 조건이 맞아야 한다");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn connection_status(cx: &mut TestAppContext, view: &Entity<MainView>) -> ConnectionStatus {
        cx.update(|cx| view.read(cx).panel.read(cx).status().clone())
    }

    fn store_state(cx: &mut TestAppContext, view: &Entity<MainView>) -> StoreState {
        cx.update(|cx| view.read(cx).store.read(cx).state().clone())
    }

    fn profiles(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<ConnectionProfile> {
        cx.update(|cx| view.read(cx).store.read(cx).profiles().to_vec())
    }

    /// 연결 목록을 다 읽을 때까지 기다린다.
    fn wait_ready(cx: &mut TestAppContext, view: &Entity<MainView>) {
        settle(cx, |cx| store_state(cx, view) == StoreState::Ready);
    }

    /// 연결 목록·키체인·작업 공간 일을 하는 스레드를 붙잡는다. 돌려준 송신자로 보내면(또는 버리면) 놓는다.
    /// 그동안 보낸 키체인 읽기는 기다린다.
    fn hold_io(cx: &mut TestAppContext, view: &Entity<MainView>) -> std::sync::mpsc::Sender<()> {
        let io = cx
            .update(|cx| view.read(cx).workspace.read(cx).worker())
            .unwrap();
        let (release, held) = std::sync::mpsc::channel::<()>();
        drop(io.run(move || {
            held.recv().ok();
        }));
        release
    }

    /// 보낸 파일·키체인 작업이 모두 끝날 때까지 기다린다.
    fn wait_saved(cx: &mut TestAppContext, view: &Entity<MainView>) {
        settle(cx, |cx| {
            cx.update(|cx| view.read(cx).store.read(cx).is_idle())
        });
    }

    /// 실제 앱처럼 한 프레임을 그린다. 바뀌었다고 알리지 않은 패널은 지난 프레임을 다시 쓰므로, 화면에서 읽은 값으로
    /// 빠진 알림을 볼 수 있다. 시험 도구의 `render_frame`은 모두 새로 그려 그런 문제를 가린다(#30).
    fn draw(window: &mut Window, cx: &mut App) {
        window.draw(cx).clear(cx);
    }

    fn render(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        cx.update_window(handle, |_, window, cx| draw(window, cx))
            .unwrap();
    }

    fn click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(handle, |_, window, cx| window.click(id, cx))
            .unwrap();
    }

    fn shown(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        id: impl Into<ElementId>,
    ) -> Option<String> {
        let id = id.into();
        cx.update_window(handle, |_, window, cx| {
            draw(window, cx);
            window
                .try_find(id)
                .and_then(|element| element.value().map(str::to_owned))
        })
        .unwrap()
    }

    fn exists(cx: &mut TestAppContext, handle: AnyWindowHandle, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        cx.update_window(handle, |_, window, cx| {
            draw(window, cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    }

    /// `id`(패널 버튼)를 눌러 연결 대화상자를 열고 그 폼을 돌려준다.
    fn open_form(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        id: &'static str,
    ) -> Entity<ConnectionForm> {
        click(cx, handle, id);
        settle(cx, |cx| exists(cx, handle, "conn-form-save"));
        cx.update(|cx| {
            view.read(cx)
                .dialog_form
                .as_ref()
                .and_then(gpui_kit::WeakEntity::upgrade)
                .unwrap()
        })
    }

    fn fill(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        form: &Entity<ConnectionForm>,
        values: &[(FormField, &str)],
    ) {
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.fill(values, window, cx));
        })
        .unwrap();
    }

    /// 새 연결 대화상자로 연결을 저장하고 파일·키체인 쓰기가 끝날 때까지 기다린다.
    fn add_connection(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        name: &str,
        password: &str,
    ) -> ConnectionId {
        wait_ready(cx, view);
        let form = open_form(cx, handle, view, "conn-new");
        fill(
            cx,
            handle,
            &form,
            &[(FormField::Name, name), (FormField::Password, password)],
        );
        click(cx, handle, "conn-form-save");
        wait_saved(cx, view);
        profiles(cx, view)
            .iter()
            .find(|profile| profile.name == name)
            .map(|profile| profile.id)
            .unwrap()
    }

    fn select(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
        click(cx, handle, ("conn-item", index));
    }

    /// 첫 저장된 연결(없으면 만든다)의 키체인 비밀번호를 `password`로 바꾸고, 목록에서 고른 뒤 연결
    /// 버튼을 눌러 연결 시도가 끝날 때까지 돌린다. 이미 연결된 항목이면 다시 연결한다.
    fn connect_with(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        state: &FakeState,
        password: &str,
    ) -> ConnectionStatus {
        wait_ready(cx, view);
        let store = cx.update(|cx| view.read(cx).store.clone());
        let profile = profiles(cx, view).first().cloned().unwrap_or_else(|| {
            let id = cx.update(|cx| store.read(cx).new_id());
            ConnectionProfile {
                id,
                name: "로컬 PG".into(),
                driver: "fake".into(),
                target: ProfileTarget::Network(NetworkProfile {
                    host: "localhost".into(),
                    port: 5432,
                    login: LoginMethod::Password,
                    user: "postgres".into(),
                    database: "postgres".into(),
                    password: PasswordStorage::Keychain,
                    tls: TlsMode::Prefer,
                    client_cert: None,
                    ssh: None,
                    proxy: None,
                }),
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                commit: dadb_core::CommitMode::Auto,
            }
        });
        store.update(cx, |store, cx| {
            store.upsert(
                profile,
                SecretChanges::password(SecretChange::Set(Password::new(password))),
                cx,
            );
        });
        wait_saved(cx, view);
        let before = state.connects.load(Ordering::SeqCst);
        cx.update_window(handle, |_, window, cx| {
            window.click(("conn-item", 0usize), cx);
            window.click("conn-connect", cx);
        })
        .unwrap();
        settle(cx, |cx| {
            state.connects.load(Ordering::SeqCst) > before
                && !matches!(
                    connection_status(cx, view),
                    ConnectionStatus::Disconnected | ConnectionStatus::Connecting { .. }
                )
        });
        connection_status(cx, view)
    }

    fn set_tls(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        form: &Entity<ConnectionForm>,
        kind: TlsKind,
    ) {
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_tls(kind, window, cx));
        })
        .unwrap();
    }

    /// 새 연결 대화상자로 TLS 모드와 CA 파일을 정해 연결을 저장한다.
    fn add_tls_connection(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        values: &[(FormField, &str)],
        kind: TlsKind,
    ) {
        wait_ready(cx, view);
        let form = open_form(cx, handle, view, "conn-new");
        set_tls(cx, handle, &form, kind);
        fill(cx, handle, &form, values);
        click(cx, handle, "conn-form-save");
        wait_saved(cx, view);
    }

    /// 목록의 `index`번째 연결을 고르고 연결 버튼을 눌러 연결 시도가 끝날 때까지 돌린다.
    fn connect_item(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        state: &FakeState,
        index: usize,
    ) -> ConnectionStatus {
        let before = state.connects.load(Ordering::SeqCst);
        cx.update_window(handle, |_, window, cx| {
            window.click(("conn-item", index), cx);
            window.click("conn-connect", cx);
        })
        .unwrap();
        settle(cx, |cx| {
            state.connects.load(Ordering::SeqCst) > before
                && !matches!(
                    connection_status(cx, view),
                    ConnectionStatus::Disconnected | ConnectionStatus::Connecting { .. }
                )
        });
        connection_status(cx, view)
    }

    /// 요소를 누를 수 없는지. 누를 수 있는 요소는 `disabled()`가 값을 주지 않는다.
    fn disabled(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        id: impl Into<gpui_kit::ElementId>,
    ) -> bool {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).disabled() == Some(true)
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn new_connection_defaults_to_prefer(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        wait_ready(cx, &view);

        let form = open_form(cx, handle, &view, "conn-new");

        let (selected, ca_enabled) = cx.update(|cx| {
            let form = form.read(cx);
            (form.selected_tls(cx), form.ca_file_enabled(cx))
        });
        assert_eq!(selected, Some(TlsKind::Prefer));
        assert!(!ca_enabled);
        assert_eq!(
            shown(cx, handle, "conn-form-tls-help").as_deref(),
            Some("서버가 받으면 암호화합니다. 인증서는 검증하지 않습니다")
        );
    }

    #[gpui_kit::test]
    fn ca_file_enabled_only_for_verify_modes(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");

        for kind in TlsKind::ALL {
            set_tls(cx, handle, &form, kind);

            let (selected, ca_enabled) = cx.update(|cx| {
                let form = form.read(cx);
                (form.selected_tls(cx), form.ca_file_enabled(cx))
            });
            assert_eq!(selected, Some(kind));
            assert_eq!(ca_enabled, kind.uses_ca_file(), "{kind:?}");
            assert_eq!(
                disabled(cx, handle, "conn-form-ca-browse"),
                !kind.uses_ca_file(),
                "{kind:?}"
            );
            assert_eq!(
                shown(cx, handle, "conn-form-tls-help").as_deref(),
                Some(kind.description())
            );
        }
    }

    #[gpui_kit::test]
    fn verify_ca_without_ca_file_shows_error_and_keeps_dialog(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        let form = open_form(cx, handle, &view, "conn-new");
        set_tls(cx, handle, &form, TlsKind::VerifyCa);

        click(cx, handle, "conn-form-save");
        cx.run_until_parked();

        assert_eq!(
            shown(cx, handle, "conn-form-error").as_deref(),
            Some("CA만 검증하려면 CA 파일을 지정하세요")
        );
        assert!(exists(cx, handle, "conn-form-save"));
        assert!(matches!(
            connection_status(cx, &view),
            ConnectionStatus::Connected { .. }
        ));
    }

    #[gpui_kit::test]
    fn switching_mode_keeps_typed_ca_file(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        set_tls(cx, handle, &form, TlsKind::VerifyFull);
        fill(
            cx,
            handle,
            &form,
            &[(FormField::CaFile, r"C:\certs\ca.pem")],
        );

        set_tls(cx, handle, &form, TlsKind::Require);
        set_tls(cx, handle, &form, TlsKind::VerifyFull);
        let typed = cx.update(|cx| form.read(cx).input(cx).ca_file);
        assert_eq!(typed, r"C:\certs\ca.pem");

        set_tls(cx, handle, &form, TlsKind::Require);
        fill(cx, handle, &form, &[(FormField::Name, "필수 PG")]);
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        let file = fx.file();
        assert!(file.contains(r#"tls = "require""#), "{file}");
        assert!(!file.contains("tls_ca_file"), "{file}");
    }

    /// 연결하기 전에 CA 경로의 `~`를 사용자 폴더로 푼다(#72). 파일에는 `~` 그대로다.
    #[gpui_kit::test]
    fn saved_tls_mode_reaches_driver(cx: &mut TestAppContext) {
        let (handle, view, state, fx) = open_main_view(cx);
        add_tls_connection(
            cx,
            handle,
            &view,
            &[
                (FormField::Name, "검증 PG"),
                (FormField::Password, "pw"),
                (FormField::CaFile, "~/certs/ca.pem"),
            ],
            TlsKind::VerifyFull,
        );
        assert!(
            fx.file().contains("tls_ca_file = \"~/certs/ca.pem\""),
            "{}",
            fx.file()
        );

        let status = connect_item(cx, handle, &view, &state, 0);

        assert!(
            matches!(status, ConnectionStatus::Connected { .. }),
            "{status:?}"
        );
        assert_eq!(
            *state.last_tls.lock().unwrap(),
            Some(TlsMode::VerifyFull {
                ca_file: Some(fx.home().join("certs/ca.pem"))
            })
        );
    }

    /// 손으로 고친 파일의 상대 CA 경로는 비밀값을 읽기 전에 거절하고 까닭을 보인다(#72 19-4).
    #[gpui_kit::test]
    fn relative_ca_file_is_refused_before_connect(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let id = ConnectionId(7);
        let profile = ConnectionProfile {
            id,
            name: "손 PG".into(),
            driver: "fake".into(),
            target: ProfileTarget::Network(NetworkProfile {
                host: "localhost".into(),
                port: 5432,
                login: LoginMethod::Password,
                user: "postgres".into(),
                database: "postgres".into(),
                password: PasswordStorage::Keychain,
                tls: TlsMode::VerifyFull {
                    ca_file: Some("certs/ca.pem".into()),
                },
                client_cert: None,
                ssh: None,
                proxy: None,
            }),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: dadb_core::CommitMode::Auto,
        };
        dadb_config::save_connections(
            fx.dir.path(),
            &dadb_config::ConnectionList::new(vec![profile]),
        )
        .unwrap();
        // 키체인을 읽으면 이유를 단 묻는 창이 뜬다. 거절은 그 전이어야 한다.
        fx.keychain.fail_always(id, SecretKind::Password);
        let (handle, view, state) = open_with(cx, &fx, Probes::default());
        wait_ready(cx, &view);

        double_click(cx, handle, 0);
        settle(cx, |cx| {
            matches!(
                connection_status(cx, &view),
                ConnectionStatus::Failed { .. }
            )
        });

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Failed {
                message: "CA 파일 경로가 상대 경로라 연결하지 않았습니다: certs/ca.pem. 연결을 \
                    편집해 절대 경로로 바꾸세요"
                    .into()
            }
        );
        let_settle(cx);
        assert!(!exists(cx, handle, "conn-prompt-connect"));
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    fn edit_dialog_shows_saved_tls_mode(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        add_tls_connection(
            cx,
            handle,
            &view,
            &[
                (FormField::Name, "터널 PG"),
                (FormField::CaFile, &abs("server-ca.pem")),
            ],
            TlsKind::VerifyCa,
        );
        select(cx, handle, 0);

        let form = open_form(cx, handle, &view, "conn-edit");

        let (selected, ca_enabled, ca_file) = cx.update(|cx| {
            let form = form.read(cx);
            (
                form.selected_tls(cx),
                form.ca_file_enabled(cx),
                form.input(cx).ca_file,
            )
        });
        assert_eq!(selected, Some(TlsKind::VerifyCa));
        assert!(ca_enabled);
        assert_eq!(ca_file, abs("server-ca.pem"));
    }

    #[gpui_kit::test]
    fn status_shows_tls_or_plain(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_tls_connection(
            cx,
            handle,
            &view,
            &[(FormField::Name, "평문 PG"), (FormField::Password, "pw")],
            TlsKind::Disable,
        );
        add_tls_connection(
            cx,
            handle,
            &view,
            &[(FormField::Name, "TLS PG"), (FormField::Password, "pw")],
            TlsKind::Prefer,
        );

        connect_item(cx, handle, &view, &state, 0);
        assert_eq!(
            shown(cx, handle, "conn-status").as_deref(),
            Some("연결됨: 평문 PG · 암호화 안 됨")
        );
        connect_item(cx, handle, &view, &state, 1);
        assert_eq!(
            shown(cx, handle, "conn-status").as_deref(),
            Some("연결됨: TLS PG · TLS")
        );
    }

    #[gpui_kit::test]
    fn tls_failure_is_shown_in_status(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_tls_connection(
            cx,
            handle,
            &view,
            &[
                (FormField::Name, "원격 PG"),
                (FormField::Host, "tls-untrusted"),
                (FormField::Password, "s3cr3t-77"),
            ],
            TlsKind::VerifyFull,
        );

        let status = connect_item(cx, handle, &view, &state, 0);

        assert!(
            matches!(status, ConnectionStatus::Failed { .. }),
            "{status:?}"
        );
        let shown = shown(cx, handle, "conn-status").unwrap_or_default();
        assert!(
            shown.starts_with("연결 실패: 서버 인증서를 발급한 기관을 신뢰할 수 없습니다."),
            "{shown}"
        );
        assert!(!shown.contains("s3cr3t-77"), "{shown}");
    }

    #[gpui_kit::test]
    fn empty_store_shows_empty_message(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);

        wait_ready(cx, &view);

        assert_eq!(
            shown(cx, handle, "conn-empty").as_deref(),
            Some("저장된 연결이 없습니다")
        );
    }

    #[gpui_kit::test]
    fn new_connection_is_listed_and_saved(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);

        let id = add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");

        assert!(exists(cx, handle, ("conn-item", 0usize)));
        assert_eq!(
            shown(cx, handle, ("conn-name", 0usize)).as_deref(),
            Some("로컬 PG")
        );
        let file = fx.file();
        assert!(file.contains("로컬 PG"), "{file}");
        assert!(!file.contains("s3cr3t-77"), "{file}");
        assert_eq!(fx.password(id).as_deref(), Some("s3cr3t-77"));
    }

    #[gpui_kit::test]
    fn connections_survive_reopening(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        add_connection(cx, handle, &view, "로컬 PG", "pw");
        drop(view);
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();

        let (handle, view, _) = open_with(cx, &fx, Probes::default());
        wait_ready(cx, &view);

        assert_eq!(
            profiles(cx, &view)
                .iter()
                .map(|profile| profile.name.as_str())
                .collect::<Vec<_>>(),
            ["로컬 PG"]
        );
        assert_eq!(
            shown(cx, handle, ("conn-name", 0usize)).as_deref(),
            Some("로컬 PG")
        );
    }

    #[gpui_kit::test]
    fn invalid_port_keeps_dialog_open(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");

        fill(cx, handle, &form, &[(FormField::Port, "abc")]);
        click(cx, handle, "conn-form-save");
        cx.run_until_parked();

        assert_eq!(
            shown(cx, handle, "conn-form-error").as_deref(),
            Some("포트는 1~65535 사이의 숫자로 입력하세요")
        );
        assert!(exists(cx, handle, "conn-form-save"));
        assert_eq!(profiles(cx, &view), [] as [ConnectionProfile; 0]);
    }

    #[gpui_kit::test]
    fn editing_keeps_password_when_left_blank(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        let id = add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");
        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");

        fill(cx, handle, &form, &[(FormField::Name, "로컬 PG 2")]);
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        assert_eq!(fx.password(id).as_deref(), Some("s3cr3t-77"));
        assert!(fx.file().contains("로컬 PG 2"), "{}", fx.file());
        assert_eq!(profiles(cx, &view).len(), 1);
    }

    /// 저장된 비밀번호를 빈 비밀번호로 바꿀 수 있다(#72 18-24). 확인란은 키체인에 둔 연결의 편집에서만 보인다.
    #[gpui_kit::test]
    fn password_can_be_cleared_to_empty(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        let id = add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");
        save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");
        assert!(exists(cx, handle, "conn-clear-password"));
        fill(cx, handle, &form, &[(FormField::Password, "typed")]);

        click(cx, handle, "conn-clear-password");

        let (typed, enabled, hint) = cx.update(|cx| {
            let form = form.read(cx);
            (
                form.typed_password(cx),
                form.password_enabled(cx),
                form.password_placeholder(cx),
            )
        });
        assert_eq!(typed.as_ref(), "");
        assert!(!enabled);
        assert_eq!(hint, None);
        // 키체인에 두지 않으면 확인란이 없다.
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_save_password(false, window, cx));
        })
        .unwrap();
        assert!(!exists(cx, handle, "conn-clear-password"));
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_save_password(true, window, cx));
        })
        .unwrap();
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);
        assert_eq!(fx.password(id).as_deref(), Some(""));

        // 새 연결과 "연결할 때 묻기" 연결의 편집에는 확인란이 없다.
        wait_dialog_closed(cx, handle);
        open_form(cx, handle, &view, "conn-new");
        assert!(!exists(cx, handle, "conn-clear-password"));
        click(cx, handle, "conn-form-cancel");
        wait_dialog_closed(cx, handle);
        select(cx, handle, 1);
        open_form(cx, handle, &view, "conn-edit");
        assert!(!exists(cx, handle, "conn-clear-password"));
    }

    /// 연결 대화상자와 묻는 창은 바깥을 눌러도 닫히지 않는다(#72 18-16).
    #[gpui_kit::test]
    fn outside_click_keeps_connection_dialog(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");
        save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
        wait_dialog_closed(cx, handle);
        select(cx, handle, 0);
        open_form(cx, handle, &view, "conn-edit");

        click(cx, handle, "conn-status");
        wait_dialog_closed(cx, handle);

        assert!(exists(cx, handle, "conn-form-save"));
        click(cx, handle, "conn-form-cancel");
        wait_dialog_closed(cx, handle);
        assert!(!exists(cx, handle, "conn-form-save"));

        double_click(cx, handle, 1);
        wait_prompt(cx, handle);
        click(cx, handle, "conn-status");
        wait_dialog_closed(cx, handle);

        assert!(exists(cx, handle, "conn-prompt-connect"));
    }

    /// 닫는 애니메이션이 끝날 때까지 시계를 넘기고 그린다.
    fn wait_dialog_closed(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        let_settle(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        let_settle(cx);
        render(cx, handle);
        let_settle(cx);
    }

    /// 대화상자를 닫으면 폼(친 비밀번호가 든 입력란)이 버려진다(#72 18-15, 29-4).
    #[gpui_kit::test]
    fn closed_dialog_drops_form(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");
        save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");
        fill(cx, handle, &form, &[(FormField::Password, "typed-secret")]);
        drop(form);

        click(cx, handle, "conn-form-cancel");
        wait_dialog_closed(cx, handle);

        let alive = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let view = view.read(cx);
                let form = view
                    .dialog_form
                    .as_ref()
                    .and_then(gpui_kit::WeakEntity::upgrade);
                let prompt = view.prompt.as_ref().and_then(gpui_kit::WeakEntity::upgrade);
                (form.is_some(), prompt.is_some())
            })
        };
        assert_eq!(alive(cx), (false, false));

        double_click(cx, handle, 1);
        wait_prompt(cx, handle);
        assert_eq!(alive(cx), (false, true));
        click(cx, handle, "conn-prompt-cancel");
        wait_dialog_closed(cx, handle);

        assert_eq!(alive(cx), (false, false));
    }

    #[gpui_kit::test]
    fn edit_form_shows_blank_password_hint(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");
        select(cx, handle, 0);

        let form = open_form(cx, handle, &view, "conn-edit");

        let (typed, hint) = cx.update(|cx| {
            let form = form.read(cx);
            (form.typed_password(cx), form.password_placeholder(cx))
        });
        assert_eq!(typed.as_ref(), "");
        assert_eq!(hint.as_deref(), Some("비워 두면 바꾸지 않습니다"));
    }

    #[gpui_kit::test]
    fn switching_to_ask_deletes_keychain_entry(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        let id = add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");
        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");

        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_save_password(false, window, cx));
        })
        .unwrap();
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        assert_eq!(fx.password(id), None);
        assert!(fx.file().contains(r#"password = "ask""#), "{}", fx.file());
    }

    #[gpui_kit::test]
    fn delete_asks_then_removes(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        let id = add_connection(cx, handle, &view, "로컬 PG", "s3cr3t-77");
        select(cx, handle, 0);

        click(cx, handle, "conn-delete");
        settle(cx, |cx| exists(cx, handle, "conn-delete-cancel"));
        click(cx, handle, "conn-delete-cancel");
        wait_saved(cx, &view);
        assert_eq!(profiles(cx, &view).len(), 1);

        click(cx, handle, "conn-delete");
        settle(cx, |cx| exists(cx, handle, "conn-delete-confirm"));
        click(cx, handle, "conn-delete-confirm");
        wait_saved(cx, &view);

        assert_eq!(profiles(cx, &view), [] as [ConnectionProfile; 0]);
        assert!(!fx.file().contains("로컬 PG"), "{}", fx.file());
        assert_eq!(fx.password(id), None);
    }

    #[gpui_kit::test]
    fn rapid_edits_leave_last_state_in_file(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        let id = add_connection(cx, handle, &view, "로컬 PG", "pw");
        let store = cx.update(|cx| view.read(cx).store.clone());
        let profile = profiles(cx, &view)[0].clone();

        store.update(cx, |store, cx| {
            for i in 1..=20 {
                let mut edited = profile.clone();
                edited.name = format!("이름 {i}");
                store.upsert(edited, SecretChanges::password(SecretChange::Keep), cx);
            }
        });
        wait_saved(cx, &view);

        let saved = dadb_config::parse_connections(&fx.file())
            .unwrap()
            .into_connections();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, id);
        assert_eq!(saved[0].name, "이름 20");
    }

    /// 저장소의 마지막 저장 실패 문구.
    fn store_error(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<String> {
        cx.update(|cx| view.read(cx).store.read(cx).save_error().map(str::to_owned))
    }

    /// 첫 프로필의 이름을 바꾸고 비밀번호 일 `change`와 함께 저장하고 끝나기를 기다린다.
    fn resave(cx: &mut TestAppContext, view: &Entity<MainView>, name: &str, change: SecretChange) {
        let store = cx.update(|cx| view.read(cx).store.clone());
        let mut profile = profiles(cx, view)[0].clone();
        profile.name = name.into();
        store.update(cx, |store, cx| {
            store.upsert(profile, SecretChanges::password(change), cx);
        });
        wait_saved(cx, view);
    }

    /// 연결 파일 자리에 폴더를 두어 읽기와 쓰기가 실패하게 한다. 돌려받은 내용으로 [`restore_file`]한다.
    fn break_file(fx: &Fixture) -> String {
        let path = fx.dir.path().join(CONNECTIONS_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        text
    }

    fn restore_file(fx: &Fixture, text: &str) {
        let path = fx.dir.path().join(CONNECTIONS_FILE);
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, text).unwrap();
    }

    #[gpui_kit::test]
    fn failed_save_keeps_keychain_work_for_next_save(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        let id = save_profile(
            cx,
            &view,
            "로컬 PG",
            PasswordStorage::Keychain,
            Some("old-pw"),
        );
        let text = break_file(&fx);

        resave(
            cx,
            &view,
            "로컬 PG 2",
            SecretChange::Set(Password::new("new-pw")),
        );

        let error = shown(cx, handle, "conn-store-error").unwrap_or_default();
        assert!(
            error.starts_with("연결 목록을 저장하지 못했습니다"),
            "{error}"
        );
        // 파일에 없는 변경의 비밀번호를 키체인에 먼저 쓰지 않는다.
        assert_eq!(fx.password(id).as_deref(), Some("old-pw"));

        restore_file(&fx, &text);
        resave(cx, &view, "로컬 PG 3", SecretChange::Keep);

        assert_eq!(store_error(cx, &view), None);
        assert_eq!(fx.password(id).as_deref(), Some("new-pw"));
        assert!(fx.file().contains("로컬 PG 3"), "{}", fx.file());
    }

    #[gpui_kit::test]
    fn failed_remove_deletes_password_on_next_save(cx: &mut TestAppContext) {
        let (_, view, _, fx) = open_main_view(cx);
        let gone = save_profile(
            cx,
            &view,
            "지울 PG",
            PasswordStorage::Keychain,
            Some("pw-1"),
        );
        save_profile(
            cx,
            &view,
            "남길 PG",
            PasswordStorage::Keychain,
            Some("pw-2"),
        );
        let store = cx.update(|cx| view.read(cx).store.clone());
        let text = break_file(&fx);

        store.update(cx, |store, cx| store.remove(gone, cx));
        wait_saved(cx, &view);

        assert!(store_error(cx, &view).is_some());
        // 파일에는 아직 그 연결이 있어, 다시 열면 그 비밀번호로 연결할 수 있어야 한다.
        assert_eq!(fx.password(gone).as_deref(), Some("pw-1"));

        restore_file(&fx, &text);
        resave(cx, &view, "남길 PG 2", SecretChange::Keep);

        assert_eq!(store_error(cx, &view), None);
        assert_eq!(fx.password(gone), None);
        assert!(!fx.file().contains("지울 PG"), "{}", fx.file());
    }

    #[gpui_kit::test]
    fn connect_after_failed_save_uses_pending_password(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        // 가짜 드라이버는 wrong으로 시작하는 비밀번호를 거절한다.
        let id = save_profile(
            cx,
            &view,
            "로컬 PG",
            PasswordStorage::Keychain,
            Some("wrong-old"),
        );
        break_file(&fx);
        resave(
            cx,
            &view,
            "로컬 PG",
            SecretChange::Set(Password::new("pw-new")),
        );
        assert!(store_error(cx, &view).is_some());

        double_click(cx, handle, 0);

        wait_connected(cx, &view);
        assert_eq!(fx.password(id).as_deref(), Some("wrong-old"));
    }

    #[gpui_kit::test]
    fn keychain_write_failure_removes_old_password(cx: &mut TestAppContext) {
        let (handle, view, state, fx) = open_main_view(cx);
        let id = save_profile(
            cx,
            &view,
            "로컬 PG",
            PasswordStorage::Keychain,
            Some("old-pw"),
        );
        // 쓰기 한 번만 실패한다. 이어서 옛 항목을 지우는 일은 된다.
        fx.keychain
            .fail_next(id, SecretKind::Password, InjectedFailure::Access);

        resave(
            cx,
            &view,
            "로컬 PG",
            SecretChange::Set(Password::new("new-pw")),
        );

        assert_eq!(fx.password(id), None);
        let error = store_error(cx, &view).unwrap_or_default();
        assert!(
            error.starts_with("비밀번호를 키체인에 저장하지 못했습니다:"),
            "{error}"
        );
        assert!(error.ends_with("연결할 때 묻습니다"), "{error}");
        assert!(!error.contains("new-pw"), "{error}");

        double_click(cx, handle, 0);
        wait_prompt(cx, handle);
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    fn keychain_write_and_delete_failure_tells_old_password_stays(cx: &mut TestAppContext) {
        let (_, view, _, fx) = open_main_view(cx);
        let id = save_profile(
            cx,
            &view,
            "로컬 PG",
            PasswordStorage::Keychain,
            Some("old-pw"),
        );
        fx.keychain.fail_always(id, SecretKind::Password);

        resave(
            cx,
            &view,
            "로컬 PG",
            SecretChange::Set(Password::new("new-pw")),
        );
        fx.keychain.stop_failing(id, SecretKind::Password);

        assert_eq!(fx.password(id).as_deref(), Some("old-pw"));
        let error = store_error(cx, &view).unwrap_or_default();
        assert!(
            error.starts_with(
                "비밀번호를 키체인에 저장하지 못했고 이전 비밀번호도 지우지 못했습니다:"
            ),
            "{error}"
        );
        assert!(
            error.ends_with("연결하면 이전 비밀번호를 씁니다"),
            "{error}"
        );
    }

    #[gpui_kit::test]
    fn file_changed_elsewhere_is_not_overwritten(cx: &mut TestAppContext) {
        let (_, view, _, fx) = open_main_view(cx);
        let id = save_profile(
            cx,
            &view,
            "로컬 PG",
            PasswordStorage::Keychain,
            Some("old-pw"),
        );
        let path = fx.dir.path().join(CONNECTIONS_FILE);
        let elsewhere = format!("{}\n# 다른 앱이 고쳤다\n", fx.file());
        std::fs::write(&path, &elsewhere).unwrap();

        resave(
            cx,
            &view,
            "로컬 PG 2",
            SecretChange::Set(Password::new("new-pw")),
        );

        assert_eq!(std::fs::read_to_string(&path).unwrap(), elsewhere);
        let error = store_error(cx, &view).unwrap_or_default();
        assert!(
            error.starts_with("다른 곳에서 연결 파일이 바뀌어 이 변경을 저장하지 않았습니다"),
            "{error}"
        );
        assert_eq!(fx.password(id).as_deref(), Some("old-pw"));
    }

    #[gpui_kit::test]
    fn unreadable_file_is_not_overwritten(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let path = fx.dir.path().join(CONNECTIONS_FILE);
        // 이 앱보다 새 형식의 파일.
        let newer = format!("version = {}\n", FORMAT_VERSION + 1);
        std::fs::write(&path, &newer).unwrap();

        let (handle, view, _) = open_with(cx, &fx, Probes::default());
        settle(cx, |cx| {
            matches!(store_state(cx, &view), StoreState::Unreadable { .. })
        });

        let message = shown(cx, handle, "conn-load-error").unwrap_or_default();
        assert!(message.contains("읽지 못했습니다"), "{message}");
        assert!(message.contains(&path.display().to_string()), "{message}");
        let new_disabled = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("conn-new").disabled()
            })
            .unwrap();
        assert_eq!(new_disabled, Some(true));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }

    #[gpui_kit::test]
    fn double_click_connects_with_keychain_password(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_connection(cx, handle, &view, "로컬 PG", "pw-1234");

        cx.update_window(handle, |_, window, cx| {
            window.double_click(("conn-item", 0usize), cx);
        })
        .unwrap();
        settle(cx, |cx| {
            matches!(
                connection_status(cx, &view),
                ConnectionStatus::Connected { .. }
            )
        });

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        // 연결 한 번에 에디터 연결과 트리 연결을 맺는다. 트리 연결은 연결됨 뒤에 맺는다.
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 2);
        let status = shown(cx, handle, "conn-status").unwrap_or_default();
        assert_eq!(status, "연결됨: 로컬 PG · TLS");
        assert!(!status.contains("pw-1234"));
    }

    #[gpui_kit::test]
    fn wrong_password_shows_server_message_without_password(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);

        let status = connect_with(cx, handle, &view, &state, "wrong-9b1c");

        let ConnectionStatus::Failed { message } = &status else {
            panic!("연결이 실패해야 한다: {status:?}");
        };
        assert!(message.contains("28P01"), "{message}");
        assert!(!status_text(&status).contains("wrong-9b1c"));
    }

    #[gpui_kit::test]
    fn dialog_password_field_is_masked(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        wait_ready(cx, &view);

        let form = open_form(cx, handle, &view, "conn-new");

        assert!(cx.update(|cx| form.read(cx).password_masked(cx)));
    }

    /// "비밀번호를 키체인에 저장"을 끄면 화면을 다시 그린 뒤에도 비밀번호 입력란을 쓸 수 없다.
    #[gpui_kit::test]
    fn turning_off_keychain_disables_password_field(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");

        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_save_password(false, window, cx));
        })
        .unwrap();
        render(cx, handle);

        assert!(!cx.update(|cx| form.read(cx).password_enabled(cx)));
    }

    fn executed(state: &FakeState) -> Vec<String> {
        state.executed.lock().unwrap().clone()
    }

    /// 쓰기 문장으로 분류되는 잠자기를 실행하고 실행 중 상태가 될 때까지 돌린다.
    fn start_write_sleep(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        state: &FakeState,
    ) {
        type_and_run(cx, handle, view, "update fake sleep where true");
        settle(cx, |cx| {
            matches!(query_state(cx, view), QueryState::Running { .. })
        });
        wait_executing(state, "update fake sleep where true");
    }

    /// 가짜 드라이버가 `sql`을 실행하기 시작할 때까지 기다린다. 세션이 문장을 시작하기 전에 누른 취소는
    /// 서버에 보내지 않고 그 실행을 건너뛰게 하므로, 취소 요청 수를 세는 테스트는 여기까지 기다린다.
    fn wait_executing(state: &FakeState, sql: &str) {
        let start = Instant::now();
        while !state.executed.lock().unwrap().iter().any(|s| s == sql) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{sql}이 실행되어야 한다"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_shown(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
        settle(cx, |cx| exists(cx, handle, id));
    }

    fn wait_gone(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
        settle(cx, |cx| !exists(cx, handle, id));
    }

    #[gpui_kit::test]
    fn risky_sql_asks_before_running(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);

        type_and_run(cx, handle, &view, "DELETE FROM orders");
        wait_shown(cx, handle, "risk-run");
        assert_eq!(executed(&state), [] as [String; 0]);
        assert_eq!(
            shown(cx, handle, ("risk-line", 0usize)).as_deref(),
            Some("WHERE 없는 DELETE라 모든 행을 지웁니다: orders")
        );
        assert_eq!(
            shown(cx, handle, ("risk-preview", 0usize)).as_deref(),
            Some("DELETE FROM orders")
        );
        click(cx, handle, "risk-cancel");
        wait_gone(cx, handle, "risk-run");
        assert_eq!(executed(&state), [] as [String; 0]);

        type_and_run(cx, handle, &view, "DELETE FROM orders");
        wait_shown(cx, handle, "risk-run");
        click(cx, handle, "risk-run");
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::CommandDone { .. })
        });
        assert_eq!(executed(&state), ["DELETE FROM orders"]);
    }

    #[gpui_kit::test]
    fn enter_and_ctrl_enter_do_not_run_risky_sql(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_and_run(cx, handle, &view, "DELETE FROM orders");
        wait_shown(cx, handle, "risk-run");

        cx.update_window(handle, |_, window, cx| {
            window.press("enter", cx);
            window.press("ctrl-enter", cx);
        })
        .unwrap();
        for _ in 0..5 {
            cx.run_until_parked();
            render(cx, handle);
        }

        assert!(exists(cx, handle, "risk-run"));
        assert_eq!(executed(&state), [] as [String; 0]);
        assert_eq!(query_state(cx, &view), QueryState::Idle);
    }

    #[gpui_kit::test]
    fn risk_dialog_shows_production_connection(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "운영 PG", true, false);
        connect_item(cx, handle, &view, &state, 0);

        type_and_run(cx, handle, &view, "DROP TABLE t");
        wait_shown(cx, handle, "risk-run");

        assert_eq!(
            shown(cx, handle, "risk-connection").as_deref(),
            Some("운영 PG에서 실행합니다")
        );
        assert_eq!(shown(cx, handle, "risk-tag").as_deref(), Some("운영"));
    }

    #[gpui_kit::test]
    fn read_only_connection_runs_risky_sql_without_asking(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
        connect_item(cx, handle, &view, &state, 0);

        run_sql(cx, handle, &view, "DELETE FROM orders");

        assert!(!exists(cx, handle, "risk-run"));
        assert_eq!(executed(&state), ["DELETE FROM orders"]);
        let status = status_line(cx, handle).unwrap_or_default();
        assert!(
            status.starts_with("오류: cannot execute DELETE in a read-only transaction"),
            "{status}"
        );
    }

    #[gpui_kit::test]
    fn read_only_lifting_is_blocked(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
        connect_item(cx, handle, &view, &state, 0);

        run_sql(cx, handle, &view, "SET default_transaction_read_only = off");

        assert_eq!(executed(&state), [] as [String; 0]);
        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("읽기 전용 연결입니다. 쓰려면 연결 편집에서 읽기 전용을 끄세요")
        );
    }

    /// 실행 중에 읽기 전용을 푸는 문장을 막으면, 다시 실행처럼 이전 실행을 취소한다. 그러지 않으면 그
    /// 실행의 상태를 잃어 더는 취소할 수 없다.
    #[gpui_kit::test]
    fn blocking_while_running_cancels_previous_run(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
        connect_item(cx, handle, &view, &state, 0);
        start_sleep(cx, handle, &view, &state);

        run_sql(
            cx,
            handle,
            &view,
            "SELECT current_setting('transaction_read_only')",
        );

        assert_eq!(query_state(cx, &view), QueryState::ReadOnlyBlocked);
        // 막는 것은 바로 보이고, 취소는 다른 스레드로 나간다.
        settle(cx, |_| state.cancels.load(Ordering::SeqCst) > 0);
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    /// 확인 창이 떠 있는 동안 연결이 바뀌면(기다리던 연결 요청이 끝남) 확인한 SQL을 새 연결로 보내지 않는다.
    /// 창에는 처음 연결의 이름이 보였다.
    #[gpui_kit::test]
    fn confirmed_sql_is_not_sent_after_connection_changed(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        let other = save_profile(cx, &view, "다른 PG", PasswordStorage::Keychain, Some("pw"));
        type_and_run(cx, handle, &view, "DELETE FROM orders");
        wait_shown(cx, handle, "risk-run");

        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                let tab = view.workspace.read(cx).active_key();
                view.connect_saved_now(LiveKey::Saved(other), tab, window, cx);
            });
        })
        .unwrap();
        settle(cx, |cx| {
            matches!(
                connection_status(cx, &view),
                ConnectionStatus::Connected { ref name, .. } if name == "다른 PG"
            )
        });
        click(cx, handle, "risk-run");
        wait_gone(cx, handle, "risk-run");
        for _ in 0..5 {
            cx.run_until_parked();
            render(cx, handle);
        }

        assert!(
            !executed(&state)
                .iter()
                .any(|sql| sql == "DELETE FROM orders"),
            "{:?}",
            executed(&state)
        );
    }

    #[gpui_kit::test]
    fn rerun_during_write_asks_first(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_write_sleep(cx, handle, &view, &state);

        type_and_run(cx, handle, &view, "select fake rows 10");
        wait_shown(cx, handle, "losing-keep");
        assert_eq!(
            shown(cx, handle, "running-preview").as_deref(),
            Some("update fake sleep where true")
        );
        click(cx, handle, "losing-keep");
        wait_gone(cx, handle, "losing-keep");
        assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);

        type_and_run(cx, handle, &view, "select fake rows 10");
        wait_shown(cx, handle, "losing-confirm");
        click(cx, handle, "losing-confirm");
        settle(cx, |cx| {
            query_state(cx, &view) == QueryState::Done { rows: 10 }
        });
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    fn rerun_during_read_does_not_ask(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);

        run_sql(cx, handle, &view, "select fake rows 10");

        assert!(!exists(cx, handle, "losing-keep"));
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    fn declining_second_dialog_keeps_running_write(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_write_sleep(cx, handle, &view, &state);

        type_and_run(cx, handle, &view, "DELETE FROM orders");
        wait_shown(cx, handle, "losing-confirm");
        click(cx, handle, "losing-confirm");
        wait_shown(cx, handle, "risk-cancel");
        click(cx, handle, "risk-cancel");
        wait_gone(cx, handle, "risk-run");

        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
        assert_eq!(executed(&state), ["update fake sleep where true"]);
    }

    #[gpui_kit::test]
    fn switching_connection_during_write_asks_before_password(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);
        start_write_sleep(cx, handle, &view, &state);

        double_click(cx, handle, 1);
        wait_shown(cx, handle, "losing-keep");
        assert!(!exists(cx, handle, "conn-prompt-connect"));
        click(cx, handle, "losing-keep");
        wait_gone(cx, handle, "losing-keep");

        assert!(!exists(cx, handle, "conn-prompt-connect"));
        assert!(matches!(
            connection_status(cx, &view),
            ConnectionStatus::Connected { ref name, .. } if name == "로컬 PG"
        ));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);

        double_click(cx, handle, 1);
        wait_shown(cx, handle, "losing-confirm");
        click(cx, handle, "losing-confirm");
        wait_prompt(cx, handle);
    }

    #[gpui_kit::test]
    fn delete_during_write_mentions_cancel(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_write_sleep(cx, handle, &view, &state);

        select(cx, handle, 0);
        click(cx, handle, "conn-delete");
        wait_shown(cx, handle, "conn-delete-confirm");

        assert_eq!(
            shown(cx, handle, "conn-delete-running").as_deref(),
            Some("실행 중인 쓰기 문장이 취소됩니다")
        );
        assert!(!exists(cx, handle, "losing-keep"));
    }

    #[gpui_kit::test]
    fn delete_while_idle_does_not_mention_cancel(cx: &mut TestAppContext) {
        let (handle, _, _, _fx) = connected(cx);

        select(cx, handle, 0);
        click(cx, handle, "conn-delete");
        wait_shown(cx, handle, "conn-delete-confirm");

        assert!(!exists(cx, handle, "conn-delete-running"));
    }

    /// 버튼의 접근성 이름(보이는 글자).
    /// 마지막으로 그린 프레임의 탭 줄에서 고른 탭의 이름.
    fn drawn_tab(window: &mut Window) -> Option<String> {
        let tabs = window.within("editor-tabs");
        (0usize..)
            .map_while(|ix| tabs.try_find(ix))
            .find(|tab| tab.selected() == Some(true))
            .and_then(|tab| tab.label().map(str::to_owned))
    }

    fn button_label(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &str) -> Option<String> {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find(id.to_owned())
                .and_then(|element| element.label().map(str::to_owned))
        })
        .unwrap()
    }

    /// `index`번째 항목을 고르고 연결 버튼을 누른다. 기다리지 않는다.
    fn press_connect(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
        cx.update_window(handle, |_, window, cx| {
            window.click(("conn-item", index), cx);
            window.click("conn-connect", cx);
        })
        .unwrap();
    }

    fn connected_name(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<String> {
        match connection_status(cx, view) {
            ConnectionStatus::Connected { name, .. } => Some(name),
            _ => None,
        }
    }

    const ROLLBACK_TEXT: &str = "커밋하지 않은 트랜잭션이 롤백됩니다";
    const FAILED_ROLLBACK_TEXT: &str =
        "실패한 트랜잭션이 롤백됩니다. ROLLBACK TO SAVEPOINT로 되살릴 수 있던 변경도 사라집니다";

    #[gpui_kit::test]
    fn status_line_shows_transaction(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "begin");
        let status = shown(cx, handle, "conn-status").unwrap_or_default();
        assert!(status.ends_with(" · 트랜잭션 안"), "{status}");

        run_sql(cx, handle, &view, "fake error");
        let status = shown(cx, handle, "conn-status").unwrap_or_default();
        assert!(
            status.ends_with(" · 실패한 트랜잭션(ROLLBACK 필요)"),
            "{status}"
        );

        run_sql(cx, handle, &view, "rollback");
        let status = shown(cx, handle, "conn-status").unwrap_or_default();
        assert!(!status.contains("트랜잭션"), "{status}");
    }

    #[gpui_kit::test]
    fn rolled_back_commit_shows_in_status_line(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        for commit in ["commit", "end"] {
            run_sql(cx, handle, &view, "begin");
            run_sql(cx, handle, &view, "fake error");
            run_sql(cx, handle, &view, commit);
            assert_eq!(
                status_line(cx, handle).as_deref(),
                Some(COMMIT_ROLLED_BACK_TEXT.get()),
                "{commit}"
            );
            let status = shown(cx, handle, "conn-status").unwrap_or_default();
            assert!(!status.contains("트랜잭션"), "{commit}: {status}");
        }

        run_sql(cx, handle, &view, "begin");
        run_sql(cx, handle, &view, "commit");
        assert_eq!(status_line(cx, handle).as_deref(), Some("완료"));
    }

    /// 스크립트 앞의 COMMIT이 롤백으로 끝나면 뒤 문장을 실행하지 않고, 멈췄다고 보인다.
    #[gpui_kit::test]
    fn script_stops_at_rolled_back_commit(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "begin");
        run_sql(cx, handle, &view, "fake error");
        type_sql(cx, handle, &view, "commit;\nfake update;");

        press_and_settle(cx, handle, &view, &["ctrl-a", "ctrl-enter"]);

        assert_eq!(executed(&state), ["begin", "fake error", "commit"]);
        assert_eq!(
            status_line(cx, handle),
            Some(format!("문장 1/2에서 멈춤: {COMMIT_ROLLED_BACK_TEXT}"))
        );
    }

    /// 트랜잭션 안에서 같은 연결을 다시 연결하면(연결 버튼) 롤백될 트랜잭션을 묻는다.
    #[gpui_kit::test]
    fn reconnect_in_transaction_asks_then_reconnects(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "begin");

        press_connect(cx, handle, 0);
        wait_shown(cx, handle, "losing-confirm");
        assert_eq!(
            shown(cx, handle, "losing-transaction").as_deref(),
            Some(ROLLBACK_TEXT)
        );
        assert!(!exists(cx, handle, "running-preview"));
        assert_eq!(
            button_label(cx, handle, "losing-confirm").as_deref(),
            Some("롤백하고 연결")
        );
        assert_eq!(
            button_label(cx, handle, "losing-keep").as_deref(),
            Some("돌아가기")
        );
        click(cx, handle, "losing-keep");
        wait_gone(cx, handle, "losing-keep");
        let status = shown(cx, handle, "conn-status").unwrap_or_default();
        assert!(status.ends_with(" · 트랜잭션 안"), "{status}");

        let before = state.connects.load(Ordering::SeqCst);
        press_connect(cx, handle, 0);
        wait_shown(cx, handle, "losing-confirm");
        click(cx, handle, "losing-confirm");
        settle(cx, |cx| {
            state.connects.load(Ordering::SeqCst) > before
                && connected_name(cx, &view).as_deref() == Some("로컬 PG")
        });
        let status = shown(cx, handle, "conn-status").unwrap_or_default();
        assert!(!status.contains("트랜잭션"), "{status}");
    }

    /// 다른 연결로 연결해도 지금 연결은 남는다(#62). 트랜잭션도 그대로라 묻지 않는다. 고른 탭만 새 연결을 쓴다.
    #[gpui_kit::test]
    fn connecting_other_keeps_transaction(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        let local = profiles(cx, &view)[0].id;
        save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
        run_sql(cx, handle, &view, "begin");

        double_click(cx, handle, 1);
        settle(cx, |cx| {
            connected_name(cx, &view).as_deref() == Some("원격 PG")
        });

        assert!(!exists(cx, handle, "losing-confirm"));
        let local_status = cx.update(|cx| {
            view.read(cx)
                .panel
                .read(cx)
                .status_of(LiveKey::Saved(local))
                .cloned()
        });
        assert!(
            matches!(
                local_status,
                Some(ConnectionStatus::Connected {
                    transaction: TransactionStatus::InTransaction,
                    ..
                })
            ),
            "{local_status:?}"
        );
        // 아래 상태 줄은 원격 PG를 보이므로, 로컬 PG의 열린 트랜잭션은 그 연결 행에 보인다(#62 최종 검토).
        assert_eq!(
            shown(cx, handle, ("conn-tx", 0usize)).as_deref(),
            Some("트랜잭션 안")
        );
        assert!(!exists(cx, handle, ("conn-tx", 1usize)));
    }

    #[gpui_kit::test]
    fn reconnect_in_failed_transaction_mentions_savepoint(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "begin");
        run_sql(cx, handle, &view, "fake error");

        press_connect(cx, handle, 0);
        wait_shown(cx, handle, "losing-confirm");

        assert_eq!(
            shown(cx, handle, "losing-transaction").as_deref(),
            Some(FAILED_ROLLBACK_TEXT)
        );
    }

    #[gpui_kit::test]
    fn running_write_in_transaction_shows_both_lines(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "begin");
        start_write_sleep(cx, handle, &view, &state);

        press_connect(cx, handle, 0);
        wait_shown(cx, handle, "losing-confirm");
        assert_eq!(
            shown(cx, handle, "running-preview").as_deref(),
            Some("update fake sleep where true")
        );
        assert_eq!(
            shown(cx, handle, "losing-transaction").as_deref(),
            Some(ROLLBACK_TEXT)
        );
        click(cx, handle, "losing-keep");
        wait_gone(cx, handle, "losing-keep");

        assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
    }

    #[gpui_kit::test]
    fn enter_does_not_confirm_transaction(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "begin");
        let before = state.connects.load(Ordering::SeqCst);

        press_connect(cx, handle, 0);
        wait_shown(cx, handle, "losing-confirm");
        press(cx, handle, "enter");
        for _ in 0..5 {
            cx.run_until_parked();
            render(cx, handle);
        }

        assert!(exists(cx, handle, "losing-confirm"));
        assert_eq!(connected_name(cx, &view).as_deref(), Some("로컬 PG"));
        assert_eq!(state.connects.load(Ordering::SeqCst), before);
    }

    #[gpui_kit::test]
    fn read_only_transaction_does_not_ask(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
        connect_item(cx, handle, &view, &state, 0);
        save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
        run_sql(cx, handle, &view, "begin");
        let status = shown(cx, handle, "conn-status").unwrap_or_default();
        assert!(status.ends_with(" · 트랜잭션 안"), "{status}");

        double_click(cx, handle, 1);
        settle(cx, |cx| {
            connected_name(cx, &view).as_deref() == Some("원격 PG")
        });
        assert!(!exists(cx, handle, "losing-confirm"));
    }

    #[gpui_kit::test]
    fn idle_after_commit_does_not_ask(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        save_profile(cx, &view, "원격 PG", PasswordStorage::Keychain, Some("pw"));
        run_sql(cx, handle, &view, "begin");
        run_sql(cx, handle, &view, "commit");

        double_click(cx, handle, 1);
        settle(cx, |cx| {
            connected_name(cx, &view).as_deref() == Some("원격 PG")
        });
        assert!(!exists(cx, handle, "losing-confirm"));
    }

    #[gpui_kit::test]
    fn delete_in_transaction_ignores_enter(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "begin");

        select(cx, handle, 0);
        click(cx, handle, "conn-delete");
        wait_shown(cx, handle, "conn-delete-confirm");
        assert_eq!(
            shown(cx, handle, "conn-delete-transaction").as_deref(),
            Some(ROLLBACK_TEXT)
        );
        press(cx, handle, "enter");
        for _ in 0..5 {
            cx.run_until_parked();
            render(cx, handle);
        }
        assert!(exists(cx, handle, "conn-delete-confirm"));
        assert_eq!(profiles(cx, &view).len(), 1);

        click(cx, handle, "conn-delete-confirm");
        wait_saved(cx, &view);
        assert_eq!(profiles(cx, &view).len(), 0);
    }

    #[gpui_kit::test]
    fn delete_idle_still_deletes_on_enter(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        select(cx, handle, 0);
        click(cx, handle, "conn-delete");
        wait_shown(cx, handle, "conn-delete-confirm");
        assert!(!exists(cx, handle, "conn-delete-transaction"));
        press(cx, handle, "enter");
        wait_saved(cx, &view);

        settle(cx, |cx| profiles(cx, &view).is_empty());
    }

    #[gpui_kit::test]
    fn close_in_transaction_asks(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "begin");
        // 친 SQL을 작업 공간에 써 두어, 닫기를 멈추는 이유가 열린 트랜잭션뿐이게 한다.
        drop(cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.workspace
                    .update(cx, crate::sql_workspace::SqlWorkspace::flush)
            })
        }));
        settle(cx, |cx| {
            cx.update(|cx| !view.read(cx).workspace.read(cx).has_unsaved())
        });
        assert!(!request_close(cx, handle));
        wait_shown(cx, handle, "losing-confirm");
        assert_eq!(
            button_label(cx, handle, "losing-confirm").as_deref(),
            Some("롤백하고 닫기")
        );
        click(cx, handle, "losing-keep");
        cx.run_until_parked();
        assert!(!window_closed(cx));

        assert!(!request_close(cx, handle));
        wait_shown(cx, handle, "losing-confirm");
        click(cx, handle, "losing-confirm");
        settle(cx, window_closed);
    }

    #[gpui_kit::test]
    fn window_has_no_safety_notice(cx: &mut TestAppContext) {
        let (handle, _, _, _fx) = open_main_view(cx);

        assert!(exists(cx, handle, "conn-status"));
        assert!(!exists(cx, handle, "conn-notice"));
    }

    /// 새 연결 대화상자로 운영 표시와 읽기 전용을 정해 연결을 저장한다. 운영을 먼저 정하고(읽기 전용이
    /// 따라 켜진다) 그다음 읽기 전용을 정한다.
    fn add_marked_connection(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        name: &str,
        production: bool,
        read_only: bool,
    ) {
        wait_ready(cx, view);
        let form = open_form(cx, handle, view, "conn-new");
        fill(
            cx,
            handle,
            &form,
            &[(FormField::Name, name), (FormField::Password, "pw")],
        );
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| {
                form.set_production(production, window, cx);
                form.set_read_only(read_only, window, cx);
            });
        })
        .unwrap();
        click(cx, handle, "conn-form-save");
        wait_saved(cx, view);
    }

    #[gpui_kit::test]
    fn production_turns_on_read_only_in_dialog(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        assert!(!cx.update(|cx| form.read(cx).read_only_checked()));
        assert!(!cx.update(|cx| form.read(cx).manual_commit_checked()));
        fill(
            cx,
            handle,
            &form,
            &[(FormField::Name, "운영 PG"), (FormField::Password, "pw")],
        );

        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_production(true, window, cx));
        })
        .unwrap();
        assert!(cx.update(|cx| form.read(cx).read_only_checked()));
        // 운영 DB는 수동 커밋도 켠다(#63). 읽기 전용인 동안은 자동 커밋으로 연결하고 칸을 끈다(최종 검토).
        assert!(cx.update(|cx| form.read(cx).manual_commit_checked()));
        assert!(disabled(cx, handle, "conn-form-manual-commit"));
        let help = shown(cx, handle, "conn-form-manual-commit-help").unwrap_or_default();
        assert!(
            help.starts_with("읽기 전용이면 자동 커밋으로 연결합니다"),
            "{help}"
        );
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_read_only(false, window, cx));
        })
        .unwrap();
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        let saved = profiles(cx, &view);
        assert_eq!(
            (saved[0].access, saved[0].tag, saved[0].commit),
            (
                AccessMode::ReadWrite,
                ConnectionTag::Production,
                dadb_core::CommitMode::Manual
            )
        );
        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");
        let input = cx.update(|cx| form.read(cx).input(cx));
        assert_eq!(
            (input.access, input.tag),
            (AccessMode::ReadWrite, ConnectionTag::Production)
        );
    }

    #[gpui_kit::test]
    fn turning_off_production_keeps_read_only(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");

        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| {
                form.set_production(true, window, cx);
                form.set_production(false, window, cx);
            });
        })
        .unwrap();

        let input = cx.update(|cx| form.read(cx).input(cx));
        assert_eq!(
            (input.access, input.tag),
            (AccessMode::ReadOnly, ConnectionTag::Untagged)
        );
    }

    #[gpui_kit::test]
    fn saved_access_reaches_driver(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);

        connect_item(cx, handle, &view, &state, 0);

        assert_eq!(
            *state.last_access.lock().unwrap(),
            Some(AccessMode::ReadOnly)
        );
    }

    #[gpui_kit::test]
    fn list_shows_production_and_read_only(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "운영 PG", true, true);
        add_marked_connection(cx, handle, &view, "로컬 PG", false, false);

        assert_eq!(
            shown(cx, handle, ("conn-tag", 0usize)).as_deref(),
            Some("운영")
        );
        // 패널 폭(240px)에서 긴 연결 대상은 끝이 잘리므로 읽기 전용 표시는 줄 앞에 둔다.
        let target = shown(cx, handle, ("conn-target", 0usize)).unwrap_or_default();
        assert!(target.starts_with("읽기 전용 · "), "{target}");
        assert!(!exists(cx, handle, ("conn-tag", 1usize)));
        let target = shown(cx, handle, ("conn-target", 1usize)).unwrap_or_default();
        assert!(!target.contains("읽기 전용"), "{target}");
    }

    #[gpui_kit::test]
    fn production_band_shows_only_while_connected_to_production(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "운영 RO", true, true);
        add_marked_connection(cx, handle, &view, "운영 RW", true, false);
        add_marked_connection(cx, handle, &view, "로컬", false, false);
        assert!(!exists(cx, handle, "prod-band"));

        connect_item(cx, handle, &view, &state, 0);
        assert_eq!(
            shown(cx, handle, "prod-band").as_deref(),
            Some("운영 · 운영 RO · 읽기 전용")
        );
        connect_item(cx, handle, &view, &state, 1);
        assert_eq!(
            shown(cx, handle, "prod-band").as_deref(),
            Some("운영 · 운영 RW · 쓰기 가능")
        );
        connect_item(cx, handle, &view, &state, 2);
        assert!(!exists(cx, handle, "prod-band"));
    }

    #[gpui_kit::test]
    fn status_shows_read_only(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);

        connect_item(cx, handle, &view, &state, 0);

        assert_eq!(
            shown(cx, handle, "conn-status").as_deref(),
            Some("연결됨: 읽기 PG · TLS · 읽기 전용")
        );
    }

    #[gpui_kit::test]
    fn editing_connected_profile_shows_reconnect_hint(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
        connect_item(cx, handle, &view, &state, 0);
        assert!(!exists(cx, handle, "conn-reconnect-hint"));

        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_read_only(false, window, cx));
        })
        .unwrap();
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        let target = shown(cx, handle, ("conn-target", 0usize)).unwrap_or_default();
        assert!(!target.contains("읽기 전용"), "{target}");
        assert_eq!(
            shown(cx, handle, "conn-status").as_deref(),
            Some("연결됨: 읽기 PG · TLS · 읽기 전용")
        );
        assert_eq!(
            shown(cx, handle, "conn-reconnect-hint").as_deref(),
            Some("다시 연결하면 반영됩니다")
        );

        connect_item(cx, handle, &view, &state, 0);
        assert!(!exists(cx, handle, "conn-reconnect-hint"));
        assert_eq!(
            shown(cx, handle, "conn-status").as_deref(),
            Some("연결됨: 읽기 PG · TLS")
        );
    }

    #[gpui_kit::test]
    fn opening_window_does_not_connect(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        render(cx, handle);
        wait_ready(cx, &view);

        assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    }

    fn query_state(cx: &mut TestAppContext, view: &Entity<MainView>) -> QueryState {
        cx.update(|cx| view.read(cx).results(cx).read(cx).state(cx))
    }

    fn row_count(cx: &mut TestAppContext, view: &Entity<MainView>) -> usize {
        cx.update(|cx| view.read(cx).results(cx).read(cx).row_count(cx))
    }

    /// 창을 열고 가짜 드라이버에 연결한다.
    fn connected(
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
        let (handle, view, state, fixture) = open_main_view(cx);
        let status = connect_with(cx, handle, &view, &state, "pw");
        assert!(
            matches!(status, ConnectionStatus::Connected { .. }),
            "{status:?}"
        );
        (handle, view, state, fixture)
    }

    /// 실행이 끝났거나 다음 요청을 기다리는 상태(받는 중이 아님)인지.
    fn settled(state: &QueryState) -> bool {
        match state {
            QueryState::Running { .. }
            | QueryState::Streaming { fetching: true, .. }
            | QueryState::AwaitingNext { .. }
            | QueryState::Cancelling { .. }
            | QueryState::Exporting { .. }
            | QueryState::ExportFinishing { .. } => false,
            QueryState::Idle
            | QueryState::NotConnected { .. }
            | QueryState::Streaming {
                fetching: false, ..
            }
            | QueryState::Done { .. }
            | QueryState::CommandDone { .. }
            | QueryState::Cancelled { .. }
            | QueryState::Failed { .. }
            | QueryState::ReadOnlyBlocked
            | QueryState::NothingToRun
            | QueryState::IdleClosed { .. }
            | QueryState::Closed { .. }
            | QueryState::Exported { .. }
            | QueryState::ExportFailed { .. } => true,
        }
    }

    /// 에디터의 글을 `sql`로 바꾸고 Ctrl+Enter로 실행한 뒤, 첫 응답을 받을 때까지 돌린다.
    fn run_sql(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        sql: &str,
    ) {
        type_and_run(cx, handle, view, sql);
        settle(cx, |cx| {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            settled(&query_state(cx, view))
        });
    }

    /// 에디터의 글을 `sql`로 바꾸고 Ctrl+Enter를 누른다. 기다리지 않는다.
    fn type_and_run(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        sql: &str,
    ) {
        cx.update_window(handle, |_, window, cx| {
            let editor = view.read(cx).editor(cx).clone();
            editor.update(cx, |editor, cx| editor.focus(window, cx));
            window.press("ctrl-a", cx);
            window.input(sql, cx);
            window.press("ctrl-enter", cx);
        })
        .unwrap();
    }

    /// 에디터의 글을 `sql`로 바꾼다. 커서는 글 끝에 있다.
    fn type_sql(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        sql: &str,
    ) {
        cx.update_window(handle, |_, window, cx| {
            let editor = view.read(cx).editor(cx).clone();
            editor.update(cx, |editor, cx| editor.focus(window, cx));
            window.press("ctrl-a", cx);
            window.input(sql, cx);
        })
        .unwrap();
    }

    fn move_cursor(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        line: u32,
        column: u32,
    ) {
        cx.update_window(handle, |_, window, cx| {
            let editor = view.read(cx).editor(cx).clone();
            editor.update(cx, |editor, cx| {
                editor.move_cursor_to(line, column, window, cx);
            });
        })
        .unwrap();
    }

    /// 키를 누르고(예: `ctrl-a`, `ctrl-enter`), 실행이 첫 응답을 받을 때까지 돌린다.
    fn press_and_settle(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        keys: &[&str],
    ) {
        cx.update_window(handle, |_, window, cx| {
            for key in keys {
                window.press(key, cx);
            }
        })
        .unwrap();
        settle(cx, |cx| {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            settled(&query_state(cx, view))
        });
    }

    #[gpui_kit::test]
    fn running_status_counts_seconds(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);

        cx.executor().advance_clock(Duration::from_secs(3));

        assert_eq!(status_line_raw(cx, handle).as_deref(), Some("실행 중… 3초"));
    }

    /// 실제 앱은 알림이 없으면 다시 그리지 않는다. 첫 응답을 기다리는 동안 1초마다 알리고, 응답이 온 뒤로는
    /// 멈춰야 한다(헤드리스 `render_frame`은 알림과 상관없이 그려서 상태 줄만으로는 알 수 없다).
    #[gpui_kit::test]
    fn waiting_redraws_every_second_until_response(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        let results = cx.update(|cx| view.read(cx).results(cx).clone());
        let notified = Rc::new(Cell::new(0_usize));
        let counter = Rc::clone(&notified);
        let _observe =
            cx.update(|cx| cx.observe(&results, move |_, _| counter.set(counter.get() + 1)));

        start_sleep(cx, handle, &view, &state);
        notified.set(0);
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(notified.get() >= 3, "{}", notified.get());

        click(cx, handle, "cancel-query");
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });
        notified.set(0);
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(notified.get() <= 1, "{}", notified.get());
    }

    #[gpui_kit::test]
    fn finished_status_shows_elapsed(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake update");

        let status = status_line_raw(cx, handle).unwrap_or_default();
        assert!(status.starts_with("완료: 영향받은 행 3 · "), "{status}");
        assert!(status.ends_with(" ms"), "{status}");
    }

    #[gpui_kit::test]
    fn ctrl_enter_runs_statement_at_cursor(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(cx, handle, &view, "fake update;\nselect fake rows 10;");
        move_cursor(cx, handle, &view, 1, 3);

        press_and_settle(cx, handle, &view, &["ctrl-enter"]);

        assert_eq!(executed(&state), ["select fake rows 10"]);
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    }

    #[gpui_kit::test]
    fn ctrl_enter_runs_selected_statements(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(cx, handle, &view, "fake update;\nselect fake rows 10;");

        press_and_settle(cx, handle, &view, &["ctrl-a", "ctrl-enter"]);

        assert_eq!(executed(&state), ["fake update", "select fake rows 10"]);
        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("문장 2개 실행 · 10행 × 20열")
        );
    }

    fn tab_labels(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
        cx.update(|cx| {
            view.read(cx)
                .results(cx)
                .read(cx)
                .tab_labels(cx)
                .iter()
                .map(ToString::to_string)
                .collect()
        })
    }

    fn shown_tab(cx: &mut TestAppContext, view: &Entity<MainView>) -> ShownTab {
        cx.update(|cx| view.read(cx).results(cx).read(cx).shown_tab())
    }

    /// 결과 탭 줄이 그려졌는지. 탭 줄 자체는 찾을 수 없고, 그 안의 탭(번호 id)이 탭 줄 경로 아래 있는지 본다.
    fn tab_bar_shown(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        let bar = ElementId::from("result-tabs");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window
                .find_all(0usize)
                .iter()
                .any(|tab| tab.path().contains(&bar))
        })
        .unwrap()
    }

    fn run_all_statements(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        sql: &str,
    ) {
        type_sql(cx, handle, view, sql);
        press_and_settle(cx, handle, view, &["ctrl-a", "ctrl-enter"]);
    }

    #[gpui_kit::test]
    fn each_result_gets_a_tab(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_all_statements(
            cx,
            handle,
            &view,
            "fake rows 10; fake update; fake rows 1500; fake rows 5",
        );

        assert_eq!(
            tab_labels(cx, &view),
            ["1: fake rows 10", "3: fake rows 1500", "4: fake rows 5"]
        );
        assert_eq!(shown_tab(cx, &view), ShownTab::Live);
        assert!(tab_bar_shown(cx, handle));
        assert!(!exists(cx, handle, "tab-status"));

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("result-tabs").click(1usize, cx);
        })
        .unwrap();

        assert_eq!(shown_tab(cx, &view), ShownTab::Earlier(1));
        assert_eq!(
            shown(cx, handle, "tab-status").as_deref(),
            Some("처음 1,000행만 받았습니다(나머지는 받아서 버렸습니다) · 20열")
        );
        let rows = cx.update(|cx| {
            let table = view.read(cx).results(cx).read(cx).shown_table().clone();
            table.read(cx).delegate().display_cell(999, 0)
        });
        assert!(rows.is_some());
    }

    #[gpui_kit::test]
    fn single_result_has_no_tab_bar(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake rows 10");

        assert!(!tab_bar_shown(cx, handle));
        assert!(!exists(cx, handle, "tab-status"));
        assert_eq!(tab_labels(cx, &view), ["1: fake rows 10"]);
    }

    #[gpui_kit::test]
    fn rerun_replaces_tabs(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_all_statements(
            cx,
            handle,
            &view,
            "fake rows 10; fake update; fake rows 1500; fake rows 5",
        );

        run_all_statements(cx, handle, &view, "fake rows 3");

        assert!(!tab_bar_shown(cx, handle));
        assert_eq!(tab_labels(cx, &view), ["1: fake rows 3"]);
        assert_eq!(shown_tab(cx, &view), ShownTab::Live);
        assert_eq!(row_count(cx, &view), 3);
    }

    #[gpui_kit::test]
    fn failure_keeps_earlier_tabs(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_all_statements(cx, handle, &view, "fake rows 3; fake error");

        assert_eq!(tab_labels(cx, &view), ["1: fake rows 3"]);
        assert_eq!(shown_tab(cx, &view), ShownTab::Earlier(0));
        assert!(!tab_bar_shown(cx, handle));
        let status = status_line(cx, handle).unwrap();
        assert!(
            status.starts_with("문장 2/2에서 실패(앞 1개는 실행됨): "),
            "{status}"
        );
        assert_eq!(
            shown(cx, handle, "tab-status").as_deref(),
            Some("3행 × 20열")
        );
    }

    #[gpui_kit::test]
    fn tabs_over_limit_report_dropped(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        let sql = vec!["fake rows 1"; 22].join("; ");

        run_all_statements(cx, handle, &view, &sql);

        assert_eq!(tab_labels(cx, &view).len(), 20);
        let status = status_line_raw(cx, handle).unwrap();
        assert!(
            status.ends_with(" · 결과 2개는 탭 상한(20개)을 넘어 표시하지 않았습니다"),
            "{status}"
        );
    }

    #[gpui_kit::test]
    fn risky_statement_outside_cursor_is_not_asked(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(
            cx,
            handle,
            &view,
            "DELETE FROM orders;\nselect fake rows 10",
        );
        move_cursor(cx, handle, &view, 1, 0);

        press_and_settle(cx, handle, &view, &["ctrl-enter"]);

        assert!(!exists(cx, handle, "risk-cancel"));
        assert_eq!(executed(&state), ["select fake rows 10"]);
    }

    #[gpui_kit::test]
    fn error_in_second_statement_moves_cursor_there(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        type_sql(cx, handle, &view, "fake update;\nfake error");

        press_and_settle(cx, handle, &view, &["ctrl-a", "ctrl-enter"]);

        let cursor = cx.update(|cx| view.read(cx).editor(cx).read(cx).cursor(cx));
        assert_eq!(cursor, (1, 5));
    }

    /// 서버 에러 위치는 글자 수다. 앞 문장에 한글(3바이트 글자)이 있어도 둘째 문장의 그 글자로 옮긴다(22-7).
    #[gpui_kit::test]
    fn error_in_second_statement_after_korean_moves_cursor_there(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        type_sql(
            cx,
            handle,
            &view,
            "update t set a = '한글' where id = 1; fake error",
        );

        press_and_settle(cx, handle, &view, &["ctrl-a", "ctrl-enter"]);

        let cursor = cx.update(|cx| view.read(cx).editor(cx).read(cx).cursor(cx));
        // 둘째 문장은 36번째 글자에서 시작하고, 서버는 그 문장의 6번째 글자(1부터)를 가리킨다.
        assert_eq!(cursor, (0, 41));
    }

    /// 보낼 문장이 없는 실행은 시작하지 않는다. "실행 중"에 머물지 않는다(22-7).
    #[gpui_kit::test]
    fn run_with_no_statements_stays_idle(cx: &mut TestAppContext) {
        let (_handle, view, state, _fx) = connected(cx);

        view.update(cx, |view, cx| {
            let tab = view.workspace.read(cx).active_key();
            view.run(
                tab,
                "fake update".into(),
                Vec::new(),
                FetchMode::OnScroll,
                cx,
            );
            // 결과 패널도 빈 목록이면 시작하지 않는다.
            let handle = view.tab_session(tab, cx).expect("연결되어 있다").handle();
            view.results(cx).update(cx, |results, cx| {
                results.run(
                    crate::session::RunId(99),
                    Vec::new(),
                    handle,
                    FetchMode::OnScroll,
                    crate::live::RunOrigin::Editor,
                    cx,
                );
            });
        });
        cx.run_until_parked();

        assert_eq!(query_state(cx, &view), QueryState::Idle);
        assert_eq!(executed(&state), [] as [String; 0]);
        // 마지막 실행(다시 실행, 에러 위치)도 바꾸지 않는다.
        assert!(cx.update(|cx| {
            view.read(cx)
                .lives
                .iter()
                .all(|live| live.last_run.is_none())
        }));
    }

    #[gpui_kit::test]
    fn empty_editor_shows_nothing_to_run(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(cx, handle, &view, "-- x");

        press_and_settle(cx, handle, &view, &["ctrl-enter"]);

        assert_eq!(query_state(cx, &view), QueryState::NothingToRun);
        assert_eq!(executed(&state), [] as [String; 0]);
    }

    #[gpui_kit::test]
    fn rerun_asks_when_current_statement_writes(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(
            cx,
            handle,
            &view,
            "select fake rows 10;\nupdate fake sleep where true",
        );
        cx.update_window(handle, |_, window, cx| {
            window.press("ctrl-a", cx);
            window.press("ctrl-enter", cx);
        })
        .unwrap();
        wait_executing(&state, "update fake sleep where true");
        cx.run_until_parked();

        type_and_run(cx, handle, &view, "select fake rows 5");

        wait_shown(cx, handle, "losing-keep");
        click(cx, handle, "losing-keep");
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    fn rerun_does_not_ask_when_current_statement_reads(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(
            cx,
            handle,
            &view,
            "update t set a = 1 where true;\nselect fake sleep",
        );
        cx.update_window(handle, |_, window, cx| {
            window.press("ctrl-a", cx);
            window.press("ctrl-enter", cx);
        })
        .unwrap();
        wait_executing(&state, "select fake sleep");
        cx.run_until_parked();

        run_sql(cx, handle, &view, "select fake rows 5");

        assert!(!exists(cx, handle, "losing-keep"));
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 5 });
    }

    /// `sql`을 끝까지 받는다(측정 모드와 같은 방식).
    ///
    /// 10만 행(묶음 100개)을 debug 빌드로 받는다. 혼자 돌면 2~3초지만 테스트를 병렬로 돌리는 부하에서는
    /// 5초를 넘을 때가 있어 30초까지 기다린다.
    fn run_all(cx: &mut TestAppContext, view: &Entity<MainView>, sql: &str) {
        view.update(cx, |view, cx| {
            let tab = view.workspace.read(cx).active_key();
            view.run(
                tab,
                sql.into(),
                std::iter::once(0..sql.len()).collect(),
                FetchMode::All,
                cx,
            );
        });
        settle_within(cx, Duration::from_secs(30), |cx| {
            matches!(query_state(cx, view), QueryState::Done { .. })
        });
    }

    /// 상태 줄에서 끝의 실행 시간(` · 35 ms`, ` · 1.23초`)을 뗀 것. 시간은 실행마다 다르다.
    fn status_line(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
        status_line_raw(cx, handle).map(|status| match status.rsplit_once(" · ") {
            Some((rest, time)) if time.ends_with(" ms") || time.ends_with('초') => rest.to_owned(),
            _ => status,
        })
    }

    fn status_line_raw(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.find("query-status").value().map(str::to_owned)
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn editor_is_focused_on_start(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);

        let focused = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                view.read(cx).editor(cx).read(cx).is_focused(window, cx)
            })
            .unwrap();

        assert!(focused);
    }

    #[gpui_kit::test]
    fn typed_text_goes_into_editor(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);

        cx.update_window(handle, |_, window, cx| window.input("SELECT 1", cx))
            .unwrap();

        let text = cx.update(|cx| view.read(cx).editor(cx).read(cx).text(cx));
        assert_eq!(text.as_ref(), "SELECT 1");
    }

    #[gpui_kit::test]
    fn ctrl_enter_without_connection_asks_to_connect(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);

        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(
            query_state(cx, &view),
            QueryState::NotConnected { connection: None }
        );
        assert_eq!(status_line(cx, handle).as_deref(), Some("먼저 연결하세요"));
    }

    #[gpui_kit::test]
    fn ctrl_enter_runs_sql_and_shows_first_chunk(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
        assert!(matches!(
            query_state(cx, &view),
            QueryState::Streaming {
                received: CHUNK_ROWS,
                more: true,
                fetching: false,
                ..
            }
        ));
        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("1,000행 받음(더 있음, 5분 동안 더 받지 않으면 닫습니다)")
        );
    }

    #[gpui_kit::test]
    fn scrolling_near_end_requests_next_chunk_once(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));
        let table = cx.update(|cx| view.read(cx).results(cx).read(cx).table().clone());

        cx.update_window(handle, |_, window, cx| {
            table.update(cx, |table, cx| table.scroll_to_row(600, cx));
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        settle(cx, |cx| {
            row_count(cx, &view) == 2 * CHUNK_ROWS && settled(&query_state(cx, &view))
        });
        for _ in 0..5 {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
        }
        std::thread::sleep(Duration::from_millis(50));
        cx.run_until_parked();

        assert_eq!(row_count(cx, &view), 2 * CHUNK_ROWS);
    }

    /// 마지막 결과 표를 `row`행으로 스크롤하고 프레임을 두 번 그린다(GPUI Kit이 끝에 가까운지 본다).
    fn scroll_live_to(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        row: usize,
    ) {
        let table = cx.update(|cx| view.read(cx).results(cx).read(cx).table().clone());
        cx.update_window(handle, |_, window, cx| {
            table.update(cx, |table, cx| table.scroll_to_row(row, cx));
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        // GPUI Kit은 load_more를 작업으로 부른다.
        cx.run_until_parked();
    }

    /// 열 머리글의 정렬 아이콘을 누른다. GPUI Kit은 내림차순 → 오름차순 → 원래 순서로 돈다.
    fn click_sort(cx: &mut TestAppContext, handle: AnyWindowHandle, col: usize) {
        click_sort_without_waiting(cx, handle, col);
        // 정렬은 백그라운드 작업이다. 끝날 때까지 돌린다.
        cx.run_until_parked();
    }

    fn click_sort_without_waiting(cx: &mut TestAppContext, handle: AnyWindowHandle, col: usize) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(("icon-sort", col), cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn sorting_shows_notice_until_done(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");

        click_sort_without_waiting(cx, handle, 0);

        assert_eq!(shown(cx, handle, "tab-status").as_deref(), Some("정렬 중…"));
        assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("1"));
        cx.run_until_parked();
        assert!(!exists(cx, handle, "tab-status"));
        assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("10"));
    }

    fn live_cell(
        cx: &mut TestAppContext,
        view: &Entity<MainView>,
        row: usize,
        col: usize,
    ) -> Option<String> {
        cx.update(|cx| {
            let table = view.read(cx).results(cx).read(cx).table().clone();
            table.read(cx).delegate().display_cell(row, col)
        })
    }

    #[gpui_kit::test]
    fn sorting_partial_result_stops_fetching_until_unsorted(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

        click_sort(cx, handle, 0);
        assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("1000"));
        scroll_live_to(cx, handle, &view, 900);
        std::thread::sleep(Duration::from_millis(50));
        cx.run_until_parked();

        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
        assert_eq!(
            shown(cx, handle, "tab-status").as_deref(),
            Some("받은 1,000행만 정렬했습니다. 원래 순서로 돌리면 이어 받습니다")
        );

        click_sort(cx, handle, 0); // 오름차순
        click_sort(cx, handle, 0); // 원래 순서
        assert!(!exists(cx, handle, "tab-status"));
        scroll_live_to(cx, handle, &view, 900);
        settle(cx, |cx| row_count(cx, &view) == 2 * CHUNK_ROWS);
    }

    #[gpui_kit::test]
    fn chunk_requested_before_sort_is_merged(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake held rows 5000");
        scroll_live_to(cx, handle, &view, 600);
        assert!(matches!(
            query_state(cx, &view),
            QueryState::Streaming { fetching: true, .. }
        ));

        click_sort(cx, handle, 0);
        state.release.notify_one();

        settle(cx, |cx| row_count(cx, &view) == 2 * CHUNK_ROWS);
        assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("2000"));
        assert_eq!(live_cell(cx, &view, 1_999, 0).as_deref(), Some("1"));
    }

    #[gpui_kit::test]
    fn new_run_clears_sort_and_column_order(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        click_sort(cx, handle, 0);
        cx.update_window(handle, |_, window, cx| {
            window.drag_to(("col-header", 0usize), ("col-header", 2usize), cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_ne!(live_cell(cx, &view, 0, 0).as_deref(), Some("1"));

        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("1"));
        assert_eq!(live_cell(cx, &view, 9, 0).as_deref(), Some("10"));
        let header = cx.update(|cx| {
            let table = view.read(cx).results(cx).read(cx).table().clone();
            table
                .read(cx)
                .delegate()
                .column_info(0)
                .map(|info| info.name.to_string())
        });
        assert_eq!(header.as_deref(), Some("id"));
    }

    /// #7 M-3: 열 너비를 끄는 동안(마우스를 놓기 전에도) 셀 글자가 새 너비만큼 늘어난다.
    #[gpui_kit::test]
    fn dragging_column_border_updates_text_before_release(cx: &mut TestAppContext) {
        /// 메모 열. 200px이라 34자까지 만든다.
        const MEMO: usize = 15;
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        // 메모 열이 보이게 옆으로 스크롤한다.
        let table = cx.update(|cx| view.read(cx).results(cx).read(cx).table().clone());
        let bounds = cx
            .update_window(handle, |_, window, cx| {
                table.update(cx, |table, cx| table.scroll_to_col(MEMO, cx));
                window.render_frame(cx);
                window.render_frame(cx);
                window.find(("col-header", MEMO)).bounds()
            })
            .unwrap();
        assert_eq!(live_cell(cx, &view, 0, MEMO).unwrap().chars().count(), 35);
        let border = gpui_kit::point(bounds.right() - px(1.), bounds.center().y);
        let mut vcx = VisualTestContext::from_window(handle, cx);

        vcx.simulate_mouse_down(
            border,
            gpui_kit::MouseButton::Left,
            gpui_kit::Modifiers::none(),
        );
        for moved in [100., 200., 300., 400.] {
            vcx.simulate_mouse_move(
                border + gpui_kit::point(px(moved), px(0.)),
                Some(gpui_kit::MouseButton::Left),
                gpui_kit::Modifiers::none(),
            );
        }
        vcx.update(gpui_kit::test::TestWindowExt::render_frame);
        vcx.run_until_parked();
        vcx.update(gpui_kit::test::TestWindowExt::render_frame);

        let memo = live_cell(&mut vcx, &view, 0, MEMO).unwrap();
        assert!(memo.chars().count() > 60, "{}", memo.chars().count());
        vcx.simulate_mouse_up(
            border + gpui_kit::point(px(400.), px(0.)),
            gpui_kit::MouseButton::Left,
            gpui_kit::Modifiers::none(),
        );
    }

    /// 보이는 탭의 표에 포커스를 주고 `select`로 고른다.
    fn select_shown(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        select: impl FnOnce(
            &mut TableState<ResultTableDelegate>,
            &mut Context<TableState<ResultTableDelegate>>,
        ),
    ) {
        let table = cx.update(|cx| view.read(cx).results(cx).read(cx).shown_table().clone());
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            table.update(cx, |table, cx| {
                select(table, cx);
                table.focus_handle(cx).focus(window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn press(cx: &mut TestAppContext, handle: AnyWindowHandle, key: &str) {
        cx.update_window(handle, |_, window, cx| {
            window.press(key, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn clipboard(cx: &mut TestAppContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    #[gpui_kit::test]
    fn ctrl_c_copies_selected_cell_full_value(cx: &mut TestAppContext) {
        const MEMO: usize = 15;
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        let Some(dadb_core::Value::Text(memo)) = crate::fake_result::fake_chunk(0, 1)
            .row(0)
            .and_then(|row| row.get(MEMO).cloned())
        else {
            panic!("메모 열은 글자다");
        };
        assert!(memo.chars().count() > 200);

        select_shown(cx, handle, &view, |table, cx| {
            table.set_selected_cell(0, MEMO, cx);
        });
        press(cx, handle, "ctrl-c");

        assert_eq!(clipboard(cx).as_deref(), Some(&*memo));
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("셀을 복사했습니다")
        );
    }

    #[gpui_kit::test]
    fn ctrl_c_copies_row_in_visible_column_order(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake tricky");
        let at = live_cell(cx, &view, 0, 3).unwrap();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.drag_to(("col-header", 0usize), ("col-header", 3usize), cx);
            window.render_frame(cx);
        })
        .unwrap();

        select_shown(cx, handle, &view, |table, cx| table.set_selected_row(0, cx));
        press(cx, handle, "ctrl-c");

        assert_eq!(
            clipboard(cx),
            Some(format!("\"a,b \"\"q\"\"\t탭\n줄\"\t1234.50\t{at}\t1"))
        );
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("행을 복사했습니다")
        );
    }

    #[gpui_kit::test]
    fn copy_column_follows_sort(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        click_sort(cx, handle, 0);

        select_shown(cx, handle, &view, |table, cx| table.set_selected_col(0, cx));
        press(cx, handle, "ctrl-c");

        assert_eq!(
            clipboard(cx).as_deref(),
            Some("10\n9\n8\n7\n6\n5\n4\n3\n2\n1")
        );
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("열을 복사했습니다(10행)")
        );
    }

    #[gpui_kit::test]
    fn copy_with_headers_adds_names(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake tricky");

        select_shown(cx, handle, &view, |table, cx| table.set_selected_row(1, cx));
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_action(Box::new(CopyWithHeaders), cx);
        })
        .unwrap();
        cx.run_until_parked();

        assert_eq!(
            clipboard(cx).as_deref(),
            Some("id\tmemo\tamount\tat\n2\t한글 값\t\t")
        );
    }

    #[gpui_kit::test]
    fn copy_without_selection_asks_to_select(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("그대로".to_owned()));

        select_shown(cx, handle, &view, TableState::clear_selection);
        press(cx, handle, "ctrl-c");

        assert_eq!(clipboard(cx).as_deref(), Some("그대로"));
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("복사할 셀, 행, 열을 먼저 선택하세요")
        );
    }

    #[gpui_kit::test]
    fn copy_from_earlier_tab_uses_that_tab(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_all_statements(cx, handle, &view, "fake rows 3; fake rows 5");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("result-tabs").click(0usize, cx);
        })
        .unwrap();

        select_shown(cx, handle, &view, |table, cx| {
            table.set_selected_cell(2, 0, cx);
        });
        press(cx, handle, "ctrl-c");

        assert_eq!(clipboard(cx).as_deref(), Some("3"));
    }

    #[gpui_kit::test]
    fn new_run_clears_notice(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        select_shown(cx, handle, &view, |table, cx| {
            table.set_selected_cell(0, 0, cx);
        });
        press(cx, handle, "ctrl-c");
        assert!(exists(cx, handle, "result-notice"));

        run_sql(cx, handle, &view, "fake rows 3");

        assert!(!exists(cx, handle, "result-notice"));
    }

    #[gpui_kit::test]
    fn ctrl_enter_in_result_table_runs_editor_statement(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(cx, handle, &view, "fake rows 3;\nfake rows 5");
        move_cursor(cx, handle, &view, 1, 0);

        select_shown(cx, handle, &view, |_, _| {});
        press(cx, handle, "ctrl-enter");
        settle(cx, |cx| settled(&query_state(cx, &view)));

        assert_eq!(
            executed(&state).last().map(String::as_str),
            Some("fake rows 5")
        );
        assert_eq!(row_count(cx, &view), 5);
        let table = cx.update(|cx| view.read(cx).results(cx).read(cx).table().clone());
        let focused = cx
            .update_window(handle, |_, window, cx| {
                table.read(cx).focus_handle(cx).is_focused(window)
            })
            .unwrap();
        assert!(focused, "포커스가 결과 표에 남아야 한다");
    }

    #[gpui_kit::test]
    fn ctrl_enter_in_result_table_asks_before_risky_sql(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_sql(cx, handle, &view, "DELETE FROM orders");

        select_shown(cx, handle, &view, |_, _| {});
        press(cx, handle, "ctrl-enter");

        wait_shown(cx, handle, "risk-run");
        assert_eq!(executed(&state), [] as [String; 0]);
    }

    #[gpui_kit::test]
    fn cells_expose_labels(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake tricky");
        let memo = live_cell(cx, &view, 1, 1);

        let (label, null_label) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                (
                    window.find(cell_id(1, 1)).label().map(str::to_owned),
                    window.find(cell_id(1, 2)).label().map(str::to_owned),
                )
            })
            .unwrap();

        assert_eq!(label, memo);
        assert_eq!(null_label.as_deref(), Some("NULL"));
    }

    #[gpui_kit::test]
    fn right_click_cell_opens_copy_menu(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.right_click(cell_id(4, 0), cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("popup-menu").click(0usize, cx);
        })
        .unwrap();
        cx.run_until_parked();

        assert_eq!(clipboard(cx).as_deref(), Some("5"));
        assert!(!exists(cx, handle, "popup-menu"));
    }

    /// 보이는 탭의 "내보내기" 단추를 눌러 내보내기 창을 띄운다.
    fn open_export(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("export-open", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 떠 있는 내보내기 창에서 `저장 위치 고르기…`를 누른다. 저장 창은 떠 있는 채로 둔다.
    fn click_export_save(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("export-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 보이는 탭을 내보내기 창의 처음 값(CSV)으로 내보내기 시작한다. 저장 창은 떠 있는 채로 둔다.
    fn click_export(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        open_export(cx, handle);
        click_export_save(cx, handle);
    }

    /// 떠 있는 저장 창에서 `path`를 고른다.
    fn choose_path(cx: &mut TestAppContext, path: &Path) {
        let path = path.to_owned();
        cx.simulate_new_path_selection(move |_| Some(path));
        cx.run_until_parked();
    }

    /// 보이는 탭을 `path`로 내보낸다.
    fn export_to(cx: &mut TestAppContext, handle: AnyWindowHandle, path: &Path) {
        click_export(cx, handle);
        choose_path(cx, path);
    }

    /// CSV 파일의 줄(맨 앞 BOM과 줄 끝 CRLF를 뗀 것). 첫 줄은 열 이름이다.
    fn csv_lines(path: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(path).unwrap();
        let text = text.strip_prefix('\u{feff}').expect("BOM으로 시작한다");
        let body = text.strip_suffix("\r\n").expect("CRLF로 끝난다");
        body.split("\r\n").map(str::to_owned).collect()
    }

    /// 열 이름 줄 뒤 줄마다 첫 칸(가짜 결과의 id).
    fn csv_ids(path: &Path) -> Vec<String> {
        csv_lines(path)
            .iter()
            .skip(1)
            .map(|line| line.split(',').next().unwrap_or_default().to_owned())
            .collect()
    }

    fn ids(range: impl Iterator<Item = usize>) -> Vec<String> {
        range.map(|id| id.to_string()).collect()
    }

    /// 알림이 뜰 때까지 기다려 그 글을 돌려준다.
    fn wait_notice(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
        let mut notice = None;
        settle(cx, |cx| {
            notice = shown(cx, handle, "result-notice");
            notice.is_some()
        });
        notice.unwrap_or_default()
    }

    fn wait_state(
        cx: &mut TestAppContext,
        view: &Entity<MainView>,
        done: impl Fn(&QueryState) -> bool,
    ) {
        settle(cx, |cx| done(&query_state(cx, view)));
    }

    #[gpui_kit::test]
    fn export_open_result_continues_to_end(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        assert!(
            !exists(cx, handle, "export-open"),
            "열이 없으면 내보낼 것이 없다"
        );
        run_sql(cx, handle, &view, "fake rows 2500");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exported { .. })
        });

        assert_eq!(csv_lines(&path).len(), 2_501);
        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("CSV로 2,500행을 내보냈습니다(표에는 1,000행)")
        );
        assert!(!has_part(&path));
    }

    #[gpui_kit::test]
    fn export_sorted_open_result_uses_received_order(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 2500");
        click_sort(cx, handle, 0);
        assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("1000"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exported { .. })
        });

        assert_eq!(csv_ids(&path), ids(1..=2_500));
        let status = status_line(cx, handle).unwrap_or_default();
        assert!(
            status.ends_with(" · 정렬은 반영하지 않았습니다"),
            "{status}"
        );
        // 표는 정렬한 그대로다.
        assert_eq!(live_cell(cx, &view, 0, 0).as_deref(), Some("1000"));
    }

    #[gpui_kit::test]
    fn export_closed_sorted_result_uses_visible_order(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        click_sort(cx, handle, 0);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        export_to(cx, handle, &path);

        assert_eq!(wait_notice(cx, handle), "CSV로 10행을 내보냈습니다");
        assert_eq!(csv_ids(&path), ids((1..=10).rev()));
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    }

    #[gpui_kit::test]
    fn export_follows_moved_columns(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake tricky");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.drag_to(("col-header", 0usize), ("col-header", 3usize), cx);
            window.render_frame(cx);
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        export_to(cx, handle, &path);
        wait_notice(cx, handle);

        assert_eq!(
            csv_lines(&path).first().map(String::as_str),
            Some("memo,amount,at,id")
        );
    }

    #[gpui_kit::test]
    fn export_earlier_tab_writes_received_rows_only(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_all_statements(cx, handle, &view, "fake rows 1500; fake rows 1");
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("result-tabs").click(0usize, cx);
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        export_to(cx, handle, &path);

        assert_eq!(wait_notice(cx, handle), "받은 1,000행만 CSV로 내보냈습니다");
        assert_eq!(csv_ids(&path), ids(1..=1_000));
    }

    #[gpui_kit::test]
    fn export_tricky_values(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake tricky");
        let at = live_cell(cx, &view, 0, 3).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        export_to(cx, handle, &path);

        assert_eq!(wait_notice(cx, handle), "CSV로 3행을 내보냈습니다");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!(
                "\u{feff}id,memo,amount,at\r\n\
                 1,\"a,b \"\"q\"\"\t탭\n줄\",1234.50,{at}\r\n\
                 2,한글 값,,\r\n\
                 3,,-0.5,{at}\r\n"
            )
        );
    }

    #[gpui_kit::test]
    fn cancel_during_export_removes_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        // 첫 묶음 뒤를 붙잡아 내보내기가 시간과 상관없이 끝나지 않게 하고, 붙잡은 묶음은 취소에 끝나게 한다(#102).
        state.stop_streams_on_cancel.store(true, Ordering::SeqCst);
        run_sql(cx, handle, &view, "fake held rows 500000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        assert!(matches!(
            query_state(cx, &view),
            QueryState::Exporting { .. }
        ));
        assert!(
            !exists(cx, handle, "export-open"),
            "내보내는 동안 다시 누를 수 없다"
        );

        // 세션 응답을 기다리지 않고 같은 처리 안에서 상태와 알림이 바뀐다.
        let (after_click, notice) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("cancel-query", cx);
                let state = view.read(cx).results(cx).read(cx).state(cx);
                window.render_frame(cx);
                let notice = window
                    .try_find("result-notice")
                    .and_then(|element| element.value().map(str::to_owned));
                (state, notice)
            })
            .unwrap();
        assert!(
            matches!(after_click, QueryState::Cancelling { .. }),
            "{after_click:?}"
        );
        assert_eq!(
            notice.as_deref(),
            Some("CSV 내보내기를 취소했습니다. 파일은 남기지 않았습니다")
        );
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Cancelled { .. })
        });
        cx.run_until_parked();

        assert!(!path.exists());
        assert!(!has_part(&path));
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("CSV 내보내기를 취소했습니다. 파일은 남기지 않았습니다")
        );
        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
    }

    /// 내보내는 중에 읽기 전용을 푸는 문장을 막으면 다시 실행처럼 이전 실행을 취소하고, 내보내기도 그만둔다.
    #[gpui_kit::test]
    fn read_only_block_during_export_removes_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
        connect_item(cx, handle, &view, &state, 0);
        run_sql(cx, handle, &view, "select fake held rows 500000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);

        run_sql(
            cx,
            handle,
            &view,
            "SELECT current_setting('transaction_read_only')",
        );
        cx.run_until_parked();

        assert_eq!(query_state(cx, &view), QueryState::ReadOnlyBlocked);
        assert!(!path.exists());
        assert!(!has_part(&path));
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("CSV 내보내기를 취소했습니다. 파일은 남기지 않았습니다")
        );
    }

    /// 이어 받는 중에 결과 받기가 실패하면 내보내기를 그만두고 파일을 남기지 않는다. 상태는 그 실패다.
    #[gpui_kit::test]
    fn fetch_failure_during_export_removes_file(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake broken rows 2500");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Failed { .. })
        });
        cx.run_until_parked();

        assert!(!path.exists());
        assert!(!has_part(&path));
        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("오류: division by zero (SQLSTATE 22012)")
        );
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("CSV 내보내기를 취소했습니다. 파일은 남기지 않았습니다")
        );
    }

    /// 내보내다 취소했는데 결과가 먼저 끝나면, 파일로 간 행이 표에 없으므로 다 받은 것으로 보이지 않는다.
    #[gpui_kit::test]
    fn cancel_racing_end_during_export_shows_cancelled(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake held rows 2000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        // 받아 둔 1,000행을 쓰고 다음 묶음(붙잡힘)을 요청했다.
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exporting { written: 1_000, .. })
        });

        view.update(cx, |view, cx| {
            view.results(cx).update(cx, ResultPanel::cancel);
        });
        // 붙잡힌 마지막 묶음과 끝이 취소보다 먼저 온다.
        state.release.notify_one();
        wait_state(cx, &view, |state| {
            !matches!(state, QueryState::Cancelling { .. })
        });

        assert_eq!(
            query_state(cx, &view),
            QueryState::Cancelled {
                received: CHUNK_ROWS
            }
        );
        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
        cx.run_until_parked();
        assert!(!path.exists());
        assert!(!has_part(&path));
    }

    /// 지금 실행의 끝 이벤트를 결과 패널에 넣는다. 실행기를 돌리지 않으므로 쓰는 작업은 아직 파일을 끝내지
    /// 않았다(결과가 끝나고 파일을 끝내기 전의 틈).
    fn deliver_end(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
        let run = query_state(cx, view)
            .active_run()
            .expect("결과를 이어 받는 중이어야 한다");
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.results(cx).update(cx, |panel, cx| {
                    panel.handle_event(SessionEvent::End { run }, window, cx);
                });
            });
        })
        .unwrap();
    }

    /// 결과가 끝나고 쓰는 작업이 파일을 끝내기 전에 취소를 누르면, 서버 쪽은 이미 끝났으므로 취소할 것이
    /// 없다. "취소 중"에 갇히지 않고 파일을 끝까지 쓴다(최종 검토 1번).
    #[gpui_kit::test]
    fn cancel_after_result_end_during_export_keeps_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake held rows 2000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exporting { written: 1_000, .. })
        });

        deliver_end(cx, handle, &view);
        view.update(cx, |view, cx| {
            view.results(cx).update(cx, ResultPanel::cancel);
        });
        let after_click = query_state(cx, &view);
        assert!(
            matches!(after_click, QueryState::ExportFinishing { .. }),
            "{after_click:?}"
        );
        assert!(!cancel_button_shown(cx, handle));

        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exported { .. })
        });
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        assert_eq!(csv_ids(&path), ids(1..=1_000));
        assert!(!has_part(&path));
        assert_eq!(shown(cx, handle, "result-notice"), None);
    }

    /// 결과가 끝나고 파일을 끝내기 전에 창을 닫아도 쓰던 `.part`를 남기지 않는다. 서버 쪽 실행이 없어 창은
    /// 기다리지 않고 닫힌다.
    #[gpui_kit::test]
    fn closing_while_export_finishes_removes_part_file(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake held rows 2000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exporting { written: 1_000, .. })
        });
        deliver_end(cx, handle, &view);
        assert!(has_part(&path));

        request_close(cx, handle);

        assert!(!has_part(&path));
    }

    /// 결과를 끝까지 받아 파일을 끝내는 중에 다시 실행해도 그 파일은 끝까지 쓰고, 끝나면 알린다(36-1).
    #[gpui_kit::test]
    fn rerun_while_export_finishes_keeps_file_and_tells(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake held rows 2000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exporting { written: 1_000, .. })
        });
        deliver_end(cx, handle, &view);
        // 세션이 붙잡아 둔 앞 실행이 끝나야 새 실행이 돈다. 그 행은 지난 실행의 것이라 버린다.
        state.release.notify_one();

        run_sql(cx, handle, &view, "fake rows 3");
        settle(cx, |cx| {
            shown(cx, handle, "result-notice")
                .is_some_and(|notice| notice.contains("앞 결과를 CSV로"))
        });

        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("앞 결과를 CSV로 1,000행 내보냈습니다")
        );
        assert_eq!(csv_ids(&path), ids(1..=1_000));
        assert!(!has_part(&path));
    }

    /// 다시 실행한 뒤 앞 결과의 파일을 끝내는 중에 창을 닫아도 그 `.part`를 남기지 않는다(23-1). 이어 받는
    /// 내보내기가 아니어도 쓰는 중인 `.part`는 모두 지운다.
    #[gpui_kit::test]
    fn closing_while_earlier_export_finishes_removes_part_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake held rows 2000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::Exporting { written: 1_000, .. })
        });
        deliver_end(cx, handle, &view);
        // 읽기라 창을 닫을 때 잃는 작업으로 묻지 않는다.
        type_and_run(cx, handle, &view, "select fake rows 3");
        let after_run = query_state(cx, &view);
        assert!(
            matches!(after_run, QueryState::Running { .. }),
            "{after_run:?}"
        );
        assert!(has_part(&path));

        request_close(cx, handle);

        assert!(!has_part(&path));
        // 붙잡아 둔 실행을 풀어 세션이 끝나게 한다.
        state.release.notify_one();
    }

    /// 결과를 끝까지 받아 파일을 끝내기 전의 틈까지 간다(`fake held rows 2000`, 첫 1,000행을 썼다).
    fn export_until_finishing(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        sql: &str,
        path: &Path,
    ) {
        run_sql(cx, handle, view, sql);
        export_to(cx, handle, path);
        wait_state(cx, view, |state| {
            matches!(state, QueryState::Exporting { written: 1_000, .. })
        });
        deliver_end(cx, handle, view);
        assert!(has_part(path));
    }

    /// 파일만 끝내던 앞 결과의 내보내기가 끝났다고 알릴 때까지 돌린다.
    fn wait_finished_export(cx: &mut TestAppContext, handle: AnyWindowHandle) -> Option<String> {
        settle(cx, |cx| {
            shown(cx, handle, "result-notice")
                .is_some_and(|notice| notice.contains("앞 결과를 CSV로"))
        });
        shown(cx, handle, "result-notice")
    }

    /// 파일을 끝내는 중에 읽기 전용을 푸는 문장을 막아도 그 파일은 끝까지 쓰고 알린다(36-1, #67 최종 검토
    /// 4번). 전에는 이어 받는 내보내기처럼 그만둬 다 받은 파일을 지웠다.
    #[gpui_kit::test]
    fn read_only_block_while_export_finishes_keeps_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        add_marked_connection(cx, handle, &view, "읽기 PG", false, true);
        connect_item(cx, handle, &view, &state, 0);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_until_finishing(cx, handle, &view, "select fake held rows 2000", &path);

        type_and_run(
            cx,
            handle,
            &view,
            "SELECT current_setting('transaction_read_only')",
        );
        assert_eq!(query_state(cx, &view), QueryState::ReadOnlyBlocked);
        state.release.notify_one();

        assert_eq!(
            wait_finished_export(cx, handle).as_deref(),
            Some("앞 결과를 CSV로 1,000행 내보냈습니다")
        );
        assert_eq!(csv_ids(&path), ids(1..=1_000));
        assert!(!has_part(&path));
    }

    /// 파일을 끝내는 중에 실행할 문장이 없어도 그 파일이 끝나면 알린다(#67 최종 검토 4번).
    #[gpui_kit::test]
    fn nothing_to_run_while_export_finishes_tells_when_done(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_until_finishing(cx, handle, &view, "fake held rows 2000", &path);

        type_and_run(cx, handle, &view, "-- x");
        assert_eq!(query_state(cx, &view), QueryState::NothingToRun);
        state.release.notify_one();

        assert_eq!(
            wait_finished_export(cx, handle).as_deref(),
            Some("앞 결과를 CSV로 1,000행 내보냈습니다")
        );
        assert_eq!(csv_ids(&path), ids(1..=1_000));
    }

    /// 지금 탭을 묻지 않고 닫는다. 실행기를 돌리지 않는다(쓰는 작업이 파일을 끝내기 전의 틈).
    fn close_active_tab_now(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
    ) {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                let tab = view.workspace.read(cx).active_key();
                view.close_tab_now(tab, window, cx);
            });
        })
        .unwrap();
    }

    /// 파일을 끝내는 중에 그 탭을 닫아도 파일은 끝까지 쓴다(#67 최종 검토 5번). 전에는 탭을 닫으며 다 받은
    /// 파일의 `.part`를 지웠다.
    #[gpui_kit::test]
    fn closing_tab_while_export_finishes_keeps_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        press(cx, handle, "ctrl-t");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_until_finishing(cx, handle, &view, "fake held rows 2000", &path);

        close_active_tab_now(cx, handle, &view);
        state.release.notify_one();
        cx.run_until_parked();

        assert_eq!(csv_ids(&path), ids(1..=1_000));
        assert!(!has_part(&path));
    }

    /// 파일을 끝내는 중에 그 탭을 닫고, 끝나기 전에 창을 닫으면 그 `.part`를 남기지 않는다(23-1, #67 최종
    /// 검토 5번). 탭이 없어도 화면이 경로를 들고 있다.
    #[gpui_kit::test]
    fn closing_window_after_closing_tab_removes_part_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        press(cx, handle, "ctrl-t");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_until_finishing(cx, handle, &view, "fake held rows 2000", &path);
        close_active_tab_now(cx, handle, &view);
        assert!(has_part(&path));

        request_close(cx, handle);

        assert!(!has_part(&path));
        state.release.notify_one();
    }

    /// 끝에 바꿀 수 없는 파일(엑셀이 열어 둔 파일, 읽기 전용)을 고르면 남은 행을 받기 전에 알린다. 열린
    /// 결과는 그대로 남아 다시 내보낼 수 있다(최종 검토 3번).
    #[gpui_kit::test]
    fn export_to_unwritable_file_keeps_result_open(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 2500");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        std::fs::write(&path, "옛 내용").unwrap();
        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        std::fs::set_permissions(&path, read_only).unwrap();

        export_to(cx, handle, &path);
        settle(cx, |cx| {
            shown(cx, handle, "result-notice").is_some()
                || !matches!(
                    query_state(cx, &view),
                    QueryState::Streaming { .. } | QueryState::Exporting { .. }
                )
        });
        let notice = shown(cx, handle, "result-notice").unwrap_or_default();
        let after = query_state(cx, &view);
        let content = std::fs::read_to_string(&path).unwrap();
        std::fs::set_permissions(&path, writable).unwrap();

        assert!(notice.starts_with("CSV를 쓰지 못했습니다: "), "{notice}");
        assert!(
            matches!(after, QueryState::Streaming { more: true, .. }),
            "{after:?}"
        );
        assert_eq!(content, "옛 내용");
        assert!(!has_part(&path));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    fn write_failure_closes_without_cancel(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 2500");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("없는 폴더").join("out.csv");

        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::ExportFailed { .. })
        });

        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
        let status = status_line(cx, handle).unwrap_or_default();
        assert!(status.starts_with("CSV를 쓰지 못했습니다: "), "{status}");
        assert!(status.ends_with(". 결과를 닫았습니다"), "{status}");
        assert!(!cancel_button_shown(cx, handle));
        // 결과를 닫았으므로 다음 실행이 그대로 돈다.
        run_sql(cx, handle, &view, "fake rows 3");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
    }

    /// 내보내기 실패로 닫는 결과도 닫기 규칙을 따른다. 트랜잭션 밖의 읽기는 취소하고, 트랜잭션 안이면
    /// (PostgreSQL) 취소하지 않는다(#63).
    #[gpui_kit::test]
    fn write_failure_cancels_read_outside_transaction(cx: &mut TestAppContext) {
        assert_eq!(export_failure_cancels(cx, false), 1);
    }

    #[gpui_kit::test]
    fn write_failure_keeps_transaction(cx: &mut TestAppContext) {
        assert_eq!(export_failure_cancels(cx, true), 0);
    }

    /// 읽기 결과를 없는 폴더로 내보내 실패시키고, 결과를 끝까지 받은 뒤 보낸 취소 요청 수를 돌려준다.
    fn export_failure_cancels(cx: &mut TestAppContext, in_transaction: bool) -> usize {
        let (handle, view, state, _fx) = connected(cx);
        if in_transaction {
            run_sql(cx, handle, &view, "begin");
        }
        run_sql(cx, handle, &view, "select fake rows 2500");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("없는 폴더").join("out.csv");

        export_to(cx, handle, &path);
        wait_state(cx, &view, |state| {
            matches!(state, QueryState::ExportFailed { .. })
        });
        // 세션이 결과를 다 닫으면 다음 실행이 돈다.
        run_sql(cx, handle, &view, "fake rows 3");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
        state.cancels.load(Ordering::SeqCst)
    }

    #[gpui_kit::test]
    fn rerun_during_export_aborts_export(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        // 첫 묶음 뒤를 붙잡아 내보내기가 시간과 상관없이 끝나지 않게 하고, 붙잡은 묶음은 취소에 끝나게 한다(#102).
        state.stop_streams_on_cancel.store(true, Ordering::SeqCst);
        run_sql(cx, handle, &view, "select fake held rows 500000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        assert!(has_part(&path));

        run_sql(cx, handle, &view, "fake rows 3");
        cx.run_until_parked();

        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
        assert!(!path.exists());
        assert!(!has_part(&path));
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 3 });
        assert_eq!(row_count(cx, &view), 3);
    }

    #[gpui_kit::test]
    fn reconnect_during_export_removes_file(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        // 다시 연결(키체인 저장, 두 연결)은 테스트를 함께 돌려 바쁘면 몇 초 걸린다. 그동안 내보내기가 끝나지
        // 않게 첫 묶음 뒤를 붙잡는 결과를 쓴다(#102). 묶음마다 기다리는 결과(약 25초)는 CI에서 다시 연결보다
        // 먼저 끝나기도 했다. 다시 연결하면 바로 취소된다.
        run_sql(cx, handle, &view, "select fake held rows 500000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        assert!(has_part(&path));

        connect_with(cx, handle, &view, &state, "pw");
        cx.run_until_parked();

        assert!(!path.exists());
        assert!(!has_part(&path));
        assert_eq!(query_state(cx, &view), QueryState::Idle);
        assert_eq!(row_count(cx, &view), 0);
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some(
                "이전 연결(로컬 PG)의 실행을 취소했습니다 · CSV 내보내기를 취소했습니다. 파일은 \
                 남기지 않았습니다"
            )
        );
    }

    #[gpui_kit::test]
    fn result_changed_while_dialog_open_skips_export(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        click_export(cx, handle);

        run_sql(cx, handle, &view, "fake rows 3");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        choose_path(cx, &path);

        assert!(!path.exists());
        assert!(!has_part(&path));
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("결과가 바뀌어 CSV로 내보내지 않았습니다")
        );
    }

    #[gpui_kit::test]
    fn closing_during_export_removes_part_file(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "select fake held rows 500000");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        export_to(cx, handle, &path);
        assert!(has_part(&path));

        assert!(!request_close(cx, handle));

        // 쓰는 작업을 기다리지 않고 지운다.
        assert!(!has_part(&path));
        settle(cx, window_closed);
        assert!(!path.exists());
        assert!(!has_part(&path));
    }

    #[gpui_kit::test]
    fn right_click_menu_exports_shown_tab(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 10");
        add_row::click_menu(cx, handle, cell_id(4, 0), "내보내기…");

        // 메뉴의 `내보내기…`는 내보내기 창을 띄운다.
        assert!(exists(cx, handle, "export-save"));
        assert!(!cx.did_prompt_for_new_path());
        click_export_save(cx, handle);
        assert!(cx.did_prompt_for_new_path());
        let dir = tempfile::tempdir().unwrap();
        choose_path(cx, &dir.path().join("out.csv"));
        assert_eq!(wait_notice(cx, handle), "CSV로 10행을 내보냈습니다");
    }

    #[gpui_kit::test]
    fn second_export_starts_in_last_folder(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, "fake rows 3");
        let dir = tempfile::tempdir().unwrap();

        click_export(cx, handle);
        let mut first = None;
        let path = dir.path().join("a.csv");
        cx.simulate_new_path_selection(|dir| {
            first = Some(dir.to_owned());
            Some(path)
        });
        cx.run_until_parked();
        wait_notice(cx, handle);
        click_export(cx, handle);
        let mut second = None;
        cx.simulate_new_path_selection(|dir| {
            second = Some(dir.to_owned());
            None
        });

        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        assert_eq!(first, Some(home));
        assert_eq!(second.as_deref(), Some(dir.path()));
    }

    #[gpui_kit::test]
    fn small_result_is_done_at_once(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
        assert_eq!(status_line(cx, handle).as_deref(), Some("10행 × 20열"));
    }

    #[gpui_kit::test]
    fn command_shows_rows_affected(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake update");

        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("완료: 영향받은 행 3")
        );
    }

    #[gpui_kit::test]
    fn server_error_moves_cursor_to_position(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake error");

        let status = status_line(cx, handle).unwrap_or_default();
        assert!(status.contains("42601"), "{status}");
        let cursor = cx.update(|cx| view.read(cx).editor(cx).read(cx).cursor(cx));
        assert_eq!(cursor, (0, 5));
    }

    /// "입력 끝" 위치(글자 수 + 1)의 문법 에러도 커서를 옮긴다(#9 M-1).
    #[gpui_kit::test]
    fn error_at_end_moves_cursor_to_end(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake error end");

        let cursor = cx.update(|cx| view.read(cx).editor(cx).read(cx).cursor(cx));
        assert_eq!(cursor, (0, 14));
    }

    #[gpui_kit::test]
    fn rerun_cancels_previous_and_shows_new_result(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_and_run(cx, handle, &view, "select fake sleep");
        cx.run_until_parked();
        assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
        wait_executing(&state, "select fake sleep");

        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
        assert_eq!(row_count(cx, &view), 10);
    }

    #[gpui_kit::test]
    fn session_panic_shows_failed_connection(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake panic");

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Failed {
                message: SESSION_ENDED_TEXT.get().to_owned()
            }
        );
        assert_eq!(
            query_state(cx, &view),
            QueryState::Failed {
                message: SESSION_ENDED_TEXT.get().to_owned(),
                position: None
            }
        );
    }

    #[gpui_kit::test]
    fn lost_connection_returns_to_disconnected(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake lost");
        settle(cx, |cx| {
            connection_status(cx, &view) == ConnectionStatus::Disconnected
        });
        run_sql(cx, handle, &view, "fake rows 10");

        assert_eq!(
            query_state(cx, &view),
            QueryState::NotConnected {
                connection: Some("로컬 PG".into())
            }
        );
    }

    #[gpui_kit::test]
    fn only_visible_cells_are_converted(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

        cx.update_window(handle, |_, window, cx| {
            let table = view.read(cx).results(cx).read(cx).table().clone();
            window.render_frame(cx);
            table.update(cx, |table, _| table.delegate_mut().reset_converted_cells());

            window.render_frame(cx);

            let table = table.read(cx);
            let converted = table.delegate().converted_cells();
            let visible = table.visible_range();
            let limit = (visible.rows().len() + 1) * (visible.cols().len() + 1);
            assert!(converted > 0);
            assert!(
                converted <= u64::try_from(limit).unwrap(),
                "{converted} cells converted for {} rows x {} cols visible",
                visible.rows().len(),
                visible.cols().len()
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn dragging_a_column_header_keeps_headers_with_their_data(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

        let name_ko = live_cell(cx, &view, 0, 1);

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.drag_to(("col-header", 0usize), ("col-header", 2usize), cx);
            window.render_frame(cx);

            // 열을 옮기면 머리글과 셀이 함께 옮겨 간다.
            assert_eq!(window.find(("col-header", 0usize)).label(), Some("name_ko"));
            assert_eq!(window.find(("col-header", 2usize)).label(), Some("id"));
        })
        .unwrap();
        assert_eq!(live_cell(cx, &view, 0, 0), name_ko);
        assert_eq!(live_cell(cx, &view, 0, 2).as_deref(), Some("1"));
    }

    #[gpui_kit::test]
    fn rerun_scrolls_back_to_top(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_all(cx, &view, &format!("fake rows {FAKE_ROWS}"));
        let table = cx.update(|cx| view.read(cx).results(cx).read(cx).table().clone());
        cx.update_window(handle, |_, window, cx| {
            table.update(cx, |table, cx| table.scroll_to_row(50_000, cx));
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(table.read(cx).visible_range().rows().contains(&50_000));
        })
        .unwrap();

        run_sql(cx, handle, &view, "fake rows 10");

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            let visible = table.read(cx).visible_range().rows().clone();
            assert_eq!(visible.start, 0, "visible rows after rerun: {visible:?}");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn far_rows_show_their_own_values(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_all(cx, &view, &format!("fake rows {FAKE_ROWS}"));

        cx.update_window(handle, |_, window, cx| {
            let table = view.read(cx).results(cx).read(cx).table().clone();
            table.update(cx, |table, cx| table.scroll_to_row(99_990, cx));
            window.render_frame(cx);
            window.render_frame(cx);

            let table = table.read(cx);
            assert!(
                table.visible_range().rows().contains(&99_990),
                "visible rows: {:?}",
                table.visible_range().rows()
            );
            assert_eq!(
                table.delegate().display_cell(99_990, 0).as_deref(),
                Some("99991")
            );
        })
        .unwrap();
    }

    fn cancel_button_shown(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("cancel-query").is_some()
        })
        .unwrap()
    }

    /// `select fake sleep`(읽기 문장으로 분류되는 잠자기)을 실행하고 실행 중 상태가 될 때까지 돌린다.
    fn start_sleep(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        state: &FakeState,
    ) {
        type_and_run(cx, handle, view, "select fake sleep");
        cx.run_until_parked();
        assert!(matches!(query_state(cx, view), QueryState::Running { .. }));
        wait_executing(state, "select fake sleep");
    }

    #[gpui_kit::test]
    fn cancel_button_appears_only_while_running(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        assert!(!cancel_button_shown(cx, handle));

        start_sleep(cx, handle, &view, &state);
        assert!(cancel_button_shown(cx, handle));

        cx.update_window(handle, |_, window, cx| window.click("cancel-query", cx))
            .unwrap();
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });
        assert!(!cancel_button_shown(cx, handle));

        run_sql(cx, handle, &view, "fake rows 10");
        assert!(!cancel_button_shown(cx, handle));
    }

    #[gpui_kit::test]
    fn clicking_cancel_shows_cancelling_on_next_frame(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);

        let (state, shown) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("cancel-query", cx);
                // 세션 응답을 기다리지 않고 바로 다음 프레임을 그린다.
                let state = view.read(cx).results(cx).read(cx).state(cx);
                window.render_frame(cx);
                let shown = window.find("query-status").value().map(str::to_owned);
                (state, shown)
            })
            .unwrap();

        assert!(matches!(state, QueryState::Cancelling { .. }), "{state:?}");
        assert_eq!(shown.as_deref(), Some("취소 중…"));
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });
    }

    #[gpui_kit::test]
    fn cancelled_query_keeps_received_rows(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        run_sql(cx, handle, &view, &format!("fake rows {FAKE_ROWS}"));

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("cancel-query", cx);
        })
        .unwrap();
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });

        assert_eq!(
            query_state(cx, &view),
            QueryState::Cancelled {
                received: CHUNK_ROWS
            }
        );
        assert_eq!(row_count(cx, &view), CHUNK_ROWS);
    }

    #[gpui_kit::test]
    fn cancel_can_be_pressed_again(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);
        // 첫 취소가 닿기 전에 두 번째를 누른다. 쿼리가 아직 실행 중이라 두 번째도 서버로 간다. 취소를 붙잡아
        // 두 클릭 사이가 길어도 첫 취소가 먼저 닿지 않게 한다(#26: 바쁜 CI에서 0.5초가 걸렸다).
        state.hold_cancels.store(true, Ordering::SeqCst);

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("cancel-query", cx);
            window.render_frame(cx);
            window.click("cancel-query", cx);
        })
        .unwrap();
        let start = Instant::now();
        while state.cancels.load(Ordering::SeqCst) < 2 {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "취소가 두 번 가야 한다"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        state.release_cancels();
        settle(cx, |cx| {
            matches!(query_state(cx, &view), QueryState::Cancelled { .. })
        });
    }

    /// 사용자가 창을 닫은 것처럼 닫기 훅을 부른다. 창을 바로 닫아도 되면 `true`.
    fn request_close(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        VisualTestContext::from_window(handle, cx).simulate_close()
    }

    fn window_closed(cx: &mut TestAppContext) -> bool {
        cx.update(|cx| cx.windows().is_empty())
    }

    #[gpui_kit::test]
    fn closing_while_idle_closes_at_once(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        // 탭이 연결을 쓰기 시작한 것을 작업 공간에 쓰는 동안은 바로 닫지 않는다(#50).
        settle(cx, |cx| {
            cx.update(|cx| !view.read(cx).workspace.read(cx).has_unsaved())
        });

        assert!(request_close(cx, handle));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    fn closing_during_write_asks_first(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_write_sleep(cx, handle, &view, &state);

        assert!(!request_close(cx, handle));
        wait_shown(cx, handle, "running-preview");
        click(cx, handle, "losing-keep");
        cx.run_until_parked();

        assert!(!window_closed(cx));
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    fn confirming_close_cancels_then_closes(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_write_sleep(cx, handle, &view, &state);
        assert!(!request_close(cx, handle));
        wait_shown(cx, handle, "losing-confirm");

        click(cx, handle, "losing-confirm");

        settle(cx, window_closed);
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    fn closing_during_read_cancels_and_closes(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);
        // 취소가 닿기 전에 닫는 중 문구를 읽는다.
        state.hold_cancels.store(true, Ordering::SeqCst);

        let start = Instant::now();
        assert!(!request_close(cx, handle));

        assert!(!exists(cx, handle, "running-preview"));
        assert_eq!(
            status_line_raw(cx, handle).as_deref(),
            Some("취소를 보내는 중…")
        );
        cx.run_until_parked();
        assert!(
            !window_closed(cx) || start.elapsed() >= CLOSE_WAIT,
            "취소가 닿기를 기다려야 한다"
        );
        state.release_cancels();
        settle(cx, window_closed);
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    fn close_wait_is_capped(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);
        *state.cancel_delay.lock().unwrap() = Duration::MAX;

        let start = Instant::now();
        assert!(!request_close(cx, handle));
        settle(cx, window_closed);
        let took = start.elapsed();

        assert!(took >= Duration::from_millis(900), "{took:?}");
    }

    #[gpui_kit::test]
    fn closing_window_cancels_running_query(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);

        // 테스트가 쥔 핸들도 놓아야 뷰와 세션이 버려진다.
        drop(view);
        cx.update_window(handle, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();

        let start = Instant::now();
        while state.cancels.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < Duration::from_secs(5), "취소가 가야 한다");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 취소를 눌렀는데 작은 결과가 그 사이 끝나면 "취소 중"에 머물지 않고 정상 결과로 끝난다.
    #[gpui_kit::test]
    fn cancel_when_small_result_ends_shows_result(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        type_and_run(cx, handle, &view, "fake rows 10");
        wait_executing(&state, "fake rows 10");
        view.update(cx, |view, cx| {
            view.results(cx).update(cx, ResultPanel::cancel);
        });
        assert!(matches!(
            query_state(cx, &view),
            QueryState::Cancelling { .. }
        ));

        settle(cx, |cx| {
            !matches!(query_state(cx, &view), QueryState::Cancelling { .. })
        });

        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
        assert_eq!(
            cx.update(|cx| view.read(cx).results(cx).read(cx).row_count(cx)),
            10
        );
        assert!(!cancel_button_shown(cx, handle));
    }

    /// 실행 중에 다시 연결하면 이전 실행을 취소하고 결과를 비운다. 취소 버튼이 사라지고, 끊은 실행은 알림
    /// 줄에 남는다. 취소는 세션을 버릴 때 한 번만 보낸다.
    #[gpui_kit::test]
    fn reconnect_while_running_ends_previous_run(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);

        let status = connect_with(cx, handle, &view, &state, "pw");

        assert!(matches!(status, ConnectionStatus::Connected { .. }));
        assert_eq!(query_state(cx, &view), QueryState::Idle);
        assert!(!cancel_button_shown(cx, handle));
        assert_eq!(
            shown(cx, handle, "result-notice").as_deref(),
            Some("이전 연결(로컬 PG)의 실행을 취소했습니다")
        );
        settle(cx, |_| state.cancels.load(Ordering::SeqCst) > 0);
        assert_eq!(state.cancels.load(Ordering::SeqCst), 1);
    }

    /// 연결이 끊기면 상태 줄에 그 사실이 남는다(세션을 버린 뒤에도 덮이지 않는다).
    #[gpui_kit::test]
    fn lost_connection_keeps_error_message(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);

        run_sql(cx, handle, &view, "fake lost");
        settle(cx, |cx| {
            connection_status(cx, &view) == ConnectionStatus::Disconnected
        });

        assert_eq!(
            status_line(cx, handle).as_deref(),
            Some("오류: 연결이 끊겼습니다. 다시 연결하세요")
        );
    }

    /// 저장된 연결을 하나 더한다(대화상자를 거치지 않는다). `password`가 있으면 키체인에 쓴다.
    fn save_profile(
        cx: &mut TestAppContext,
        view: &Entity<MainView>,
        name: &str,
        storage: PasswordStorage,
        password: Option<&str>,
    ) -> ConnectionId {
        wait_ready(cx, view);
        let store = cx.update(|cx| view.read(cx).store.clone());
        let id = cx.update(|cx| store.read(cx).new_id());
        let profile = ConnectionProfile {
            id,
            name: name.into(),
            driver: "fake".into(),
            target: ProfileTarget::Network(NetworkProfile {
                host: "localhost".into(),
                port: 5432,
                login: LoginMethod::Password,
                user: "postgres".into(),
                database: "postgres".into(),
                password: storage,
                tls: TlsMode::Prefer,
                client_cert: None,
                ssh: None,
                proxy: None,
            }),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: dadb_core::CommitMode::Auto,
        };
        let secret = password.map_or(SecretChange::Keep, |password| {
            SecretChange::Set(Password::new(password))
        });
        store.update(cx, |store, cx| {
            store.upsert(profile, SecretChanges::password(secret), cx);
        });
        wait_saved(cx, view);
        id
    }

    fn double_click(cx: &mut TestAppContext, handle: AnyWindowHandle, index: usize) {
        cx.update_window(handle, |_, window, cx| {
            window.double_click(("conn-item", index), cx);
        })
        .unwrap();
    }

    /// 비밀번호 묻기 대화상자가 뜰 때까지 기다린다.
    fn wait_prompt(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        settle(cx, |cx| exists(cx, handle, "conn-prompt-connect"));
    }

    fn answer_prompt(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        password: &str,
    ) {
        let prompt = cx.update(|cx| {
            view.read(cx)
                .prompt
                .as_ref()
                .and_then(gpui_kit::WeakEntity::upgrade)
                .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            prompt.update(cx, |prompt, cx| prompt.fill(password, window, cx));
        })
        .unwrap();
        click(cx, handle, "conn-prompt-connect");
    }

    fn wait_connected(cx: &mut TestAppContext, view: &Entity<MainView>) {
        settle(cx, |cx| {
            matches!(
                connection_status(cx, view),
                ConnectionStatus::Connected { .. }
            )
        });
    }

    /// 다른 스레드의 일이 끝날 시간을 주고 GPUI 작업을 돌린다. "아무 일도 일어나지 않음"을 볼 때 쓴다.
    fn let_settle(cx: &mut TestAppContext) {
        for _ in 0..5 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn ask_storage_prompts_and_connects(cx: &mut TestAppContext) {
        let (handle, view, state, fx) = open_main_view(cx);
        let id = save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);

        double_click(cx, handle, 0);
        wait_prompt(cx, handle);
        assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
        assert!(!exists(cx, handle, "conn-prompt-reason"));
        answer_prompt(cx, handle, &view, "pw");
        wait_connected(cx, &view);

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "묻기 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        // 연결 한 번에 에디터 연결과 트리 연결을 맺는다. 트리 연결은 연결됨 뒤에 맺는다.
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 2);
        assert_eq!(fx.password(id), None);
    }

    #[gpui_kit::test]
    fn missing_keychain_entry_prompts(cx: &mut TestAppContext) {
        let (handle, view, state, fx) = open_main_view(cx);
        let id = save_profile(cx, &view, "로컬 PG", PasswordStorage::Keychain, Some("pw"));
        fx.keychain.delete_secret(id, SecretKind::Password).unwrap();

        double_click(cx, handle, 0);
        wait_prompt(cx, handle);

        assert!(!exists(cx, handle, "conn-prompt-reason"));
        assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
        answer_prompt(cx, handle, &view, "pw");
        wait_connected(cx, &view);
    }

    #[gpui_kit::test]
    fn keychain_read_failure_prompts_with_reason(cx: &mut TestAppContext) {
        let (handle, view, state, fx) = open_main_view(cx);
        let id = save_profile(cx, &view, "로컬 PG", PasswordStorage::Keychain, Some("pw"));
        fx.keychain
            .fail_next(id, SecretKind::Password, InjectedFailure::Access);

        double_click(cx, handle, 0);
        wait_prompt(cx, handle);

        let reason = shown(cx, handle, "conn-prompt-reason").unwrap_or_default();
        assert!(
            reason.starts_with("키체인에서 비밀번호를 읽지 못했습니다"),
            "{reason}"
        );
        assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    fn cancelling_prompt_keeps_current_connection(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        save_profile(cx, &view, "묻기 PG", PasswordStorage::Ask, None);

        double_click(cx, handle, 1);
        wait_prompt(cx, handle);
        click(cx, handle, "conn-prompt-cancel");
        let_settle(cx);

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        // 연결 한 번에 에디터 연결과 트리 연결을 맺는다. 트리 연결은 연결됨 뒤에 맺는다.
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 2);
        run_sql(cx, handle, &view, "fake rows 10");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    }

    #[gpui_kit::test]
    fn empty_saved_password_connects_without_prompt(cx: &mut TestAppContext) {
        let (handle, view, _, fx) = open_main_view(cx);
        let id = add_connection(cx, handle, &view, "로컬 PG", "");
        assert_eq!(fx.password(id).as_deref(), Some(""));

        double_click(cx, handle, 0);
        wait_connected(cx, &view);

        assert!(!exists(cx, handle, "conn-prompt-connect"));
    }

    #[gpui_kit::test]
    fn unknown_driver_cannot_connect(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let file = concat!(
            "version = 1\n\n[[connections]]\n",
            "id = \"7\"\nname = \"다른 DB\"\ndriver = \"nope\"\nhost = \"localhost\"\n",
            "port = 1\nuser = \"u\"\ndatabase = \"d\"\npassword = \"ask\"\n",
        );
        std::fs::write(fx.dir.path().join(CONNECTIONS_FILE), file).unwrap();
        let (handle, view, state) = open_with(cx, &fx, Probes::default());
        wait_ready(cx, &view);

        assert_eq!(
            shown(cx, handle, ("conn-target", 0usize)).as_deref(),
            Some("이 빌드에 없는 드라이버: nope")
        );
        double_click(cx, handle, 0);
        let_settle(cx);
        let connect_disabled = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.find("conn-connect").disabled()
            })
            .unwrap();

        assert_eq!(connect_disabled, Some(true));
        assert!(!exists(cx, handle, "conn-prompt-connect"));
        assert_eq!(state.connects.load(Ordering::SeqCst), 0);
    }

    /// #9 M-5: 연결된 상태에서 입력 검증이 실패해도 연결 상태와 세션이 그대로다.
    #[gpui_kit::test]
    fn invalid_edit_while_connected_keeps_connection(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");

        fill(cx, handle, &form, &[(FormField::Port, "abc")]);
        click(cx, handle, "conn-form-save");
        cx.run_until_parked();

        assert_eq!(
            shown(cx, handle, "conn-form-error").as_deref(),
            Some("포트는 1~65535 사이의 숫자로 입력하세요")
        );
        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        click(cx, handle, "conn-form-cancel");
        run_sql(cx, handle, &view, "fake rows 10");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    }

    #[gpui_kit::test]
    fn editing_connected_profile_keeps_session(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");

        fill(cx, handle, &form, &[(FormField::Name, "새 이름")]);
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        assert_eq!(profiles(cx, &view)[0].name, "새 이름");
        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        // 연결 한 번에 에디터 연결과 트리 연결을 맺는다. 트리 연결은 연결됨 뒤에 맺는다.
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 2);
        run_sql(cx, handle, &view, "fake rows 10");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 10 });
    }

    #[gpui_kit::test]
    fn deleting_connected_profile_disconnects(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);
        select(cx, handle, 0);

        click(cx, handle, "conn-delete");
        settle(cx, |cx| exists(cx, handle, "conn-delete-confirm"));
        click(cx, handle, "conn-delete-confirm");
        wait_saved(cx, &view);

        assert_eq!(connection_status(cx, &view), ConnectionStatus::Disconnected);
        assert_eq!(
            query_state(cx, &view),
            QueryState::Cancelled { received: 0 }
        );
        assert_eq!(profiles(cx, &view), [] as [ConnectionProfile; 0]);
        let start = Instant::now();
        while state.cancels.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed() < Duration::from_secs(5), "취소가 가야 한다");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 키체인 읽기를 기다리는 동안 다른 연결을 누르면 둘 다 연결하고(연결 요청은 연결마다다, 18-13), 고른
    /// 탭은 나중에 누른 연결을 쓴다(읽기는 누른 차례로 끝난다).
    #[gpui_kit::test]
    fn later_connect_request_wins(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        let a = save_profile(cx, &view, "A", PasswordStorage::Keychain, Some("pw-a"));
        let b = save_profile(cx, &view, "B", PasswordStorage::Keychain, Some("pw-b"));

        cx.update_window(handle, |_, window, cx| {
            window.double_click(("conn-item", 0usize), cx);
            window.double_click(("conn-item", 1usize), cx);
        })
        .unwrap();
        settle(cx, |cx| {
            connected_name(cx, &view).as_deref() == Some("B")
                && matches!(
                    cx.update(|cx| {
                        view.read(cx)
                            .panel
                            .read(cx)
                            .status_of(LiveKey::Saved(a))
                            .cloned()
                    }),
                    Some(ConnectionStatus::Connected { .. })
                )
        });
        let_settle(cx);

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "B".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        assert_eq!(
            cx.update(|cx| view.read(cx).panel.read(cx).active()),
            Some(b)
        );
        // 연결마다 에디터 연결과 트리 연결을 맺는다. 트리 연결은 연결됨 뒤에 맺는다.
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 4);
    }

    /// 이미 연결된 항목을 두 번 클릭해도 다시 연결하지 않는다. 다시 연결하면 실행 중인 쿼리와 커밋하지
    /// 않은 트랜잭션이 확인 없이 사라진다. 일부러 다시 연결할 때는 연결 버튼을 쓴다.
    #[gpui_kit::test]
    fn double_clicking_connected_item_keeps_session(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        start_sleep(cx, handle, &view, &state);

        double_click(cx, handle, 0);
        let_settle(cx);

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
        // 연결 한 번에 에디터 연결과 트리 연결을 맺는다. 트리 연결은 연결됨 뒤에 맺는다.
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 2);
        assert_eq!(state.cancels.load(Ordering::SeqCst), 0);
    }

    /// 키체인 읽기를 기다리는 동안 "연결할 때 묻기" 연결을 눌러도 앞 요청은 버리지 않는다(연결 요청은
    /// 연결마다다, 18-13). 앞 연결은 묻는 동안 제 연결로 맺어지고, 답하면 고른 탭은 뒤 연결을 쓴다.
    #[gpui_kit::test]
    fn prompt_request_keeps_other_pending_request(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        let a = save_profile(cx, &view, "A", PasswordStorage::Keychain, Some("pw-a"));
        save_profile(cx, &view, "B", PasswordStorage::Ask, None);
        let status_of_a = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                view.read(cx)
                    .panel
                    .read(cx)
                    .status_of(LiveKey::Saved(a))
                    .cloned()
            })
        };

        cx.update_window(handle, |_, window, cx| {
            window.double_click(("conn-item", 0usize), cx);
            window.double_click(("conn-item", 1usize), cx);
        })
        .unwrap();
        wait_prompt(cx, handle);
        settle(cx, |cx| {
            matches!(status_of_a(cx), Some(ConnectionStatus::Connected { .. }))
        });
        assert!(exists(cx, handle, "conn-prompt-connect"));
        answer_prompt(cx, handle, &view, "pw-b");
        settle(cx, |cx| connected_name(cx, &view).as_deref() == Some("B"));

        assert!(matches!(
            status_of_a(cx),
            Some(ConnectionStatus::Connected { .. })
        ));
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 4);
        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "B".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
    }

    #[gpui_kit::test]
    fn probe_connect_bypasses_store(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let probes = Probes {
            connect: vec![ConnectionConfig {
                target: Target::Network(NetworkTarget {
                    host: "localhost".into(),
                    port: 5432,
                    user: "postgres".into(),
                    login: LoginMethod::Password,
                    password: Password::new("probe-pw"),
                    database: "postgres".into(),
                    tls: TlsMode::Disable,
                    route: Route::Direct,
                    client_cert: None,
                }),
                access: AccessMode::ReadWrite,
                purpose: dadb_core::ConnectionPurpose::Editor,
                commit: dadb_core::CommitMode::Auto,
            }],
            ..Probes::default()
        };

        let (_, view, _) = open_with(cx, &fx, probes);
        wait_connected(cx, &view);
        wait_ready(cx, &view);
        wait_saved(cx, &view);

        assert_eq!(
            connection_status(cx, &view),
            ConnectionStatus::Connected {
                name: "postgres@localhost:5432/postgres".into(),
                transport: Transport::Plain,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }
        );
        assert_eq!(cx.update(|cx| view.read(cx).panel.read(cx).active()), None);
        assert!(!fx.dir.path().join(CONNECTIONS_FILE).exists());
    }

    /// 고른 탭이 쓰는 연결의 트리 모델.
    fn catalog(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<Entity<CatalogModel>> {
        cx.update(|cx| {
            let view = view.read(cx);
            let key = view.workspace.read(cx).active_connection()?;
            view.live(key)?.catalog.clone()
        })
    }

    /// 트리 모델의 스키마 이름. 스키마 목록을 다 불러왔을 때만 `Some`이다.
    fn loaded_schemas(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<Vec<String>> {
        let model = catalog(cx, view)?;
        cx.update(|cx| {
            let tree = model.read(cx).tree();
            (*tree.state(Parent::Root) == LoadState::Loaded).then(|| {
                tree.schemas()
                    .map(|id| tree.node(id).name.to_string())
                    .collect()
            })
        })
    }

    #[gpui_kit::test]
    fn connecting_loads_schema_list(cx: &mut TestAppContext) {
        let (_, view, state, _fx) = connected(cx);

        settle(cx, |cx| loaded_schemas(cx, &view).is_some());

        assert_eq!(
            loaded_schemas(cx, &view).unwrap(),
            ["audit".to_owned(), "public".to_owned()]
        );
        assert_eq!(state.connects.load(Ordering::SeqCst), 2);
    }

    #[gpui_kit::test]
    fn disconnect_drops_catalog(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        settle(cx, |cx| loaded_schemas(cx, &view).is_some());
        select(cx, handle, 0);

        click(cx, handle, "conn-delete");
        settle(cx, |cx| exists(cx, handle, "conn-delete-confirm"));
        click(cx, handle, "conn-delete-confirm");
        wait_saved(cx, &view);

        assert!(catalog(cx, &view).is_none());
    }

    /// 트리 연결을 열지 못했으면 그 원인이다.
    fn tree_unavailable(cx: &mut TestAppContext, view: &Entity<MainView>) -> Option<String> {
        let model = catalog(cx, view)?;
        cx.update(|cx| match model.read(cx).status() {
            CatalogStatus::Unavailable(message) => Some(message.to_owned()),
            CatalogStatus::Connecting | CatalogStatus::Open | CatalogStatus::Lost(_) => None,
        })
    }

    #[gpui_kit::test]
    fn catalog_refused_keeps_editor(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        state.refuse_catalog.store(true, Ordering::SeqCst);

        let status = connect_with(cx, handle, &view, &state, "pw");

        assert!(
            matches!(status, ConnectionStatus::Connected { .. }),
            "{status:?}"
        );
        settle(cx, |cx| tree_unavailable(cx, &view).is_some());
        let message = tree_unavailable(cx, &view).unwrap();
        assert!(message.contains("too many clients"), "{message}");
        run_sql(cx, handle, &view, "fake rows 1");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 1 });
    }

    /// 서버 연결 한도가 남은 하나뿐이면 에디터 연결이 그 자리를 얻고 트리 연결만 거절된다. 두 연결을 동시에
    /// 맺으면 서버가 맺는 중인 연결까지 세어 에디터 연결도 거절될 수 있었다(#24 6단계).
    #[gpui_kit::test]
    fn connection_limit_keeps_editor(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        *state.connection_limit.lock().unwrap() = Some(1);

        let status = connect_with(cx, handle, &view, &state, "pw");

        assert!(
            matches!(status, ConnectionStatus::Connected { .. }),
            "{status:?}"
        );
        settle(cx, |cx| tree_unavailable(cx, &view).is_some());
        let message = tree_unavailable(cx, &view).unwrap();
        assert!(message.contains("too many connections"), "{message}");
        run_sql(cx, handle, &view, "fake rows 1");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 1 });
    }

    /// 에디터는 트리 연결을 기다리지 않는다. 트리 연결을 맺는 동안 트리 자리는 불러오는 중이다.
    #[gpui_kit::test]
    fn editor_ready_before_tree_connects(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        state.hold_catalog_connect.store(true, Ordering::SeqCst);

        let status = connect_with(cx, handle, &view, &state, "pw");

        assert!(
            matches!(status, ConnectionStatus::Connected { .. }),
            "{status:?}"
        );
        assert!(exists(cx, handle, ("tree-loading", 0usize)));
        run_sql(cx, handle, &view, "fake rows 1");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 1 });
        state.connect_release.notify_one();
        settle(cx, |cx| loaded_schemas(cx, &view).is_some());
    }

    #[gpui_kit::test]
    fn reconnect_replaces_catalog(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        settle(cx, |cx| loaded_schemas(cx, &view).is_some());
        let old = catalog(cx, &view).unwrap().downgrade();
        *state.catalog_delay.lock().unwrap() = Duration::from_millis(200);

        connect_with(cx, handle, &view, &state, "pw");
        *state.catalog_delay.lock().unwrap() = Duration::ZERO;
        settle(cx, |cx| loaded_schemas(cx, &view).is_some());

        let new = catalog(cx, &view).unwrap();
        assert_ne!(new.entity_id(), old.entity_id());
        assert!(old.upgrade().is_none(), "옛 모델은 버려져야 한다");
    }

    /// 지금 트리 모델에서 이름으로 노드 번호를 찾는다. `path`는 스키마부터 차례로다.
    fn tree_node(cx: &mut TestAppContext, view: &Entity<MainView>, path: &[&str]) -> u32 {
        let model = catalog(cx, view).unwrap();
        cx.update(|cx| {
            let tree = model.read(cx).tree();
            let mut parent = Parent::Root;
            let mut found = None;
            for name in path {
                let id = *tree
                    .children(parent)
                    .iter()
                    .find(|id| &*tree.node(**id).name == *name)
                    .unwrap_or_else(|| panic!("{name}이 트리에 있어야 한다"));
                parent = Parent::Node(id);
                found = Some(id.0);
            }
            found.unwrap()
        })
    }

    /// 노드 `id`의 자식 수. 모델이 없으면 0.
    fn child_count(cx: &mut TestAppContext, view: &Entity<MainView>, id: u32) -> usize {
        let Some(model) = catalog(cx, view) else {
            return 0;
        };
        cx.update(|cx| {
            model
                .read(cx)
                .tree()
                .children(Parent::Node(NodeId(id)))
                .len()
        })
    }

    /// 스키마 `name`의 자식 수. 그 스키마가 없으면 0.
    fn schema_child_count(cx: &mut TestAppContext, view: &Entity<MainView>, name: &str) -> usize {
        let Some(model) = catalog(cx, view) else {
            return 0;
        };
        cx.update(|cx| {
            let tree = model.read(cx).tree();
            tree.find_schema(name)
                .map_or(0, |id| tree.children(Parent::Node(id)).len())
        })
    }

    /// 스키마 목록을 불러올 때까지 기다리고 트리를 그린다.
    fn wait_tree(cx: &mut TestAppContext, handle: AnyWindowHandle, view: &Entity<MainView>) {
        settle(cx, |cx| loaded_schemas(cx, view).is_some());
        render(cx, handle);
    }

    /// 노드 행(이름)이 보일 때까지 기다리고 그 이름을 돌려준다.
    fn wait_row(cx: &mut TestAppContext, handle: AnyWindowHandle, id: u32) -> String {
        settle(cx, |cx| exists(cx, handle, ("tree-name", id as usize)));
        shown(cx, handle, ("tree-name", id as usize)).unwrap()
    }

    fn row_shown(cx: &mut TestAppContext, handle: AnyWindowHandle, id: u32) -> bool {
        exists(cx, handle, ("tree-name", id as usize))
    }

    fn toggle(cx: &mut TestAppContext, handle: AnyWindowHandle, id: u32) {
        click(cx, handle, ("tree-toggle", id as usize));
        render(cx, handle);
    }

    /// 커넥션을 만들기 전에 가짜 카탈로그를 바꾼다.
    fn set_catalog(state: &FakeState, catalog: FakeCatalog) {
        *state.catalog.lock().unwrap() = catalog;
    }

    #[gpui_kit::test]
    fn tree_shows_schemas_under_connected_item(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        let (audit, public) = (
            tree_node(cx, &view, &["audit"]),
            tree_node(cx, &view, &["public"]),
        );

        assert_eq!(wait_row(cx, handle, audit), "audit");
        assert_eq!(wait_row(cx, handle, public), "public");
    }

    #[gpui_kit::test]
    fn expanding_schema_loads_relations(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        let public = tree_node(cx, &view, &["public"]);

        toggle(cx, handle, public);
        settle(cx, |cx| {
            render(cx, handle);
            child_count(cx, &view, public) == 3
        });

        let orders = tree_node(cx, &view, &["public", "orders"]);
        assert_eq!(wait_row(cx, handle, orders), "orders");
        assert_eq!(
            shown(cx, handle, ("tree-detail", orders as usize)).as_deref(),
            Some("테이블")
        );
        let relations_calls = state
            .catalog_calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| *call == "relations:public")
            .count();
        assert_eq!(relations_calls, 1);
    }

    #[gpui_kit::test]
    fn only_schema_is_expanded_on_connect(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        let mut only_public = FakeCatalog::default();
        only_public
            .schemas
            .retain(|schema| &*schema.name == "public");
        set_catalog(&state, only_public);

        connect_with(cx, handle, &view, &state, "pw");
        wait_tree(cx, handle, &view);

        settle(cx, |cx| {
            render(cx, handle);
            schema_child_count(cx, &view, "public") == 3
        });
        let users = tree_node(cx, &view, &["public", "users"]);
        assert_eq!(wait_row(cx, handle, users), "users");
    }

    #[gpui_kit::test]
    fn collapse_and_reexpand_while_loading(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        let public = tree_node(cx, &view, &["public"]);
        *state.catalog_delay.lock().unwrap() = Duration::MAX;

        toggle(cx, handle, public);
        settle(cx, |cx| {
            exists(cx, handle, ("tree-loading", public as usize + 1))
        });
        toggle(cx, handle, public);
        settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);
        *state.catalog_delay.lock().unwrap() = Duration::ZERO;
        toggle(cx, handle, public);

        settle(cx, |cx| {
            render(cx, handle);
            child_count(cx, &view, public) == 3
        });
        let orders = tree_node(cx, &view, &["public", "orders"]);
        assert_eq!(wait_row(cx, handle, orders), "orders");
    }

    #[gpui_kit::test]
    fn failed_load_shows_retry_row(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        let mut catalog_with_broken = FakeCatalog::default();
        catalog_with_broken.schemas.insert(
            0,
            dadb_core::SchemaInfo {
                name: "broken".into(),
            },
        );
        set_catalog(&state, catalog_with_broken);
        connect_with(cx, handle, &view, &state, "pw");
        wait_tree(cx, handle, &view);
        let broken = tree_node(cx, &view, &["broken"]);

        toggle(cx, handle, broken);
        let failed = ("tree-failed", broken as usize + 1);
        settle(cx, |cx| exists(cx, handle, failed));

        assert_eq!(
            shown(cx, handle, failed).as_deref(),
            Some(
                "불러오지 못했습니다: permission denied for schema broken (SQLSTATE 42501) · \
                 누르면 다시 불러옵니다"
            )
        );
        click(cx, handle, failed);
        settle(cx, |_| {
            state
                .catalog_calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| *call == "relations:broken")
                .count()
                == 2
        });
    }

    #[gpui_kit::test]
    fn lost_catalog_keeps_loaded_nodes_and_editor(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        let mut catalog_with_gone = FakeCatalog::default();
        catalog_with_gone.schemas.insert(
            0,
            dadb_core::SchemaInfo {
                name: "gone".into(),
            },
        );
        set_catalog(&state, catalog_with_gone);
        connect_with(cx, handle, &view, &state, "pw");
        wait_tree(cx, handle, &view);
        let (gone, public) = (
            tree_node(cx, &view, &["gone"]),
            tree_node(cx, &view, &["public"]),
        );
        toggle(cx, handle, public);
        settle(cx, |cx| child_count(cx, &view, public) == 3);

        toggle(cx, handle, gone);
        settle(cx, |cx| exists(cx, handle, "tree-status"));

        let status = shown(cx, handle, "tree-status").unwrap();
        assert!(status.starts_with("트리 연결이 끊겼습니다: "), "{status}");
        assert!(status.ends_with(" · 다시 연결하면 새로 엽니다"), "{status}");
        let orders = tree_node(cx, &view, &["public", "orders"]);
        assert_eq!(wait_row(cx, handle, orders), "orders");
        run_sql(cx, handle, &view, "fake rows 1");
        assert_eq!(query_state(cx, &view), QueryState::Done { rows: 1 });
    }

    #[gpui_kit::test]
    fn tree_expands_while_query_runs(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        start_sleep(cx, handle, &view, &state);
        let public = tree_node(cx, &view, &["public"]);

        toggle(cx, handle, public);
        settle(cx, |cx| child_count(cx, &view, public) == 3);

        let users = tree_node(cx, &view, &["public", "users"]);
        assert_eq!(wait_row(cx, handle, users), "users");
        assert!(matches!(query_state(cx, &view), QueryState::Running { .. }));
    }

    #[gpui_kit::test]
    fn tree_expands_while_result_is_open(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        run_sql(cx, handle, &view, "fake rows 5000");
        assert!(matches!(
            query_state(cx, &view),
            QueryState::Streaming { .. }
        ));
        let public = tree_node(cx, &view, &["public"]);

        toggle(cx, handle, public);
        settle(cx, |cx| child_count(cx, &view, public) == 3);

        let users = tree_node(cx, &view, &["public", "users"]);
        assert_eq!(wait_row(cx, handle, users), "users");
    }

    #[gpui_kit::test]
    fn selection_survives_load(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        let (audit, public) = (
            tree_node(cx, &view, &["audit"]),
            tree_node(cx, &view, &["public"]),
        );
        click(cx, handle, ("tree-node", public as usize));

        toggle(cx, handle, audit);
        settle(cx, |cx| child_count(cx, &view, audit) == 1);
        render(cx, handle);

        let selected = cx.update(|cx| view.read(cx).panel.read(cx).selected_node());
        assert_eq!(selected, Some(NodeId(public)));
    }

    #[gpui_kit::test]
    fn buttons_follow_connection_rows_only(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        let public = tree_node(cx, &view, &["public"]);

        click(cx, handle, ("tree-node", public as usize));
        for id in [
            "conn-connect",
            "conn-disconnect",
            "conn-edit",
            "conn-delete",
        ] {
            assert!(disabled(cx, handle, id), "{id}");
        }
        select(cx, handle, 0);
        for id in [
            "conn-connect",
            "conn-disconnect",
            "conn-edit",
            "conn-delete",
        ] {
            assert!(!disabled(cx, handle, id), "{id}");
        }
    }

    #[gpui_kit::test]
    fn keyboard_moves_and_expands(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        let (audit, public) = (
            tree_node(cx, &view, &["audit"]),
            tree_node(cx, &view, &["public"]),
        );
        select(cx, handle, 0);
        let selected =
            |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).panel.read(cx).selected_node());

        press(cx, handle, "down");
        assert_eq!(selected(cx), Some(NodeId(audit)));
        press(cx, handle, "down");
        assert_eq!(selected(cx), Some(NodeId(public)));
        press(cx, handle, "right");
        settle(cx, |cx| {
            render(cx, handle);
            child_count(cx, &view, public) == 3
        });
        render(cx, handle);
        press(cx, handle, "right");
        let first = tree_node(cx, &view, &["public", "active_users"]);
        assert_eq!(selected(cx), Some(NodeId(first)));
        press(cx, handle, "left");
        assert_eq!(selected(cx), Some(NodeId(public)));
        press(cx, handle, "left");
        assert!(!row_shown(cx, handle, first));
    }

    #[gpui_kit::test]
    fn enter_on_connection_row_connects_once(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        wait_tree(cx, handle, &view);
        let before = state.connects.load(Ordering::SeqCst);
        select(cx, handle, 0);

        press(cx, handle, "enter");
        let_settle(cx);

        assert_eq!(state.connects.load(Ordering::SeqCst), before);
        assert!(matches!(
            connection_status(cx, &view),
            ConnectionStatus::Connected { .. }
        ));
    }

    #[gpui_kit::test]
    fn bidi_names_are_drawn_clean(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        set_catalog(&state, FakeCatalog::with_schemas(&["x\u{202E}y", "z"]));
        connect_with(cx, handle, &view, &state, "pw");
        wait_tree(cx, handle, &view);

        let tricky = tree_node(cx, &view, &["x\u{202E}y"]);

        assert_eq!(wait_row(cx, handle, tricky), "xy");
    }

    #[gpui_kit::test]
    fn probe_mode_shows_probe_row_and_expands_schema(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let probes = Probes {
            connect: vec![ConnectionConfig {
                target: Target::Network(NetworkTarget {
                    host: "localhost".into(),
                    port: 5432,
                    user: "postgres".into(),
                    login: LoginMethod::Password,
                    password: Password::new("probe-pw"),
                    database: "postgres".into(),
                    tls: TlsMode::Disable,
                    route: Route::Direct,
                    client_cert: None,
                }),
                access: AccessMode::ReadWrite,
                purpose: dadb_core::ConnectionPurpose::Editor,
                commit: dadb_core::CommitMode::Auto,
            }],
            expand: Some("public".into()),
            ..Probes::default()
        };

        let (handle, view, _) = open_with(cx, &fx, probes);
        wait_connected(cx, &view);
        wait_tree(cx, handle, &view);

        assert!(exists(cx, handle, "conn-probe"));
        settle(cx, |cx| {
            render(cx, handle);
            schema_child_count(cx, &view, "public") == 3
        });
        let users = tree_node(cx, &view, &["public", "users"]);
        assert_eq!(wait_row(cx, handle, users), "users");
    }

    /// 측정 모드 연결을 여러 개 주면 대상마다 연결한다(#62). 첫 연결은 처음 탭이 쓰고 나머지는 열기만 한다.
    #[gpui_kit::test]
    fn probe_mode_opens_every_target(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let target = |database: &str| ConnectionConfig {
            target: Target::Network(NetworkTarget {
                host: "localhost".into(),
                port: 5432,
                user: "postgres".into(),
                login: LoginMethod::Password,
                password: Password::new("probe-pw"),
                database: database.into(),
                tls: TlsMode::Disable,
                route: Route::Direct,
                client_cert: None,
            }),
            access: AccessMode::ReadWrite,
            purpose: dadb_core::ConnectionPurpose::Editor,
            commit: dadb_core::CommitMode::Auto,
        };
        let probes = Probes {
            connect: vec![target("first"), target("second"), target("third")],
            ..Probes::default()
        };

        let (handle, view, state) = open_with(cx, &fx, probes);
        let status_of = |cx: &mut TestAppContext, index| {
            cx.update(|cx| {
                view.read(cx)
                    .panel
                    .read(cx)
                    .status_of(LiveKey::Probe(index))
                    .cloned()
            })
        };
        settle(cx, |cx| {
            (0..3).all(|index| {
                matches!(
                    status_of(cx, index),
                    Some(ConnectionStatus::Connected { .. })
                )
            })
        });

        assert_eq!(
            connected_name(cx, &view).as_deref(),
            Some("postgres@localhost:5432/first")
        );
        assert!(exists(cx, handle, "conn-probe"));
        assert!(exists(cx, handle, ("conn-probe", 2usize)));
        assert_eq!(
            shown(cx, handle, ("conn-probe-target", 2usize)).as_deref(),
            Some("postgres@localhost:5432/third")
        );
        // 연결마다 에디터 연결과 트리 연결을 맺는다.
        settle(cx, |_| state.connects.load(Ordering::SeqCst) == 6);
    }

    /// 측정 모드 연결은 이름을 준 드라이버를 쓴다. 없는 이름이면 연결하지 않는다.
    #[gpui_kit::test]
    fn probe_mode_uses_named_driver(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let form = || {
            TargetForm::Network(NetworkDefaults {
                port: 1,
                user: "",
                database: "",
                logins: LoginMethod::PASSWORD_ONLY,
                host: HostForm::Address,
                client_cert: dadb_core::ClientCertSupport::Unsupported,
            })
        };
        for (id, expected) in [
            (None, [2, 0]),
            (Some("second"), [0, 2]),
            (Some("x"), [0, 0]),
        ] {
            let fx = Fixture::new();
            let drivers = [("first", "첫째"), ("second", "둘째")]
                .map(|(id, name)| FakeDriver::with_form(id, name, form()));
            let states = drivers.each_ref().map(|driver| Arc::clone(&driver.state));
            let probes = Probes {
                connect: crate::probe_connect::parse_probe_targets("u@h:1/d", "pw")
                    .expect("대상을 읽어야 한다"),
                driver: id.map(str::to_owned),
                ..Probes::default()
            };

            let (_, view) = open_with_drivers(cx, &fx, probes, drivers.into());
            wait_saved(cx, &view);

            // 연결 하나는 에디터와 트리 둘로 맺는다.
            let connects = || states.each_ref().map(|s| s.connects.load(Ordering::SeqCst));
            settle(cx, |_| connects() == expected);
        }
    }

    /// 측정용: 관계 1만 개를 펼친 패널을 휠로 끝까지 내리며 그린 프레임의 시간. 헤드리스라 그리기(GPU)는
    /// 빠지고 레이아웃과 가상 목록 비용만 든다.
    /// `cargo test -p dadb-app --release -- --ignored ten_thousand_relations_frame_time --nocapture`
    #[gpui_kit::test]
    #[ignore = "측정용: 관계 1만 개 트리 프레임 시간(release로 돌린다)"]
    fn ten_thousand_relations_frame_time(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        let mut big = FakeCatalog::with_schemas(&["big", "public"]);
        let names: Vec<String> = (1..=10_000).map(|i| format!("t{i:05}")).collect();
        let relations: Vec<(&str, dadb_core::RelationKind)> = names
            .iter()
            .map(|name| (name.as_str(), dadb_core::RelationKind::Table))
            .collect();
        big.set_relations("big", &relations);
        set_catalog(&state, big);
        connect_with(cx, handle, &view, &state, "pw");
        wait_tree(cx, handle, &view);
        let big = tree_node(cx, &view, &["big"]);
        // 다시 그리기만 하는 프레임 시간. 펼치기 전(기준선)과 뒤를 비교한다.
        let idle_frames = |cx: &mut TestAppContext| {
            let mut frames: Vec<Duration> = (0..100)
                .map(|_| {
                    let started = Instant::now();
                    cx.update_window(handle, |_, window, cx| {
                        window.refresh();
                        window.render_frame(cx);
                    })
                    .unwrap();
                    started.elapsed()
                })
                .collect();
            frames.sort();
            frames[frames.len() / 2]
        };
        let before = idle_frames(cx);

        let start = Instant::now();
        toggle(cx, handle, big);
        settle(cx, |cx| child_count(cx, &view, big) == 10_000);
        render(cx, handle);
        let expand = start.elapsed();
        let after = idle_frames(cx);

        let mut frames = Vec::new();
        for _ in 0..500 {
            let started = Instant::now();
            cx.update_window(handle, |_, window, cx| {
                window.scroll(
                    "conn-rows",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-600.))),
                    cx,
                );
                window.render_frame(cx);
            })
            .unwrap();
            frames.push(started.elapsed());
        }
        frames.sort();
        let last = tree_node(cx, &view, &["big", "t10000"]);
        let (top, rows) = cx.update(|cx| view.read(cx).panel.read(cx).scroll_top_row());
        println!(
            "관계 1만 개: 다시 그리기 중앙값 펼치기 전 {before:?}, 뒤 {after:?}. 펼치기 {expand:?}. \
             휠 프레임 중앙값 {:?}, 최대 {:?}, 맨 위 행 {top}/{rows}, 끝 행 보임 {}",
            frames[frames.len() / 2],
            frames[frames.len() - 1],
            row_shown(cx, handle, last)
        );
    }

    fn editor_text(cx: &mut TestAppContext, view: &Entity<MainView>) -> String {
        cx.update(|cx| view.read(cx).editor(cx).read(cx).text(cx).to_string())
    }

    fn editor_focused(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
    ) -> bool {
        cx.update_window(handle, |_, window, cx| {
            view.read(cx).editor(cx).read(cx).is_focused(window, cx)
        })
        .unwrap()
    }

    /// 트리에서 `public`을 펼쳐 관계 셋을 불러 두고 그 번호를 돌려준다.
    fn expand_public(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
    ) -> u32 {
        wait_tree(cx, handle, view);
        let public = tree_node(cx, view, &["public"]);
        toggle(cx, handle, public);
        settle(cx, |cx| child_count(cx, view, public) == 3);
        render(cx, handle);
        public
    }

    /// 행 `id`를 오른쪽 클릭하고 메뉴의 `item`번째 항목을 누른다.
    fn menu_item(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        id: impl Into<ElementId>,
        item: usize,
    ) {
        let id = id.into();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.right_click(id, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.within("popup-menu").click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 행 `id`를 오른쪽 클릭하고 메뉴에서 이름이 `label`인 항목을 누른다. 이름을 읽은 그 메뉴에서 누른다. 닫고 다시 열면 그사이
    /// 연결 뒤의 조회가 끝나 항목이 늘고, 다른 항목을 누르게 된다.
    fn menu_named(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        id: impl Into<ElementId>,
        label: &str,
    ) {
        let labels = tree_gaps::open_menu(cx, handle, id);
        let item = labels
            .iter()
            .position(|item| item == label)
            .unwrap_or_else(|| panic!("메뉴에 {label}이 없다: {labels:?}"));
        cx.update_window(handle, |_, window, cx| {
            window.within("popup-menu").click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn calls(state: &FakeState, call: &str) -> usize {
        state
            .catalog_calls
            .lock()
            .unwrap()
            .iter()
            .filter(|made| *made == call)
            .count()
    }

    /// Shift+Enter는 관계의 데이터를 열지 않고 이름만 넣는다(#154).
    #[gpui_kit::test]
    fn shift_enter_on_relation_inserts_qualified_name(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        expand_public(cx, handle, &view);
        let orders = tree_node(cx, &view, &["public", "orders"]);

        click(cx, handle, ("tree-node", orders as usize));
        press(cx, handle, "shift-enter");
        settle(cx, |cx| editor_text(cx, &view) == "public.orders");

        assert!(editor_focused(cx, handle, &view));
        let_settle(cx);
        assert_eq!(executed(&state), Vec::<String>::new());
    }

    #[gpui_kit::test]
    fn enter_on_column_inserts_column_name(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        expand_public(cx, handle, &view);
        let users = tree_node(cx, &view, &["public", "users"]);
        toggle(cx, handle, users);
        settle(cx, |cx| child_count(cx, &view, users) == 3);
        let email = tree_node(cx, &view, &["public", "users", "email"]);
        wait_row(cx, handle, email);

        click(cx, handle, ("tree-node", email as usize));
        press(cx, handle, "enter");

        settle(cx, |cx| editor_text(cx, &view) == "email");
    }

    #[gpui_kit::test]
    fn quoted_names_are_inserted_quoted(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        let mut mixed = FakeCatalog::with_schemas(&["Mixed"]);
        mixed.set_relations("Mixed", &[("My Table", dadb_core::RelationKind::Table)]);
        mixed.set_columns(
            "Mixed",
            "My Table",
            &[(
                "한글",
                "text",
                dadb_core::Nullability::Nullable,
                dadb_core::ColumnKey::Plain,
            )],
        );
        set_catalog(&state, mixed);
        connect_with(cx, handle, &view, &state, "pw");
        wait_tree(cx, handle, &view);
        settle(cx, |cx| schema_child_count(cx, &view, "Mixed") == 1);
        let table = tree_node(cx, &view, &["Mixed", "My Table"]);
        wait_row(cx, handle, table);

        menu_named(cx, handle, ("tree-node", table as usize), "이름 넣기");
        settle(cx, |cx| editor_text(cx, &view) == "\"Mixed\".\"My Table\"");

        toggle(cx, handle, table);
        settle(cx, |cx| child_count(cx, &view, table) == 1);
        let column = tree_node(cx, &view, &["Mixed", "My Table", "한글"]);
        wait_row(cx, handle, column);
        type_sql(cx, handle, &view, "");
        cx.update_window(handle, |_, window, cx| {
            window.double_click(("tree-node", column as usize), cx);
        })
        .unwrap();
        settle(cx, |cx| editor_text(cx, &view) == "\"한글\"");
    }

    #[gpui_kit::test]
    fn menu_copy_name_writes_clipboard(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        expand_public(cx, handle, &view);
        let orders = tree_node(cx, &view, &["public", "orders"]);

        menu_named(cx, handle, ("tree-node", orders as usize), "이름 복사");

        assert_eq!(clipboard(cx).as_deref(), Some("public.orders"));
    }

    #[gpui_kit::test]
    fn menu_select_inserts_preview(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = connected(cx);
        type_sql(cx, handle, &view, "SELECT 1");
        move_cursor(cx, handle, &view, 0, 0);
        expand_public(cx, handle, &view);
        let orders = tree_node(cx, &view, &["public", "orders"]);

        folders::pick_submenu(
            cx,
            handle,
            ("tree-node", orders as usize),
            "SQL 넣기",
            "SELECT",
        );

        settle(cx, |cx| {
            editor_text(cx, &view) == "SELECT 1;\nSELECT * FROM public.orders LIMIT 200;"
        });
        assert!(editor_focused(cx, handle, &view));
    }

    #[gpui_kit::test]
    fn menu_refresh_reloads_expanded(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        let public = expand_public(cx, handle, &view);
        let users = tree_node(cx, &view, &["public", "users"]);
        toggle(cx, handle, users);
        settle(cx, |cx| child_count(cx, &view, users) == 3);

        menu_named(cx, handle, ("tree-node", public as usize), "새로고침");
        settle(cx, |_| {
            calls(&state, "relations:public") == 2 && calls(&state, "columns:public.users") == 2
        });

        let orders = tree_node(cx, &view, &["public", "orders"]);
        state.catalog.lock().unwrap().set_relations(
            "public",
            &[
                ("active_users", dadb_core::RelationKind::View),
                ("users", dadb_core::RelationKind::Table),
            ],
        );
        menu_named(cx, handle, ("tree-node", public as usize), "새로고침");
        settle(cx, |cx| {
            render(cx, handle);
            child_count(cx, &view, public) == 2 && !row_shown(cx, handle, orders)
        });
        assert_eq!(
            child_count(cx, &view, users),
            3,
            "남은 users의 열은 그대로다"
        );
    }

    /// 끊긴 줄 모르고 새로고침해도 불러온 행은 남는다(수행계획서 3.4절 "이미 불러온 노드는 그대로 보인다").
    #[gpui_kit::test]
    fn refresh_after_lost_keeps_loaded_rows(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        let public = expand_public(cx, handle, &view);
        let orders = tree_node(cx, &view, &["public", "orders"]);
        state.lose_catalog.store(true, Ordering::SeqCst);

        menu_named(cx, handle, ("tree-node", public as usize), "새로고침");
        settle(cx, |cx| {
            render(cx, handle);
            exists(cx, handle, ("tree-failed", public as usize + 1))
        });

        assert!(
            row_shown(cx, handle, orders),
            "불러온 관계 행이 남아야 한다"
        );
        assert!(exists(cx, handle, "tree-status"));
    }

    /// 접어 둔 관계는 새로고침 뒤 다시 펼칠 때 열을 다시 불러온다.
    #[gpui_kit::test]
    fn refresh_reloads_collapsed_children_on_expand(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        let public = expand_public(cx, handle, &view);
        let users = tree_node(cx, &view, &["public", "users"]);
        toggle(cx, handle, users);
        settle(cx, |cx| child_count(cx, &view, users) == 3);
        toggle(cx, handle, users);
        state.catalog.lock().unwrap().set_columns(
            "public",
            "users",
            &[
                ("id", "int8", Nullability::NotNull, ColumnKey::Primary),
                ("email", "text", Nullability::NotNull, ColumnKey::Plain),
                ("note", "text", Nullability::Nullable, ColumnKey::Plain),
                ("x", "int4", Nullability::Nullable, ColumnKey::Plain),
            ],
        );

        menu_named(cx, handle, ("tree-node", public as usize), "새로고침");
        settle(cx, |_| calls(&state, "relations:public") == 2);
        toggle(cx, handle, users);

        settle(cx, |cx| child_count(cx, &view, users) == 4);
    }

    #[gpui_kit::test]
    fn connection_row_menu_has_actions(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        wait_tree(cx, handle, &view);

        menu_named(cx, handle, ("conn-item", 0usize), "새로고침");
        settle(cx, |_| calls(&state, "schemas") == 2);

        menu_named(cx, handle, ("conn-item", 0usize), "편집");
        settle(cx, |cx| exists(cx, handle, "conn-form-save"));
    }

    /// 트리에서 실행하는 것은 데이터 보기(#154)뿐이다. 넣기와 복사는 실행하지 않는다.
    #[gpui_kit::test]
    fn tree_insert_and_copy_never_execute(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected(cx);
        expand_public(cx, handle, &view);
        let orders = tree_node(cx, &view, &["public", "orders"]);

        menu_named(cx, handle, ("tree-node", orders as usize), "이름 넣기");
        menu_named(cx, handle, ("tree-node", orders as usize), "이름 복사");
        folders::pick_submenu(
            cx,
            handle,
            ("tree-node", orders as usize),
            "SQL 넣기",
            "SELECT",
        );
        let_settle(cx);

        assert!(state.executed.lock().unwrap().is_empty());
    }

    // ---- 자동완성의 이름 후보(Task #25 3단계)

    /// 에디터 글을 `text`로 바꾸고 커서를 `cursor`(바이트)에 둔 뒤 에디터에 포커스를 준다.
    fn edit_sql(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        text: &str,
        cursor: usize,
    ) {
        let editor = cx.update(|cx| view.read(cx).editor(cx).clone());
        cx.update_window(handle, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_text(text, cursor, window, cx);
                editor.focus(window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// 에디터에 글자를 친다(영문 키처럼).
    fn type_keys(cx: &mut TestAppContext, handle: AnyWindowHandle, text: &str) {
        cx.update_window(handle, |_, window, cx| window.input(text, cx))
            .unwrap();
        cx.run_until_parked();
    }

    fn put_cursor(cx: &mut TestAppContext, view: &Entity<MainView>, cursor: usize) {
        let editor = cx.update(|cx| view.read(cx).editor(cx).clone());
        editor.update(cx, |editor, cx| editor.set_cursor(cursor, cx));
        cx.run_until_parked();
    }

    fn menu(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
        cx.update(|cx| view.read(cx).editor(cx).read(cx).menu_labels(cx))
    }

    fn has(labels: &[String], label: &str) -> bool {
        labels.iter().any(|shown| shown == label)
    }

    /// 이름 조회를 붙잡은 채 글자를 치고, 키 처리가 끝난 뒤 푼다.
    ///
    /// GPUI Kit은 공급자의 처음 후보를 따로 띄운 작업에서 메뉴에 넣고, 그 작업이 이름이 온 뒤 다시 채운 메뉴보다
    /// 늦게 돌면 처음 후보로 덮어쓴다. 실제 앱은 그 작업이 키를 누를 때 줄을 서고 DB 응답은 나중에 와서 순서가
    /// 지켜진다. 가짜 드라이버는 바로 답하고 GPUI 테스트 실행기는 실행할 작업의 순서를 섞으므로, 응답이 키 처리
    /// 뒤에 오게 고정한다(#26: 바쁜 CI에서 순서가 뒤집혀 실패했다).
    fn type_keys_then_names(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        state: &FakeState,
        text: &str,
    ) {
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        type_keys(cx, handle, text);
        state.release_catalog_calls();
    }

    /// 연결하고 스키마 목록까지 불러온 상태.
    fn connected_with_tree(
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, Entity<MainView>, Arc<FakeState>, Fixture) {
        let (handle, view, state, fixture) = connected(cx);
        wait_tree(cx, handle, &view);
        (handle, view, state, fixture)
    }

    #[gpui_kit::test]
    fn completion_offers_columns_after_connect(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        edit_sql(cx, handle, &view, "SELECT  FROM users", 7);

        type_keys_then_names(cx, handle, &state, "e");

        settle(cx, |cx| has(&menu(cx, &view), "email"));
    }

    #[gpui_kit::test]
    fn late_names_refill_open_menu(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        edit_sql(cx, handle, &view, "SELECT  FROM users", 7);

        type_keys(cx, handle, "n");
        let first = menu(cx, &view);
        assert!(has(&first, "NOT"), "키워드는 바로 보인다: {first:?}");
        assert!(!has(&first, "note"));
        state.release_catalog_calls();

        settle(cx, |cx| has(&menu(cx, &view), "note"));
        assert_eq!(calls(&state, "columns:public.users"), 1);
    }

    /// 기다리던 자리가 실패로 끝나면 메뉴를 다시 채우지 않는다. 다시 채우면 고른 줄이 첫 행으로 돌아간다(#65 25-8).
    ///
    /// 관계 목록과 열을 모두 실패하게 해, 트리가 어디까지 불러 두었든 기다리던 자리가 실패로만 끝나게 한다. 판은 키
    /// 처리가 끝난 뒤(GPUI Kit이 처음 후보를 넣은 뒤) 읽는다. 조회는 그때까지 붙잡아 둔다.
    #[gpui_kit::test]
    fn failed_names_do_not_refill_menu(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.fail_catalog_calls.lock().unwrap().extend([
            "relations:public".to_owned(),
            "columns:public.users".to_owned(),
        ]);
        edit_sql(cx, handle, &view, "SELECT  FROM users", 7);

        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        type_keys(cx, handle, "n");
        let_settle(cx);
        assert!(has(&menu(cx, &view), "NOT"));
        let revision = cx.update(|cx| view.read(cx).editor(cx).read(cx).menu_revision(cx));
        state.release_catalog_calls();

        settle(cx, |_| {
            calls(&state, "relations:public") + calls(&state, "columns:public.users") >= 1
        });
        std::thread::sleep(Duration::from_millis(300));
        let_settle(cx);

        assert!(has(&menu(cx, &view), "NOT"), "메뉴는 그대로 열려 있다");
        assert_eq!(
            cx.update(|cx| view.read(cx).editor(cx).read(cx).menu_revision(cx)),
            revision,
            "실패한 자리로 메뉴를 다시 채우지 않는다"
        );
    }

    /// 다시 연결하면 옛 트리에서 기다리던 자동완성 요청을 버린다. 옛 트리의 늦은 응답이 메뉴를 바꾸지 않고, 새
    /// 트리에 그 요청을 넘기지 않는다(#65 25-11).
    #[gpui_kit::test]
    fn reconnect_drops_waiting_completion(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        edit_sql(cx, handle, &view, "SELECT  FROM users", 7);
        type_keys(cx, handle, "n");
        assert!(!has(&menu(cx, &view), "note"));
        settle(cx, |_| {
            calls(&state, "relations:public") + calls(&state, "columns:public.users") >= 1
        });
        let old = catalog(cx, &view).unwrap().downgrade();

        connect_with(cx, handle, &view, &state, "pw");
        state.release_catalog_calls();
        settle(cx, |cx| loaded_schemas(cx, &view).is_some());
        let before = calls(&state, "columns:public.users");
        std::thread::sleep(Duration::from_millis(500));
        let_settle(cx);

        assert!(old.upgrade().is_none(), "옛 트리 모델은 버려진다");
        assert!(
            !has(&menu(cx, &view), "note"),
            "옛 트리의 응답으로 채우지 않는다"
        );
        assert_eq!(
            calls(&state, "columns:public.users"),
            before,
            "새 트리에 옛 요청을 넘기지 않는다"
        );
    }

    #[gpui_kit::test]
    fn closed_menu_does_not_open_late(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        edit_sql(cx, handle, &view, "SELECT u. FROM users u", 9);

        cx.update_window(handle, |_, window, cx| window.press("ctrl-space", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(menu(cx, &view), [] as [String; 0]);
        std::thread::sleep(LATE_OPEN_LIMIT + Duration::from_millis(50));
        state.release_catalog_calls();

        let public = tree_node(cx, &view, &["public"]);
        settle(cx, |cx| child_count(cx, &view, public) == 3);
        let_settle(cx);
        assert!(
            menu(cx, &view).is_empty(),
            "1초가 지나 온 이름으로 열지 않는다"
        );
        assert_eq!(calls(&state, "columns:public.users"), 0);
    }

    #[gpui_kit::test]
    fn member_menu_opens_when_names_arrive_in_time(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        edit_sql(cx, handle, &view, "SELECT u FROM users u", 8);

        type_keys(cx, handle, ".");
        assert_eq!(menu(cx, &view), [] as [String; 0]);
        state.release_catalog_calls();

        settle(cx, |cx| menu(cx, &view) == ["email", "id", "note"]);
    }

    #[gpui_kit::test]
    fn superseded_request_withdraws_interest(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        *state.catalog_delay.lock().unwrap() = Duration::MAX;
        let sql = "SELECT  FROM users;\n";
        edit_sql(cx, handle, &view, sql, 7);
        type_keys(cx, handle, "e");
        settle(cx, |_| calls(&state, "relations:public") == 1);

        put_cursor(cx, &view, sql.len() + 1);
        // 식 자리의 `x`는 함수 폴더를 찾으려고 같은 스키마를 원한다(#84). 이어 친 `.`(모르는 이름 뒤)은 아무 자리도
        // 원하지 않아 앞 요청의 관심을 거둔다.
        type_keys(cx, handle, "x");
        type_keys(cx, handle, ".");

        settle(cx, |_| state.catalog_cancels.load(Ordering::SeqCst) == 1);
        assert_eq!(calls(&state, "relations:public"), 1);
    }

    #[gpui_kit::test]
    fn tree_view_keeps_load_after_completion_withdraws(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        *state.catalog_delay.lock().unwrap() = Duration::MAX;
        let public = tree_node(cx, &view, &["public"]);
        toggle(cx, handle, public);
        let sql = "SELECT  FROM users;\n";
        edit_sql(cx, handle, &view, sql, 7);
        type_keys(cx, handle, "e");

        put_cursor(cx, &view, sql.len() + 1);
        // 식 자리의 `x`는 함수 폴더를 찾으려고 같은 스키마를 원한다(#84). 이어 친 `.`(모르는 이름 뒤)은 아무 자리도
        // 원하지 않아 앞 요청의 관심을 거둔다.
        type_keys(cx, handle, "x");
        type_keys(cx, handle, ".");

        let_settle(cx);
        // 트리가 펼친 자리는 자동완성이 관심을 거둬도 계속 불러온다(취소되지 않고 불러오는 중이다). 늦게 끝나는
        // 때를 기다리면 자동완성이 그사이 다음 자리(열)를 요청했다 거두는 정상 취소가 섞이므로, 끝나지 않게 둔다.
        assert_eq!(state.catalog_cancels.load(Ordering::SeqCst), 0);
        let model = catalog(cx, &view).unwrap();
        let loading = cx.update(|cx| {
            matches!(
                model.read(cx).tree().state(Parent::Node(NodeId(public))),
                LoadState::Loading(_)
            )
        });
        assert!(loading, "트리의 불러오기가 이어져야 한다");
    }

    #[gpui_kit::test]
    fn keywords_only_when_catalog_unavailable(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = open_main_view(cx);
        state.refuse_catalog.store(true, Ordering::SeqCst);
        connect_with(cx, handle, &view, &state, "pw");
        settle(cx, |cx| tree_unavailable(cx, &view).is_some());
        let sql = "SELECT * FROM ";
        edit_sql(cx, handle, &view, sql, sql.len());

        type_keys(cx, handle, "u");

        let shown = menu(cx, &view);
        assert!(has(&shown, "UNION"), "{shown:?}");
        assert!(!has(&shown, "users"));
    }

    #[gpui_kit::test]
    fn disconnect_falls_back_to_keywords(cx: &mut TestAppContext) {
        let (handle, view, _state, _fx) = connected_with_tree(cx);
        select(cx, handle, 0);
        click(cx, handle, "conn-delete");
        settle(cx, |cx| exists(cx, handle, "conn-delete-confirm"));
        click(cx, handle, "conn-delete-confirm");
        wait_saved(cx, &view);
        let sql = "SELECT * FROM ";
        edit_sql(cx, handle, &view, sql, sql.len());

        type_keys(cx, handle, "u");

        let shown = menu(cx, &view);
        assert!(has(&shown, "UNION"), "{shown:?}");
        assert!(!has(&shown, "users"));
    }

    #[gpui_kit::test]
    fn reconnect_switches_catalog(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        let mut catalog = FakeCatalog::default();
        catalog.set_relations("public", &[("zeta", dadb_core::RelationKind::Table)]);
        set_catalog(&state, catalog);

        connect_with(cx, handle, &view, &state, "pw");
        wait_tree(cx, handle, &view);
        let sql = "SELECT * FROM ";
        edit_sql(cx, handle, &view, sql, sql.len());
        type_keys_then_names(cx, handle, &state, "z");

        settle(cx, |cx| has(&menu(cx, &view), "zeta"));
    }

    // ---- 최종 검토에서 찾은 것(Task #25)

    /// 실제 시간으로 `limit` 동안 GPUI 작업을 돌린다. 늦은 응답이 오고도 남을 만큼 기다린 뒤 상태를 볼 때 쓴다.
    fn run_for(cx: &mut TestAppContext, limit: Duration) {
        let start = Instant::now();
        while start.elapsed() < limit {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn typing_on_while_loading_keeps_the_load(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        edit_sql(cx, handle, &view, "SELECT  FROM users", 7);
        type_keys(cx, handle, "e");
        settle(cx, |_| calls(&state, "relations:public") == 1);

        type_keys(cx, handle, "m");
        type_keys(cx, handle, "a");
        state.release_catalog_calls();

        settle(cx, |cx| has(&menu(cx, &view), "email"));
        assert_eq!(state.catalog_cancels.load(Ordering::SeqCst), 0);
        assert_eq!(calls(&state, "relations:public"), 1);
    }

    /// 이름이 다음 키 바로 앞에 와도 메뉴에 남는다(#114). GPUI Kit은 처음 후보를 따로 띄운 작업에서 메뉴에 넣으므로, 그
    /// 작업이 이미 다시 채운 메뉴를 이름이 없는 처음 후보로 덮어쓰면 안 된다.
    #[gpui_kit::test]
    fn names_just_before_key_stay_in_menu(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        // 열은 관계 목록 다음에 불러오므로 붙잡기로는 열만 늦출 수 없다. PC가 바빠 이름이 더 일찍 오면 이 순서를 만들지
        // 못할 뿐, 잘못 실패하지는 않는다.
        *state.catalog_delay.lock().unwrap() = Duration::from_millis(50);
        edit_sql(cx, handle, &view, "SELECT  FROM users", 7);
        type_keys(cx, handle, "e");
        settle(cx, |_| calls(&state, "columns:public.users") == 1);
        // GPUI 작업을 돌리지 않고 기다린다. 열 이름이 도착해 다음 키보다 먼저 줄을 선다.
        std::thread::sleep(Duration::from_millis(300));

        type_keys(cx, handle, "m");

        settle(cx, |cx| has(&menu(cx, &view), "email"));
    }

    #[gpui_kit::test]
    fn escape_during_load_keeps_menu_closed(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        edit_sql(cx, handle, &view, "SELECT  FROM users", 7);
        type_keys(cx, handle, "n");
        assert_ne!(menu(cx, &view), [] as [String; 0]);

        cx.update_window(handle, |_, window, cx| window.press("escape", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(menu(cx, &view), [] as [String; 0]);

        state.release_catalog_calls();
        run_for(cx, Duration::from_millis(900));
        assert!(
            menu(cx, &view).is_empty(),
            "닫은 메뉴는 이름이 와도 다시 열지 않는다"
        );
    }

    #[gpui_kit::test]
    fn ctrl_enter_during_load_keeps_menu_closed(cx: &mut TestAppContext) {
        let (handle, view, state, _fx) = connected_with_tree(cx);
        state.hold_catalog_calls.store(true, Ordering::SeqCst);
        edit_sql(cx, handle, &view, "SELECT u. FROM users u", 9);
        cx.update_window(handle, |_, window, cx| window.press("ctrl-space", cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(menu(cx, &view), [] as [String; 0]);

        cx.update_window(handle, |_, window, cx| window.press("ctrl-enter", cx))
            .unwrap();

        state.release_catalog_calls();
        run_for(cx, Duration::from_millis(900));
        assert!(
            menu(cx, &view).is_empty(),
            "실행한 뒤 늦게 온 이름으로 메뉴를 열지 않는다"
        );
    }

    /// 이름과 모양이 다른 가짜 드라이버 셋: 네트워크 둘(기본값이 다르다)과 파일 하나.
    fn three_drivers() -> Vec<FakeDriver> {
        vec![
            FakeDriver::with_form(
                "fake",
                "가짜 PG",
                TargetForm::Network(NetworkDefaults {
                    port: 5432,
                    user: "postgres",
                    database: "postgres",
                    logins: LoginMethod::PASSWORD_ONLY,
                    host: HostForm::Address,
                    client_cert: dadb_core::ClientCertSupport::Unsupported,
                }),
            ),
            FakeDriver::with_form(
                "fake-my",
                "가짜 MySQL",
                TargetForm::Network(NetworkDefaults {
                    port: 3306,
                    user: "root",
                    database: "",
                    logins: LoginMethod::PASSWORD_ONLY,
                    host: HostForm::Address,
                    client_cert: dadb_core::ClientCertSupport::Unsupported,
                }),
            ),
            FakeDriver::with_form("fake-file", "가짜 파일", TargetForm::File),
        ]
    }

    fn open_three(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fixture = Fixture::new();
        let (handle, view) = open_with_drivers(cx, &fixture, Probes::default(), three_drivers());
        (handle, view, fixture)
    }

    fn set_driver(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        form: &Entity<ConnectionForm>,
        index: usize,
    ) {
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |form, cx| form.set_driver(index, window, cx));
        })
        .unwrap();
    }

    fn field_text(
        cx: &mut TestAppContext,
        form: &Entity<ConnectionForm>,
        field: FormField,
    ) -> String {
        cx.update(|cx| form.read(cx).field_text(field, cx))
    }

    fn defaults_shown(cx: &mut TestAppContext, form: &Entity<ConnectionForm>) -> [String; 3] {
        [FormField::Port, FormField::User, FormField::Database].map(|f| field_text(cx, form, f))
    }

    #[gpui_kit::test]
    fn driver_select_lists_drivers_in_order(cx: &mut TestAppContext) {
        let (handle, view, _fx) = open_three(cx);
        wait_ready(cx, &view);

        let form = open_form(cx, handle, &view, "conn-new");

        assert!(exists(cx, handle, "conn-form-driver"));
        assert!(!exists(cx, handle, "conn-form-driver-fixed"));
        let (names, selected) = cx.update(|cx| {
            let form = form.read(cx);
            (form.driver_names(), form.selected_driver(cx))
        });
        assert_eq!(names, ["가짜 PG", "가짜 MySQL", "가짜 파일"]);
        assert_eq!(selected.as_deref(), Some("가짜 PG"));
        assert_eq!(defaults_shown(cx, &form), ["5432", "postgres", "postgres"]);
    }

    #[gpui_kit::test]
    fn changing_driver_updates_untouched_defaults(cx: &mut TestAppContext) {
        let (handle, view, _fx) = open_three(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");

        set_driver(cx, handle, &form, 1);
        assert_eq!(defaults_shown(cx, &form), ["3306", "root", ""]);

        // 사용자가 고친 칸은 그대로 두고, 앞 드라이버의 기본값 그대로인 칸만 바꾼다.
        fill(cx, handle, &form, &[(FormField::Port, "6000")]);
        set_driver(cx, handle, &form, 0);
        assert_eq!(defaults_shown(cx, &form), ["6000", "postgres", "postgres"]);
    }

    #[gpui_kit::test]
    fn file_driver_shows_path_field(cx: &mut TestAppContext) {
        let (handle, view, _fx) = open_three(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");

        set_driver(cx, handle, &form, 2);

        assert!(exists(cx, handle, "conn-form-path"));
        assert!(exists(cx, handle, "conn-form-browse"));
        for network_only in ["conn-form-host", "conn-form-tls", "conn-form-password"] {
            assert!(!exists(cx, handle, network_only), "{network_only}");
        }
        set_driver(cx, handle, &form, 0);
        assert!(exists(cx, handle, "conn-form-host"));
        assert!(!exists(cx, handle, "conn-form-path"));
    }

    #[gpui_kit::test]
    fn empty_path_is_refused(cx: &mut TestAppContext) {
        let (handle, view, _fx) = open_three(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        set_driver(cx, handle, &form, 2);
        fill(cx, handle, &form, &[(FormField::Name, "로컬 파일")]);

        click(cx, handle, "conn-form-save");
        settle(cx, |cx| exists(cx, handle, "conn-form-error"));

        assert_eq!(
            shown(cx, handle, "conn-form-error").as_deref(),
            Some("파일 경로를 입력하세요")
        );
        assert_eq!(profiles(cx, &view), [] as [ConnectionProfile; 0]);
    }

    #[gpui_kit::test]
    fn file_connection_does_not_ask_password(cx: &mut TestAppContext) {
        let (handle, view, fx) = open_three(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        set_driver(cx, handle, &form, 2);
        fill(
            cx,
            handle,
            &form,
            &[
                (FormField::Name, "로컬 파일"),
                (FormField::Path, r"C:\data\app.db"),
            ],
        );
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        let saved = profiles(cx, &view);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].driver, "fake-file");
        assert_eq!(
            saved[0].target,
            ProfileTarget::File {
                path: r"C:\data\app.db".into()
            }
        );
        assert_eq!(fx.password(saved[0].id), None);
        assert!(fx.file().contains("path = "), "{}", fx.file());

        select(cx, handle, 0);
        click(cx, handle, "conn-connect");
        settle(cx, |cx| {
            matches!(
                connection_status(cx, &view),
                ConnectionStatus::Connected { .. }
            )
        });

        let status = connection_status(cx, &view);
        assert!(
            matches!(
                status,
                ConnectionStatus::Connected {
                    transport: Transport::Local,
                    ..
                }
            ),
            "{status:?}"
        );
        assert_eq!(status_text(&status), "연결됨: 로컬 파일");
        assert!(cx.update(|cx| view.read(cx).prompt.is_none()));
    }

    #[gpui_kit::test]
    fn edit_shows_fixed_driver(cx: &mut TestAppContext) {
        let (handle, view, _fx) = open_three(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        set_driver(cx, handle, &form, 1);
        fill(
            cx,
            handle,
            &form,
            &[(FormField::Name, "마이"), (FormField::Password, "pw")],
        );
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        select(cx, handle, 0);
        let form = open_form(cx, handle, &view, "conn-edit");

        assert!(!exists(cx, handle, "conn-form-driver"));
        assert_eq!(
            shown(cx, handle, "conn-form-driver-fixed").as_deref(),
            Some("가짜 MySQL")
        );
        fill(cx, handle, &form, &[(FormField::Name, "마이 2")]);
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);
        let saved = profiles(cx, &view);
        assert_eq!(
            (saved[0].name.as_str(), saved[0].driver.as_str()),
            ("마이 2", "fake-my")
        );
    }

    /// 손으로 고친 연결 목록: 네트워크 드라이버를 가리키는 파일 항목은 연결하지 못하고 이유가 보인다.
    #[gpui_kit::test]
    fn mismatched_target_cannot_connect(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fixture = Fixture::new();
        let text = concat!(
            "version = 4\n\n[[connections]]\nid = \"5\"\nname = \"엉킨 연결\"\n",
            "driver = \"fake\"\npath = 'C:\\data\\app.db'\naccess = \"read-write\"\ntag = \"none\"\n",
        );
        std::fs::write(fixture.dir.path().join(CONNECTIONS_FILE), text).unwrap();
        let (handle, view) = open_with_drivers(cx, &fixture, Probes::default(), three_drivers());
        wait_ready(cx, &view);

        select(cx, handle, 0);

        assert!(disabled(cx, handle, "conn-connect"));
        assert_eq!(
            shown(cx, handle, ("conn-target", 0usize)).as_deref(),
            Some("연결 설정이 드라이버와 맞지 않습니다: fake")
        );
    }

    #[gpui_kit::test]
    fn row_shows_driver_name(cx: &mut TestAppContext) {
        let (handle, view, _fx) = open_three(cx);
        wait_ready(cx, &view);
        let form = open_form(cx, handle, &view, "conn-new");
        fill(
            cx,
            handle,
            &form,
            &[(FormField::Name, "로컬"), (FormField::Password, "pw")],
        );
        click(cx, handle, "conn-form-save");
        wait_saved(cx, &view);

        assert_eq!(
            shown(cx, handle, ("conn-target", 0usize)).as_deref(),
            Some("가짜 PG · postgres@localhost:5432/postgres")
        );
    }

    /// 지금 테마의 모드와 에디터 강조 테마의 모드.
    fn theme_modes(cx: &mut TestAppContext) -> (ThemeMode, ThemeMode) {
        cx.update(|cx| {
            let theme = cx.theme();
            (theme.mode, theme.highlight_theme.appearance)
        })
    }

    /// 위험 단추의 글자색을 이미 고쳤는지(다시 고쳐도 그대로다).
    fn danger_button_is_fixed(cx: &mut TestAppContext) -> bool {
        cx.update(|cx| {
            let shown = cx.theme().button_danger_foreground;
            fix_danger_button(cx);
            cx.theme().button_danger_foreground == shown
        })
    }

    fn follow(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        view: &Entity<MainView>,
        appearance: WindowAppearance,
    ) {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.follow_appearance(appearance, window, cx);
            });
        })
        .unwrap();
    }

    /// 창을 열고, `MainView::new`가 끝난 바로 그때(첫 프레임 전)의 테마 모드를 돌려준다. GPUI `open_window`는
    /// 루트 뷰를 만든 뒤 모양 관찰자를 한 번 부르는데, 그것은 첫 그리기 뒤라서 창을 연 뒤의 테마만 보면
    /// 첫 프레임의 테마를 알 수 없다.
    fn theme_when_built(cx: &mut TestAppContext, fixture: &Fixture, probes: Probes) -> ThemeMode {
        let storage = Storage {
            config_dir: Some(fixture.dir.path().to_owned()),
            keychain: Arc::clone(&fixture.keychain),
            tunnels: Arc::clone(&fixture.tunnels) as Arc<dyn TunnelOpener>,
            home: Some(fixture.home()),
            dbeaver: DbeaverDir::Given(fixture.dbeaver()),
            layout: dadb_config::read_layout(fixture.dir.path()),
            theme: dadb_config::read_settings(fixture.dir.path())
                .settings
                .display
                .theme,
        };
        let driver: Arc<dyn Driver> = Arc::new(FakeDriver::default());
        let mut built = None;
        open_window(cx, |window, cx| {
            let view = cx.new(|cx| MainView::new(window, cx, probes, vec![driver], storage));
            built = Some(cx.theme().mode);
            view
        });
        built.unwrap()
    }

    #[gpui_kit::test]
    fn fixed_dark_theme_applies_before_first_frame(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let probes = Probes {
            theme: Some(ThemeMode::Dark),
            ..Probes::default()
        };

        assert_eq!(theme_when_built(cx, &fx, probes), ThemeMode::Dark);
        assert_eq!(theme_modes(cx), (ThemeMode::Dark, ThemeMode::Dark));
    }

    #[gpui_kit::test]
    fn window_appearance_decides_theme_before_first_frame(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        // 앞의 테마가 어둡게여도, 고정하지 않았으면 창의 모양(테스트 창은 밝게)을 따른다.
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        let fx = Fixture::new();

        assert_eq!(
            theme_when_built(cx, &fx, Probes::default()),
            ThemeMode::Light
        );
        assert_eq!(theme_modes(cx), (ThemeMode::Light, ThemeMode::Light));
    }

    #[gpui_kit::test]
    fn theme_follows_appearance_change(cx: &mut TestAppContext) {
        let (handle, view, _, _fx) = open_main_view(cx);
        // 테스트 창의 모양은 밝게다.
        assert_eq!(theme_modes(cx), (ThemeMode::Light, ThemeMode::Light));
        assert!(danger_button_is_fixed(cx));

        follow(cx, handle, &view, WindowAppearance::Dark);
        render(cx, handle);
        assert_eq!(theme_modes(cx), (ThemeMode::Dark, ThemeMode::Dark));
        assert!(danger_button_is_fixed(cx));

        follow(cx, handle, &view, WindowAppearance::VibrantLight);
        render(cx, handle);
        assert_eq!(theme_modes(cx), (ThemeMode::Light, ThemeMode::Light));
        assert!(danger_button_is_fixed(cx));
    }

    #[gpui_kit::test]
    fn fixed_theme_ignores_appearance_change(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fx = Fixture::new();
        let probes = Probes {
            theme: Some(ThemeMode::Light),
            ..Probes::default()
        };
        let (handle, view, _) = open_with(cx, &fx, probes);

        follow(cx, handle, &view, WindowAppearance::Dark);

        assert_eq!(theme_modes(cx), (ThemeMode::Light, ThemeMode::Light));
    }
}
