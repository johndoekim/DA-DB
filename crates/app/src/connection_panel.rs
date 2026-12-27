//! 창 왼쪽의 연결 패널: 연결 폴더(#73)와 저장된 연결 목록, 새 연결·편집·삭제·연결·끊기 버튼, 열린 연결마다의
//! 스키마 트리, 고른 에디터 탭이 쓰는 연결의 상태.
//!
//! 패널은 무엇을 할지 [`PanelEvent`]로 알리기만 하고, 대화상자와 연결은 `MainView`가 한다.
//! 화면에 보이는 문자열(이름, 연결 대상, 상태, 에러)에는 비밀번호가 들어가지 않는다.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use dadb_config::{
    ConnectionId, ConnectionList, ConnectionProfile, ConnectionTag, FolderId, FolderItem,
    MoveTarget, ProfileTarget, TargetState,
};
use dadb_core::{
    AccessMode, AuthFailure, BackupScope, BackupUnit, ClientCertRefusal, ClientKeyProblem,
    CommitMode, ConnectError, DesignFeature, MaintenanceTarget, ObjectDetail, ObjectGroup,
    ObjectInfo, RelationKind, RelationTarget, SessionTools, SqlDialect, StatementKind, Text,
    TlsFailure, TlsMode, TransactionStatus, Transport, can_drop, display_label, plural,
    preview_select, qualified_name, quote_identifier, scoped_name, supports, table_select, tr,
    tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, ElementId, Entity,
    EventEmitter, FocusHandle, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    ListAlignment, ListState, ParentElement as _, Pixels, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window, div, list, px, relative,
};

use crate::backup_dialog::Purpose;
use crate::catalog_model::{CatalogModel, CatalogStatus};
use crate::catalog_session::InspectTarget;
use crate::catalog_tree::{CatalogTree, LoadState, Naming, NodeId, NodeKind, Parent};
use crate::compare_view::CompareRequest;
use crate::connection_store::{ConnectionStore, StoreState};
use crate::diagram_view::DiagramRequest;
use crate::driver_choice::{DriverChoice, DriverMatch, match_driver, row_target_text};
#[cfg(test)]
use crate::folder_dialog::FolderForm;
use crate::folder_dialog::{
    FolderRequest, TOP_PLACE, folder_delete_text, open_folder_delete_confirm, open_folder_dialog,
};
use crate::language::width_by_language;
use crate::live::{DatabaseKey, LiveKey};
use crate::maintenance_dialog::MaintenanceRequest;
use crate::object_dialog::{AlterTarget, ObjectRequest, ObjectWork};
use crate::object_panel::{InspectRequest, ObjectTab, relation_title};
use crate::panel_rows::{
    Fold, FolderFold, FolderSlot, Layout, LiveRow, LiveTree, Nav, NavKey, PanelRow, SearchQuery,
    Spot, TreeKey, changed_span, column_detail_text, group_item_text, group_text, navigate,
    navigate_found, object_detail_text, panel_rows, relation_kind_text, search_rows,
};
use crate::query_state::COPY_TO_LABEL;
use crate::server_search::data::DataStart;
use crate::single_line::single_line_input;
use crate::table_dialog::DesignRequest;
use crate::theme::danger_text;
use crate::tunnel::{ConnectPath, ssh_failure_text};

/// 연결된 항목의 읽기 전용이나 운영 표시를 바꿨는데 아직 다시 연결하지 않았다는 안내.
const RECONNECT_HINT: Text = Text::new(
    "다시 연결하면 반영됩니다",
    "Takes effect after you reconnect",
);
/// 패널의 처음 너비. 열 타입이 보이게 #18의 240px보다 넓다. 경계를 끌어 바꾸고, 바꾼 너비는 화면 배치 파일에 남는다.
pub const PANEL_DEFAULT_WIDTH: Pixels = px(300.);
/// 패널을 끌어 줄일 수 있는 가장 작은 너비. 머리글의 이름과 단추가 다 보이는 너비라 언어마다 다르다(#152).
pub fn panel_min_width() -> Pixels {
    width_by_language(200., 240.)
}
/// 패널을 끌어 늘릴 수 있는 가장 큰 너비.
pub const PANEL_MAX_WIDTH: Pixels = px(640.);
/// 목록 키를 묶는 문맥.
const KEY_CONTEXT: &str = "ConnectionPanel";
/// 연결 패널 접기 단축키와 그 화면 문구(#85). 다른 편집기의 옆 막대 키와 같다. 창 전체 문맥에 묶는다(`MainView`).
#[cfg(target_os = "macos")]
pub const PANEL_KEY: (&str, &str) = ("cmd-b", "Cmd+B");
#[cfg(not(target_os = "macos"))]
pub const PANEL_KEY: (&str, &str) = ("ctrl-b", "Ctrl+B");
#[cfg(target_os = "macos")]
const COLLAPSE_TOOLTIP: Text = Text::new(
    "연결 패널 접기 (Cmd+B)",
    "Collapse connection panel (Cmd+B)",
);
#[cfg(not(target_os = "macos"))]
const COLLAPSE_TOOLTIP: Text = Text::new(
    "연결 패널 접기 (Ctrl+B)",
    "Collapse connection panel (Ctrl+B)",
);
/// 접기 단추의 접근성 이름. 아이콘만 있는 단추라 따로 준다.
const COLLAPSE_LABEL: Text = Text::new("연결 패널 접기", "Collapse connection panel");
/// 목록의 접근성 이름.
const LIST_LABEL: Text = Text::new("연결과 스키마", "Connections and schemas");
const LOADING_TEXT: Text = Text::new("불러오는 중…", "Loading…");
const EMPTY_TEXT: Text = Text::new("(비어 있음)", "(empty)");
/// 측정 모드 연결 행의 이름.
const PROBE_NAME: Text = Text::new("측정 연결", "Measurement");
/// 트리 이름을 그릴 때의 최대 글자 묶음 수. PostgreSQL 이름은 63바이트까지라 넉넉하다.
const NAME_CHARS: usize = 128;
/// 트리 깊이 하나의 들여쓰기.
const INDENT: Pixels = px(12.);
/// 펼침 화살표 칸의 너비. 펼칠 수 없는 행도 이만큼 비워 이름을 맞춘다.
const TOGGLE_WIDTH: Pixels = px(12.);
/// 가상 목록이 보이는 곳 위아래로 더 그리는 높이.
const LIST_OVERDRAW: Pixels = px(200.);
/// 아직 재지 않은 행의 높이 힌트. 트리 행 한 줄의 높이에 가깝다. 그린 행은 실제 높이로 바뀐다.
const ROW_HEIGHT_HINT: Pixels = px(24.);
/// 관계의 데이터를 새 탭에 여는 항목(#154). 두 번 누르기, Enter와 같다.
const MENU_OPEN_DATA: Text = Text::new("데이터 보기", "View data");
const MENU_COPY_NAME: Text = Text::new("이름 복사", "Copy name");
const MENU_INSERT_NAME: Text = Text::new("이름 넣기", "Insert name");
/// 문장을 고르는 하위 메뉴(#164).
const MENU_INSERT_SQL: Text = Text::new("SQL 넣기", "Insert SQL");
pub const MENU_MAINTENANCE: Text = Text::new("유지보수", "Maintenance");
/// 테이블에 CSV 파일을 가져온다(#169).
const MENU_IMPORT_CSV: Text = Text::new("CSV 가져오기…", "Import CSV…");
/// DB의 도구로 백업하고 복원한다(#171).
const MENU_BACKUP: Text = Text::new("백업…", "Back up…");
const MENU_RESTORE: Text = Text::new("복원…", "Restore…");
const MENU_REFRESH: Text = Text::new("새로고침", "Refresh");
const MENU_INFO: Text = Text::new("정보 보기", "Show info");
const MENU_DDL: Text = Text::new("DDL 보기", "Show DDL");
/// 서버 전체에서 찾는 창(#168).
pub const MENU_FIND: Text = Text::new("서버에서 찾기…", "Find on server…");
/// 스키마나 테이블의 데이터에서 값을 찾는 창(#168).
pub const MENU_FIND_DATA: Text = Text::new("데이터 찾기…", "Find data…");
const MENU_CONNECT: Text = Text::new("연결", "Connect");
/// 같은 서버의 다른 DB를 담은 트리 폴더(#161).
const DATABASES_TEXT: Text = Text::new("다른 데이터베이스", "Other databases");
/// 고른 탭이 이미 쓰는 연결에서 `연결` 자리에 두는 이름. 누르면 다시 연결한다.
const MENU_RECONNECT: Text = Text::new("다시 연결", "Reconnect");
const MENU_EDIT: Text = Text::new("편집", "Edit");
const MENU_DUPLICATE: Text = Text::new("복제", "Duplicate");
const MENU_DELETE: Text = Text::new("삭제", "Delete");
const MENU_DISCONNECT: Text = Text::new("끊기", "Disconnect");
const MENU_NEW_FOLDER: Text = Text::new("새 폴더…", "New folder…");
const MENU_RENAME_FOLDER: Text = Text::new("이름 바꾸기…", "Rename…");
/// 스키마나 테이블의 ER 다이어그램(#173).
pub const MENU_DIAGRAM: Text = Text::new("다이어그램 보기", "View diagram");
/// 서버의 세션과 락(#175).
pub const MENU_SESSIONS: Text = Text::new("세션과 락", "Sessions and locks");
/// 서버 상태의 그래프(#176).
pub const MENU_STATUS: Text = Text::new("서버 상태", "Server status");
/// 스키마와 테이블, 뷰의 구조 비교(#174).
pub const MENU_COMPARE: Text = Text::new("구조 비교…", "Compare structure…");
/// 테이블을 만드는 창(#172).
pub const MENU_CREATE_TABLE: Text = Text::new("테이블 만들기…", "Create table…");
/// 테이블의 구조를 바꾸는 창(#172).
pub const MENU_CHANGE_TABLE: Text = Text::new("구조 바꾸기…", "Change structure…");
/// 테이블이나 뷰의 이름을 바꾸는 창(#172).
pub const MENU_RENAME_OBJECT: Text = Text::new("이름 바꾸기…", "Rename…");
/// 객체를 지우는 창(#172).
pub const MENU_DROP_OBJECT: Text = Text::new("삭제…", "Delete…");
const MENU_MOVE: Text = Text::new("폴더로 옮기기", "Move to folder");
/// 머리글 `⋯` 메뉴의 DBeaver 가져오기(#74).
pub const MENU_IMPORT: Text = Text::new("DBeaver에서 가져오기…", "Import from DBeaver…");
/// 옮길 곳에 같은 이름의 폴더가 있어 고를 수 없는 항목에 붙이는 글.
const MOVE_NAME_TAKEN: Text = Text::new("같은 이름이 있습니다", "name already in use");
/// 이름 찾기 칸의 자리표시 글과 접근성 이름(#85).
const SEARCH_LABEL: Text = Text::new("이름 찾기", "Find by name");
/// 찾기 결과가 없을 때 목록 자리에 보이는 글(#85).
pub const NO_MATCH_TEXT: Text = Text::new(
    "이름이 맞는 항목이 없습니다. 펼친 적 없는 노드는 찾지 않습니다",
    "No names match. Nodes that were never expanded are not searched",
);
/// 찾기 칸을 감싼 키 문맥.
const SEARCH_CONTEXT: &str = "ConnectionSearch";
/// 찾기 칸 안에서만 쓰는 키의 문맥. 입력란의 같은 키보다 먼저 맞는다.
const SEARCH_KEYS: &str = "ConnectionSearch > Input";

gpui_kit::actions!(
    connection_panel,
    [
        SelectPrevious,
        SelectNext,
        SelectFirst,
        SelectLast,
        ExpandRow,
        CollapseRow,
        ActivateRow,
        InspectRow,
        InsertRowName,
        FocusFound
    ]
);

/// 연결 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting {
        name: String,
    },
    /// `name`, `access`, `tag`는 연결할 때의 값이다(연결한 뒤 편집해도 다시 연결하기 전까지 그대로다).
    /// `transport`는 연결이 실제로 암호화됐는지, `path`는 터널을 거치는지, `transaction`은 마지막으로 본
    /// 트랜잭션 상태, `commit`은 지금 커밋 방식이다(연결한 뒤 바꿀 수 있다, #63).
    Connected {
        name: String,
        transport: Transport,
        access: AccessMode,
        tag: ConnectionTag,
        path: ConnectPath,
        transaction: TransactionStatus,
        commit: CommitMode,
    },
    Failed {
        message: String,
    },
}

/// 패널이 `MainView`에 알리는 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelEvent {
    /// 새 연결. 만들 폴더(고른 행의 폴더, #73)를 든다.
    New(Option<FolderId>),
    Edit(ConnectionId),
    /// 연결을 복제한다(#85).
    Duplicate(ConnectionId),
    Delete(ConnectionId),
    /// 저장된 연결이나 그 서버의 다른 DB(#161)로 연결한다.
    Connect(LiveKey),
    /// 열린 연결을 끊는다(그 연결을 쓰던 탭은 연결이 없어진다). 저장된 연결이면 거기서 연 다른 DB도 끊는다.
    Disconnect(LiveKey),
    /// 관계의 데이터를 새 편집 탭에 연다(#154). `name`은 탭 이름으로 쓸 관계 이름, `sql`은 모든 행을 읽는 문장이다.
    OpenData {
        live: LiveKey,
        name: String,
        sql: String,
    },
    /// 트리에서 고른 이름(따옴표를 붙인 글자)을 에디터 커서 자리에 넣는다.
    InsertName(String),
    /// 미리 보기 `SELECT` 문장을 에디터의 커서가 있는 문장 뒤에 넣는다. `dialect`는 그 트리 연결의 방언이다.
    InsertSelect {
        sql: String,
        dialect: SqlDialect,
    },
    /// 테이블 문장의 틀을 에디터의 커서가 있는 문장 뒤에 넣는다(#164).
    InsertTemplate(TemplateRequest),
    /// 테이블에 CSV 파일을 가져온다(#169).
    ImportCsv(TableRequest),
    /// 테이블이나 뷰를 다른 연결의 테이블에 복사한다(#170).
    CopyTo(TableRequest),
    /// 백업하거나 복원한다(#171).
    Backup(BackupRequest),
    /// 객체의 이름을 바꾸거나 지운다(#172).
    AlterObject(ObjectRequest),
    /// 유지보수 작업의 확인 창을 연다(#177).
    Maintain(MaintenanceRequest),
    /// 테이블을 만들거나 구조를 바꾼다(#172).
    DesignTable(DesignRequest),
    /// 스키마나 테이블의 ER 다이어그램을 연다(#173).
    Diagram(DiagramRequest),
    /// 스키마나 관계의 구조를 다른 것과 비교한다(#174).
    Compare(CompareRequest),
    /// 서버의 세션과 락을 연다(#175).
    Sessions(LiveKey),
    /// 서버 상태의 그래프를 연다(#176).
    ServerStatus(LiveKey),
    /// 관계나 객체를 객체 패널에 연다(#69).
    Inspect(InspectRequest),
    /// 이 연결의 서버에서 찾는 창을 연다(#168).
    FindOnServer(LiveKey),
    /// 스키마나 테이블의 데이터에서 값을 찾는 창을 연다(#168).
    FindData {
        live: LiveKey,
        start: DataStart,
    },
    /// DBeaver 연결 가져오기 대화상자를 연다(#74).
    Import,
    /// 패널을 접는다(#85).
    Collapse,
    /// 접은 폴더([`ConnectionPanel::collapsed_folders`])가 바뀌었다(#123).
    FoldersChanged,
}

/// 틀을 만들 문장과 테이블.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateRequest {
    pub live: LiveKey,
    pub kind: StatementKind,
    pub schema: Arc<str>,
    pub relation: Arc<str>,
}

/// 행을 옮길 테이블이나 뷰(CSV 가져오기 #169, 다른 연결로 복사 #170).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRequest {
    pub live: LiveKey,
    pub schema: Arc<str>,
    pub relation: Arc<str>,
}

/// 백업할 것이나 복원할 곳(#171).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupRequest {
    pub live: LiveKey,
    pub purpose: Purpose,
    pub scope: BackupScope,
}

/// 연결 에러를 화면에 보일 문장으로 바꾼다.
pub fn connect_error_text(err: &ConnectError) -> String {
    match err {
        ConnectError::Unreachable(source) => tr_format!(
            "서버에 연결하지 못했습니다: {source}",
            "Could not connect to the server: {source}"
        ),
        ConnectError::Rejected(server) => server.to_string(),
        ConnectError::Tls(failure) => tls_failure_text(failure),
        ConnectError::Auth(AuthFailure::UnsupportedMethod { supported }) => tr_format!(
            "서버가 요구한 인증 방식을 지원하지 않습니다. 지원하는 방식: {}. 서버의 인증 설정을 \
             바꾸세요",
            "The server requires an authentication method that is not supported. Supported \
             methods: {}. Change the authentication settings on the server",
            supported.join(", ")
        ),
        ConnectError::Auth(AuthFailure::Other(source)) => {
            tr_format!(
                "인증 중에 오류가 났습니다: {source}",
                "Authentication failed with an error: {source}"
            )
        }
        ConnectError::Ssh(failure) => ssh_failure_text(failure),
        ConnectError::ReadOnlyNotApplied => tr!(
            "읽기 전용으로 설정하지 못했습니다. 연결 풀러나 프록시를 거친다면 세션 \
             설정(PostgreSQL은 시작 매개변수 options)을 넘기도록 설정하세요",
            "Could not make the connection read-only. If you connect through a pooler or proxy, \
             configure it to pass session settings (the startup parameter options in PostgreSQL)"
        )
        .to_owned(),
        ConnectError::UnsupportedTarget => tr!(
            "연결 설정이 드라이버와 맞지 않습니다. 연결을 새로 만드세요",
            "The connection settings do not match the driver. Create the connection again"
        )
        .to_owned(),
    }
}

/// TLS 실패를 사용자가 할 일과 함께 보일 문장으로 바꾼다.
fn tls_failure_text(failure: &TlsFailure) -> String {
    match failure {
        TlsFailure::ServerRefused => tr!(
            "서버가 TLS를 지원하지 않습니다. 서버에서 TLS를 켜거나 TLS 모드를 \
                 \"가능하면\"으로 바꾸세요",
            "The server does not support TLS. Turn on TLS on the server, or change the TLS \
                 mode to \"Prefer\""
        )
        .to_owned(),
        TlsFailure::UnknownIssuer => tr!(
            "서버 인증서를 발급한 기관을 신뢰할 수 없습니다. 서버의 CA 파일을 지정하거나, \
             암호화만 하려면 TLS 모드를 \"필수\"로 바꾸세요",
            "The authority that issued the server certificate is not trusted. Choose the CA file \
             of the server, or change the TLS mode to \"Require\" if you only need encryption"
        )
        .to_owned(),
        TlsFailure::NameMismatch { host, presented } => {
            let names = if presented.is_empty() {
                String::new()
            } else {
                tr_format!(
                    " 인증서에 적힌 이름: {}.",
                    " Names in the certificate: {}.",
                    presented.join(", ")
                )
            };
            tr_format!(
                "서버 인증서가 이 호스트({host})의 것이 아닙니다.{names} {}",
                "The server certificate is not for this host ({host}).{names} {}",
                tr!(
                    "IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 쓰세요",
                    "If you connect by IP address or through a tunnel, use \"Verify certificate \
                     (CA only)\""
                )
            )
        }
        TlsFailure::Expired { not_after } => match not_after {
            Some(date) => tr_format!(
                "서버 인증서의 유효 기간이 끝났습니다({date})",
                "The server certificate expired ({date})"
            ),
            None => tr!(
                "서버 인증서의 유효 기간이 끝났습니다",
                "The server certificate has expired"
            )
            .to_owned(),
        },
        TlsFailure::NotYetValid { not_before } => match not_before {
            Some(date) => tr_format!(
                "서버 인증서의 유효 기간이 아직 시작되지 않았습니다({date}부터)",
                "The server certificate is not valid yet (valid from {date})"
            ),
            None => tr!(
                "서버 인증서의 유효 기간이 아직 시작되지 않았습니다",
                "The server certificate is not valid yet"
            )
            .to_owned(),
        },
        TlsFailure::Revoked => tr!(
            "서버 인증서가 폐기되었습니다",
            "The server certificate was revoked"
        )
        .to_owned(),
        TlsFailure::CaFile { path, reason } => {
            tr_format!(
                "CA 파일을 읽지 못했습니다: {}: {reason}",
                "Could not read the CA file: {}: {reason}",
                path.display()
            )
        }
        TlsFailure::ClientCertFile { path, reason } => tr_format!(
            "클라이언트 인증서 파일을 읽지 못했습니다: {}: {reason}",
            "Could not read the client certificate file: {}: {reason}",
            path.display()
        ),
        TlsFailure::ClientKeyFile { path, problem } => client_key_text(path, problem),
        TlsFailure::ClientCertRefused(refusal) => client_refusal_text(*refusal).to_owned(),
        // 암호화를 요구한 연결(운영 DB일 수 있다)에는 암호화를 끄라고 안내하지 않는다. "가능하면"은 이미
        // 평문을 받아들인 모드다.
        TlsFailure::Other { source, mode } => match mode {
            TlsMode::Prefer => tr_format!(
                "TLS 연결에 실패했습니다: {source}. {}",
                "The TLS connection failed: {source}. {}",
                tr!(
                    "서버의 TLS 설정을 확인하거나, 암호화 없이 연결하려면 TLS 모드를 \"끔\"으로 \
                     바꾸세요",
                    "Check the TLS settings on the server, or change the TLS mode to \"Off\" to \
                     connect without encryption"
                )
            ),
            TlsMode::Disable
            | TlsMode::Require
            | TlsMode::VerifyCa { .. }
            | TlsMode::VerifyFull { .. } => {
                tr_format!(
                    "TLS 연결에 실패했습니다: {source}. 서버의 TLS 설정을 확인하세요",
                    "The TLS connection failed: {source}. Check the TLS settings on the server"
                )
            }
        },
    }
}

/// 클라이언트 인증서의 키를 쓰지 못한 까닭과 할 일(#182).
fn client_key_text(path: &Path, problem: &ClientKeyProblem) -> String {
    let path = path.display();
    match problem {
        ClientKeyProblem::Unreadable(reason) => tr_format!(
            "클라이언트 개인 키 파일을 읽지 못했습니다: {path}: {reason}",
            "Could not read the client private key file: {path}: {reason}"
        ),
        ClientKeyProblem::BadFormat => tr_format!(
            "클라이언트 개인 키 파일이 아니거나 지원하지 않는 형식입니다: {path}. PEM이나 DER 형식의 키를 \
             지정하세요",
            "This is not a client private key file, or its format is not supported: {path}. \
             Choose a key in PEM or DER format"
        ),
        ClientKeyProblem::PassphraseNeeded => tr_format!(
            "클라이언트 개인 키에 암호가 있습니다: {path}. 연결 설정에 키 암호를 입력하세요",
            "The client private key has a passphrase: {path}. Enter the key passphrase in the \
             connection settings"
        ),
        ClientKeyProblem::WrongPassphrase => tr_format!(
            "클라이언트 개인 키의 암호가 맞지 않습니다: {path}",
            "The passphrase of the client private key is wrong: {path}"
        ),
        ClientKeyProblem::UnsupportedEncryption => tr_format!(
            "클라이언트 개인 키의 암호화 방식을 지원하지 않습니다: {path}. \"openssl pkcs8 -topk8 -in <기존 키> \
             -out <새 키>\" 명령으로 바꾼 키를 지정하세요",
            "The encryption of the client private key is not supported: {path}. Convert the key \
             with \"openssl pkcs8 -topk8 -in <old key> -out <new key>\" and choose the new file"
        ),
        ClientKeyProblem::WrongCertificate => tr_format!(
            "클라이언트 인증서와 개인 키가 서로 맞지 않습니다: {path}. 인증서를 만들 때 쓴 키를 지정하세요",
            "The client certificate and the private key do not match: {path}. Choose the key that \
             the certificate was made with"
        ),
    }
}

/// 서버가 클라이언트 인증서를 받지 않은 까닭과 할 일(#182).
fn client_refusal_text(refusal: ClientCertRefusal) -> &'static str {
    match refusal {
        ClientCertRefusal::Required => tr!(
            "서버가 클라이언트 인증서를 요구합니다. 연결 설정에서 클라이언트 인증서를 지정하세요",
            "The server requires a client certificate. Choose one in the connection settings"
        ),
        ClientCertRefusal::UnknownIssuer => tr!(
            "서버가 클라이언트 인증서를 발급한 기관을 신뢰하지 않습니다. 서버가 신뢰하는 CA에서 발급한 인증서를 \
             지정하세요",
            "The server does not trust the authority that issued the client certificate. Choose a \
             certificate issued by a CA that the server trusts"
        ),
        ClientCertRefusal::Expired => tr!(
            "클라이언트 인증서의 유효 기간이 끝나 서버가 거부했습니다. 새로 발급한 인증서를 지정하세요",
            "The server rejected the client certificate because it has expired. Choose a newly \
             issued certificate"
        ),
        ClientCertRefusal::Revoked => tr!(
            "클라이언트 인증서가 폐기되어 서버가 거부했습니다. 새로 발급한 인증서를 지정하세요",
            "The server rejected the client certificate because it was revoked. Choose a newly \
             issued certificate"
        ),
        ClientCertRefusal::Other => tr!(
            "서버가 클라이언트 인증서를 거부했습니다. 자세한 이유는 서버 로그에 있습니다",
            "The server rejected the client certificate. See the server log for the reason"
        ),
        ClientCertRefusal::Closed => tr!(
            "서버가 클라이언트 인증서를 받은 뒤 연결을 끊었습니다. 서버가 신뢰하는 CA에서 발급한 인증서인지 \
             확인하세요. 자세한 이유는 서버 로그에 있습니다",
            "The server closed the connection after receiving the client certificate. Check that it \
             was issued by a CA that the server trusts. See the server log for the reason"
        ),
    }
}

/// 연결 상태를 화면에 보일 문장으로 바꾼다.
pub fn status_text(status: &ConnectionStatus) -> String {
    match status {
        ConnectionStatus::Disconnected => tr!("연결 안 됨", "Not connected").to_owned(),
        ConnectionStatus::Connecting { .. } => tr!("연결 중…", "Connecting…").to_owned(),
        ConnectionStatus::Connected {
            name,
            transport,
            access,
            path,
            transaction,
            commit,
            ..
        } => {
            // 파일 DB(`Local`)는 네트워크를 거치지 않아 암호화 표시를 붙이지 않는다. 터널은 SSH 서버까지만
            // 암호화하므로 그 뒤(DB 구간)가 평문인지를 보인다.
            let transport = match (transport, path) {
                (Transport::Tls, _) => Some("TLS"),
                (Transport::Plain, ConnectPath::Direct | ConnectPath::Proxy) => {
                    Some(tr!("암호화 안 됨", "Not encrypted"))
                }
                (Transport::Plain, ConnectPath::Ssh) => Some(tr!(
                    "DB 구간 암호화 안 됨",
                    "Not encrypted between SSH server and database"
                )),
                (Transport::Local, _) => None,
            };
            let mut text = tr_format!("연결됨: {name}", "Connected: {name}");
            match path {
                ConnectPath::Direct => {}
                ConnectPath::Proxy => text.push_str(tr!(" · 프록시", " · Proxy")),
                ConnectPath::Ssh => text.push_str(tr!(" · SSH 터널", " · SSH tunnel")),
            }
            if let Some(transport) = transport {
                text.push_str(" · ");
                text.push_str(transport);
            }
            if *access == AccessMode::ReadOnly {
                text.push_str(tr!(" · 읽기 전용", " · Read-only"));
            }
            if *commit == CommitMode::Manual {
                text.push_str(tr!(" · 수동 커밋", " · Manual commit"));
            }
            match transaction {
                TransactionStatus::Idle => {}
                TransactionStatus::InTransaction => {
                    text.push_str(tr!(" · 트랜잭션 안", " · In transaction"));
                }
                TransactionStatus::Failed => text.push_str(tr!(
                    " · 실패한 트랜잭션(ROLLBACK 필요)",
                    " · Failed transaction (ROLLBACK needed)"
                )),
            }
            text
        }
        ConnectionStatus::Failed { message } => {
            tr_format!("연결 실패: {message}", "Connection failed: {message}")
        }
    }
}

/// 운영 연결에 연결된 동안 작업 영역 위에 보이는 띠의 문구.
pub fn production_band_text(name: &str, access: AccessMode) -> String {
    match access {
        AccessMode::ReadOnly => tr_format!(
            "운영 · {name} · 읽기 전용",
            "Production · {name} · Read-only"
        ),
        AccessMode::ReadWrite => tr_format!(
            "운영 · {name} · 쓰기 가능",
            "Production · {name} · Writable"
        ),
    }
}

/// 저장된 설정(`profile`)이 지금 연결(`status`)과 달라 다시 연결해야 반영되는지. 읽기 전용은 세션에 걸리는
/// 설정이라 편집만으로는 바뀌지 않는다.
pub fn needs_reconnect(profile: &ConnectionProfile, status: &ConnectionStatus) -> bool {
    match status {
        ConnectionStatus::Connected { access, tag, .. } => {
            (*access, *tag) != (profile.access, profile.tag)
        }
        ConnectionStatus::Disconnected
        | ConnectionStatus::Connecting { .. }
        | ConnectionStatus::Failed { .. } => false,
    }
}

/// 연결 패널 뷰. 저장된 연결 목록과, 열린 연결 행 아래의 스키마 트리를 가상 목록 하나로 그린다.
///
/// 행은 [`panel_rows`]가 만들고, 바뀌면 바뀐 구간만 가상 목록에 알린다(보던 스크롤 자리를 잃지 않는다).
/// 보이는 행만 그린다. 연결을 여러 개 열면(#62) 연결마다 상태와 트리가 있다. 아래 상태 줄은 고른 에디터
/// 탭이 쓰는 연결의 것이다.
pub struct ConnectionPanel {
    store: Entity<ConnectionStore>,
    /// 이 빌드에 있는 드라이버. 없는 드라이버나 모양이 다른 연결은 연결할 수 없다.
    drivers: Vec<DriverChoice>,
    /// 고른 행.
    selected: Option<RowKey>,
    /// 열린 연결(연결 중, 연결됨, 실패, 끊김). 연 순서다.
    lives: Vec<PanelLive>,
    /// 고른 에디터 탭이 쓰는 연결. 아래 상태 줄과 다시 연결 안내가 이 연결을 따른다.
    shown: Option<LiveKey>,
    /// 측정 모드 연결의 대상(`사용자@호스트:포트/DB`). 자리가 [`LiveKey::Probe`]의 번호다.
    probes: Vec<String>,
    /// 측정 모드에서 스키마 목록을 불러오면 펼칠 스키마.
    probe_expand: Option<String>,
    /// 접은 연결 폴더(#73). 처음엔 비어 모두 펼친다. 앱이 떠 있는 동안만 남는다(수행계획서 3.5절).
    collapsed: HashSet<FolderId>,
    /// 마지막으로 연 폴더 이름 대화상자의 폼. 테스트가 칸을 채운다.
    #[cfg(test)]
    folder_form: Option<WeakEntity<FolderForm>>,
    /// 이름 찾기 칸(#85).
    search: Entity<InputState>,
    /// 찾기 글. 비었으면 `None`이고 목록은 펼침대로다. 있으면 목록은 찾기 결과([`search_rows`])다.
    query: Option<SearchQuery>,
    /// 찾기 결과에서 이름이 맞는 첫 행의 자리. 찾는 중이 아니거나 결과가 없으면 `None`이다.
    first_match: Option<usize>,
    /// 지금 그리는 행.
    rows: Vec<PanelRow>,
    list: ListState,
    focus: FocusHandle,
    _observe: Subscription,
    _search_events: Subscription,
    /// 시험 도구: `render`를 부른 횟수.
    #[cfg(test)]
    renders: usize,
}

/// 스키마 목록을 처음 불러온 뒤의 펼치기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoExpand {
    /// 스키마 목록이 오기를 기다린다.
    Waiting,
    /// 했다(펼칠 스키마가 없었어도). 다시 하지 않는다.
    Done,
}

/// 패널이 보이는 열린 연결 하나.
struct PanelLive {
    key: LiveKey,
    status: ConnectionStatus,
    /// 스키마 트리 모델. 연결되기 전과 세션을 버린 뒤에는 없다.
    catalog: Option<Entity<CatalogModel>>,
    /// 펼친 자리. 접어도 그 아래의 펼침은 남겨 두어, 다시 펼치면 되살린다.
    expanded: HashSet<TreeKey>,
    /// 스키마 목록을 처음 불러온 뒤의 펼치기(스키마가 하나뿐이면 그 스키마, 측정 모드의 스키마)를 했는지.
    auto_expand: AutoExpand,
    /// 이 연결을 쓰는 에디터 탭 수.
    tabs: usize,
    /// 트리 모델 구독. 들고만 있다(버리면 멈춘다).
    catalog_observer: Option<Subscription>,
}

impl PanelLive {
    /// 연결됐거나 연결 중이다.
    fn is_open(&self) -> bool {
        matches!(
            self.status,
            ConnectionStatus::Connected { .. } | ConnectionStatus::Connecting { .. }
        )
    }
}

/// 고른 행을 가리키는 키. 행 목록이 바뀌어도 같은 것을 다시 찾는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKey {
    Folder(FolderId),
    Connection(ConnectionId),
    /// 저장된 연결의 서버에서 연 다른 DB(#161)
    Database(ConnectionId, DatabaseKey),
    Probe(usize),
    Node(LiveKey, NodeId),
    Placeholder(LiveKey, TreeKey),
    Status(LiveKey),
}

impl RowKey {
    /// `live`의 트리를 다는 행.
    fn of(live: LiveKey) -> Self {
        match live {
            LiveKey::Saved(id) => Self::Connection(id),
            LiveKey::Database(id, database) => Self::Database(id, database),
            LiveKey::Probe(index) => Self::Probe(index),
        }
    }

    /// 트리를 다는 행이면 그 연결. 열려 있지 않은 저장된 연결도 준다.
    fn live(self) -> Option<LiveKey> {
        match self {
            Self::Connection(id) => Some(LiveKey::Saved(id)),
            Self::Database(id, database) => Some(LiveKey::Database(id, database)),
            Self::Probe(index) => Some(LiveKey::Probe(index)),
            Self::Folder(_) | Self::Node(..) | Self::Placeholder(..) | Self::Status(_) => None,
        }
    }
}

/// 연결이 없는 탭의 상태.
static DISCONNECTED: ConnectionStatus = ConnectionStatus::Disconnected;

/// 목록에 없는 저장된 연결(지운 직후, 목록을 읽기 전)의 행 번호. 어떤 행과도 맞지 않는다.
const UNLISTED: usize = usize::MAX;

impl EventEmitter<PanelEvent> for ConnectionPanel {}

/// 목록 키를 키 문맥 [`KEY_CONTEXT`]에 묶는다. 패널을 만들 때 부른다.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(KEY_CONTEXT)),
        KeyBinding::new("home", SelectFirst, Some(KEY_CONTEXT)),
        KeyBinding::new("end", SelectLast, Some(KEY_CONTEXT)),
        KeyBinding::new("right", ExpandRow, Some(KEY_CONTEXT)),
        KeyBinding::new("left", CollapseRow, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", ActivateRow, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-enter", InspectRow, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-enter", InsertRowName, Some(KEY_CONTEXT)),
        KeyBinding::new("down", FocusFound, Some(SEARCH_KEYS)),
    ]);
}

impl ConnectionPanel {
    pub fn new(
        store: Entity<ConnectionStore>,
        drivers: Vec<DriverChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        bind_keys(cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(SEARCH_LABEL.get())
                .clean_on_escape()
        });
        let search_events = cx.subscribe_in(&search, window, Self::on_search_event);
        let observe = cx.observe(&store, |panel, _, cx| {
            panel.forget_removed_folders(cx);
            panel.rebuild_rows(cx);
            cx.notify();
        });
        let mut panel = Self {
            store,
            drivers,
            selected: None,
            lives: Vec::new(),
            shown: None,
            probes: Vec::new(),
            probe_expand: None,
            collapsed: HashSet::new(),
            #[cfg(test)]
            folder_form: None,
            search,
            query: None,
            first_match: None,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, LIST_OVERDRAW),
            focus: cx.focus_handle(),
            _observe: observe,
            _search_events: search_events,
            #[cfg(test)]
            renders: 0,
        };
        panel.rebuild_rows(cx);
        panel
    }

    /// 고른 탭이 쓰는 연결의 상태. 연결이 없으면 "연결 안 됨"이다.
    pub fn status(&self) -> &ConnectionStatus {
        self.shown
            .and_then(|key| self.live(key))
            .map_or(&DISCONNECTED, |live| &live.status)
    }

    /// `key` 연결의 상태. 열려 있지 않으면 없다.
    pub fn status_of(&self, key: LiveKey) -> Option<&ConnectionStatus> {
        self.live(key).map(|live| &live.status)
    }

    /// 고른 탭이 쓰는 저장된 연결.
    pub fn active(&self) -> Option<ConnectionId> {
        self.shown.and_then(LiveKey::saved)
    }

    fn live(&self, key: LiveKey) -> Option<&PanelLive> {
        self.lives.iter().find(|live| live.key == key)
    }

    fn live_mut(&mut self, key: LiveKey) -> Option<&mut PanelLive> {
        self.lives.iter_mut().find(|live| live.key == key)
    }

    /// `key` 연결의 상태를 바꾼다. 처음 보는 연결이면 목록에 더한다(트리는 펼친 채로 시작한다).
    pub fn set_status(&mut self, key: LiveKey, status: ConnectionStatus, cx: &mut Context<Self>) {
        match self.live_mut(key) {
            Some(live) => live.status = status,
            None => self.lives.push(PanelLive {
                key,
                status,
                catalog: None,
                expanded: HashSet::from([TreeKey::Live]),
                auto_expand: AutoExpand::Waiting,
                tabs: 0,
                catalog_observer: None,
            }),
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 연결된 동안 마지막으로 본 트랜잭션 상태와, 지금 DB를 붙인 이름(#161)을 바꾼다. 연결되어 있지 않거나 같으면 아무것도
    /// 하지 않는다.
    pub fn set_session(
        &mut self,
        key: LiveKey,
        shown: &str,
        status: TransactionStatus,
        cx: &mut Context<Self>,
    ) {
        if let Some(PanelLive {
            status:
                ConnectionStatus::Connected {
                    name, transaction, ..
                },
            ..
        }) = self.live_mut(key)
            && (*transaction != status || name != shown)
        {
            *transaction = status;
            shown.clone_into(name);
            cx.notify();
        }
    }

    /// `key` 연결의 커밋 방식을 바꾼다(#63). 연결됐을 때만 바꾼다.
    pub fn set_commit_mode(&mut self, key: LiveKey, mode: CommitMode, cx: &mut Context<Self>) {
        if let Some(PanelLive {
            status: ConnectionStatus::Connected { commit, .. },
            ..
        }) = self.live_mut(key)
            && *commit != mode
        {
            *commit = mode;
            cx.notify();
        }
    }

    /// 측정 모드 연결의 대상과, 스키마 목록을 불러오면 펼칠 스키마. `index`는 [`LiveKey::Probe`]의 번호다.
    pub fn set_probe(
        &mut self,
        index: usize,
        target: String,
        expand: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.probes.len() <= index {
            self.probes.resize(index + 1, String::new());
        }
        self.probes[index] = target;
        self.probe_expand = expand;
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// `key` 연결의 스키마 트리 모델. 펼침은 연결된 행(트리 전체)만 남기고 비운다.
    pub fn set_catalog(
        &mut self,
        key: LiveKey,
        catalog: Option<Entity<CatalogModel>>,
        cx: &mut Context<Self>,
    ) {
        let observer = catalog
            .as_ref()
            .map(|model| cx.observe(model, move |panel, _, cx| panel.on_catalog_changed(key, cx)));
        let Some(live) = self.live_mut(key) else {
            return;
        };
        live.catalog_observer = observer;
        live.catalog = catalog;
        live.expanded = HashSet::from([TreeKey::Live]);
        live.auto_expand = AutoExpand::Waiting;
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// `key` 연결을 목록에서 뺀다(끊기, 삭제). 그 트리도 사라진다.
    pub fn remove(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        self.lives.retain(|live| live.key != key);
        if self.shown == Some(key) {
            self.shown = None;
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 고른 탭이 쓰는 연결과 연결마다 쓰는 탭 수(#62). 바뀐 것이 없으면 다시 그리지 않는다.
    pub fn set_tabs(
        &mut self,
        shown: Option<LiveKey>,
        counts: &[(LiveKey, usize)],
        cx: &mut Context<Self>,
    ) {
        let mut changed = self.shown != shown;
        self.shown = shown;
        for live in &mut self.lives {
            let tabs = counts
                .iter()
                .find(|(key, _)| *key == live.key)
                .map_or(0, |(_, count)| *count);
            changed |= live.tabs != tabs;
            live.tabs = tabs;
        }
        if changed {
            cx.notify();
        }
    }

    /// 고른 트리 노드.
    #[cfg(test)]
    pub fn selected_node(&self) -> Option<NodeId> {
        match self.selected {
            Some(RowKey::Node(_, id)) => Some(id),
            _ => None,
        }
    }

    /// 마지막으로 연 폴더 대화상자의 폼(#73 테스트). 닫혔으면 `None`이다.
    #[cfg(test)]
    pub fn folder_form(&self) -> Option<Entity<FolderForm>> {
        self.folder_form.as_ref().and_then(WeakEntity::upgrade)
    }

    /// 행마다 깊이만큼 두 칸 들여쓴 글(#73 테스트). 폴더는 `▾ 이름`·`▸ 이름`, 연결은 이름, 연 DB는 `[이름]`, 트리 노드는
    /// 노드 이름, 그 밖은 `…`다. 고른 행은 들여쓰기 뒤에 `*`가 붙는다.
    #[cfg(test)]
    pub fn outline(&self, cx: &App) -> Vec<String> {
        let store = self.store.read(cx);
        let list = store.list();
        let selected = self.selected_index(cx);
        self.rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let text = match *row {
                    PanelRow::Folder { index, .. } => {
                        list.folders()
                            .get(index)
                            .map_or_else(String::new, |folder| {
                                let arrow = if self.collapsed.contains(&folder.id) {
                                    "▸"
                                } else {
                                    "▾"
                                };
                                format!("{arrow} {}", folder.name)
                            })
                    }
                    PanelRow::Connection { index, .. } => list
                        .connections()
                        .get(index)
                        .map_or_else(String::new, |profile| profile.name.clone()),
                    PanelRow::Database { live, .. } => self
                        .lives
                        .get(live)
                        .and_then(|live| live.key.database())
                        .map_or_else(String::new, |database| format!("[{}]", database.name())),
                    PanelRow::Node { live, id, .. } => self
                        .lives
                        .get(live)
                        .and_then(|live| self.tree(live.key, cx))
                        .map_or_else(String::new, |tree| tree.node(id).name.to_string()),
                    _ => "…".to_owned(),
                };
                let mark = if selected == Some(ix) { "*" } else { "" };
                format!("{}{mark}{text}", "  ".repeat(row.depth()))
            })
            .collect()
    }

    /// 목록 맨 위에 보이는 행 번호와 행 수.
    #[cfg(test)]
    pub fn scroll_top_row(&self) -> (usize, usize) {
        (self.list.logical_scroll_top().item_ix, self.rows.len())
    }

    /// 목록의 행 수(측정용 빌드의 트리 스크롤 `T2`).
    #[cfg(feature = "frame-probe")]
    pub fn probe_row_count(&self) -> usize {
        self.rows.len()
    }

    /// 목록 맨 위에 보이는 행 번호(측정용 빌드). `T2`가 실제로 내렸는지 결과 파일에 남긴다.
    #[cfg(feature = "frame-probe")]
    pub fn probe_scroll_top(&self) -> usize {
        self.list.logical_scroll_top().item_ix
    }

    /// 트리 노드가 보이고, 펼친 자리 가운데 불러오는 중인 곳이 없는지(측정용 빌드). 펼친 큰 스키마를 다 불러온 뒤에
    /// 트리 스크롤을 재려고 본다.
    #[cfg(feature = "frame-probe")]
    pub fn probe_tree_settled(&self) -> bool {
        self.rows
            .iter()
            .any(|row| matches!(row, PanelRow::Node { .. }))
            && !self
                .rows
                .iter()
                .any(|row| matches!(row, PanelRow::Loading { .. }))
    }

    /// 목록 맨 위에 `row`번 행을 둔다(측정용 빌드). 휠처럼 한 행씩 내릴 때 쓴다.
    #[cfg(feature = "frame-probe")]
    pub fn probe_scroll_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.list.scroll_to(gpui_kit::ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// 아래 버튼, 새 항목 자리, Alt+Enter가 따르는 선택. 찾는 동안 결과에서 빠져 보이지 않는 행은 고르지 않은 것으로
    /// 본다(#85 최종 검토: 보이지 않는 운영 연결을 끊거나 연결하지 않게). 고른 행 자체는 남아, 찾기 글을 지우면 다시
    /// 보이고 다시 듣는다.
    fn acting(&self, cx: &App) -> Option<RowKey> {
        let key = self.selected?;
        (self.folds() || self.row_index(key, cx).is_some()).then_some(key)
    }

    /// 고른 행으로 연결할 곳(저장된 연결, 그 서버의 다른 DB)과 그 설정이 든 저장된 연결. 연결 버튼이 따른다.
    fn selected_target(&self, cx: &App) -> Option<(LiveKey, ConnectionId)> {
        let key = self.acting_live(cx)?;
        Some((key, key.saved()?))
    }

    /// 고른 행이 가리키는 연결: 연결 행, 연 DB의 행, 폴더 안의 다른 DB 이름(#161). 그 밖의 트리 행은 `None`이다.
    fn acting_live(&self, cx: &App) -> Option<LiveKey> {
        let key = self.acting(cx)?;
        match key {
            RowKey::Node(live, id) => self.listed_database(live, id, cx),
            _ => key.live(),
        }
    }

    /// 다른 DB 폴더(#161)에 든 이름이면 그 DB를 여는 열쇠.
    fn listed_database(&self, live: LiveKey, id: NodeId, cx: &App) -> Option<LiveKey> {
        let node = self.tree(live, cx)?.node(id);
        (node.kind == NodeKind::Database)
            .then(|| Some(LiveKey::on_server(live.saved()?, Some(&node.name))))?
    }

    /// 고른 연결 행. 편집·삭제 버튼은 이것을 따른다. 트리 행이나 연 DB의 행을 고르면 `None`이다.
    fn selected_connection(&self, cx: &App) -> Option<ConnectionId> {
        match self.acting(cx) {
            Some(RowKey::Connection(id)) => Some(id),
            _ => None,
        }
    }

    /// 고른 폴더 행.
    fn selected_folder(&self, cx: &App) -> Option<FolderId> {
        match self.acting(cx) {
            Some(RowKey::Folder(id)) => Some(id),
            _ => None,
        }
    }

    /// 새 연결과 새 폴더를 만들 곳(수행계획서 3.6절). 고른 행이 폴더면 그 폴더, 저장된 연결이나 그 트리 행이면 그
    /// 연결이 든 폴더, 그 밖은 맨 위다.
    fn place_for_new(&self, cx: &App) -> Option<FolderId> {
        let list = self.store.read(cx).list();
        let connection = match self.acting(cx)? {
            RowKey::Folder(id) => return list.folder(id).map(|folder| folder.id),
            RowKey::Connection(id) | RowKey::Database(id, _) => id,
            RowKey::Node(live, _) | RowKey::Placeholder(live, _) | RowKey::Status(live) => {
                live.saved()?
            }
            RowKey::Probe(_) => return None,
        };
        list.folder_of(connection)
    }

    /// 고른 폴더의 이름 바꾸기나 연결의 편집. 아래 편집 버튼이 부른다.
    fn edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected_folder(cx) {
            Some(id) => self.open_rename_folder(id, window, cx),
            None => self.emit_for_selected(PanelEvent::Edit, cx),
        }
    }

    /// 고른 폴더나 연결의 삭제(확인을 받는다). 아래 삭제 버튼이 부른다.
    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected_folder(cx) {
            Some(id) => self.confirm_delete_folder(id, window, cx),
            None => self.emit_for_selected(PanelEvent::Delete, cx),
        }
    }

    /// 새 폴더 대화상자를 연다. 저장하면 `parent`를 펼치고 새 폴더를 고른다.
    fn open_new_folder(
        &mut self,
        parent: Option<FolderId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = FolderRequest {
            title: tr!("새 폴더", "New folder"),
            name: String::new(),
            place: place_text(self.store.read(cx).list(), parent),
        };
        let (store, panel) = (self.store.clone(), cx.entity().downgrade());
        let on_save = std::rc::Rc::new(move |name: &str, cx: &mut App| {
            let id = store.update(cx, |store, cx| store.add_folder(name, parent, cx))?;
            panel
                .update(cx, |panel, cx| {
                    if let Some(parent) = parent {
                        panel.reveal_folder(parent, cx);
                    }
                    panel.mark_selected(RowKey::Folder(id), cx);
                })
                .ok();
            Ok(())
        });
        let form = open_folder_dialog(window, cx, &request, on_save);
        #[cfg(test)]
        {
            self.folder_form = Some(form.downgrade());
        }
        #[cfg(not(test))]
        let _ = form;
    }

    /// 폴더 이름 바꾸기 대화상자를 연다.
    fn open_rename_folder(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.store.read(cx).list();
        let Some(folder) = list.folder(id) else {
            return;
        };
        let request = FolderRequest {
            title: tr!("폴더 이름 바꾸기", "Rename folder"),
            name: folder.name.clone(),
            place: place_text(list, folder.parent),
        };
        let store = self.store.clone();
        let on_save = std::rc::Rc::new(move |name: &str, cx: &mut App| {
            store.update(cx, |store, cx| store.rename_folder(id, name, cx))
        });
        let form = open_folder_dialog(window, cx, &request, on_save);
        #[cfg(test)]
        {
            self.folder_form = Some(form.downgrade());
        }
        #[cfg(not(test))]
        let _ = form;
    }

    /// 폴더를 지울지 묻고 지운다. 안의 것은 위 폴더나 맨 위로 옮긴다.
    fn confirm_delete_folder(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.store.read(cx).list();
        let Some(folder) = list.folder(id) else {
            return;
        };
        let detail = folder_delete_text(list.contents(id), &place_text(list, folder.parent));
        let name = folder.name.clone();
        let store = self.store.clone();
        open_folder_delete_confirm(
            window,
            cx,
            &name,
            detail,
            std::rc::Rc::new(move |_, cx| {
                // 다른 곳에서 이미 지웠으면 할 일이 없다.
                let _ = store.update(cx, |store, cx| store.remove_folder(id, cx));
            }),
        );
    }

    /// 연결이나 폴더를 옮긴다. 옮겨 간 폴더를 펼치고 옮긴 행을 고른다.
    fn move_item(&mut self, item: FolderItem, to: Option<FolderId>, cx: &mut Context<Self>) {
        if self
            .store
            .update(cx, |store, cx| store.move_item(item, to, cx))
            .is_err()
        {
            return;
        }
        if let Some(to) = to {
            self.reveal_folder(to, cx);
        }
        self.mark_selected(
            match item {
                FolderItem::Connection(id) => RowKey::Connection(id),
                FolderItem::Folder(id) => RowKey::Folder(id),
            },
            cx,
        );
    }

    /// `id` 폴더와 그 위 폴더를 모두 펼친다. 그 안에 연결이나 폴더를 만들거나 옮긴 뒤 부른다.
    pub fn reveal_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        let list = self.store.read(cx).list();
        let before = self.collapsed.len();
        self.collapsed.retain(|folder| !list.is_within(id, *folder));
        if self.collapsed.len() != before {
            cx.emit(PanelEvent::FoldersChanged);
            self.rebuild_rows(cx);
            cx.notify();
        }
    }

    /// 접은 폴더. 화면 배치 파일에 늘 같은 순서로 남게 id 순서로 준다.
    pub fn collapsed_folders(&self) -> Vec<FolderId> {
        let mut folders: Vec<FolderId> = self.collapsed.iter().copied().collect();
        folders.sort_unstable_by_key(|folder| folder.0);
        folders
    }

    /// 앞 실행이 접은 폴더로 시작한다(#123). 그사이 없어진 폴더는 목록을 읽은 뒤 잊는다.
    pub fn restore_collapsed(&mut self, folders: &[FolderId], cx: &mut Context<Self>) {
        self.collapsed = folders.iter().copied().collect();
        self.rebuild_rows(cx);
    }

    /// `id` 연결을 고르고 목록에 보이게 한다(복제한 뒤, #85). 든 폴더와 그 위 폴더를 펼친다. 포커스는 옮기지 않는다.
    pub fn reveal_connection(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        if let Some(folder) = self.store.read(cx).list().folder_of(id) {
            self.reveal_folder(folder, cx);
        }
        // 저장소의 알림보다 먼저 올 수 있어 새 행이 든 목록으로 맞춘다. 바뀐 것이 없으면 아무것도 하지 않는다.
        self.rebuild_rows(cx);
        let key = RowKey::Connection(id);
        if let Some(ix) = self.row_index(key, cx) {
            self.selected = Some(key);
            self.list.scroll_to_reveal_item(ix);
        }
        cx.notify();
    }

    /// 고른 행을 끊을 수 있으면 그 연결. 끊기 버튼이 따른다.
    fn selected_live(&self, cx: &App) -> Option<LiveKey> {
        self.acting_live(cx).filter(|key| self.can_disconnect(*key))
    }

    /// `key`가 열린 연결이거나, 닫힌 저장된 연결이라도 거기서 연 다른 DB가 있다(#161). 연결을 끊으면 그 DB들도 끊는다.
    fn can_disconnect(&self, key: LiveKey) -> bool {
        self.live(key).is_some()
            || matches!(key, LiveKey::Saved(id) if self.databases_of(id).next().is_some())
    }

    /// 저장된 연결 `id`의 서버에서 연 다른 DB들(#161).
    fn databases_of(&self, id: ConnectionId) -> impl Iterator<Item = &PanelLive> {
        self.lives
            .iter()
            .filter(move |live| matches!(live.key, LiveKey::Database(from, _) if from == id))
    }

    /// 접은 연결 행에 숨은, 거기서 연 다른 DB의 수(#161). 접은 폴더처럼 열린 것이 있다고 알린다.
    fn hidden_databases(&self, id: ConnectionId) -> usize {
        let key = LiveKey::Saved(id);
        let folded =
            self.folds() && self.model(key).is_some() && !self.is_expanded((key, TreeKey::Live));
        if !folded {
            return 0;
        }
        self.databases_of(id).filter(|live| live.is_open()).count()
    }

    /// 다른 DB `key`의 메뉴에 필요한 것(#161).
    fn database_actions(&self, key: LiveKey, cx: &App) -> DatabaseActions {
        DatabaseActions {
            key,
            connect: self.connect_label(key),
            usable: key.saved().is_some_and(|id| self.can_connect(id, cx)),
            live: self.live(key).is_some(),
        }
    }

    /// `key`의 연결 단추와 메뉴 항목의 이름. 고른 탭이 그 연결을 쓰고 있으면 누를 때 다시 연결한다.
    fn connect_label(&self, key: LiveKey) -> &'static str {
        if self.activates(key) {
            MENU_CONNECT.get()
        } else {
            MENU_RECONNECT.get()
        }
    }

    /// 목록 아래의 단추 줄. 고른 항목에 한다.
    fn render_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let store = self.store.read(cx);
        let ready = *store.state() == StoreState::Ready;
        // 지워진 항목을 가리키던 선택은 없는 것으로 본다.
        let selected = self
            .selected_connection(cx)
            .and_then(|id| store.profile(id));
        let folder = self
            .selected_folder(cx)
            .and_then(|id| store.list().folder(id));
        // 편집·삭제는 고른 연결이나 폴더(#73)에, 연결은 고른 연결에만 한다.
        let can_act = ready && (selected.is_some() || folder.is_some());
        let target = self.selected_target(cx);
        let can_connect = ready && target.is_some_and(|(_, id)| self.can_connect(id, cx));
        let connect_label = target.map_or(MENU_CONNECT.get(), |(key, _)| self.connect_label(key));
        let can_disconnect = self.selected_live(cx).is_some();
        // 패널이 좁아 넘치면 다음 줄로 내린다.
        h_flex()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new("conn-connect")
                    .small()
                    .label(connect_label)
                    .disabled(!can_connect)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some((key, _)) = this.selected_target(cx) {
                            cx.emit(PanelEvent::Connect(key));
                        }
                    })),
            )
            .child(
                Button::new("conn-disconnect")
                    .small()
                    .label(tr!("끊기", "Disconnect"))
                    .disabled(!can_disconnect)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(key) = this.selected_live(cx) {
                            cx.emit(PanelEvent::Disconnect(key));
                        }
                    })),
            )
            .child(
                Button::new("conn-edit")
                    .small()
                    .label(tr!("편집", "Edit"))
                    .disabled(!can_act)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.edit_selected(window, cx);
                    })),
            )
            // 되돌릴 수 없는 일이라 오른쪽 끝에 떨어뜨린다.
            .child(
                Button::new("conn-delete")
                    .small()
                    .ml_auto()
                    .label(tr!("삭제", "Delete"))
                    .disabled(!can_act)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.delete_selected(window, cx);
                    })),
            )
    }

    /// 저장된 연결 `id`의 설정으로 이 빌드에서 연결할 수 있는지.
    fn can_connect(&self, id: ConnectionId, cx: &App) -> bool {
        self.store
            .read(cx)
            .profile(id)
            .is_some_and(|profile| self.driver_match(profile).usable())
    }

    /// 연결 행을 두 번 누르거나 Enter를 눌렀을 때 연결을 알릴지. 고른 탭이 이미 쓰는 열린 연결은 다시 연결하지
    /// 않는다. 다시 연결하면 실행 중인 쿼리와 커밋하지 않은 트랜잭션이 확인 없이 사라진다. 일부러 다시 연결할
    /// 때는 연결 버튼을 쓴다. 다른 탭이 쓰는 열린 연결이면 다시 연결하지 않고 고른 탭이 그 연결을 쓴다.
    fn activates(&self, key: LiveKey) -> bool {
        !(self.shown == Some(key) && self.live(key).is_some_and(PanelLive::is_open))
    }

    fn driver_match(&self, profile: &ConnectionProfile) -> DriverMatch<'_> {
        match_driver(&self.drivers, profile)
    }

    fn emit_for_selected(&mut self, event: fn(ConnectionId) -> PanelEvent, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_connection(cx) {
            cx.emit(event(id));
        }
    }

    /// 열린 연결마다 트리를 다는 행과 그 트리. 자리가 `lives`와 같다.
    fn live_trees<'a>(&'a self, cx: &'a App) -> Vec<LiveTree<'a>> {
        let profiles = self.store.read(cx).profiles();
        let number_of = |id: ConnectionId| {
            profiles
                .iter()
                .position(|profile| profile.id == id)
                .unwrap_or(UNLISTED)
        };
        self.lives
            .iter()
            .map(|live| {
                let row = match live.key {
                    LiveKey::Saved(id) => LiveRow::Saved(number_of(id)),
                    LiveKey::Database(id, _) => LiveRow::Database {
                        connection: number_of(id),
                    },
                    LiveKey::Probe(index) => LiveRow::Probe(index),
                };
                let tree = live.catalog.as_ref().map(|model| {
                    let model = model.read(cx);
                    (model.tree(), model.status())
                });
                LiveTree {
                    row,
                    tree,
                    expanded: &live.expanded,
                }
            })
            .collect()
    }

    /// 저장소 목록의 폴더와 연결 자리, 접은 폴더. 목록을 읽기 전이나 읽지 못했으면 비었다.
    fn layout(&self, cx: &App) -> Layout {
        let store = self.store.read(cx);
        if *store.state() != StoreState::Ready {
            return Layout::default();
        }
        let list = store.list();
        let number: HashMap<FolderId, usize> = list
            .folders()
            .iter()
            .enumerate()
            .map(|(index, folder)| (folder.id, index))
            .collect();
        let slot_of = |folder: Option<FolderId>| folder.and_then(|id| number.get(&id).copied());
        Layout {
            folders: list
                .folders()
                .iter()
                .map(|folder| FolderSlot {
                    parent: slot_of(folder.parent),
                    fold: if self.collapsed.contains(&folder.id) {
                        FolderFold::Closed
                    } else {
                        FolderFold::Open
                    },
                })
                .collect(),
            connections: list
                .connections()
                .iter()
                .map(|profile| slot_of(list.folder_of(profile.id)))
                .collect(),
        }
    }

    fn rebuild_rows(&mut self, cx: &App) {
        let (layout, lives) = (self.layout(cx), self.live_trees(cx));
        let (rows, first_match) = match &self.query {
            None => (panel_rows(&layout, &lives), None),
            Some(query) => {
                let list = self.store.read(cx).list();
                let databases: Vec<Option<std::sync::Arc<str>>> = self
                    .lives
                    .iter()
                    .map(|live| live.key.database().map(DatabaseKey::name))
                    .collect();
                let name_of = |row| match row {
                    PanelRow::Database { live, .. } => databases.get(live)?.as_deref(),
                    PanelRow::Folder { index, .. } => {
                        list.folders().get(index).map(|folder| folder.name.as_str())
                    }
                    PanelRow::Connection { index, .. } => list
                        .connections()
                        .get(index)
                        .map(|profile| profile.name.as_str()),
                    _ => None,
                };
                let found = search_rows(&layout, &lives, name_of, query);
                (found.rows, found.first_match)
            }
        };
        self.first_match = first_match;
        let (range, count) = changed_span(&self.rows, &rows);
        if !range.is_empty() || count > 0 {
            self.list.splice(range, count);
            hint_row_heights(&self.list);
        }
        self.rows = rows;
        self.reselect(cx);
    }

    fn row_key(&self, row: PanelRow, cx: &App) -> Option<RowKey> {
        let key_of = |live: usize| self.lives.get(live).map(|live| live.key);
        Some(match row {
            PanelRow::Folder { index, .. } => {
                RowKey::Folder(self.store.read(cx).list().folders().get(index)?.id)
            }
            PanelRow::Connection { index, .. } => {
                RowKey::Connection(self.store.read(cx).profiles().get(index)?.id)
            }
            PanelRow::Database { live, .. } => RowKey::of(key_of(live)?),
            PanelRow::Probe { index } => RowKey::Probe(index),
            PanelRow::Node { live, id, .. } => RowKey::Node(key_of(live)?, id),
            PanelRow::Loading { live, parent, .. }
            | PanelRow::Failed { live, parent, .. }
            | PanelRow::Empty { live, parent, .. } => {
                RowKey::Placeholder(key_of(live)?, tree_key(parent))
            }
            PanelRow::TreeStatus { live, .. } => RowKey::Status(key_of(live)?),
        })
    }

    fn row_index(&self, key: RowKey, cx: &App) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| self.row_key(*row, cx) == Some(key))
    }

    fn selected_index(&self, cx: &App) -> Option<usize> {
        self.row_index(self.selected?, cx)
    }

    /// 고른 행이 목록에서 사라졌으면 가장 가까운 남은 조상(트리 노드, 그 연결의 행, 보이는 폴더)으로 옮긴다.
    /// 지운 연결이나 폴더의 행이면 선택을 없앤다.
    fn reselect(&mut self, cx: &App) {
        let Some(key) = self.selected else {
            return;
        };
        // 찾는 동안 결과에서 빠진 행은 고른 채로 둔다. 찾기 글을 지우면 다시 보인다(#85).
        if self.query.is_some() {
            return;
        }
        if self.row_index(key, cx).is_none() {
            self.selected = self.fallback(key, cx);
        }
    }

    fn fallback(&self, key: RowKey, cx: &App) -> Option<RowKey> {
        let list = self.store.read(cx).list();
        let (live, mut parent) = match key {
            RowKey::Node(live, id) => (live, self.tree(live, cx).map(|tree| tree.parent(id))),
            RowKey::Placeholder(live, TreeKey::Node(id)) => (live, Some(Parent::Node(id))),
            RowKey::Placeholder(live, TreeKey::Live) | RowKey::Status(live) => {
                (live, Some(Parent::Root))
            }
            // 접은 폴더 안으로 숨었으면 보이는 폴더를 고른다. 지운 것이면 든 폴더가 없어 선택이 없어진다.
            RowKey::Connection(id) => return self.visible_folder(list.folder_of(id), cx),
            RowKey::Folder(id) => {
                return self.visible_folder(list.folder(id).and_then(|folder| folder.parent), cx);
            }
            // 연 DB를 끊었거나 연결 행을 접었으면 연결 행을 고른다.
            RowKey::Database(id, _) => return self.or_fallback(RowKey::Connection(id), cx),
            RowKey::Probe(_) => return None,
        };
        let tree = self.tree(live, cx);
        while let (Some(Parent::Node(id)), Some(tree)) = (parent, tree) {
            if self.row_index(RowKey::Node(live, id), cx).is_some() {
                return Some(RowKey::Node(live, id));
            }
            parent = Some(tree.parent(id));
        }
        self.or_fallback(RowKey::of(live), cx)
    }

    /// `row`가 목록에 있으면 그 행, 없으면 그 행을 대신할 행([`Self::fallback`]).
    fn or_fallback(&self, row: RowKey, cx: &App) -> Option<RowKey> {
        match self.row_index(row, cx) {
            Some(_) => Some(row),
            None => self.fallback(row, cx),
        }
    }

    /// `folder`나 그 위 폴더 가운데 목록에 보이는 가장 가까운 폴더 행.
    fn visible_folder(&self, mut folder: Option<FolderId>, cx: &App) -> Option<RowKey> {
        let list = self.store.read(cx).list();
        for _ in 0..=list.folders().len() {
            let id = folder?;
            if self.row_index(RowKey::Folder(id), cx).is_some() {
                return Some(RowKey::Folder(id));
            }
            folder = list.folder(id).and_then(|folder| folder.parent);
        }
        None
    }

    /// 폴더를 펼치거나 접는다. 접어도 그 안의 펼침(하위 폴더, 연결의 트리)은 남는다.
    fn toggle_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        cx.emit(PanelEvent::FoldersChanged);
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 접은 `folder` 안(아래 폴더 포함)의 열린 연결(연결 중, 연결됨) 수와 그 가운데 운영 연결 수.
    fn open_inside(&self, folder: FolderId, cx: &App) -> HiddenOpen {
        let list = self.store.read(cx).list();
        self.lives
            .iter()
            .filter(|live| live.is_open())
            .filter_map(|live| live.key.saved())
            .filter_map(|id| {
                let inside = list.folder_of(id)?;
                list.is_within(inside, folder)
                    .then(|| list.connections().iter().find(|profile| profile.id == id))
                    .flatten()
            })
            .fold(HiddenOpen::default(), |hidden, profile| HiddenOpen {
                open: hidden.open + 1,
                production: hidden.production
                    + usize::from(profile.tag == ConnectionTag::Production),
            })
    }

    /// 지운 폴더를 접은 폴더 집합에서 뺀다. 목록을 아직 읽지 않았거나 읽지 못했으면 빈 목록을 보고 모두 잊지 않게
    /// 둔다(#123).
    fn forget_removed_folders(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if *store.state() != StoreState::Ready {
            return;
        }
        let before = self.collapsed.len();
        let list = store.list();
        self.collapsed.retain(|id| list.folder(*id).is_some());
        if self.collapsed.len() != before {
            cx.emit(PanelEvent::FoldersChanged);
        }
    }

    /// `live` 연결의 트리 모델.
    fn model(&self, live: LiveKey) -> Option<&Entity<CatalogModel>> {
        self.live(live)?.catalog.as_ref()
    }

    fn tree<'a>(&'a self, live: LiveKey, cx: &'a App) -> Option<&'a CatalogTree> {
        self.model(live).map(|model| model.read(cx).tree())
    }

    fn on_catalog_changed(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        let first_load = self.live(key).is_some_and(|live| {
            live.auto_expand == AutoExpand::Waiting && self.schemas_loaded(key, cx)
        });
        if first_load {
            if let Some(live) = self.live_mut(key) {
                live.auto_expand = AutoExpand::Done;
            }
            if let Some(id) = self.auto_expand_node(key, cx) {
                self.expand((key, TreeKey::Node(id)), cx);
                return;
            }
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    fn schemas_loaded(&self, key: LiveKey, cx: &App) -> bool {
        self.tree(key, cx)
            .is_some_and(|tree| *tree.state(Parent::Root) == LoadState::Loaded)
    }

    /// 스키마 목록을 처음 불러왔을 때 펼칠 스키마. 측정 모드 연결이면 `DADB_PROBE_EXPAND`의 스키마, 아니면
    /// 스키마가 하나뿐일 때 그 스키마다.
    fn auto_expand_node(&self, key: LiveKey, cx: &App) -> Option<NodeId> {
        let tree = self.tree(key, cx)?;
        if let (Some(name), LiveKey::Probe(_)) = (&self.probe_expand, key) {
            return tree.find_schema(name);
        }
        let mut schemas = tree.schemas();
        schemas.next().filter(|_| schemas.next().is_none())
    }

    fn is_expanded(&self, (live, key): (LiveKey, TreeKey)) -> bool {
        self.live(live)
            .is_some_and(|live| live.expanded.contains(&key))
    }

    fn toggle(&mut self, spot: (LiveKey, TreeKey), cx: &mut Context<Self>) {
        if self.is_expanded(spot) {
            self.collapse(spot, cx);
        } else {
            self.expand(spot, cx);
        }
    }

    /// 펼친다. 그 자리와, 그 아래에서 펼쳐 두었던 자리의 자식을 원한다(처음이면 불러온다).
    fn expand(&mut self, (live, key): (LiveKey, TreeKey), cx: &mut Context<Self>) {
        if !self
            .live_mut(live)
            .is_some_and(|entry| entry.expanded.insert(key))
        {
            return;
        }
        let parents = self.wanted_by(live, key, cx);
        if let Some(model) = self.model(live).cloned() {
            model.update(cx, |model, cx| {
                for parent in parents {
                    model.request(parent, cx);
                }
            });
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 접는다. 그 자리와 그 아래에서 펼쳐 둔 자리를 더는 원하지 않는다(불러오는 중이면 거둔다). 아래의
    /// 펼침은 남겨 다시 펼치면 되살린다.
    fn collapse(&mut self, (live, key): (LiveKey, TreeKey), cx: &mut Context<Self>) {
        if !self
            .live_mut(live)
            .is_some_and(|entry| entry.expanded.remove(&key))
        {
            return;
        }
        let parents = self.wanted_by(live, key, cx);
        if let Some(model) = self.model(live).cloned() {
            model.update(cx, |model, cx| {
                for parent in parents {
                    model.withdraw(parent, cx);
                }
            });
        }
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// `key`를 펼쳤을 때 트리가 원하는 자리: `key` 자신(연결된 행이면 빼고, 스키마 목록은 모델이 원한다)과
    /// 그 아래에서 펼쳐 둔 노드들.
    fn wanted_by(&self, live: LiveKey, key: TreeKey, cx: &App) -> Vec<Parent> {
        let mut wanted = match key {
            TreeKey::Live => Vec::new(),
            TreeKey::Node(id) => vec![Parent::Node(id)],
        };
        let (Some(tree), Some(entry)) = (self.tree(live, cx), self.live(live)) else {
            return wanted;
        };
        let mut stack = vec![key.parent()];
        while let Some(parent) = stack.pop() {
            for &child in tree.children(parent) {
                if entry.expanded.contains(&TreeKey::Node(child)) {
                    wanted.push(Parent::Node(child));
                    stack.push(Parent::Node(child));
                }
            }
        }
        wanted
    }

    fn retry(&mut self, live: LiveKey, parent: Parent, cx: &mut Context<Self>) {
        if let Some(model) = self.model(live).cloned() {
            model.update(cx, |model, cx| model.retry(parent, cx));
        }
    }

    /// Enter·두 번 누르기가 펼치거나 접는 노드인지(스키마, 폴더). 아니면 [`Self::open_node`]를 한다.
    fn toggles_on_activate(&self, live: LiveKey, id: NodeId, cx: &App) -> bool {
        self.tree(live, cx)
            .is_some_and(|tree| tree.node(id).kind.toggles_on_activate())
    }

    /// 이름이 없는 객체(SQLite 제약)인지. 이름 복사를 끈 채로 보인다.
    fn is_unnamed(&self, live: LiveKey, id: NodeId, cx: &App) -> bool {
        self.tree(live, cx).is_some_and(|tree| {
            matches!(
                tree.node(id).kind,
                NodeKind::Object {
                    naming: Naming::Unnamed,
                    ..
                }
            )
        })
    }

    fn select(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(key);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn on_nav(&mut self, key: NavKey, cx: &mut Context<Self>) {
        let current = self.selected_index(cx);
        let nav = match self.query {
            Some(_) => navigate_found(&self.rows, current, key),
            None => navigate(
                &self.rows,
                current,
                key,
                &self.live_trees(cx),
                &self.layout(cx),
            ),
        };
        let spot = |spot: Spot| self.lives.get(spot.live).map(|live| (live.key, spot.key));
        match nav {
            Nav::Select(ix) => {
                if let Some(row) = self.rows.get(ix).copied() {
                    self.selected = self.row_key(row, cx);
                    self.list.scroll_to_reveal_item(ix);
                    cx.notify();
                }
            }
            Nav::Expand(at) => {
                if let Some(at) = spot(at) {
                    self.expand(at, cx);
                }
            }
            Nav::Collapse(at) => {
                if let Some(at) = spot(at) {
                    self.collapse(at, cx);
                }
            }
            Nav::ExpandFolder(index) | Nav::CollapseFolder(index) => {
                let id = self
                    .store
                    .read(cx)
                    .list()
                    .folders()
                    .get(index)
                    .map(|f| f.id);
                if let Some(id) = id {
                    self.toggle_folder(id, cx);
                }
            }
            Nav::Stay => {}
        }
    }

    /// Enter. 연결 폴더는 펼치기·접기, 연결 행은 연결(고른 탭이 이미 쓰는 열린 연결은 다시 연결하지 않는다),
    /// 스키마와 객체 폴더는 펼치기·접기, 관계는 데이터 보기(#154), 열·객체는 이름 넣기, 실패 행은 다시 불러오기다.
    fn activate(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self
            .selected_index(cx)
            .and_then(|ix| self.rows.get(ix).copied())
        else {
            return;
        };
        let key_of = |live: usize| self.lives.get(live).map(|live| live.key);
        match row {
            PanelRow::Folder { .. } if !self.folds() => {}
            PanelRow::Folder { index, .. } => {
                let id = self
                    .store
                    .read(cx)
                    .list()
                    .folders()
                    .get(index)
                    .map(|f| f.id);
                if let Some(id) = id {
                    self.toggle_folder(id, cx);
                }
            }
            PanelRow::Connection { index, .. } => {
                let Some((id, known)) = self
                    .store
                    .read(cx)
                    .profiles()
                    .get(index)
                    .map(|profile| (profile.id, self.driver_match(profile).usable()))
                else {
                    return;
                };
                let key = LiveKey::Saved(id);
                if known && self.activates(key) {
                    cx.emit(PanelEvent::Connect(key));
                }
            }
            PanelRow::Database { live, .. } => {
                if let Some(key) = key_of(live) {
                    self.connect_database(key, cx);
                }
            }
            PanelRow::Node { live, id, .. } => {
                let Some(live) = key_of(live) else {
                    return;
                };
                if self.toggles_on_activate(live, id, cx) {
                    if self.folds() {
                        self.toggle((live, TreeKey::Node(id)), cx);
                    }
                } else {
                    self.open_node(live, id, cx);
                }
            }
            PanelRow::Failed { live, parent, .. } => {
                if let Some(live) = key_of(live) {
                    self.retry(live, parent, cx);
                }
            }
            PanelRow::Probe { .. }
            | PanelRow::Loading { .. }
            | PanelRow::Empty { .. }
            | PanelRow::TreeStatus { .. } => {}
        }
    }

    /// 연 DB의 행이나 폴더 안의 DB 이름을 두 번 누르거나 Enter를 눌렀다. 연결 행과 같다([`Self::activates`]).
    fn connect_database(&mut self, key: LiveKey, cx: &mut Context<Self>) {
        let usable = key.saved().is_some_and(|id| self.can_connect(id, cx));
        if usable && self.activates(key) {
            cx.emit(PanelEvent::Connect(key));
        }
    }

    /// 노드의 이름을 SQL에 넣을 글자로 만든다(따옴표 포함). 이름 넣기와 이름 복사가 같은 글자를 쓴다.
    ///
    /// 관계는 늘 `스키마.이름`이다(Task #24 수행계획서 3.7절). 객체는 그 DB의 이름 범위를 따른다: 스키마 안의
    /// 이름(함수, PostgreSQL 인덱스, MySQL 트리거 등)은 `스키마.이름`, 관계 안의 이름은 이름만이다(Task #69
    /// 수행계획서 3.5절). 폴더와 이름이 없는 객체는 `None`이다.
    fn name_text(&self, live: LiveKey, id: NodeId, cx: &App) -> Option<String> {
        let model = self.model(live)?.read(cx);
        let (tree, dialect) = (model.tree(), model.dialect());
        let node = tree.node(id);
        let qualified = |owner: Parent| {
            let Parent::Node(schema) = owner else {
                return None;
            };
            Some(qualified_name(&tree.node(schema).name, &node.name, dialect))
        };
        match &node.kind {
            NodeKind::Database | NodeKind::Schema | NodeKind::Column { .. } => {
                Some(quote_identifier(&node.name, dialect).into_owned())
            }
            NodeKind::Relation(_) => qualified(tree.parent(id)),
            NodeKind::Databases
            | NodeKind::Group(_)
            | NodeKind::Object {
                naming: Naming::Unnamed,
                ..
            } => None,
            NodeKind::Object {
                naming: Naming::Named,
                ..
            } => {
                let (InspectTarget::Object { schema, group, .. }, _) = tree.inspect_target(id)?
                else {
                    return None;
                };
                Some(scoped_name(
                    tree.name_scope(group),
                    &schema,
                    &node.name,
                    dialect,
                ))
            }
        }
    }

    /// 노드를 객체 패널에 열 요청. 관계는 `열` 탭, 다른 객체는 `DDL` 탭으로 연다. 관계와 객체가 아니면 `None`이다.
    pub fn inspect_request(&self, live: LiveKey, id: NodeId, cx: &App) -> Option<InspectRequest> {
        let tree = self.tree(live, cx)?;
        let (target, groups) = tree.inspect_target(id)?;
        let (title, subtitle, tab) = match (&target, &tree.node(id).kind) {
            (InspectTarget::Relation { schema, name, kind }, _) => (
                relation_title(*kind, schema, name),
                None,
                ObjectTab::Columns,
            ),
            (
                InspectTarget::Object {
                    schema,
                    relation,
                    group,
                    name,
                    ..
                },
                NodeKind::Object { detail, naming },
            ) => {
                // 이름이 없는 객체는 트리 행처럼 설명을 이름 자리에 두고, 함수는 인자를 붙여 겹친 정의를 가른다.
                let text = object_detail_text(detail);
                let shown = match (naming, &**detail) {
                    (Naming::Unnamed, _) => text.unwrap_or_default(),
                    (Naming::Named, ObjectDetail::Routine { .. }) => {
                        format!("{name}{}", text.unwrap_or_default())
                    }
                    (Naming::Named, _) => name.to_string(),
                };
                let at = match relation {
                    Some(relation) => format!("{schema}.{relation}"),
                    None => schema.to_string(),
                };
                (
                    format!("{} {shown}", group_item_text(*group)),
                    Some(at),
                    ObjectTab::Ddl,
                )
            }
            _ => return None,
        };
        Some(InspectRequest {
            live,
            target,
            groups,
            title,
            subtitle,
            tab,
        })
    }

    /// Alt+Enter. 고른 관계나 객체를 객체 패널에 연다.
    fn inspect_selected(&mut self, cx: &mut Context<Self>) {
        let Some(RowKey::Node(live, id)) = self.acting(cx) else {
            return;
        };
        if let Some(request) = self.inspect_request(live, id, cx) {
            cx.emit(PanelEvent::Inspect(request));
        }
    }

    /// Shift+Enter. 고른 노드의 이름을 에디터에 넣게 한다. 관계도 데이터를 열지 않고 이름만 넣는다(#154).
    fn insert_selected_name(&mut self, cx: &mut Context<Self>) {
        if let Some(RowKey::Node(live, id)) = self.acting(cx) {
            self.insert_name(live, id, cx);
        }
    }

    /// `live` 연결의 트리 모델(객체 패널이 조회를 보낸다). 트리가 없으면 `None`이다.
    pub fn catalog(&self, live: LiveKey) -> Option<&Entity<CatalogModel>> {
        self.model(live)
    }

    /// `SQL 넣기` 하위 메뉴의 항목(#164): 문장 이름과 그 요청. 관계가 아니면 비어 있다. 구체화 뷰는 행을 바꿀 수 없어 `SELECT`만
    /// 있다.
    fn statement_items(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Vec<(&'static str, PanelEvent)> {
        let Some(model) = self.model(live) else {
            return Vec::new();
        };
        let model = model.read(cx);
        let tree = model.tree();
        let node = tree.node(id);
        let (NodeKind::Relation(kind), Parent::Node(schema)) = (&node.kind, tree.parent(id)) else {
            return Vec::new();
        };
        let (schema, dialect) = (&*tree.node(schema).name, model.dialect());
        let select = PanelEvent::InsertSelect {
            sql: preview_select(schema, &node.name, dialect),
            dialect,
        };
        let mut items = vec![("SELECT", select)];
        if *kind != RelationKind::MaterializedView {
            let (schema, relation) = (Arc::<str>::from(schema), Arc::<str>::from(&*node.name));
            items.extend(
                [
                    ("INSERT", StatementKind::Insert),
                    ("UPDATE", StatementKind::Update),
                    ("DELETE", StatementKind::Delete),
                ]
                .map(|(name, kind)| {
                    let request = TemplateRequest {
                        live,
                        kind,
                        schema: Arc::clone(&schema),
                        relation: Arc::clone(&relation),
                    };
                    (name, PanelEvent::InsertTemplate(request))
                }),
            );
        }
        items
    }

    /// 테이블에 CSV를 가져올 요청(#169). 읽기 전용 연결이면 `Err`이고, 행을 넣을 테이블이 아니면 `None`이다.
    fn csv_request(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Option<Result<TableRequest, ReadOnly>> {
        if !matches!(
            self.tree(live, cx)?.node(id).kind,
            NodeKind::Relation(
                RelationKind::Table | RelationKind::PartitionedTable | RelationKind::ForeignTable,
            )
        ) {
            return None;
        }
        if self.is_read_only(live) {
            return Some(Err(ReadOnly));
        }
        self.table_request(live, id, cx).map(Ok)
    }

    fn is_read_only(&self, live: LiveKey) -> bool {
        matches!(
            self.status_of(live),
            Some(ConnectionStatus::Connected {
                access: AccessMode::ReadOnly,
                ..
            })
        )
    }

    /// 도구로 백업하고 복원하는 가장 큰 것(#171). 연결되지 않았거나 드라이버에 그런 도구가 없으면 `None`이다.
    fn backup_unit(&self, live: LiveKey, cx: &App) -> Option<BackupUnit> {
        let Some(ConnectionStatus::Connected { .. }) = self.status_of(live) else {
            return None;
        };
        let profile = self.store.read(cx).profile(live.saved()?)?;
        match match_driver(&self.drivers, profile) {
            DriverMatch::Usable(choice) => choice.backup,
            DriverMatch::Missing | DriverMatch::Mismatch => None,
        }
    }

    /// `scope`를 백업하는 항목. 복원은 도구가 한 번에 다루는 가장 큰 것에만 한다.
    fn backup_items(
        &self,
        live: LiveKey,
        scope: &BackupScope,
        unit: BackupUnit,
    ) -> Vec<(Text, Result<BackupRequest, ReadOnly>)> {
        let request = |purpose| BackupRequest {
            live,
            purpose,
            scope: scope.clone(),
        };
        let whole = matches!(
            (scope, unit),
            (BackupScope::Database, BackupUnit::Database)
                | (BackupScope::Schema(_), BackupUnit::Schema)
        );
        let restore = whole.then(|| {
            let restore = if self.is_read_only(live) {
                Err(ReadOnly)
            } else {
                Ok(request(Purpose::Restore))
            };
            (MENU_RESTORE, restore)
        });
        std::iter::once((MENU_BACKUP, Ok(request(Purpose::Backup))))
            .chain(restore)
            .collect()
    }

    /// 연결 행과 연 DB 행의 백업과 복원. DB마다 따로 백업하는 드라이버에만 있다.
    fn database_backup(
        &self,
        live: LiveKey,
        cx: &App,
    ) -> Vec<(Text, Result<BackupRequest, ReadOnly>)> {
        match self.backup_unit(live, cx) {
            Some(unit @ BackupUnit::Database) => {
                self.backup_items(live, &BackupScope::Database, unit)
            }
            Some(BackupUnit::Schema) | None => Vec::new(),
        }
    }

    /// 스키마와 관계 행의 백업과 복원. 다른 행이면 비어 있다.
    fn node_backup(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Vec<(Text, Result<BackupRequest, ReadOnly>)> {
        let (Some(unit), Some(tree)) = (self.backup_unit(live, cx), self.tree(live, cx)) else {
            return Vec::new();
        };
        let node = tree.node(id);
        let scope = match (&node.kind, tree.parent(id)) {
            (NodeKind::Schema, _) => BackupScope::Schema(node.name.to_string()),
            (NodeKind::Relation(_), Parent::Node(schema)) => BackupScope::Relation {
                schema: tree.node(schema).name.to_string(),
                name: node.name.to_string(),
            },
            _ => return Vec::new(),
        };
        self.backup_items(live, &scope, unit)
    }

    /// 스키마 행과 테이블 행의 다이어그램 보기(#173). 뷰는 외래 키가 없어 넣지 않는다.
    fn diagram_item(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Option<(Text, Result<PanelEvent, ReadOnly>)> {
        let tree = self.tree(live, cx)?;
        let node = tree.node(id);
        let (schema, table) = match (&node.kind, tree.parent(id)) {
            (NodeKind::Schema, _) => (&node.name, None),
            (
                NodeKind::Relation(
                    RelationKind::Table
                    | RelationKind::PartitionedTable
                    | RelationKind::ForeignTable,
                ),
                Parent::Node(schema),
            ) => (&tree.node(schema).name, Some(Arc::from(&*node.name))),
            _ => return None,
        };
        let request = DiagramRequest {
            live,
            schema: Arc::from(&**schema),
            table,
        };
        Some((MENU_DIAGRAM, Ok(PanelEvent::Diagram(request))))
    }

    /// 서버에 볼 세션이 있는지(#175). 파일로 여는 DB에는 없다.
    fn has_sessions(&self, live: LiveKey, cx: &App) -> bool {
        self.catalog(live)
            .is_some_and(|model| model.read(cx).session_tools() != SessionTools::None)
    }

    /// 그릴 서버 상태가 있는지(#176).
    fn has_status(&self, live: LiveKey, cx: &App) -> bool {
        self.catalog(live)
            .is_some_and(|model| model.read(cx).status_graphs().is_some())
    }

    /// 스키마 행과 테이블, 뷰 행의 구조 비교(#174).
    fn compare_item(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Option<(Text, Result<PanelEvent, ReadOnly>)> {
        let tree = self.tree(live, cx)?;
        let node = tree.node(id);
        let (schema, relation) = match (&node.kind, tree.parent(id)) {
            (NodeKind::Schema, _) => (&node.name, None),
            (NodeKind::Relation(_), Parent::Node(schema)) => {
                (&tree.node(schema).name, Some(Arc::from(&*node.name)))
            }
            _ => return None,
        };
        let request = CompareRequest {
            live,
            schema: Arc::from(&**schema),
            relation,
        };
        Some((MENU_COMPARE, Ok(PanelEvent::Compare(request))))
    }

    /// 스키마 행의 테이블 만들기, 테이블 행의 구조 바꾸기(#172). 외부 테이블은 다른 서버의 것이라 바꾸지 않는다.
    fn design_items(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Option<(Text, Result<PanelEvent, ReadOnly>)> {
        let model = self.model(live)?.read(cx);
        if !supports(model.dialect(), DesignFeature::Tables) {
            return None;
        }
        let tree = model.tree();
        let node = tree.node(id);
        let (label, schema, table) = match (&node.kind, tree.parent(id)) {
            (NodeKind::Schema, _) => (MENU_CREATE_TABLE, node, None),
            (
                NodeKind::Relation(RelationKind::Table | RelationKind::PartitionedTable),
                Parent::Node(schema),
            ) => (
                MENU_CHANGE_TABLE,
                tree.node(schema),
                Some(Arc::from(&*node.name)),
            ),
            _ => return None,
        };
        let request = DesignRequest {
            live,
            schema: Arc::from(&*schema.name),
            table,
        };
        Some((
            label,
            self.unless_read_only(live, PanelEvent::DesignTable(request)),
        ))
    }

    /// 관계와 객체 행의 이름 바꾸기와 삭제(#172). 그 DB에서 할 수 없는 일은 넣지 않는다.
    fn object_items(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Vec<(Text, Result<PanelEvent, ReadOnly>)> {
        let Some(model) = self.model(live).map(|model| model.read(cx)) else {
            return Vec::new();
        };
        let (Some(inspect), dialect) = (self.inspect_request(live, id, cx), model.dialect()) else {
            return Vec::new();
        };
        let target = match (&inspect.target, &model.tree().node(id).kind) {
            (InspectTarget::Relation { schema, name, kind }, _) => AlterTarget::Relation {
                schema: Arc::clone(schema),
                name: Arc::clone(name),
                kind: *kind,
            },
            (
                InspectTarget::Object {
                    schema,
                    relation,
                    name,
                    ..
                },
                NodeKind::Object { detail, naming },
            ) => AlterTarget::Object {
                schema: Arc::clone(schema),
                relation: relation.clone(),
                object: Box::new(ObjectInfo {
                    name: (*naming == Naming::Named).then(|| (**name).into()),
                    detail: (**detail).clone(),
                }),
            },
            _ => return Vec::new(),
        };
        let title = match &inspect.subtitle {
            Some(at) => format!("{} · {at}", inspect.title),
            None => inspect.title,
        };
        let renames = target.rename_sql("x", dialect).is_some();
        let drops = can_drop(target.drop_target(), dialect);
        [
            (renames, MENU_RENAME_OBJECT, ObjectWork::Rename),
            (drops, MENU_DROP_OBJECT, ObjectWork::Drop),
        ]
        .into_iter()
        .filter(|(possible, ..)| *possible)
        .map(|(_, label, work)| {
            let request = ObjectRequest {
                live,
                work,
                target: target.clone(),
                title: title.clone(),
            };
            (
                label,
                self.unless_read_only(live, PanelEvent::AlterObject(request)),
            )
        })
        .collect()
    }

    /// 스키마, 관계, 인덱스, 트리거 행의 유지보수 작업(#177): 메뉴 글과 요청. 그 서버에서 되는 일만 있다.
    fn maintenance_items(
        &self,
        live: LiveKey,
        id: NodeId,
        cx: &App,
    ) -> Vec<(String, Result<PanelEvent, ReadOnly>)> {
        let Some(model) = self.model(live).map(|model| model.read(cx)) else {
            return Vec::new();
        };
        let Some((target, title)) = maintenance_target(model.tree(), id) else {
            return Vec::new();
        };
        let tools = model.maintenance().iter();
        tools
            .filter(|tool| tool.applies(&target))
            .map(|&tool| {
                let request = MaintenanceRequest {
                    live,
                    tool,
                    target: target.clone(),
                    title: title.clone(),
                };
                (
                    format!("{}…", tool.label.get()),
                    self.unless_read_only(live, PanelEvent::Maintain(request)),
                )
            })
            .collect()
    }

    /// 읽기 전용 연결에서는 할 수 없는 일.
    fn unless_read_only(&self, live: LiveKey, event: PanelEvent) -> Result<PanelEvent, ReadOnly> {
        if self.is_read_only(live) {
            Err(ReadOnly)
        } else {
            Ok(event)
        }
    }

    /// 관계(테이블, 뷰 등)를 가리키는 요청. 관계가 아니면 `None`이다.
    fn table_request(&self, live: LiveKey, id: NodeId, cx: &App) -> Option<TableRequest> {
        let tree = self.tree(live, cx)?;
        let node = tree.node(id);
        let (NodeKind::Relation(_), Parent::Node(schema)) = (&node.kind, tree.parent(id)) else {
            return None;
        };
        Some(TableRequest {
            live,
            schema: Arc::from(&*tree.node(schema).name),
            relation: Arc::from(&*node.name),
        })
    }

    /// 관계의 데이터를 여는 요청(#154). 관계가 아니면 `None`이다.
    fn data_request(&self, live: LiveKey, id: NodeId, cx: &App) -> Option<PanelEvent> {
        let model = self.model(live)?.read(cx);
        let tree = model.tree();
        let node = tree.node(id);
        let (NodeKind::Relation(_), Parent::Node(schema)) = (&node.kind, tree.parent(id)) else {
            return None;
        };
        Some(PanelEvent::OpenData {
            live,
            name: node.name.to_string(),
            sql: table_select(&tree.node(schema).name, &node.name, model.dialect()),
        })
    }

    /// 스키마와 관계 행의 `데이터 찾기…`가 여는 것(#168). 다른 행이면 `None`이다.
    fn find_data_request(&self, live: LiveKey, id: NodeId, cx: &App) -> Option<PanelEvent> {
        let tree = self.tree(live, cx)?;
        let node = tree.node(id);
        let (schema, relation) = match (&node.kind, tree.parent(id)) {
            (NodeKind::Schema, _) => (&node.name, None),
            (NodeKind::Relation(_), Parent::Node(schema)) => {
                (&tree.node(schema).name, Some(&*node.name))
            }
            _ => return None,
        };
        let start = DataStart {
            schema: (&**schema).into(),
            relation: relation.map(Into::into),
        };
        Some(PanelEvent::FindData { live, start })
    }

    /// Enter·두 번 누르기: 관계는 데이터를 열고(#154), 다른 DB는 연결하고(#161), 열과 객체는 이름을 에디터에 넣는다.
    fn open_node(&mut self, live: LiveKey, id: NodeId, cx: &mut Context<Self>) {
        if let Some(database) = self.listed_database(live, id, cx) {
            self.connect_database(database, cx);
            return;
        }
        match self.data_request(live, id, cx) {
            Some(request) => cx.emit(request),
            None => self.insert_name(live, id, cx),
        }
    }

    /// 관계·열·객체의 이름을 에디터에 넣게 한다. 실행하지 않는다. 이름이 없으면 아무것도 하지 않는다.
    fn insert_name(&mut self, live: LiveKey, id: NodeId, cx: &mut Context<Self>) {
        if let Some(text) = self.name_text(live, id, cx) {
            cx.emit(PanelEvent::InsertName(text));
        }
    }

    /// `live`의 트리를 모두 다시 불러온다(#171, 복원한 뒤). 연결이 끊겼으면 아무것도 하지 않는다.
    pub fn refresh_all(&mut self, live: LiveKey, cx: &mut Context<Self>) {
        self.refresh(live, Parent::Root, cx);
    }

    /// 그 자리와, 그 아래에서 펼쳐 둔 자리를 다시 불러온다. 펼친 채로 둔다.
    fn refresh(&mut self, live: LiveKey, parent: Parent, cx: &mut Context<Self>) {
        let (Some(model), Some(entry)) = (self.model(live).cloned(), self.live(live)) else {
            return;
        };
        let expanded = entry.expanded.clone();
        model.update(cx, |model, cx| {
            model.refresh(parent, |parent| expanded.contains(&tree_key(parent)), cx);
        });
    }

    /// 오른쪽 클릭 메뉴를 열 때 그 행을 고른다. 포커스는 메뉴가 가져간다.
    fn mark_selected(&mut self, key: RowKey, cx: &mut Context<Self>) {
        self.selected = Some(key);
        cx.notify();
    }

    /// 목록의 `ix`번째 행을 그린다. 가상 목록이 보이는 행에만 부른다.
    fn render_row(
        &self,
        ix: usize,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let Some(row) = self.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        let selected = self
            .row_key(row, cx)
            .is_some_and(|key| self.selected == Some(key));
        let theme = cx.theme();
        let key_of = |live: usize| self.lives.get(live).map(|live| live.key);
        match row {
            PanelRow::Folder { index, depth } => {
                self.render_folder((index, depth), selected, entity, window, cx)
            }
            PanelRow::Connection { index, depth } => {
                self.render_connection((index, depth), selected, entity, window, cx)
            }
            PanelRow::Database { live: slot, depth } => {
                self.render_database((slot, depth), selected, entity, window, cx)
            }
            PanelRow::Probe { index } => self.render_probe(index, selected, entity, window, cx),
            PanelRow::Node {
                live: slot,
                id,
                depth,
                fold,
            } => match key_of(slot) {
                Some(live) => {
                    self.render_node((slot, live), id, depth, fold, selected, entity, window, cx)
                }
                None => div().into_any_element(),
            },
            PanelRow::Loading {
                live: slot,
                parent,
                depth,
            } => placeholder(
                LOADING_TEXT.get(),
                ("tree-loading", element_slot(slot, parent_slot(parent))),
                depth,
                selected,
                cx,
            ),
            PanelRow::Empty {
                live: slot,
                parent,
                depth,
            } => placeholder(
                EMPTY_TEXT.get(),
                ("tree-empty", element_slot(slot, parent_slot(parent))),
                depth,
                selected,
                cx,
            ),
            PanelRow::Failed {
                live: slot,
                parent,
                depth,
            } => self.render_failed((slot, parent, depth), selected, entity, window, cx),
            PanelRow::TreeStatus { live: slot, depth } => {
                let text = key_of(slot)
                    .and_then(|live| self.model(live))
                    .map_or_else(String::new, |model| {
                        tree_status_text(model.read(cx).status())
                    });
                indent(depth)
                    .when(selected, |row| row.bg(theme.accent))
                    .child(
                        Label::new(text)
                            .id(slot_element("tree-status", slot))
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(theme.danger),
                    )
                    .into_any_element()
            }
        }
    }

    /// 펼친 자리의 자식을 불러오지 못한 행. 누르면 다시 불러온다.
    fn render_failed(
        &self,
        (slot, parent, depth): (usize, Parent, usize),
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let Some(live) = self.lives.get(slot).map(|live| live.key) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let reason = self
            .tree(live, cx)
            .and_then(|tree| match tree.state(parent) {
                LoadState::Failed(message) => Some(failed_text(message)),
                _ => None,
            });
        let at = element_slot(slot, parent_slot(parent));
        indent(depth)
            .id(("tree-failed-row", at))
            .cursor_pointer()
            .when(selected, |row| row.bg(theme.accent))
            .child(
                Label::new(reason.unwrap_or_default())
                    .id(("tree-failed", at))
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(theme.danger),
            )
            .on_click(
                window.listener_for(entity, move |panel, _: &ClickEvent, window, cx| {
                    panel.select(RowKey::Placeholder(live, tree_key(parent)), window, cx);
                    panel.retry(live, parent, cx);
                }),
            )
            .test_support()
            .into_any_element()
    }

    fn render_connection(
        &self,
        (index, depth): (usize, usize),
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let Some(profile) = store.profiles().get(index) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let id = profile.id;
        let key = LiveKey::Saved(id);
        let live = self.live(key);
        let status = live.map(|live| &live.status);
        let connected = matches!(status, Some(ConnectionStatus::Connected { .. }));
        let name = row_name(&profile.name, status);
        let tabs = live.map_or(0, |live| live.tabs);
        let marks = row_marks(live.map(|live| &live.status));
        let matched = self.driver_match(profile);
        let known = matched.usable();
        let target = target_line(
            row_target_text(matched, profile),
            &profile.target,
            index,
            muted,
        );
        let production = profile.tag == ConnectionTag::Production;
        let hidden = self.hidden_databases(id);
        let slot = self.lives.iter().position(|live| live.key == key);
        let toggle = slot.filter(|_| self.model(key).is_some()).map(|slot| {
            self.render_toggle(
                slot_element("conn-toggle", slot),
                (key, TreeKey::Live),
                entity,
                window,
            )
        });
        let row = div()
            .id(("conn-item", index))
            .px_2()
            .py_1()
            .rounded_md()
            .overflow_hidden()
            .when(selected, |item| item.bg(cx.theme().accent))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .children(toggle)
                    .when(production, |row| {
                        row.child(production_tag(("conn-tag", index), cx))
                    })
                    .when(connected, |row| {
                        row.child(connected_dot(&profile.name, ("conn-dot", index), cx))
                    })
                    .child(Label::new(name).id(("conn-name", index)).text_ellipsis())
                    .when(tabs > 0, |row| {
                        row.child(row_note(tab_count_text(tabs), ("conn-tabs", index), cx))
                    })
                    .when(hidden > 0, |row| {
                        row.child(row_note(
                            databases_open_text(hidden),
                            ("conn-databases", index),
                            cx,
                        ))
                    })
                    .when_some(marks.transaction, |row, text| {
                        row.child(transaction_badge(text, ("conn-tx", index), cx))
                    }),
            )
            .child(target)
            .when_some(marks.error, |row, text| {
                row.child(error_line(text, ("conn-error", index), cx))
            })
            .on_click(
                window.listener_for(entity, move |panel, event: &ClickEvent, window, cx| {
                    panel.select(RowKey::Connection(id), window, cx);
                    if event.click_count() >= 2 && known && panel.activates(key) {
                        cx.emit(PanelEvent::Connect(key));
                    }
                }),
            )
            .test_support();
        let panel = entity.downgrade();
        let menu = ConnectionMenu {
            id,
            known,
            live: self.can_disconnect(key),
            tree: self.model(key).is_some(),
        };
        div()
            .pl(indent_width(depth))
            .child(row)
            .context_menu(move |menu_view, window, cx| {
                connection_menu(menu_view, &panel, menu, window, cx)
            })
            .into_any_element()
    }

    /// 저장된 연결의 서버에서 연 다른 DB의 행(#161). 표시와 누르기는 연결 행과 같다. 대상 줄은 없다(이름이 DB이고 서버는
    /// 위의 연결 행에 있다).
    fn render_database(
        &self,
        (slot, depth): (usize, usize),
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let Some((live, id, database)) = self.lives.get(slot).and_then(|live| match live.key {
            LiveKey::Database(id, database) => Some((live, id, database)),
            LiveKey::Saved(_) | LiveKey::Probe(_) => None,
        }) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let key = live.key;
        let database = display_label(&database.name(), NAME_CHARS);
        let connected = matches!(live.status, ConnectionStatus::Connected { .. });
        let production = self
            .store
            .read(cx)
            .profile(id)
            .is_some_and(|profile| profile.tag == ConnectionTag::Production);
        let marks = row_marks(Some(&live.status));
        let toggle = live.catalog.as_ref().map(|_| {
            self.render_toggle(
                ("db-toggle", slot).into(),
                (key, TreeKey::Live),
                entity,
                window,
            )
        });
        let row = div()
            .id(("db-item", slot))
            .px_2()
            .py_0p5()
            .rounded_md()
            .overflow_hidden()
            .when(selected, |item| item.bg(theme.accent))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .children(toggle)
                    .when(production, |row| {
                        row.child(production_tag(("db-tag", slot), cx))
                    })
                    .when(connected, |row| {
                        row.child(connected_dot(&database, ("db-dot", slot), cx))
                    })
                    .child(
                        Label::new(row_name(&database, Some(&live.status)))
                            .id(("db-name", slot))
                            .text_sm()
                            .text_ellipsis(),
                    )
                    .when(live.tabs > 0, |row| {
                        row.child(row_note(tab_count_text(live.tabs), ("db-tabs", slot), cx))
                    })
                    .when_some(marks.transaction, |row, text| {
                        row.child(transaction_badge(text, ("db-tx", slot), cx))
                    }),
            )
            .when_some(marks.error, |row, text| {
                row.child(error_line(text, ("db-error", slot), cx))
            })
            .on_click(
                window.listener_for(entity, move |panel, event: &ClickEvent, window, cx| {
                    panel.select(RowKey::of(key), window, cx);
                    if event.click_count() >= 2 {
                        panel.connect_database(key, cx);
                    }
                }),
            )
            .test_support();
        let panel = entity.downgrade();
        div()
            .pl(indent_width(depth))
            .child(row)
            .context_menu(move |menu, _, cx| database_menu(menu, &panel, key, cx))
            .into_any_element()
    }

    /// 연결 폴더 행(#73): 펼침 화살표, 이름, 접혀 있으면 안의 열린 연결 수. 누르면 고르고 두 번 누르면 펼치거나
    /// 접는다.
    fn render_folder(
        &self,
        (index, depth): (usize, usize),
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let Some(folder) = store.list().folders().get(index) else {
            return div().into_any_element();
        };
        let id = folder.id;
        let theme = cx.theme();
        let open = !self.collapsed.contains(&id);
        let hidden = if open {
            HiddenOpen::default()
        } else {
            self.open_inside(id, cx)
        };
        let toggle = if self.folds() {
            div()
                .id(("folder-toggle", index))
                .w(TOGGLE_WIDTH)
                .flex_none()
                .cursor_pointer()
                .child(if open { "▾" } else { "▸" })
                .on_click(
                    window.listener_for(entity, move |panel, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        panel.toggle_folder(id, cx);
                    }),
                )
                .test_support()
                .into_any_element()
        } else {
            toggle_space()
        };
        // 연결 행과 같은 모양(바깥 들여쓰기, 안쪽 여백)이라 화살표가 연결 행과 줄을 맞춘다.
        let row = h_flex()
            .id(("folder-item", index))
            .min_w_0()
            .px_2()
            .py_1()
            .gap_1()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |row| row.bg(theme.accent))
            .child(toggle)
            .child(
                Label::new(folder.name.clone())
                    .id(("folder-name", index))
                    .min_w_0()
                    .text_ellipsis(),
            )
            // 숨은 열린 운영 연결은 연결 행과 같은 운영 표시로 알린다(CLAUDE.md 7절).
            .when(hidden.production > 0, |row| {
                row.child(production_tag(("folder-tag", index), cx))
            })
            .when(hidden.open > 0, |row| {
                row.child(row_note(
                    folder_open_text(hidden.open),
                    ("folder-open", index),
                    cx,
                ))
            })
            .on_click(
                window.listener_for(entity, move |panel, event: &ClickEvent, window, cx| {
                    panel.select(RowKey::Folder(id), window, cx);
                    if event.click_count() >= 2 && panel.folds() {
                        panel.toggle_folder(id, cx);
                    }
                }),
            )
            .test_support();
        let panel = entity.downgrade();
        div()
            .pl(indent_width(depth))
            .child(row)
            .context_menu(move |menu, window, cx| folder_menu(menu, &panel, id, window, cx))
            .into_any_element()
    }

    fn render_probe(
        &self,
        index: usize,
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let key = LiveKey::Probe(index);
        let status = self.live(key).map(|live| &live.status);
        let marks = row_marks(status);
        let connected = matches!(status, Some(ConnectionStatus::Connected { .. }));
        let base = probe_name(index);
        let name = row_name(&base, status);
        let slot = self.lives.iter().position(|live| live.key == key);
        let toggle = slot.filter(|_| self.model(key).is_some()).map(|slot| {
            self.render_toggle(
                slot_element("conn-toggle", slot),
                (key, TreeKey::Live),
                entity,
                window,
            )
        });
        div()
            .id(slot_element("conn-probe", index))
            .px_2()
            .py_1()
            .rounded_md()
            .overflow_hidden()
            .when(selected, |item| item.bg(cx.theme().accent))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .children(toggle)
                    .when(connected, |row| {
                        row.child(connected_dot(
                            &base,
                            slot_element("conn-probe-dot", index),
                            cx,
                        ))
                    })
                    .child(
                        Label::new(name)
                            .id(slot_element("conn-probe-name", index))
                            .text_ellipsis(),
                    )
                    .when_some(marks.transaction, |row, text| {
                        row.child(transaction_badge(
                            text,
                            slot_element("conn-probe-tx", index),
                            cx,
                        ))
                    }),
            )
            .child(
                Label::new(self.probes.get(index).cloned().unwrap_or_default())
                    .id(slot_element("conn-probe-target", index))
                    .text_xs()
                    .text_color(muted)
                    .text_ellipsis(),
            )
            .when_some(marks.error, |row, text| {
                row.child(error_line(
                    text,
                    slot_element("conn-probe-error", index),
                    cx,
                ))
            })
            .on_click(
                window.listener_for(entity, move |panel, _: &ClickEvent, window, cx| {
                    panel.select(RowKey::Probe(index), window, cx);
                }),
            )
            .test_support()
            .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "행 하나를 그리는 데 행의 값과 그리기 문맥이 함께 든다"
    )]
    fn render_node(
        &self,
        (slot, live): (usize, LiveKey),
        id: NodeId,
        depth: usize,
        fold: Fold,
        selected: bool,
        entity: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let Some(model) = self.model(live) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let node = model.read(cx).tree().node(id);
        let (name, detail) = node_texts(&node.name, &node.kind);
        let toggles = node.kind.toggles_on_activate();
        let expandable = fold == Fold::Expandable;
        let at = element_slot(slot, id.0 as usize);
        let key = TreeKey::Node(id);
        let expanded = self.is_expanded((live, key));
        let row = indent(depth)
            .id(("tree-node", at))
            .gap_1()
            .when(selected, |row| row.bg(theme.accent))
            .role(Role::TreeItem)
            .aria_label(name.clone())
            .when(expandable, |row| row.aria_expanded(expanded))
            .map(|row| {
                if expandable {
                    row.child(self.render_toggle(
                        ("tree-toggle", at).into(),
                        (live, key),
                        entity,
                        window,
                    ))
                } else {
                    row.child(div().w(TOGGLE_WIDTH).flex_none())
                }
            })
            // 넘치는 글은 패널 끝에서 잘리지 않고 말줄임표로 끝난다. 흐린 글이 있으면 그것이 먼저 줄고, 이름은 행의
            // 70%를 넘을 때만 준다(열이 많은 인덱스에서도 이름이 보이게). 흐린 글이 없으면(이름 없는 제약) 이름이 줄어든다.
            .child(
                Label::new(name)
                    .id(("tree-name", at))
                    .map(|label| {
                        if detail.is_some() {
                            label.flex_none().max_w(relative(0.7))
                        } else {
                            label.min_w_0()
                        }
                    })
                    .text_sm()
                    .text_ellipsis(),
            )
            .children(detail.map(|detail| {
                Label::new(detail)
                    .id(("tree-detail", at))
                    .min_w_0()
                    .text_xs()
                    .text_ellipsis()
                    .text_color(theme.muted_foreground)
            }))
            .on_click(
                window.listener_for(entity, move |panel, event: &ClickEvent, window, cx| {
                    panel.select(RowKey::Node(live, id), window, cx);
                    if event.click_count() < 2 {
                        return;
                    }
                    // 스키마·폴더는 두 번 누르면 펼치거나 접고, 나머지는 데이터를 열거나 연결하거나 이름을 넣는다.
                    if toggles {
                        if panel.folds() {
                            panel.toggle((live, key), cx);
                        }
                    } else {
                        panel.open_node(live, id, cx);
                    }
                }),
            )
            .test_support();
        let panel = entity.downgrade();
        div()
            .child(row)
            .context_menu(move |menu, window, cx| {
                node_menu(menu, &panel, (live, id), fold, window, cx)
            })
            .into_any_element()
    }

    /// 펼침 화살표. 누르면 펼치거나 접고, 행의 누르기(고르기, 두 번 누르기)로 넘기지 않는다. 찾는 동안에는
    /// 화살표 없이 자리만 둔다(#85).
    fn render_toggle(
        &self,
        id: ElementId,
        spot: (LiveKey, TreeKey),
        entity: &Entity<Self>,
        window: &mut Window,
    ) -> AnyElement {
        if !self.folds() {
            return toggle_space();
        }
        let arrow = if self.is_expanded(spot) { "▾" } else { "▸" };
        div()
            .id(id)
            .w(TOGGLE_WIDTH)
            .flex_none()
            .cursor_pointer()
            .child(arrow)
            .on_click(
                window.listener_for(entity, move |panel, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    panel.toggle(spot, cx);
                }),
            )
            .test_support()
            .into_any_element()
    }
}

/// 펼침 화살표 자리. 화살표가 없는 행도 이름이 같은 줄에 선다.
fn toggle_space() -> AnyElement {
    div().w(TOGGLE_WIDTH).flex_none().into_any_element()
}

/// 유지보수할 객체와 창에 보일 이름(#177). 폴더, 열, 제약, 함수처럼 할 일이 없는 행이면 `None`이다.
fn maintenance_target(tree: &CatalogTree, id: NodeId) -> Option<(MaintenanceTarget, String)> {
    let node = tree.node(id);
    if node.kind == NodeKind::Schema {
        let target = MaintenanceTarget::Schema(Arc::from(&*node.name));
        return Some((target, node.name.to_string()));
    }
    match tree.inspect_target(id)?.0 {
        InspectTarget::Relation { schema, name, kind } => {
            let title = relation_title(kind, &schema, &name);
            let relation = RelationTarget { schema, name, kind };
            Some((MaintenanceTarget::Relation(relation), title))
        }
        InspectTarget::Object {
            schema,
            relation: Some(table),
            group,
            name,
            ..
        } => {
            let title = format!("{} {name} · {schema}.{table}", group_item_text(group));
            let relation = RelationTarget {
                kind: tree.relation_kind_above(id)?,
                schema,
                name: table,
            };
            let target = match group {
                ObjectGroup::Indexes => MaintenanceTarget::Index { relation, name },
                ObjectGroup::Triggers => MaintenanceTarget::Trigger { relation, name },
                _ => return None,
            };
            Some((target, title))
        }
        InspectTarget::Object { relation: None, .. } => None,
    }
}

/// 읽기 전용 연결이라 할 수 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ReadOnly;

/// 트리 노드의 오른쪽 클릭 메뉴. 관계: 데이터 보기, 이름 복사, 이름 넣기, SQL 넣기(하위 메뉴), CSV 가져오기(테이블), 정보
/// 보기, DDL 보기, 데이터 찾기, 다이어그램 보기(테이블, #173), 유지보수(하위 메뉴, #177), 구조 바꾸기(테이블), 이름 바꾸기와 삭제(#172), 새로고침. 다른
/// DB: 연결, 열려 있으면 끊기, 이름 복사. 스키마: 이름 복사, 데이터 찾기, 다이어그램 보기, 테이블 만들기, 새로고침. 폴더:
/// 새로고침. 열: 이름 복사. 객체: 이름 복사(이름이 없는 객체는 꺼 둔다), DDL 보기, 삭제. 메뉴를 열면 그 행을 고른다. 데이터
/// 보기만 `SELECT`를 실행하고(#154), 나머지는 글을 넣거나 복사하거나 보이기만 한다.
fn node_menu(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    (live, id): (LiveKey, NodeId),
    fold: Fold,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(entity) = panel.upgrade() else {
        return menu;
    };
    entity.update(cx, |panel, cx| {
        panel.mark_selected(RowKey::Node(live, id), cx);
    });
    let (database, data, name, unnamed, statements, inspect, tools, find) = {
        let view = entity.read(cx);
        (
            view.listed_database(live, id, cx)
                .map(|key| view.database_actions(key, cx)),
            view.data_request(live, id, cx),
            view.name_text(live, id, cx),
            view.is_unnamed(live, id, cx),
            view.statement_items(live, id, cx),
            view.inspect_request(live, id, cx),
            view.diagram_item(live, id, cx)
                .into_iter()
                .chain(view.compare_item(live, id, cx)),
            view.find_data_request(live, id, cx),
        )
    };
    let (csv, copy, backup, design, object) = {
        let view = entity.read(cx);
        (
            view.csv_request(live, id, cx),
            view.table_request(live, id, cx),
            view.node_backup(live, id, cx),
            view.design_items(live, id, cx),
            view.object_items(live, id, cx),
        )
    };
    let mut menu = menu;
    let relation = data.is_some();
    // 테이블과 뷰는 항목이 많아 비슷한 일끼리 줄로 나눈다. 다른 행은 많아야 일곱 개라 나누지 않는다.
    let divided = |menu: PopupMenu| if relation { menu.separator() } else { menu };
    let emit = |event: PanelEvent| {
        let panel = panel.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let event = event.clone();
            panel.update(cx, |_, cx| cx.emit(event)).ok();
        }
    };
    if let Some(actions) = database {
        menu = database_items(menu, panel, &actions);
    }
    if let Some(data) = data {
        menu = menu.item(PopupMenuItem::new(MENU_OPEN_DATA.get()).on_click(emit(data)));
    }
    if let Some(name) = name {
        let insert = relation.then(|| PanelEvent::InsertName(name.clone()));
        menu = menu.item(
            PopupMenuItem::new(MENU_COPY_NAME.get()).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            }),
        );
        // 열과 객체는 두 번 누르기와 Enter가 이름 넣기라 항목을 따로 두지 않는다.
        if let Some(insert) = insert {
            menu = menu.item(PopupMenuItem::new(MENU_INSERT_NAME.get()).on_click(emit(insert)));
        }
    } else if unnamed {
        menu = menu.item(PopupMenuItem::new(MENU_COPY_NAME.get()).disabled(true));
    }
    if !statements.is_empty() {
        menu = with_statements(menu, panel, statements, window, cx);
    }
    menu = divided(menu);
    if let Some(request) = inspect {
        if request.tab == ObjectTab::Columns {
            let info = PanelEvent::Inspect(request.clone());
            menu = menu.item(PopupMenuItem::new(MENU_INFO.get()).on_click(emit(info)));
        }
        let ddl = InspectRequest {
            tab: ObjectTab::Ddl,
            ..request
        };
        menu =
            menu.item(PopupMenuItem::new(MENU_DDL.get()).on_click(emit(PanelEvent::Inspect(ddl))));
    }
    menu = with_items(menu, panel, tools);
    if let Some(find) = find {
        menu = menu.item(PopupMenuItem::new(MENU_FIND_DATA.get()).on_click(emit(find)));
    }
    let csv = csv.map(|csv| (MENU_IMPORT_CSV, csv.map(PanelEvent::ImportCsv)));
    menu = with_items(divided(menu), panel, csv);
    let copy = copy.map(|copy| (COPY_TO_LABEL, Ok(PanelEvent::CopyTo(copy))));
    menu = with_items(menu, panel, copy);
    menu = with_backup_items(menu, panel, backup);
    menu = with_maintenance(divided(menu), panel, (live, id), window, cx);
    menu = with_items(menu, panel, design.into_iter().chain(object));
    if fold == Fold::Expandable {
        let panel = panel.clone();
        menu = divided(menu).item(PopupMenuItem::new(MENU_REFRESH.get()).on_click(
            move |_, _, cx| {
                panel
                    .update(cx, |panel, cx| panel.refresh(live, Parent::Node(id), cx))
                    .ok();
            },
        ));
    }
    menu
}

/// 연결 행 메뉴에 필요한 것.
#[derive(Clone, Copy)]
struct ConnectionMenu {
    id: ConnectionId,
    /// 이 빌드의 드라이버로 연결할 수 있다.
    known: bool,
    /// 열린 연결이다(끊을 수 있다).
    live: bool,
    /// 트리가 있다(새로고침할 수 있다).
    tree: bool,
}

/// 연결 행의 오른쪽 클릭 메뉴: 연결, 편집, 복제, 폴더로 옮기기, 삭제(패널 아래 버튼과 같은 동작과 확인), 열린 연결이면 끊기,
/// 트리가 있으면 새로고침(스키마 목록). 메뉴를 열면 그 행을 고른다.
fn connection_menu(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    row: ConnectionMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let ConnectionMenu {
        id,
        known,
        live,
        tree,
    } = row;
    let connect = panel.upgrade().map_or(MENU_CONNECT.get(), |entity| {
        entity.update(cx, |panel, cx| {
            panel.mark_selected(RowKey::Connection(id), cx);
            panel.connect_label(LiveKey::Saved(id))
        })
    });
    let emit = |event: PanelEvent| {
        let panel = panel.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let event = event.clone();
            panel.update(cx, |_, cx| cx.emit(event)).ok();
        }
    };
    let mut menu = menu
        .item(
            PopupMenuItem::new(connect)
                .disabled(!known)
                .on_click(emit(PanelEvent::Connect(LiveKey::Saved(id)))),
        )
        .item(PopupMenuItem::new(MENU_EDIT.get()).on_click(emit(PanelEvent::Edit(id))))
        .item(PopupMenuItem::new(MENU_DUPLICATE.get()).on_click(emit(PanelEvent::Duplicate(id))));
    menu = move_menu(menu, panel, FolderItem::Connection(id), window, cx);
    let mut menu =
        menu.item(PopupMenuItem::new(MENU_DELETE.get()).on_click(emit(PanelEvent::Delete(id))));
    if live {
        menu = menu.item(
            PopupMenuItem::new(MENU_DISCONNECT.get())
                .on_click(emit(PanelEvent::Disconnect(LiveKey::Saved(id)))),
        );
    }
    if !tree {
        return menu;
    }
    let find = emit(PanelEvent::FindOnServer(LiveKey::Saved(id)));
    let backup = panel.upgrade().map_or_else(Vec::new, |entity| {
        entity.read(cx).database_backup(LiveKey::Saved(id), cx)
    });
    menu = menu.item(PopupMenuItem::new(MENU_FIND.get()).on_click(find));
    let live = LiveKey::Saved(id);
    let (sessions, status) = panel.upgrade().map_or((false, false), |entity| {
        let panel = entity.read(cx);
        (panel.has_sessions(live, cx), panel.has_status(live, cx))
    });
    if sessions {
        let open = emit(PanelEvent::Sessions(live));
        menu = menu.item(PopupMenuItem::new(MENU_SESSIONS.get()).on_click(open));
    }
    if status {
        let open = emit(PanelEvent::ServerStatus(live));
        menu = menu.item(PopupMenuItem::new(MENU_STATUS.get()).on_click(open));
    }
    menu = with_backup_items(menu, panel, backup);
    let panel = panel.clone();
    menu.item(
        PopupMenuItem::new(MENU_REFRESH.get()).on_click(move |_, _, cx| {
            panel
                .update(cx, |panel, cx| {
                    panel.refresh(LiveKey::Saved(id), Parent::Root, cx);
                })
                .ok();
        }),
    )
}

/// 백업과 복원 항목(#171). 읽기 전용 연결이면 복원은 꺼 둔다.
fn with_backup_items(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    items: Vec<(Text, Result<BackupRequest, ReadOnly>)>,
) -> PopupMenu {
    let items = items
        .into_iter()
        .map(|(label, request)| (label, request.map(PanelEvent::Backup)));
    with_items(menu, panel, items)
}

/// 에디터에 넣을 SQL을 고르는 하위 메뉴.
fn with_statements(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    statements: Vec<(&'static str, PanelEvent)>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let panel = panel.clone();
    menu.submenu(MENU_INSERT_SQL.get(), window, cx, move |menu, _, _| {
        statements.iter().fold(menu, |menu, (name, insert)| {
            let (panel, insert) = (panel.clone(), insert.clone());
            menu.item(PopupMenuItem::new(*name).on_click(move |_, _, cx| {
                panel.update(cx, |_, cx| cx.emit(insert.clone())).ok();
            }))
        })
    })
}

/// 유지보수 작업(#177)을 고르는 하위 메뉴. 할 일이 없으면 넣지 않는다.
fn with_maintenance(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    (live, id): (LiveKey, NodeId),
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let items = panel.upgrade().map_or_else(Vec::new, |entity| {
        entity.read(cx).maintenance_items(live, id, cx)
    });
    if items.is_empty() {
        return menu;
    }
    let panel = panel.clone();
    menu.submenu(MENU_MAINTENANCE.get(), window, cx, move |menu, _, _| {
        items.iter().fold(menu, |menu, (label, event)| {
            let item = PopupMenuItem::new(label.clone());
            menu.item(match event {
                Ok(event) => {
                    let (panel, event) = (panel.clone(), event.clone());
                    item.on_click(move |_, _, cx| {
                        panel.update(cx, |_, cx| cx.emit(event.clone())).ok();
                    })
                }
                Err(ReadOnly) => item.disabled(true),
            })
        })
    })
}

/// 누르면 `MainView`에 알리는 항목들. 읽기 전용이라 할 수 없는 것은 꺼 둔다.
fn with_items(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    items: impl IntoIterator<Item = (Text, Result<PanelEvent, ReadOnly>)>,
) -> PopupMenu {
    items.into_iter().fold(menu, |menu, (label, event)| {
        let item = PopupMenuItem::new(label.get());
        let panel = panel.clone();
        menu.item(match event {
            Ok(event) => item.on_click(move |_, _, cx| {
                let event = event.clone();
                panel.update(cx, |_, cx| cx.emit(event)).ok();
            }),
            Err(ReadOnly) => item.disabled(true),
        })
    })
}

/// 다른 DB(#161)에 할 수 있는 일. 연 DB의 행과 폴더 안의 이름이 같은 메뉴 항목을 쓴다.
struct DatabaseActions {
    key: LiveKey,
    connect: &'static str,
    /// 이 빌드의 드라이버로 연결할 수 있다.
    usable: bool,
    /// 열린 DB다(끊을 수 있다).
    live: bool,
}

/// 다른 DB의 메뉴 항목: 연결, 열려 있으면 끊기.
fn database_items(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    actions: &DatabaseActions,
) -> PopupMenu {
    let emit = |event: PanelEvent| {
        let panel = panel.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let event = event.clone();
            panel.update(cx, |_, cx| cx.emit(event)).ok();
        }
    };
    let menu = menu.item(
        PopupMenuItem::new(actions.connect)
            .disabled(!actions.usable)
            .on_click(emit(PanelEvent::Connect(actions.key))),
    );
    if !actions.live {
        return menu;
    }
    menu.item(
        PopupMenuItem::new(MENU_DISCONNECT.get())
            .on_click(emit(PanelEvent::Disconnect(actions.key))),
    )
}

/// 연 DB 행의 오른쪽 클릭 메뉴(#161): 연결, 끊기, 트리가 있으면 새로고침(스키마 목록). 메뉴를 열면 그 행을 고른다.
fn database_menu(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    key: LiveKey,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(entity) = panel.upgrade() else {
        return menu;
    };
    let (actions, tree, backup) = entity.update(cx, |panel, cx| {
        panel.mark_selected(RowKey::of(key), cx);
        let backup = panel.database_backup(key, cx);
        let tree = panel.model(key).is_some();
        (panel.database_actions(key, cx), tree, backup)
    });
    let menu = database_items(menu, panel, &actions);
    if !tree {
        return menu;
    }
    let finder = panel.clone();
    let menu = menu.item(
        PopupMenuItem::new(MENU_FIND.get()).on_click(move |_, _, cx| {
            finder
                .update(cx, |_, cx| cx.emit(PanelEvent::FindOnServer(key)))
                .ok();
        }),
    );
    let menu = with_backup_items(menu, panel, backup);
    let panel = panel.clone();
    menu.item(
        PopupMenuItem::new(MENU_REFRESH.get()).on_click(move |_, _, cx| {
            panel
                .update(cx, |panel, cx| panel.refresh(key, Parent::Root, cx))
                .ok();
        }),
    )
}

/// 폴더 행의 오른쪽 클릭 메뉴(#73): 새 폴더(이 폴더 안에), 이름 바꾸기, 폴더로 옮기기, 삭제. 메뉴를 열면 그 행을
/// 고른다.
fn folder_menu(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    id: FolderId,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    if let Some(entity) = panel.upgrade() {
        entity.update(cx, |panel, cx| {
            panel.mark_selected(RowKey::Folder(id), cx);
        });
    }
    let act =
        |f: fn(&mut ConnectionPanel, FolderId, &mut Window, &mut Context<ConnectionPanel>)| {
            let panel = panel.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                panel.update(cx, |panel, cx| f(panel, id, window, cx)).ok();
            }
        };
    let menu = menu
        .item(
            PopupMenuItem::new(MENU_NEW_FOLDER.get()).on_click(act(|panel, id, window, cx| {
                panel.open_new_folder(Some(id), window, cx);
            })),
        )
        .item(
            PopupMenuItem::new(MENU_RENAME_FOLDER.get())
                .on_click(act(ConnectionPanel::open_rename_folder)),
        );
    move_menu(menu, panel, FolderItem::Folder(id), window, cx).item(
        PopupMenuItem::new(MENU_DELETE.get()).on_click(act(ConnectionPanel::confirm_delete_folder)),
    )
}

/// "폴더로 옮기기" 하위 메뉴: 맨 위와 옮길 수 있는 폴더(경로로 적는다). 지금 있는 곳은 표시하고 고를 수 없다.
/// 폴더를 옮길 때 같은 이름의 폴더가 있는 곳은 까닭을 붙이고 고를 수 없다. 폴더가 하나도 없으면 넣지 않는다.
fn move_menu(
    menu: PopupMenu,
    panel: &WeakEntity<ConnectionPanel>,
    item: FolderItem,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(entity) = panel.upgrade() else {
        return menu;
    };
    let targets: Vec<(String, MoveTarget)> = {
        let list = entity.read(cx).store.read(cx).list();
        if list.folders().is_empty() {
            return menu;
        }
        list.move_targets(item)
            .into_iter()
            .map(|target| (move_target_text(list, target), target))
            .collect()
    };
    let panel = panel.clone();
    menu.submenu(MENU_MOVE.get(), window, cx, move |mut menu, _, _| {
        for (label, target) in &targets {
            let (panel, to) = (panel.clone(), target.to);
            menu = menu.item(
                PopupMenuItem::new(label.clone())
                    .checked(target.state == TargetState::Current)
                    .disabled(target.state != TargetState::Open)
                    .on_click(move |_, _, cx| {
                        panel
                            .update(cx, |panel, cx| panel.move_item(item, to, cx))
                            .ok();
                    }),
            );
        }
        menu
    })
}

/// 아직 재지 않은 행에 높이 힌트를 넣는다.
///
/// GPUI `list`는 재지 않은 행을 높이 0으로 쳐서, 휠과 스크롤 막대가 잰 곳까지만 움직인다. 관계 1만 개를
/// 펼치면 스크롤 막대 손잡이가 실제보다 크고 끝까지 끌 수 없다(Task #24 4단계에서 쟀다). 그래서 행을 바꿀
/// 때마다 재지 않은 행에 한 줄 높이를 넣는다. 스크롤 자리는 그대로이고, 그린 행은 실제 높이로 다시 잰다.
fn hint_row_heights(list: &ListState) {
    // `with_uniform_item_height`는 같은 상태(`Rc`)를 바꾸고 그 손잡이를 돌려준다.
    let _hinted = list.clone().with_uniform_item_height(ROW_HEIGHT_HINT);
}

/// 불러오는 중·비어 있음 행.
fn placeholder(
    text: &'static str,
    id: impl Into<ElementId>,
    depth: usize,
    selected: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    indent(depth)
        .when(selected, |row| row.bg(theme.accent))
        .child(
            Label::new(text)
                .id(id)
                .text_sm()
                .text_color(theme.muted_foreground),
        )
        .into_any_element()
}

/// 깊이 `depth`의 들여쓰기 너비. 깊이마다 [`INDENT`]다.
fn indent_width(depth: usize) -> Pixels {
    INDENT * f32::from(u16::try_from(depth).unwrap_or(u16::MAX))
}

/// 목록 위의 글: 읽지 못한 까닭, 또는 비었다는 글. 그 밖에는 없다. 무엇을 할지는 결과 자리의 안내가 알린다(#146).
fn list_message(store: &Entity<ConnectionStore>, cx: &App) -> Option<AnyElement> {
    let store = store.read(cx);
    let theme = cx.theme();
    if let StoreState::Unreadable { message } = store.state() {
        return Some(
            Label::new(message.clone())
                .id("conn-load-error")
                .text_color(theme.danger)
                .into_any_element(),
        );
    }
    // 폴더만 있으면(#73) 빈 목록이 아니다. 폴더 행 위에 "없다"를 띄우지 않는다.
    store.is_blank().then(|| {
        Label::new(tr!("저장된 연결이 없습니다", "No saved connections"))
            .id("conn-empty")
            .text_color(theme.muted_foreground)
            .into_any_element()
    })
}

/// 연결 행의 이름. 연결 중이면 그렇다고 붙인다. 연결된 것은 [`connected_dot`]이 알린다.
fn row_name(name: &str, status: Option<&ConnectionStatus>) -> String {
    match status {
        Some(ConnectionStatus::Connecting { .. }) => {
            tr_format!("{name} 연결 중…", "{name} connecting…")
        }
        _ => name.to_owned(),
    }
}

/// 연결된 행의 이름 앞에 두는 점. 연결되지 않은 행에는 두지 않아 색을 가리지 못해도 알 수 있다. 화면 읽기 프로그램과
/// 확인 스크립트(`capture_app.ps1`, `check_ime.ps1`)는 이름으로 안다.
fn connected_dot(name: &str, id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .size_2()
        .rounded_full()
        .bg(cx.theme().success)
        .role(Role::Image)
        .aria_label(tr_format!("{name} 연결됨", "{name} connected"))
        .test_support()
}

/// 패널 머리글: 제목, `+ 새 연결`, `⋯` 메뉴(새 폴더 #73, DBeaver 가져오기 #74). 연결과 폴더는 고른 행의 자리에
/// 만든다([`ConnectionPanel::place_for_new`]). 폴더는 가끔 만들어 메뉴에 둔다. 패널이 가장 좁아도 다 보인다(#146).
fn render_header(ready: bool, cx: &mut Context<ConnectionPanel>) -> AnyElement {
    let panel = cx.entity().downgrade();
    h_flex()
        .justify_between()
        .items_center()
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    Button::new("conn-panel-collapse")
                        .icon(IconName::PanelLeftClose)
                        .accessibility_label(COLLAPSE_LABEL.get())
                        .ghost()
                        .small()
                        .tooltip(COLLAPSE_TOOLTIP.get())
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::Collapse))),
                )
                .child(Label::new(tr!("연결", "Connections")).id("conn-panel-title")),
        )
        .child(
            h_flex()
                .gap_1()
                .child(
                    Button::new("conn-new")
                        // 패널이 좁으면 긴 이름은 잘린다. 영어는 옆의 패널 이름(`Connections`)이 무엇을 더하는지 알려 준다.
                        .label(tr!("+ 새 연결", "+ New"))
                        .disabled(!ready)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let folder = this.place_for_new(cx);
                            cx.emit(PanelEvent::New(folder));
                        })),
                )
                .child(
                    Button::new("conn-more")
                        .label("⋯")
                        .accessibility_label(tr!("더 보기", "More"))
                        .tooltip(tr!("더 보기", "More"))
                        .disabled(!ready)
                        .dropdown_menu(move |menu, _, _| {
                            let (folder, import) = (panel.clone(), panel.clone());
                            menu.item(PopupMenuItem::new(MENU_NEW_FOLDER.get()).on_click(
                                move |_, window, cx| {
                                    folder
                                        .update(cx, |panel, cx| {
                                            let parent = panel.place_for_new(cx);
                                            panel.open_new_folder(parent, window, cx);
                                        })
                                        .ok();
                                },
                            ))
                            .item(
                                PopupMenuItem::new(MENU_IMPORT.get()).on_click(move |_, _, cx| {
                                    import.update(cx, |_, cx| cx.emit(PanelEvent::Import)).ok();
                                }),
                            )
                        }),
                ),
        )
        .into_any_element()
}

/// 옮기기 하위 메뉴 항목 글: 위치 글([`place_text`]). 같은 이름의 폴더가 있어 옮길 수 없으면 그 까닭을 붙인다.
fn move_target_text(list: &ConnectionList, target: MoveTarget) -> String {
    let place = place_text(list, target.to);
    match target.state {
        TargetState::NameTaken => format!("{place} ({MOVE_NAME_TAKEN})"),
        TargetState::Open | TargetState::Current => place,
    }
}

/// 접은 폴더 안의 열린 연결(연결 중, 연결됨).
#[derive(Debug, Default, Clone, Copy)]
struct HiddenOpen {
    open: usize,
    /// 그 가운데 운영 연결.
    production: usize,
}

/// 접은 폴더 안에 열린 연결이 있다는 표시.
fn folder_open_text(open: usize) -> String {
    tr_format!("열림 {open}", "{open} open")
}

/// 접은 연결 행에 숨은, 그 서버에서 연 다른 DB의 수(#161).
fn databases_open_text(open: usize) -> String {
    let databases_en = plural(open, "database", "databases");
    tr_format!("DB {open}개 열림", "{open} {databases_en} open")
}

/// 폴더가 있는 곳의 글: 폴더 경로(` / `로 잇는다), 맨 위면 [`TOP_PLACE`].
fn place_text(list: &ConnectionList, folder: Option<FolderId>) -> String {
    match folder {
        Some(id) => list.path(id).join(" / "),
        None => TOP_PLACE.get().to_owned(),
    }
}

/// 트리 행의 들여쓰기. 깊이마다 [`INDENT`]다.
fn indent(depth: usize) -> gpui_kit::Div {
    let depth = u16::try_from(depth).unwrap_or(u16::MAX);
    h_flex()
        .w_full()
        .min_w_0()
        .px_2()
        .py_0p5()
        .rounded_md()
        .pl(INDENT * f32::from(depth))
}

/// 자리표시 행 id의 번호. 루트 0, 노드 `NodeId + 1`.
fn parent_slot(parent: Parent) -> usize {
    match parent {
        Parent::Root => 0,
        Parent::Node(id) => id.0 as usize + 1,
    }
}

/// 트리 행 id의 번호. 첫 트리(`live` 0)는 번호 그대로이고, 다음 트리부터는 위쪽 자리에 트리 자리를 넣어 겹치지
/// 않게 한다(노드 번호는 트리마다 0부터 센다).
fn element_slot(live: usize, number: usize) -> usize {
    number + (live << 32)
}

/// 연결마다 하나인 요소의 id. 첫 자리(0)는 이름 그대로다(연결이 하나일 때와 같다).
fn slot_element(name: &'static str, slot: usize) -> ElementId {
    if slot == 0 {
        name.into()
    } else {
        (name, slot).into()
    }
}

/// 측정 모드 연결 행의 이름. 첫 연결은 번호를 붙이지 않는다.
fn probe_name(index: usize) -> String {
    if index == 0 {
        PROBE_NAME.get().to_owned()
    } else {
        format!("{PROBE_NAME} {}", index + 1)
    }
}

/// 연결 행의 탭 수 표시.
fn tab_count_text(tabs: usize) -> String {
    let tabs_en = plural(tabs, "tab", "tabs");
    tr_format!("탭 {tabs}", "{tabs} {tabs_en}")
}

/// 운영 연결의 표시. 연결 행, 거기서 연 다른 DB의 행, 접은 폴더 행이 같은 것을 쓴다.
fn production_tag(id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    Label::new(tr!("운영", "Production"))
        .id(id)
        .flex_none()
        .px_1()
        .rounded_sm()
        .text_xs()
        .bg(theme.danger)
        .text_color(danger_text(theme))
}

/// 행 이름 옆의 흐린 글(탭 수, 숨은 열린 연결 수).
fn row_note(text: String, id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    Label::new(text)
        .id(id)
        .flex_none()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
}

/// 연결 행 이름 옆의 트랜잭션 표시. 운영 표시와 같은 색이다.
fn transaction_badge(text: &'static str, id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    Label::new(text)
        .id(id)
        .flex_none()
        .px_1()
        .rounded_sm()
        .text_xs()
        .bg(theme.danger)
        .text_color(danger_text(theme))
}

/// 연결 행의 대상 줄. 긴 파일 DB 경로는 가운데를 줄여 끝의 파일 이름이 보이게 한다(#72). 네트워크 대상은 끝을
/// 줄인다(앞의 사용자와 호스트가 중요하다).
/// 연결 행의 대상 줄. 파일 경로는 가운데를 줄여 끝의 파일 이름이 보이게 한다(#72 28-7).
fn target_line(
    text: String,
    target: &ProfileTarget,
    index: usize,
    muted: Hsla,
) -> impl IntoElement {
    let label = Label::new(text)
        .id(("conn-target", index))
        .text_xs()
        .text_color(muted);
    match target {
        ProfileTarget::File { .. } => label.text_ellipsis_middle(),
        ProfileTarget::Network(_) => label.text_ellipsis(),
    }
}

/// 연결 행 대상 아래의 연결 실패 까닭.
fn error_line(text: String, id: impl Into<ElementId>, cx: &App) -> impl IntoElement {
    Label::new(text)
        .id(id)
        .text_xs()
        .text_color(cx.theme().danger)
        .text_ellipsis()
}

/// 연결 행에 붙이는 표시. 아래 상태 줄은 고른 탭의 연결만 보이므로, 탭이 보이지 않는 연결의 열린 트랜잭션(잠금을
/// 쥐고 있다)과 연결 실패 까닭은 그 연결 행에서 보여야 한다(#62).
#[derive(Debug, PartialEq, Eq)]
pub struct RowMarks {
    /// 이름 옆 표시: 열린 트랜잭션, 실패한 트랜잭션.
    pub transaction: Option<&'static str>,
    /// 대상 아래 줄: 연결 실패와 그 까닭.
    pub error: Option<String>,
}

/// 연결 상태로 연결 행의 표시를 정한다. 열려 있지 않은 연결(`None`)은 표시가 없다.
pub fn row_marks(status: Option<&ConnectionStatus>) -> RowMarks {
    let transaction = match status {
        Some(ConnectionStatus::Connected {
            transaction: TransactionStatus::InTransaction,
            ..
        }) => Some(tr!("트랜잭션 안", "In transaction")),
        Some(ConnectionStatus::Connected {
            transaction: TransactionStatus::Failed,
            ..
        }) => Some(tr!("실패한 트랜잭션", "Failed transaction")),
        _ => None,
    };
    let error = match status {
        Some(failed @ ConnectionStatus::Failed { .. }) => Some(status_text(failed)),
        _ => None,
    };
    RowMarks { transaction, error }
}

fn tree_key(parent: Parent) -> TreeKey {
    match parent {
        Parent::Root => TreeKey::Live,
        Parent::Node(id) => TreeKey::Node(id),
    }
}

/// 트리 노드 행의 이름과 오른쪽의 흐린 글. 폴더는 묶음 이름이고, 이름이 없는 객체는 이름 자리에 종류와 열을
/// 보인다.
fn node_texts(name: &str, kind: &NodeKind) -> (String, Option<String>) {
    match kind {
        NodeKind::Databases => (DATABASES_TEXT.get().to_owned(), None),
        NodeKind::Database | NodeKind::Schema => (display_label(name, NAME_CHARS), None),
        NodeKind::Relation(kind) => (
            display_label(name, NAME_CHARS),
            Some(relation_kind_text(*kind).to_owned()),
        ),
        NodeKind::Column {
            type_name,
            nullability,
            key,
        } => (
            display_label(name, NAME_CHARS),
            Some(column_detail_text(type_name, *nullability, *key)),
        ),
        NodeKind::Group(group) => (group_text(*group).to_owned(), None),
        NodeKind::Object {
            detail,
            naming: Naming::Named,
        } => (display_label(name, NAME_CHARS), object_detail_text(detail)),
        NodeKind::Object {
            detail,
            naming: Naming::Unnamed,
        } => (
            display_label(&object_detail_text(detail).unwrap_or_default(), NAME_CHARS),
            None,
        ),
    }
}

/// 실패 행의 문구.
fn failed_text(reason: &str) -> String {
    tr_format!(
        "불러오지 못했습니다: {reason} · 누르면 다시 불러옵니다",
        "Could not load: {reason} · Click to try again"
    )
}

/// 트리 상태 행의 문구. 트리 연결이 열려 있으면 빈 문자열이다(그 행이 없다).
fn tree_status_text(status: CatalogStatus<'_>) -> String {
    match status {
        CatalogStatus::Connecting | CatalogStatus::Open => String::new(),
        CatalogStatus::Unavailable(reason) => {
            tr_format!(
                "트리 연결을 열지 못했습니다: {reason} · 다시 연결하면 재시도합니다",
                "Could not open the tree connection: {reason} · Reconnect to try again"
            )
        }
        CatalogStatus::Lost(reason) => {
            tr_format!(
                "트리 연결이 끊겼습니다: {reason} · 다시 연결하면 새로 엽니다",
                "The tree connection was lost: {reason} · Reconnect to open a new one"
            )
        }
    }
}

impl Render for ConnectionPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        let message = list_message(&self.store, cx);
        let store = self.store.read(cx);
        let ready = *store.state() == StoreState::Ready;
        let save_error = store.save_error().map(str::to_owned);
        let reconnect = self
            .active()
            .and_then(|id| store.profile(id))
            .is_some_and(|profile| needs_reconnect(profile, self.status()));
        let theme = cx.theme();
        let (danger, muted) = (theme.danger, theme.muted_foreground);

        let header = render_header(ready, cx);
        let no_match = self.query.is_some() && self.rows.is_empty();
        // 빈 목록에서도 둔다. 첫 연결을 더할 때 목록 자리가 밀리지 않는다.
        let search = self.render_search(cx);
        let actions = self.render_actions(cx);
        // Label은 글자를 접근성 값으로 남겨 화면 테스트가 보이는 문구를 읽을 수 있다.
        let footer = v_flex()
            .gap_1()
            .when_some(save_error, |footer, message| {
                footer.child(
                    Label::new(message)
                        .id("conn-store-error")
                        .text_color(danger),
                )
            })
            .child(Label::new(status_text(self.status())).id("conn-status"))
            .when(reconnect, |footer| {
                footer.child(
                    Label::new(RECONNECT_HINT.get())
                        .id("conn-reconnect-hint")
                        .text_color(muted),
                )
            });

        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .child(header)
            .child(search)
            .children(message)
            .when(no_match, |panel| {
                panel.child(
                    Label::new(NO_MATCH_TEXT.get())
                        .id("conn-search-empty")
                        .text_sm()
                        .text_color(muted),
                )
            })
            .child(self.render_list(cx))
            .child(actions)
            .child(footer)
    }
}

impl ConnectionPanel {
    /// 이름 찾기 칸(#85). ↓는 찾기 결과로 포커스를 옮긴다. Enter는 칸이 알리고([`Self::on_search_event`]), Esc는
    /// 칸이 글을 지운다.
    fn render_search(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .key_context(SEARCH_CONTEXT)
            .on_action(cx.listener(|this, _: &FocusFound, window, cx| this.focus_found(window, cx)))
            .child(
                single_line_input(&self.search)
                    .id("conn-search")
                    .aria_label(SEARCH_LABEL.get())
                    .cleanable(true),
            )
            .into_any_element()
    }

    /// 찾기 칸의 글이 바뀌었거나 Enter를 눌렀다. GPUI Kit의 입력란은 한글을 조합하는 중에는 바뀜을 알리지
    /// 않고 글자를 확정할 때 알린다. 그래서 조합 중인 글자로는 거르지 않는다(`composing_text_waits_for_commit`이
    /// 지킨다).
    fn on_search_event(
        &mut self,
        search: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = search.read(cx).value();
                self.set_query(SearchQuery::new(&text), cx);
            }
            InputEvent::PressEnter { .. } => self.focus_found(window, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    /// 찾기 글을 바꾼다. 같은 글이면 다시 거르지 않는다. 지우면 찾기 전 펼침 그대로의 목록으로 돌아간다.
    fn set_query(&mut self, query: Option<SearchQuery>, cx: &mut Context<Self>) {
        if self.query == query {
            return;
        }
        self.query = query;
        self.rebuild_rows(cx);
        cx.notify();
    }

    /// 찾기 칸에서 목록으로 간다(Enter, ↓). 찾는 중이면 이름이 맞는 첫 행을 고르고, 아니면 고른 행을 그대로
    /// 둔다(없으면 첫 행). 행이 없으면 아무것도 하지 않는다.
    fn focus_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = match (&self.query, self.selected_index(cx)) {
            (Some(_), _) => self.first_match,
            (None, Some(ix)) => Some(ix),
            (None, None) => (!self.rows.is_empty()).then_some(0),
        };
        let Some((ix, row)) = ix.and_then(|ix| Some((ix, *self.rows.get(ix)?))) else {
            return;
        };
        self.selected = self.row_key(row, cx);
        self.list.scroll_to_reveal_item(ix);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// 펼치거나 접을 수 있는지. 찾는 동안에는 결과가 펼침과 상관없이 모두 보이므로 펼치거나 접지 않는다(#85).
    fn folds(&self) -> bool {
        self.query.is_none()
    }

    /// `render`를 부른 횟수.
    #[cfg(test)]
    pub fn renders(&self) -> usize {
        self.renders
    }

    /// 찾기 칸(테스트가 포커스를 주고 글을 넣는다).
    #[cfg(test)]
    pub fn search_input(&self) -> Entity<InputState> {
        self.search.clone()
    }

    /// 고른 행을 바꾸지 않고 목록에 포커스를 준다(테스트).
    #[cfg(test)]
    pub fn focus_list(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// 연결 행과 트리 행의 가상 목록. 키보드는 이 목록에 포커스가 있을 때 쓴다.
    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let rows = list(self.list.clone(), move |ix, window, cx| {
            let panel = entity.read(cx);
            panel.render_row(ix, &entity, window, cx)
        })
        .size_full();
        div()
            .id("conn-list")
            .test_support()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .role(Role::Tree)
            .aria_label(LIST_LABEL.get())
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.on_nav(NavKey::Up, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.on_nav(NavKey::Down, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.on_nav(NavKey::Home, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.on_nav(NavKey::End, cx)))
            .on_action(cx.listener(|this, _: &ExpandRow, _, cx| this.on_nav(NavKey::Right, cx)))
            .on_action(cx.listener(|this, _: &CollapseRow, _, cx| this.on_nav(NavKey::Left, cx)))
            .on_action(cx.listener(|this, _: &ActivateRow, _, cx| this.activate(cx)))
            .on_action(cx.listener(|this, _: &InspectRow, _, cx| this.inspect_selected(cx)))
            .on_action(cx.listener(|this, _: &InsertRowName, _, cx| this.insert_selected_name(cx)))
            .flex_1()
            .min_h_0()
            // 화면 테스트가 목록을 찾아 스크롤할 수 있게 감싸 둔다.
            .child(div().id("conn-rows").size_full().child(rows).test_support())
            .vertical_scrollbar(&self.list)
    }
}

#[cfg(test)]
mod tests {
    use dadb_config::{
        ConnectionId, ConnectionProfile, ConnectionTag, NetworkProfile, PasswordStorage,
        ProfileTarget,
    };
    use dadb_core::{
        AccessMode, AuthFailure, ConnectError, LoginMethod, ServerError, TlsMode,
        TransactionStatus, Transport,
    };

    use super::{
        ConnectionStatus, RowMarks, connect_error_text, needs_reconnect, row_marks, status_text,
    };
    use crate::tunnel::ConnectPath;

    #[test]
    fn status_texts() {
        assert_eq!(status_text(&ConnectionStatus::Disconnected), "연결 안 됨");
        assert_eq!(
            status_text(&ConnectionStatus::Connecting {
                name: "로컬 PG".into()
            }),
            "연결 중…"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }),
            "연결됨: 로컬 PG · 암호화 안 됨"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "운영 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Production,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }),
            "연결됨: 운영 PG · TLS"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "운영 PG".into(),
                transport: Transport::Tls,
                access: AccessMode::ReadOnly,
                tag: ConnectionTag::Production,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }),
            "연결됨: 운영 PG · TLS · 읽기 전용"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access: AccessMode::ReadOnly,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            }),
            "연결됨: 로컬 PG · 암호화 안 됨 · 읽기 전용"
        );
        assert_eq!(
            status_text(&ConnectionStatus::Failed {
                message: "서버에 연결하지 못했습니다".into()
            }),
            "연결 실패: 서버에 연결하지 못했습니다"
        );
    }

    /// 뒤에 붙이는 말까지 영어로 나온다.
    #[test]
    fn status_text_in_english() {
        let status = ConnectionStatus::Connected {
            name: "Orders".into(),
            transport: Transport::Plain,
            access: AccessMode::ReadOnly,
            tag: ConnectionTag::Production,
            path: ConnectPath::Ssh,
            transaction: TransactionStatus::Failed,
            commit: dadb_core::CommitMode::Manual,
        };
        assert_eq!(
            dadb_core::with_language(dadb_core::Language::English, || status_text(&status)),
            "Connected: Orders · SSH tunnel · Not encrypted between SSH server and database · \
             Read-only · Manual commit · Failed transaction (ROLLBACK needed)"
        );
    }

    /// 트랜잭션이 열려 있거나 실패했으면 상태 줄 끝에 붙인다(#35).
    #[test]
    fn status_shows_transaction() {
        let connected = |access, transaction| {
            status_text(&ConnectionStatus::Connected {
                name: "로컬 PG".into(),
                transport: Transport::Plain,
                access,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Direct,
                transaction,
                commit: dadb_core::CommitMode::Auto,
            })
        };

        assert_eq!(
            connected(AccessMode::ReadWrite, TransactionStatus::Idle),
            "연결됨: 로컬 PG · 암호화 안 됨"
        );
        assert_eq!(
            connected(AccessMode::ReadWrite, TransactionStatus::InTransaction),
            "연결됨: 로컬 PG · 암호화 안 됨 · 트랜잭션 안"
        );
        assert_eq!(
            connected(AccessMode::ReadOnly, TransactionStatus::Failed),
            "연결됨: 로컬 PG · 암호화 안 됨 · 읽기 전용 · 실패한 트랜잭션(ROLLBACK 필요)"
        );
    }

    /// 수동 커밋이면 읽기 전용 표시 뒤, 트랜잭션 표시 앞에 붙인다(#63).
    #[test]
    fn status_shows_manual_commit() {
        let connected = |access, transaction| {
            status_text(&ConnectionStatus::Connected {
                name: "운영 PG".into(),
                transport: Transport::Tls,
                access,
                tag: ConnectionTag::Production,
                path: ConnectPath::Direct,
                transaction,
                commit: dadb_core::CommitMode::Manual,
            })
        };

        assert_eq!(
            connected(AccessMode::ReadWrite, TransactionStatus::Idle),
            "연결됨: 운영 PG · TLS · 수동 커밋"
        );
        assert_eq!(
            connected(AccessMode::ReadOnly, TransactionStatus::InTransaction),
            "연결됨: 운영 PG · TLS · 읽기 전용 · 수동 커밋 · 트랜잭션 안"
        );
    }

    /// 프록시는 암호화하지 않으므로 바로 연결한 것처럼 알린다.
    #[test]
    fn status_shows_proxy() {
        for (transport, expected) in [
            (Transport::Tls, "연결됨: 운영 · 프록시 · TLS"),
            (Transport::Plain, "연결됨: 운영 · 프록시 · 암호화 안 됨"),
        ] {
            let text = status_text(&ConnectionStatus::Connected {
                name: "운영".into(),
                transport,
                access: AccessMode::ReadWrite,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Proxy,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            });
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn status_shows_ssh_tunnel() {
        let connected = |transport, access| {
            status_text(&ConnectionStatus::Connected {
                name: "운영".into(),
                transport,
                access,
                tag: ConnectionTag::Untagged,
                path: ConnectPath::Ssh,
                transaction: TransactionStatus::Idle,
                commit: dadb_core::CommitMode::Auto,
            })
        };

        assert_eq!(
            connected(Transport::Tls, AccessMode::ReadWrite),
            "연결됨: 운영 · SSH 터널 · TLS"
        );
        assert_eq!(
            connected(Transport::Tls, AccessMode::ReadOnly),
            "연결됨: 운영 · SSH 터널 · TLS · 읽기 전용"
        );
        // SSH 서버와 DB 사이는 암호화되지 않는다.
        assert_eq!(
            connected(Transport::Plain, AccessMode::ReadWrite),
            "연결됨: 운영 · SSH 터널 · DB 구간 암호화 안 됨"
        );
    }

    /// 탭이 보이지 않는 연결도 행에서 열린 트랜잭션과 실패 까닭이 보인다(#62).
    #[test]
    fn row_marks_show_transaction_and_failure() {
        let connected = |transaction| ConnectionStatus::Connected {
            name: "운영 PG".into(),
            transport: Transport::Tls,
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Production,
            path: ConnectPath::Direct,
            transaction,
            commit: dadb_core::CommitMode::Auto,
        };
        let none = RowMarks {
            transaction: None,
            error: None,
        };

        assert_eq!(row_marks(None), none);
        assert_eq!(row_marks(Some(&connected(TransactionStatus::Idle))), none);
        assert_eq!(
            row_marks(Some(&connected(TransactionStatus::InTransaction))).transaction,
            Some("트랜잭션 안")
        );
        assert_eq!(
            row_marks(Some(&connected(TransactionStatus::Failed))).transaction,
            Some("실패한 트랜잭션")
        );
        assert_eq!(
            row_marks(Some(&ConnectionStatus::Failed {
                message: "거절".into()
            })),
            RowMarks {
                transaction: None,
                error: Some("연결 실패: 거절".into()),
            }
        );
        assert_eq!(row_marks(Some(&ConnectionStatus::Disconnected)), none);
    }

    #[test]
    fn needs_reconnect_compares_access_and_tag() {
        let profile = ConnectionProfile {
            id: ConnectionId(1),
            name: "운영 PG".into(),
            driver: "postgres".into(),
            target: ProfileTarget::Network(NetworkProfile {
                host: "db".into(),
                port: 5432,
                login: LoginMethod::Password,
                user: "app".into(),
                database: "app".into(),
                password: PasswordStorage::Ask,
                tls: TlsMode::Prefer,
                client_cert: None,
                ssh: None,
                proxy: None,
            }),
            access: AccessMode::ReadOnly,
            tag: ConnectionTag::Production,
            commit: dadb_core::CommitMode::Auto,
        };
        let connected = |access, tag| ConnectionStatus::Connected {
            name: "운영 PG".into(),
            transport: Transport::Tls,
            access,
            tag,
            path: ConnectPath::Direct,
            transaction: TransactionStatus::Idle,
            commit: dadb_core::CommitMode::Auto,
        };

        assert!(!needs_reconnect(
            &profile,
            &connected(AccessMode::ReadOnly, ConnectionTag::Production)
        ));
        assert!(needs_reconnect(
            &profile,
            &connected(AccessMode::ReadWrite, ConnectionTag::Production)
        ));
        assert!(needs_reconnect(
            &profile,
            &connected(AccessMode::ReadOnly, ConnectionTag::Untagged)
        ));
        assert!(!needs_reconnect(&profile, &ConnectionStatus::Disconnected));
    }

    #[test]
    fn tls_failure_texts() {
        use std::path::PathBuf;

        use dadb_core::{Date, TlsFailure, TlsMode};

        let text = |failure| connect_error_text(&ConnectError::Tls(failure));
        let date = Date::from_ymd(2025, 3, 1).unwrap();

        assert_eq!(
            text(TlsFailure::ServerRefused),
            "서버가 TLS를 지원하지 않습니다. 서버에서 TLS를 켜거나 TLS 모드를 \"가능하면\"으로 \
             바꾸세요"
        );
        assert_eq!(
            text(TlsFailure::UnknownIssuer),
            "서버 인증서를 발급한 기관을 신뢰할 수 없습니다. 서버의 CA 파일을 지정하거나, \
             암호화만 하려면 TLS 모드를 \"필수\"로 바꾸세요"
        );
        assert_eq!(
            text(TlsFailure::NameMismatch {
                host: "10.0.0.5".into(),
                presented: vec!["db.example.test".into(), "db2.example.test".into()],
            }),
            "서버 인증서가 이 호스트(10.0.0.5)의 것이 아닙니다. 인증서에 적힌 이름: \
             db.example.test, db2.example.test. IP나 터널로 연결한다면 \"인증서 검증(CA만)\"을 \
             쓰세요"
        );
        assert_eq!(
            text(TlsFailure::NameMismatch {
                host: "10.0.0.5".into(),
                presented: Vec::new(),
            }),
            "서버 인증서가 이 호스트(10.0.0.5)의 것이 아닙니다. IP나 터널로 연결한다면 \"인증서 \
             검증(CA만)\"을 쓰세요"
        );
        assert_eq!(
            text(TlsFailure::Expired {
                not_after: Some(date)
            }),
            "서버 인증서의 유효 기간이 끝났습니다(2025-03-01)"
        );
        assert_eq!(
            text(TlsFailure::Expired { not_after: None }),
            "서버 인증서의 유효 기간이 끝났습니다"
        );
        assert_eq!(
            text(TlsFailure::NotYetValid {
                not_before: Some(date)
            }),
            "서버 인증서의 유효 기간이 아직 시작되지 않았습니다(2025-03-01부터)"
        );
        assert_eq!(
            text(TlsFailure::NotYetValid { not_before: None }),
            "서버 인증서의 유효 기간이 아직 시작되지 않았습니다"
        );
        assert_eq!(text(TlsFailure::Revoked), "서버 인증서가 폐기되었습니다");
        let path = PathBuf::from(r"C:\인증서\ca.pem");
        assert_eq!(
            text(TlsFailure::CaFile {
                path: path.clone(),
                reason: "파일이 없습니다".into(),
            }),
            format!(
                "CA 파일을 읽지 못했습니다: {}: 파일이 없습니다",
                path.display()
            )
        );
        assert_eq!(
            text(TlsFailure::Other {
                source: "handshake failure".into(),
                mode: TlsMode::Prefer,
            }),
            "TLS 연결에 실패했습니다: handshake failure. 서버의 TLS 설정을 확인하거나, 암호화 \
             없이 연결하려면 TLS 모드를 \"끔\"으로 바꾸세요"
        );
        // 암호화를 요구한 연결(운영 DB일 수 있다)에는 암호화를 끄라고 안내하지 않는다.
        for mode in [
            TlsMode::Require,
            TlsMode::VerifyCa {
                ca_file: path.clone(),
            },
            TlsMode::VerifyFull { ca_file: None },
        ] {
            assert_eq!(
                text(TlsFailure::Other {
                    source: "handshake failure".into(),
                    mode: mode.clone(),
                }),
                "TLS 연결에 실패했습니다: handshake failure. 서버의 TLS 설정을 확인하세요",
                "{mode:?}"
            );
        }
    }

    /// 파일의 문제와 서버의 거절을 나눠 알리고, 할 일이 있으면 함께 보인다(#182).
    #[test]
    fn client_certificate_failure_texts() {
        use dadb_core::{ClientCertRefusal as Refusal, ClientKeyProblem as Problem, TlsFailure};

        let text = |failure| connect_error_text(&ConnectError::Tls(failure));
        let key = |problem| {
            text(TlsFailure::ClientKeyFile {
                path: "client.key".into(),
                problem,
            })
        };

        assert_eq!(
            text(TlsFailure::ClientCertFile {
                path: "client.crt".into(),
                reason: "파일이 없습니다".into(),
            }),
            "클라이언트 인증서 파일을 읽지 못했습니다: client.crt: 파일이 없습니다"
        );
        for (problem, told) in [
            (
                Problem::Unreadable("파일이 없습니다".into()),
                "파일이 없습니다",
            ),
            (Problem::BadFormat, "PEM이나 DER 형식의 키를 지정하세요"),
            (Problem::PassphraseNeeded, "키 암호를 입력하세요"),
            (Problem::WrongPassphrase, "암호가 맞지 않습니다"),
            (Problem::UnsupportedEncryption, "openssl pkcs8 -topk8"),
            (
                Problem::WrongCertificate,
                "인증서를 만들 때 쓴 키를 지정하세요",
            ),
        ] {
            let shown = key(problem);
            assert!(shown.contains(told), "{shown}");
            assert!(shown.contains("client.key"), "{shown}");
        }
        for (refusal, told) in [
            (Refusal::Required, "서버가 클라이언트 인증서를 요구합니다"),
            (Refusal::UnknownIssuer, "발급한 기관을 신뢰하지 않습니다"),
            (Refusal::Expired, "유효 기간이 끝나"),
            (Refusal::Revoked, "폐기되어"),
            (Refusal::Other, "서버 로그에 있습니다"),
            (Refusal::Closed, "인증서를 받은 뒤 연결을 끊었습니다"),
        ] {
            let shown = text(TlsFailure::ClientCertRefused(refusal));
            assert!(shown.contains(told), "{shown}");
        }
    }

    #[test]
    fn connect_error_texts() {
        let rejected = ConnectError::Rejected(ServerError {
            sqlstate: "28P01".into(),
            message: "password authentication failed".into(),
            detail: None,
            hint: None,
            position: None,
            native_code: None,
        });
        let unreachable = ConnectError::Unreachable("connection refused".into());

        assert_eq!(
            connect_error_text(&rejected),
            "password authentication failed (SQLSTATE 28P01)"
        );
        assert_eq!(
            connect_error_text(&unreachable),
            "서버에 연결하지 못했습니다: connection refused"
        );
        assert_eq!(
            connect_error_text(&ConnectError::Auth(AuthFailure::UnsupportedMethod {
                supported: &["password", "md5", "scram-sha-256"],
            })),
            "서버가 요구한 인증 방식을 지원하지 않습니다. 지원하는 방식: password, md5, \
             scram-sha-256. 서버의 인증 설정을 바꾸세요"
        );
        assert_eq!(
            connect_error_text(&ConnectError::Auth(AuthFailure::Other(
                "invalid nonce".into()
            ))),
            "인증 중에 오류가 났습니다: invalid nonce"
        );
        assert_eq!(
            connect_error_text(&ConnectError::ReadOnlyNotApplied),
            "읽기 전용으로 설정하지 못했습니다. 연결 풀러나 프록시를 거친다면 세션 \
             설정(PostgreSQL은 시작 매개변수 options)을 넘기도록 설정하세요"
        );
        assert_eq!(
            connect_error_text(&ConnectError::UnsupportedTarget),
            "연결 설정이 드라이버와 맞지 않습니다. 연결을 새로 만드세요"
        );
    }

    /// 파일 DB 연결은 네트워크를 거치지 않아 암호화 표시를 붙이지 않는다.
    #[test]
    fn local_transport_has_no_encryption_mark() {
        let connected = |access| ConnectionStatus::Connected {
            name: "로컬 파일".into(),
            transport: Transport::Local,
            access,
            tag: ConnectionTag::Untagged,
            path: ConnectPath::Direct,
            transaction: TransactionStatus::Idle,
            commit: dadb_core::CommitMode::Auto,
        };

        assert_eq!(
            status_text(&connected(AccessMode::ReadWrite)),
            "연결됨: 로컬 파일"
        );
        assert_eq!(
            status_text(&connected(AccessMode::ReadOnly)),
            "연결됨: 로컬 파일 · 읽기 전용"
        );
    }
}
