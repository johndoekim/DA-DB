//! 열린 연결들(#62). 연결마다 세션, 스키마 트리 모델, 연결·이벤트 작업, 마지막 실행을 든다.
//!
//! 연결은 `MainView`가 목록으로 들고, 에디터 탭마다 쓸 연결을 고른다([`LiveKey`]). 여기에는 연결 하나의 상태와,
//! 화면과 상관없는 판단(연결 버튼에 할 일, 탭이 쓰는 연결 수)을 둔다.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use dadb_config::{ConnectionId, ConnectionProfile, ConnectionTag};
use dadb_core::{ColumnInfo, PlanMode, ServerMatching, ServerView, Text, TransactionStatus};
use gpui_kit::{Entity, SharedString, Task};

use crate::alter_dialog::ShownAlter;
use crate::catalog_model::CatalogModel;
use crate::export_dialog::ExportChoice;
use crate::result_panel::RerunFile;
use crate::run_text::RunText;
use crate::session::{RunId, Session};
use crate::sql_tab::TabKey;
use crate::transfer::ShownTransfer;

/// 열린 연결을 가리키는 값. 같은 저장된 연결은 하나만 연다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveKey {
    /// 저장된 연결
    Saved(ConnectionId),
    /// 저장된 연결의 설정에서 DB 이름만 바꿔 연, 같은 서버의 다른 DB(#161)
    Database(ConnectionId, DatabaseKey),
    /// 측정 모드 연결(`DADB_PROBE_CONNECT`의 몇 번째 대상). 저장된 연결 목록에 없다.
    Probe(usize),
}

impl LiveKey {
    /// 저장된 연결 `id`에서 `database`를 연 것. 없으면 그 연결 자신이다.
    pub fn on_server(id: ConnectionId, database: Option<&str>) -> Self {
        match database {
            Some(name) => Self::Database(id, DatabaseKey::of(name)),
            None => Self::Saved(id),
        }
    }

    /// 설정을 가져온 저장된 연결. 서버의 다른 DB를 연 것이면 그 바탕이 된 연결이다.
    pub fn saved(self) -> Option<ConnectionId> {
        match self {
            Self::Saved(id) | Self::Database(id, _) => Some(id),
            Self::Probe(_) => None,
        }
    }

    /// 연결 설정과 다른 DB를 연 것이면 그 DB(#161).
    pub fn database(self) -> Option<DatabaseKey> {
        match self {
            Self::Database(_, database) => Some(database),
            Self::Saved(_) | Self::Probe(_) => None,
        }
    }
}

/// DB 이름 하나를 가리키는 번호(#161). 같은 이름은 늘 같은 번호다.
///
/// [`LiveKey`]는 화면 곳곳에서 값으로 오간다. 글을 그대로 들면 그때마다 복제해야 해서, 이름은 표에 한 번만 두고 번호를 준다.
/// 표는 줄지 않지만 사용자가 연 DB만큼만 는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DatabaseKey(usize);

/// [`DatabaseKey`]의 이름표. 번호가 자리다.
static DATABASE_NAMES: Mutex<Vec<Arc<str>>> = Mutex::new(Vec::new());

impl DatabaseKey {
    pub fn of(name: &str) -> Self {
        // 뒤에 더하기만 하므로 다른 스레드가 멈췄어도 표는 온전하다.
        let mut names = DATABASE_NAMES
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let at = names.iter().position(|known| **known == *name);
        Self(at.unwrap_or_else(|| {
            names.push(Arc::from(name));
            names.len() - 1
        }))
    }

    pub fn name(self) -> Arc<str> {
        let names = DATABASE_NAMES
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::clone(&names[self.0])
    }
}

/// 연결 상태에 보일 이름과 표시. 연결할 때의 값이고, 연결한 뒤 편집해도 다시 연결하기 전까지 그대로다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectLabel {
    pub name: String,
    /// 연결 대상(`사용자@호스트:포트/DB`나 파일 경로). 이름이 같은 연결을 가를 때 붙인다(#124).
    pub target: String,
    pub tag: ConnectionTag,
    /// 저장된 연결에서 연 다른 DB의 이름(#161). 연결 설정의 DB면 없다.
    pub database: Option<Arc<str>>,
}

impl ConnectLabel {
    /// `profile`은 DB 이름까지 바꾼, 연결에 쓸 설정이다.
    pub fn of(key: LiveKey, profile: &ConnectionProfile) -> Self {
        Self {
            name: profile.name.clone(),
            target: profile.target(),
            tag: profile.tag,
            database: key.database().map(DatabaseKey::name),
        }
    }

    /// 화면에 보일 이름: `연결 이름 / DB`. `now`는 드라이버가 알려 준 지금 DB다. 알려 주지 않았으면 연 DB의 이름을, 그것도
    /// 없으면 연결 이름만 보인다.
    pub fn shown(&self, now: Option<&str>) -> String {
        match now
            .or(self.database.as_deref())
            .filter(|name| !name.is_empty())
        {
            Some(database) => format!("{} / {database}", self.name),
            None => self.name.clone(),
        }
    }
}

/// 실행한 글이 어디서 왔는지(#82).
#[derive(Debug, Clone, PartialEq)]
pub enum RunOrigin {
    /// 에디터 글. 서버 에러 위치로 에디터 커서를 옮긴다.
    Editor,
    /// 결과의 `서버에서 정렬`·`서버에서 필터`. 실행한 글은 원래 문장을 감싼 것이라 에러 위치가 에디터 글의 위치가 아니다.
    Server(ServerRun),
    /// 결과의 `다시 실행해 모든 행` 내보내기(#83). 실행한 글은 마지막 결과를 낸 글(서버에서 정렬·필터했으면 감싼 글)이라
    /// 에러 위치가 에디터 글의 위치가 아니다.
    Export(RerunExport),
    /// 에디터 글을 실행하고 결과를 표 대신 파일에 쓴다(저장한 내보내기 작업, #179). 매개변수를 묻고, 에러 위치는 에디터
    /// 글의 위치다.
    File(Arc<RerunFile>),
    /// 에디터 글의 실행 계획(#163). 에러 위치는 에디터 글의 위치다.
    Plan(PlanMode),
}

impl RunOrigin {
    /// 문장을 실행하지 않고 예상한 계획만 묻는지.
    pub fn only_estimates(&self) -> bool {
        matches!(self, Self::Plan(PlanMode::Estimate))
    }

    /// 실행한 글이 에디터에 있는 글인지. 결과를 낸 글을 다시 보낸 실행이 아니다.
    pub fn is_editor_text(&self) -> bool {
        matches!(self, Self::Editor | Self::File(_) | Self::Plan(_))
    }
}

/// 다시 실행해 내보내는 실행(#83). 결과는 표에 붙이지 않고, 열 정보가 오면 바로 파일에 쓴다.
#[derive(Debug, Clone, PartialEq)]
pub struct RerunExport {
    /// 원래 문장과 서버에 건 것. 다시 실행해도 다음 정렬·필터·내보내기의 바탕은 감싼 글이 아니라 이것이다.
    pub source: ServerRun,
    /// 쓸 파일과 방법. 결과 패널만 읽는다.
    pub file: Arc<RerunFile>,
}

/// 결과 패널이 보이는 결과의 내보내기를 작업으로 저장해 달라고 한다(#179).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveExportRequested {
    /// 결과를 낸 문장. 서버에서 정렬하고 필터했으면 감싼 글이고, 비밀번호 이름의 매개변수는 값 대신 이름이다.
    pub sql: String,
    pub choice: ExportChoice,
    /// 저장 창이 열릴 폴더.
    pub folder: PathBuf,
}

/// 결과 패널이 다시 실행해 내보내 달라고 한다(#83). `sql`은 마지막 결과를 낸 글이다.
#[derive(Debug, Clone, PartialEq)]
pub struct RerunExportRequested {
    pub sql: String,
    pub export: RerunExport,
}

/// 결과를 낸 문장과 서버가 그 결과에 건 정렬·필터(#82, #159).
#[derive(Debug, Clone, PartialEq)]
pub struct ServerRun {
    /// 감싸기 전 원래 문장. 그 결과를 다시 서버로 보내면 감싼 글이 아니라 이 문장을 감싼다.
    pub statement: String,
    /// 서버에 걸 때의 결과 열. 원래 문장을 그대로 실행했으면 비었다.
    pub columns: Arc<[ColumnInfo]>,
    /// 서버에 건 필터와 정렬. 비었으면 원래 문장 그대로 실행했다.
    pub view: ServerView,
    /// 서버의 조건이 앱 안의 필터와 같게 걸리는지.
    pub matching: ServerMatching,
    /// 원래 문장에 비밀번호 이름의 매개변수(#165)가 들었으면 실행 기록에 남길 글. 다시 실행할 때도 값을 남기지 않는다.
    pub recorded: Option<String>,
}

impl ServerRun {
    /// `statement`를 그대로 실행했다.
    pub fn plain(statement: String) -> Self {
        Self {
            statement,
            columns: Arc::from([]),
            view: ServerView::default(),
            matching: ServerMatching::Same,
            recorded: None,
        }
    }
}

/// 결과 패널이 서버에서 정렬하고 필터해 달라고 한다. `sql`은 원래 문장을 감싼 글이다.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerRunRequested {
    pub sql: String,
    pub run: ServerRun,
}

/// 연결 하나의 마지막 실행. 서버 에러 위치로 커서를 옮기고, 실행 중인 문장을 찾을 때 쓴다. 세션은 실행을
/// 차례로 하므로 연결에서 일하는 것은 마지막 실행뿐이다.
pub struct LastRun {
    pub run: RunId,
    /// 실행을 시작한 탭.
    pub tab: TabKey,
    /// 실행한 글과 보낸 문장들.
    pub text: RunText,
    /// 세션이 지금(또는 마지막으로) 실행한 문장의 번호.
    pub current: usize,
    /// 그 문장을 보내기 전의 트랜잭션 상태. 취소로 끝난 문장이 트랜잭션 전체를 되돌렸는지 볼 때 쓴다(28-1).
    pub before_statement: TransactionStatus,
    /// 글이 어디서 왔는지. 에디터 글(실행 계획 포함)일 때만 에러 위치로 커서를 옮긴다.
    pub origin: RunOrigin,
}

/// 커밋·롤백이나 커밋 방식 바꾸기를 세션에 보내고 답을 기다리는 중(#63). 답이 오면 `tab`의 알림 줄에 결과를
/// 보인다. 기다리는 동안 커밋·롤백 단추와 커밋 방식 단추는 꺼진다.
pub struct TransactionCommand {
    pub run: RunId,
    /// 단추를 누른 탭(그때 고른 탭).
    pub tab: TabKey,
}

/// 셀 편집 저장을 세션에 보내고 답을 기다리는 중(#71). 그동안 연결은 바쁘다: 다른 실행, 커밋·롤백, 커밋 방식
/// 바꾸기를 받지 않는다. 답은 `tab`의 결과 패널이 받는다.
pub struct SaveCommand {
    pub run: RunId,
    /// 저장한 결과의 탭.
    pub tab: TabKey,
    /// 첫 문장. "잃는 작업"과 창 닫기에서 실행 중인 쓰기로 보인다.
    pub first: String,
}

/// 행 옮기기(CSV 가져오기 #169, DB 간 복사 #170)나 구조 바꾸기(#172)를 세션에 보내고 답을 기다리는 중. 그동안 연결은 셀
/// 편집을 저장할 때처럼 바쁘다.
pub struct TransferCommand {
    pub run: RunId,
    pub role: TransferRole,
    /// 값을 뺀 `INSERT` 문장, 읽는 문장, 구조를 바꾸는 문장. 쓰기면 "잃는 작업"과 창 닫기에서 실행 중인 쓰기로 보인다.
    pub sql: String,
    /// 다른 일을 받지 않는 까닭.
    pub busy: Text,
}

/// 행을 옮기거나 구조를 바꾸는 연결이 하는 일.
pub enum TransferRole {
    /// 행을 넣는다. 진행과 결과를 창에 보인다.
    Into(Rc<dyn ShownTransfer>),
    /// 넣을 행을 읽는다. 결과는 넣는 연결이 알린다.
    From,
    /// 구조를 바꾼다(#172). 결과를 창에 보인다.
    Alter(Rc<dyn ShownAlter>),
}

/// 트리가 이 앱이 바꾼 구조를 따라잡았는지(#172).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TreeState {
    #[default]
    Current,
    /// 구조를 바꿨고 아직 다시 읽지 않았다. 트리는 다른 연결로 읽어, 커밋해야 바뀐 구조가 보인다.
    Behind,
}

/// 열린 연결 하나. 연결 중이거나, 연결됐거나, 실패했거나 끊긴 연결이다(끊긴 연결도 탭이 계속 가리킨다).
/// 연결 상태 문구는 연결 패널이 든다.
pub struct LiveConnection {
    pub key: LiveKey,
    pub label: ConnectLabel,
    /// 연결을 맺을 때마다 새로 받는 번호(창 안에서 늘기만 한다). 확인 창이 떠 있는 동안 다시 연결됐는지,
    /// 늦게 온 연결 결과와 세션 종료가 지금 연결의 것인지 가린다.
    pub generation: u64,
    /// 에디터 연결. 버리면 실행 중인 쿼리를 취소하고 연결을 닫는다.
    pub session: Option<Session>,
    /// 스키마 트리 모델(트리 전용 연결 포함). 세션을 버리면 함께 버린다.
    pub catalog: Option<Entity<CatalogModel>>,
    /// 트리가 보이는 DB(#167). 연결할 때의 DB이고, 에디터에서 `USE`로 바꿔도 그대로다. 드라이버가 알려 주지 않으면 없다.
    pub catalog_database: Option<Arc<str>>,
    /// 진행 중인 연결 시도. 다시 연결하거나 끊으면 버려서 멈춘다.
    pub connecting: Option<Task<()>>,
    /// 세션 이벤트를 받는 작업.
    pub events: Option<Task<()>>,
    pub last_run: Option<LastRun>,
    /// 답을 기다리는 커밋·롤백이나 커밋 방식 바꾸기(#63).
    pub transaction_command: Option<TransactionCommand>,
    /// 답을 기다리는 셀 편집 저장(#71).
    pub saving: Option<SaveCommand>,
    /// 답을 기다리는 행 옮기기(#169, #170)나 구조 바꾸기(#172).
    pub transfer: Option<TransferCommand>,
    pub tree: TreeState,
    /// 연결한 뒤 세션 설정을 바꾸는 문장을 실행했는지(#160).
    pub settings: SessionSettings,
}

/// 연결 하나를 가리키는 창(#168)이 보일 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionPlace {
    pub key: LiveKey,
    pub name: SharedString,
    pub tag: ConnectionTag,
}

impl ConnectionPlace {
    pub fn is_production(&self) -> bool {
        self.tag == ConnectionTag::Production
    }
}

/// 에디터 연결의 세션 설정(`search_path`, 고른 DB, 임시 테이블 등)이 연결할 때 그대로인지. 바뀌었으면 같은 문장이 트리
/// 연결에서 다른 테이블이나 다른 행을 볼 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionSettings {
    #[default]
    AsConnected,
    Changed,
}

impl LiveConnection {
    pub fn new(key: LiveKey, label: ConnectLabel, generation: u64) -> Self {
        Self {
            key,
            label,
            generation,
            session: None,
            catalog: None,
            catalog_database: None,
            connecting: None,
            events: None,
            last_run: None,
            transaction_command: None,
            saving: None,
            transfer: None,
            tree: TreeState::Current,
            settings: SessionSettings::AsConnected,
        }
    }

    /// 드라이버가 알려 준 지금 DB(#161). 연결되지 않았거나 알려 주지 않으면 없다.
    pub fn database(&self) -> Option<Arc<str>> {
        self.session.as_ref().and_then(Session::database)
    }

    /// 화면에 보일 이름과 지금 쓰는 DB([`ConnectLabel::shown`]).
    pub fn shown_name(&self) -> String {
        self.label.shown(self.database().as_deref())
    }

    /// 창에 보일 이 연결의 이름과 운영 표시.
    pub fn place(&self) -> ConnectionPlace {
        ConnectionPlace {
            key: self.key,
            name: self.shown_name().into(),
            tag: self.label.tag,
        }
    }

    /// 연결됐거나 연결 중이다. 실패했거나 끊긴 연결은 아니다.
    pub fn is_open(&self) -> bool {
        self.session.is_some() || self.connecting.is_some()
    }
}

/// 연결 버튼(또는 연결 행 두 번 누르기)에 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectPlan {
    /// 이미 열린(연결됨, 연결 중) 연결이다. 다시 연결하지 않고 고른 탭만 그 연결을 쓰게 한다.
    Attach,
    /// 연결을 맺는다. 그 연결이 열려 있으면 버리고 다시 맺는다(다시 연결).
    Connect,
}

/// 연결 버튼에 할 일을 정한다. `open`은 그 연결이 열려 있는지, `tab_uses`는 고른 탭이 이미 그 연결을
/// 쓰는지다. 고른 탭이 쓰는 연결을 다시 누르면 일부러 다시 연결하는 것이다(설정을 고친 뒤 등).
pub fn connect_plan(open: bool, tab_uses: bool) -> ConnectPlan {
    if open && !tab_uses {
        ConnectPlan::Attach
    } else {
        ConnectPlan::Connect
    }
}

/// 연결마다 그 연결을 쓰는 탭 수. `tabs`는 탭마다 쓰는 연결이다. 쓰는 탭이 없는 연결은 넣지 않는다.
pub fn tab_counts(tabs: impl IntoIterator<Item = Option<LiveKey>>) -> Vec<(LiveKey, usize)> {
    let mut counts: Vec<(LiveKey, usize)> = Vec::new();
    for key in tabs.into_iter().flatten() {
        match counts.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, count)) => *count += 1,
            None => counts.push((key, 1)),
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use dadb_config::{ConnectionId, ConnectionTag};

    use super::{ConnectLabel, ConnectPlan, DatabaseKey, LiveKey, connect_plan, tab_counts};

    #[test]
    fn connect_attaches_to_open_connection_unless_tab_already_uses_it() {
        assert_eq!(connect_plan(true, false), ConnectPlan::Attach);
        assert_eq!(connect_plan(true, true), ConnectPlan::Connect);
        assert_eq!(connect_plan(false, false), ConnectPlan::Connect);
        assert_eq!(connect_plan(false, true), ConnectPlan::Connect);
    }

    #[test]
    fn tab_counts_skip_tabs_without_connection() {
        let (a, b) = (LiveKey::Saved(ConnectionId(1)), LiveKey::Probe(0));

        assert_eq!(
            tab_counts([Some(a), None, Some(b), Some(a)]),
            vec![(a, 2), (b, 1)]
        );
        assert_eq!(tab_counts([None, None]), Vec::new());
    }

    #[test]
    fn saved_key_has_id() {
        assert_eq!(
            LiveKey::Saved(ConnectionId(3)).saved(),
            Some(ConnectionId(3))
        );
        assert_eq!(LiveKey::Probe(0).saved(), None);
    }

    /// 다른 DB의 열쇠는 바탕 연결과 DB 이름을 함께 든다. 이름은 대소문자까지 같아야 같다(#161).
    #[test]
    fn database_key_keeps_connection_and_name() {
        let id = ConnectionId(3);
        let sales = LiveKey::on_server(id, Some("sales"));

        assert_eq!(sales, LiveKey::on_server(id, Some("sales")));
        assert_ne!(sales, LiveKey::on_server(id, Some("Sales")));
        assert_ne!(sales, LiveKey::on_server(ConnectionId(4), Some("sales")));
        assert_eq!(sales.saved(), Some(id));
        assert_eq!(
            sales.database().map(|name| name.name().to_string()),
            Some("sales".into())
        );
        assert_eq!(LiveKey::on_server(id, None), LiveKey::Saved(id));
        assert_eq!(LiveKey::Saved(id).database(), None);
    }

    #[test]
    fn label_shows_the_database_in_use() {
        let label = |database: Option<&str>| ConnectLabel {
            name: "운영".into(),
            target: "app@db:1433/app".into(),
            tag: ConnectionTag::Production,
            database: database.map(|name| DatabaseKey::of(name).name()),
        };

        // 드라이버가 알려 주지 않는 DB는 이름이 지금과 같다.
        assert_eq!(label(None).shown(None), "운영");
        assert_eq!(label(None).shown(Some("")), "운영");
        assert_eq!(label(None).shown(Some("app")), "운영 / app");
        // 연결하기 전에는 열려는 DB, 연결한 뒤에는 지금 DB다(`USE`).
        assert_eq!(label(Some("sales")).shown(None), "운영 / sales");
        assert_eq!(label(Some("sales")).shown(Some("app")), "운영 / app");
    }
}
