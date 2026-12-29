//! 이 PC에 깔린 도구와 실제 서버로 백업하고 다른 DB에 복원한다. 도구가 이름과 파일을 읽는 방식은 OS마다 달라, 컨테이너 안의
//! 도구로 하는 드라이버 시험으로는 다 볼 수 없다.
//!
//! 서버는 환경 변수 `DADB_BACKUP_SERVER`(`드라이버|포트|사용자|비밀번호|DB`)로 받는다. `DB`와 `DB_2`라는 이름의 빈 DB 둘이 있어야
//! 한다. 도구 폴더(`DADB_BACKUP_TOOLS`)를 주지 않으면 앱이 찾는다.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dadb_config::{
    ConnectionProfile, ConnectionTag, NetworkProfile, PasswordStorage, ProfileTarget, SecretChange,
    SecretChanges, Settings,
};
use dadb_core::{AccessMode, BackupFormat, CommitMode, LoginMethod, Password, TlsMode};
use gpui_kit::{ElementId, TestAppContext};

use super::{BACKUP, RESTORE, Screen, answer_file};
use crate::main_view::Probes;
use crate::main_view::tests::multi::click_tab;
use crate::main_view::tests::{
    ConnectionStatus, Fixture, child_count, click, connection_status, disabled, exists, let_settle,
    live_cell, menu_named, open_with_engines, press, query_state, run_sql, settle_within, shown,
    toggle, tree_node, type_and_run, wait_ready, wait_saved, wait_shown, wait_tree,
};
use crate::query_state::QueryState;
use crate::settings::AppSettings;

const LIMIT: Duration = Duration::from_secs(60);
const TABLE: &str = "주문 내역";

struct Server {
    driver: String,
    port: u16,
    user: String,
    password: String,
    /// 백업할 DB와 복원할 DB.
    databases: [String; 2],
}

impl Server {
    fn given() -> Self {
        let given = std::env::var("DADB_BACKUP_SERVER").unwrap();
        let [driver, port, user, password, database]: [&str; 5] = given
            .split('|')
            .collect::<Vec<_>>()
            .try_into()
            .expect("드라이버|포트|사용자|비밀번호|DB");
        Self {
            driver: driver.into(),
            port: port.parse().unwrap(),
            user: user.into(),
            password: password.into(),
            databases: [database.into(), format!("{database}_2")],
        }
    }

    fn is_postgres(&self) -> bool {
        self.driver == "postgres"
    }

    /// SQL에 쓰는 테이블 이름. 연결한 DB에서 찾는다.
    fn table(&self) -> String {
        if self.is_postgres() {
            format!("\"{TABLE}\"")
        } else {
            format!("`{TABLE}`")
        }
    }

    /// 줄바꿈 꼴 둘, 따옴표, 역슬래시, Ctrl-Z(Windows가 글 파일의 끝으로 보는 글자)와 이진 값이 든 테이블.
    fn setup(&self) -> [String; 2] {
        let table = self.table();
        if self.is_postgres() {
            return [
                format!("CREATE TABLE {table} (id int PRIMARY KEY, memo text, raw bytea)"),
                format!(
                    r"INSERT INTO {table} SELECT n, '메모 ' || n || E'\r\n둘째 줄\n''따옴표'' \\ \x1a 끝', decode(md5(n::text) || '1a00', 'hex') FROM generate_series(1, 20000) n"
                ),
            ];
        }
        [
            format!("CREATE TABLE {table} (id int PRIMARY KEY, memo text, raw blob)"),
            format!(
                r"INSERT INTO {table} WITH RECURSIVE s AS (SELECT 1 n UNION ALL SELECT n + 1 FROM s WHERE n < 1000) SELECT n, CONCAT('메모 ', n, '\r\n둘째 줄\n''따옴표'' \\ ', CHAR(26), ' 끝'), CONCAT(UNHEX(MD5(n)), CHAR(26), CHAR(0)) FROM s"
            ),
        ]
    }

    /// 테이블의 행 수와 모든 값의 검사합.
    fn checksum(&self) -> String {
        let table = self.table();
        if self.is_postgres() {
            format!(
                "SELECT count(*) || ' ' || md5(string_agg(id || memo || raw::text, '|' ORDER BY id)) FROM {table}"
            )
        } else {
            format!(
                "SELECT CONCAT(COUNT(*), ' ', SUM(CRC32(CONCAT(id, memo))), ' ', SUM(CRC32(raw))) FROM {table}"
            )
        }
    }

    fn profile(&self, id: dadb_config::ConnectionId, index: usize) -> ConnectionProfile {
        ConnectionProfile {
            id,
            name: ["가", "나"][index].into(),
            driver: self.driver.clone(),
            target: ProfileTarget::Network(NetworkProfile {
                host: "127.0.0.1".into(),
                port: self.port,
                login: LoginMethod::Password,
                user: self.user.clone(),
                database: self.databases[index].clone(),
                password: PasswordStorage::Keychain,
                tls: TlsMode::Prefer,
                client_cert: None,
                ssh: None,
                proxy: None,
            }),
            access: AccessMode::ReadWrite,
            tag: ConnectionTag::Untagged,
            commit: CommitMode::Auto,
        }
    }
}

impl Screen {
    /// 실제 드라이버로 창을 열고 두 DB의 연결을 저장한다.
    fn with_server(cx: &mut TestAppContext, server: &Server) -> Self {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let fixture = Fixture::new();
        let engines = dadb_drivers::drivers().into_iter().map(Arc::from).collect();
        let (handle, view) = open_with_engines(cx, &fixture, Probes::default(), engines);
        if let Some(folder) = std::env::var_os("DADB_BACKUP_TOOLS") {
            let settings = Settings {
                tool_folders: [(server.driver.clone(), PathBuf::from(folder))].into(),
                ..Settings::default()
            };
            cx.update(|cx| AppSettings::set(settings, cx));
        }
        wait_ready(cx, &view);
        let store = cx.update(|cx| view.read(cx).store.clone());
        for index in 0..server.databases.len() {
            let id = cx.update(|cx| store.read(cx).new_id());
            let secret = SecretChange::Set(Password::new(server.password.as_str()));
            store.update(cx, |store, cx| {
                store.upsert(
                    server.profile(id, index),
                    SecretChanges::password(secret),
                    cx,
                );
            });
        }
        wait_saved(cx, &view);
        Self {
            handle,
            view,
            state: Arc::default(),
            folder: tempfile::tempdir().unwrap(),
            fixture,
        }
    }

    /// 보이는 탭을 `index`번째 연결에 붙인다.
    fn connect(&self, cx: &mut TestAppContext, index: usize) {
        click(cx, self.handle, ("conn-item", index));
        click(cx, self.handle, "conn-connect");
        settle_within(cx, LIMIT, |cx| {
            matches!(
                connection_status(cx, &self.view),
                ConnectionStatus::Connected { .. }
            )
        });
    }

    fn run(&self, cx: &mut TestAppContext, sql: &str) {
        run_sql(cx, self.handle, &self.view, sql);
        let state = query_state(cx, &self.view);
        assert!(
            !matches!(state, QueryState::Failed { .. }),
            "{sql}: {state:?}"
        );
    }

    /// 지우는 문장이라 앱이 확인을 받는다.
    fn drop_table(&self, cx: &mut TestAppContext, server: &Server) {
        let sql = format!("DROP TABLE {}", server.table());
        type_and_run(cx, self.handle, &self.view, &sql);
        wait_shown(cx, self.handle, "risk-run");
        self.click(cx, "risk-run");
        settle_within(cx, LIMIT, |cx| {
            matches!(query_state(cx, &self.view), QueryState::CommandDone { .. })
        });
    }

    fn first_cell(&self, cx: &mut TestAppContext, sql: &str) -> String {
        self.run(cx, sql);
        live_cell(cx, &self.view, 0, 0).unwrap()
    }

    /// 백업하는 단위의 행. `PostgreSQL`은 연결 행, `MySQL`은 트리의 스키마 행이다.
    fn unit_row(&self, cx: &mut TestAppContext, server: &Server, index: usize) -> ElementId {
        if server.is_postgres() {
            return ("conn-item", index).into();
        }
        self.tree_row(cx, index, &[&server.databases[index]])
    }

    fn tree_row(&self, cx: &mut TestAppContext, index: usize, path: &[&str]) -> ElementId {
        // 트리의 내용은 보이는 탭의 연결에서 읽는다.
        click_tab(cx, self.handle, index);
        wait_tree(cx, self.handle, &self.view);
        let_settle(cx);
        let node = tree_node(cx, &self.view, path);
        ("tree-node", node as usize + (index << 32)).into()
    }

    /// 끝나기를 기다리고 결과와 도구의 줄을 보인다.
    fn end(&self, cx: &mut TestAppContext) -> String {
        settle_within(cx, LIMIT, |cx| exists(cx, self.handle, "backup-end"));
        let end = self.shown(cx, "backup-end");
        println!("{end}");
        (0..10_usize)
            .filter_map(|line| shown(cx, self.handle, ("backup-message", line)))
            .for_each(|line| println!("  {line}"));
        self.click(cx, "backup-close");
        end
    }

    fn save_real(&self, cx: &mut TestAppContext, row: ElementId, format: BackupFormat, name: &str) {
        menu_named(cx, self.handle, row, BACKUP);
        self.wait_tool(cx);
        println!("{}", self.shown(cx, "backup-tool"));
        self.pick_format(cx, format);
        self.save_to(cx, name);
        let end = self.end(cx);
        assert!(end.contains("저장했습니다"), "{end}");
        assert_eq!(self.left(), [name]);
    }

    fn restore_real(&self, cx: &mut TestAppContext, row: ElementId, name: &str) {
        menu_named(cx, self.handle, row, RESTORE);
        answer_file(cx, &self.file(name));
        self.wait_tool(cx);
        self.click(cx, "backup-consent");
        self.click(cx, "backup-start");
        let end = self.end(cx);
        assert!(end.starts_with("복원했습니다"), "{end}");
        click_tab(cx, self.handle, 1);
        std::fs::remove_file(self.file(name)).unwrap();
    }
}

#[gpui_kit::test]
#[ignore = "실제 도구와 서버가 있어야 한다(#171): DADB_BACKUP_SERVER=... cargo test -p dadb-app -- --ignored real_tools --nocapture"]
fn real_tools_bring_everything_back(cx: &mut TestAppContext) {
    let server = Server::given();
    let screen = Screen::with_server(cx, &server);
    // 첫 탭은 백업할 DB, 둘째 탭은 복원할 DB에 붙는다.
    screen.connect(cx, 0);
    for sql in server.setup() {
        screen.run(cx, &sql);
    }
    let expected = screen.first_cell(cx, &server.checksum());
    println!("{expected}");
    press(cx, screen.handle, "ctrl-t");
    screen.connect(cx, 1);

    let formats: &[BackupFormat] = if server.is_postgres() {
        &[BackupFormat::Archive, BackupFormat::Sql]
    } else {
        &[BackupFormat::Sql]
    };
    for format in formats {
        let name = format!("가게 백업.{}", format.extension());
        let from = screen.unit_row(cx, &server, 0);
        screen.save_real(cx, from, *format, &name);
        let to = screen.unit_row(cx, &server, 1);
        screen.restore_real(cx, to, &name);
        assert_eq!(screen.first_cell(cx, &server.checksum()), expected);
        screen.drop_table(cx, &server);
    }

    // 테이블 하나. 이름을 인자로 넘기는 길이 DB와 다르다.
    let schema = if server.is_postgres() {
        "public"
    } else {
        &server.databases[0]
    };
    screen.tree_row(cx, 0, &[schema]);
    let node = tree_node(cx, &screen.view, &[schema]);
    // 연결한 DB의 스키마는 처음부터 펼쳐져 있다.
    let_settle(cx);
    if child_count(cx, &screen.view, node) == 0 {
        toggle(cx, screen.handle, node);
    }
    settle_within(cx, LIMIT, |cx| child_count(cx, &screen.view, node) > 0);
    let row = screen.tree_row(cx, 0, &[schema, TABLE]);
    if cfg!(windows) && server.driver == "mysql" {
        menu_named(cx, screen.handle, row.clone(), BACKUP);
        screen.wait_tool(cx);
        let problem = shown(cx, screen.handle, "transfer-problem");
        if let Some(problem) = problem {
            // `MySQL`의 `mysqldump`는 이름을 읽지 못한다. 깨진 이름으로 실패하기 전에 알린다.
            println!("{problem}");
            assert!(problem.contains("이름을 읽지 못합니다"), "{problem}");
            assert!(disabled(cx, screen.handle, "backup-start"));
            return;
        }
        screen.click(cx, "backup-close");
    }
    screen.save_real(cx, row, BackupFormat::Sql, "표.sql");
    let to = screen.unit_row(cx, &server, 1);
    screen.restore_real(cx, to, "표.sql");
    assert_eq!(screen.first_cell(cx, &server.checksum()), expected);
}
