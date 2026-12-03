# Task #29 구현계획서: SSH 터널

| 항목 | 값 |
|---|---|
| 이슈 | #29 |
| 브랜치 | `task/29-ssh-tunnel` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_29.md](task_29.md) |
| 작성일 | 2026-12-03 |
| 승인 | 작업지시자 지시 "승인 후 추천대로 쭉 진행"(2026-12-03)에 따라 G2·G3·G4에서 멈추지 않고 PR 생성까지 진행한다(작업 절차 1절 예외). 실행 방식: 이 세션에서 직접 실행하고, 끝에 새 검토자가 브랜치 전체를 본다(AI 권고). G5 머지는 따로 승인받는다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 바로 닿지 않는 DB 서버에 SSH 서버를 거쳐 연결하고, 취소·스트리밍·트리·읽기 전용·TLS 검증을 바로 연결할 때와 같은 약속으로 쓴다.

**구성:** `dadb-ssh`가 SSH 세션 둘을 열어 core의 `Tunnel` 둘(에디터용, 트리용)로 내준다. `dadb-driver-net`이 길(`Route`)에 따라 TCP나 터널 스트림을 돌려주고, 드라이버는 같은 스트림 타입으로 본 연결과 취소를 맺는다. app은 터널을 여는 일(`TunnelOpener`)과 화면을 맡는다.

**도구:** Rust 1.100.1(stable, MSVC), russh 0.65.4, tokio 1, PowerShell 7, git, gh, Docker(OpenSSH·PostgreSQL·MySQL 컨테이너)

## 공통 제약

- **새 의존성**: `russh = { version = "=0.65.4", default-features = false, features = ["ring", "rsa"] }`를 `dadb-ssh`에만 더한다. `ring`(HMAC-SHA1, known_hosts의 감춘 이름)은 이미 트리에 있는 버전을 쓴다. core에 `tokio`(기능 없음). 다른 직접 의존성은 워크스페이스에 있는 것만 쓴다.
- `russh` 타입을 `dadb-ssh` 공개 API에 드러내지 않는다. 드라이버와 core는 `dadb-ssh`를 모른다. app만 `dadb-ssh`를 의존한다.
- 설정 폴더의 `known_hosts`와 `~/.ssh/known_hosts`를 읽고 쓰는 일은 `dadb-config`가 한다. `dadb-ssh`는 파일 내용을 글로 받아 판단만 한다.
- 비밀값은 `Password`로만 넘기고 에러·`Debug`에 나오지 않는다.
- 터널이 있는 연결은 어떤 경우에도 터널 없이 연결하지 않는다.
- **고정 값과 이름**

  | 항목 | 값 |
  |---|---|
  | 크레이트 | `crates/ssh`, `dadb-ssh` |
  | 로그인 시간 제한 | `pub const LOGIN_TIMEOUT: Duration` = 10초(세션마다) |
  | 생존 확인 | 15초, 3번 |
  | 받는 작업 | 쌓는 상한 `BUFFER_BYTES` = 1 MiB, 멈춘 동안 `DRIP_EVERY` = 10초마다 `DRIP_BYTES` = 256 KiB |
  | 스트림을 버린 뒤 보낼 것을 기다리는 시간 | `DRAIN_TIMEOUT` = 2초 |
  | 호스트 키 종류 | Ed25519, ECDSA(P-256, P-384, P-521), RSA(SHA-512, SHA-256). SHA-1 `ssh-rsa`는 받지 않는다 |
  | 앱 파일 | `{설정 폴더}/known_hosts` |
  | 키체인 | `connection/{id}/ssh-password`, `connection/{id}/ssh-passphrase` |
  | 파일 형식 | `FORMAT_VERSION` = 5 |

## 검토 시 주의할 점

1. **결과를 다 받지 않고 5분 두기**: SSH 서버가 세션을 끊지 않고, 그동안 취소와 트리가 되고, 이어 받을 수 있다(1단계 `paused_channel_survives_server_keepalive`, 2단계 `open_result_can_be_cancelled_through_tunnel`).
2. **터널을 무시하고 바로 연결**: DB 호스트가 `/…`여도 터널 설정이 있으면 로컬 소켓으로 가지 않는다(2단계 `unix_path_does_not_bypass_tunnel`).
3. **저장된 키와 종류가 다른 키**: 저장된 종류를 먼저 요구하고, 그래도 다르면 바뀐 것으로 본다(1단계 `known_key_type_is_requested_first`, `different_key_type_counts_as_changed`).
4. **비밀번호가 틀림**: 서버에 실패가 한 번만 남고 두 번째 로그인을 하지 않는다(1단계 `wrong_password_fails_once`).
5. **호스트 키 확인 창이 떠 있는 동안의 실패**: 키를 저장하지 못하면 연결하지 않고 알린다. 취소하면 아무것도 저장하지 않는다(4단계 `trust_failure_is_reported`, `cancelling_host_key_saves_nothing`).

---

## 1단계: `dadb-ssh` 크레이트

**파일**

| 파일 | 맡는 것 |
|---|---|
| `crates/core/src/tunnel.rs` | `SshConfig`, `SshAuth`, `HostKey`, `SshFailure`, `KeyFileProblem`, `Tunnel`, `TunnelStream` |
| `crates/ssh/src/lib.rs` | 공개 API(`open`, `SshTunnel`) |
| `crates/ssh/src/known_hosts.rs` | `known_hosts` 내용 → 판단(순수) |
| `crates/ssh/src/key_file.rs` | 키 파일 읽기와 실패 갈래 |
| `crates/ssh/src/login.rs` | 세션 하나: TCP, 키 교환, 호스트 키, 인증 |
| `crates/ssh/src/link.rs` | 세션 둘의 수명과 끊김 원인 |
| `crates/ssh/src/stream.rs` | 채널 하나의 스트림과 받는·보내는 작업 |
| `crates/ssh/src/test_server.rs` | 프로세스 안 SSH 서버(`cfg(test)`) |
| `crates/ssh/tests/openssh.rs`, `tests/common/mod.rs` | 실제 OpenSSH 컨테이너 |

- 수정: 루트 `Cargo.toml`, `crates/core/Cargo.toml`, `crates/core/src/{lib.rs,error.rs}`

**core가 만드는 것**

```rust
pub struct SshConfig { pub host: String, pub port: u16, pub user: String, pub auth: SshAuth }
pub enum SshAuth { Password(Password), KeyFile { path: PathBuf, passphrase: Password } } // 빈 암호는 암호 없는 키
pub struct HostKey { pub host: String, pub port: u16, pub key_type: String, pub fingerprint: String, pub openssh: String }
pub enum SshFailure {
    Unreachable(BoxError), UnknownHostKey(Box<HostKey>),
    HostKeyChanged { key: Box<HostKey>, file: PathBuf, line: usize },
    AuthRejected { accepted: Vec<String> }, MoreStepsRequired,
    KeyFile { path: PathBuf, problem: KeyFileProblem },
    ForwardingRefused, TargetUnreachable { host: String, port: u16 }, Lost(String), Other(BoxError),
}
pub enum KeyFileProblem { Unreadable(String), BadFormat, PassphraseNeeded, WrongPassphrase }
pub trait TunnelStream: AsyncRead + AsyncWrite + Send + Unpin {} // 담요 구현
#[async_trait] pub trait Tunnel: Send + Sync {
    async fn connect(&self, host: &str, port: u16) -> Result<Box<dyn TunnelStream>, SshFailure>;
    async fn connect_cancel(&self, host: &str, port: u16) -> Result<Box<dyn TunnelStream>, SshFailure>;
    fn lost(&self) -> Option<String>; // 끊겼으면 까닭. "SSH 터널이 끊겼다"로 시작한다
}
```

**`dadb-ssh`가 만드는 것**

```rust
pub struct KnownHostsFile { pub path: PathBuf, pub text: String }
/// 첫 로그인을 마치고 돌아온다. 두 번째 로그인은 뒤에서 한다.
pub async fn open(config: SshConfig, known_hosts: Vec<KnownHostsFile>) -> Result<SshTunnel, SshFailure>;
impl SshTunnel {
    pub fn editor(&self) -> Arc<dyn Tunnel>; // 본 연결은 데이터 세션, 취소는 제어 세션
    pub fn tree(&self) -> Arc<dyn Tunnel>;   // 둘 다 제어 세션
    pub async fn ready(&self) -> Result<(), SshFailure>; // 두 번째 로그인을 기다린다
}
```

- 스트림: `tokio::io::duplex`의 한쪽을 드라이버가 쓰고, 다른 쪽과 채널 사이를 tokio 작업이 옮긴다. 드라이버가 읽기·쓰기를 도중에 버려도 채널 쪽 일은 버려지지 않는다(`russh` #833을 피한다).
- 채널 열기는 따로 띄운 작업이 하고, 기다리던 쪽이 없으면 연 채널을 닫는다.
- 인증: 비밀번호 방식은 `none`으로 받는 방식을 먼저 묻고 `password`, 없으면 `keyboard-interactive`를 쓴다.

- [ ] **1. 실패하는 테스트 작성**
  - `known_hosts.rs`: `same_key_is_trusted`(이름, `[이름]:포트`, 감춘 이름 `|1|`, 대소문자), `unknown_host_is_new`, `changed_key_names_file_and_line`(주석·빈 줄이 있어도 실제 줄 번호), `different_key_type_counts_as_changed`, `any_matching_key_wins`(파일 둘 가운데 하나에라도 같은 키가 있으면 믿음), `markers_and_wildcards_are_ignored`, `broken_lines_are_skipped`, `known_types_come_first`
  - `key_file.rs`: OpenSSH·PKCS#8·PKCS#1·`.ppk`(v3)의 Ed25519·RSA·ECDSA, 암호 있음·없음·틀림·필요, 없는 파일, 공개 키 파일, 빈 파일
  - 프로세스 안 서버(`login.rs`, `stream.rs`, `link.rs`): `wrong_password_fails_once`, `keyboard_interactive_only_server`, `second_question_is_unsupported`, `known_key_type_is_requested_first`, `unknown_host_key_stops_before_auth`(서버가 인증 요청을 받지 않는다), `paused_editor_channel_does_not_block_control`, `paused_channel_memory_is_bounded`, `dropped_stream_closes_channel`, `written_bytes_survive_drop`, `cancelled_reads_and_writes_lose_nothing`, `half_close_reaches_the_server`, `losing_one_session_closes_the_other`, `dropping_everything_closes_both_sessions`, `second_login_failure_reaches_ready`, `lost_reason_starts_with_fixed_text`, `abandoned_open_closes_channel`, `errors_have_no_secrets`
  - `tests/openssh.rs`(Docker): 비밀번호·키(암호 있음·없음)·`keyboard-interactive`, 닫힌 포트와 없는 이름 → `TargetUnreachable`, `AllowTcpForwarding no` → `ForwardingRefused`, `paused_channel_survives_server_keepalive`(`ClientAliveInterval 15`·`CountMax 3`, 60초), 같은 시험의 5분 판(`#[ignore]`, 이 단계에서 한 번 돌린다)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-ssh` → 크레이트가 없어 실패
- [ ] **3. 구현**
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-ssh`, `cargo test -p dadb-ssh --release --test openssh -- --ignored --nocapture`. **합격 기준**: 5분 멈춘 채널이 끊기지 않고 끝까지 받는다. 멈춘 동안 다른 길의 왕복이 1초 안이다. 받는 작업이 쌓은 양이 9 MiB 이하다. 통과하지 못하면 멈추고 수행계획서 4.1절을 다시 정한다
- [ ] **5. 크기**: app이 아직 쓰지 않으므로 크기는 4단계 뒤에 잰다(수행계획서 위험 6의 기준 5 MB). 이 단계는 패키지 수와 빌드 시간을 기록한다
- [ ] **6. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **7. 단계 보고서**: `mydocs/working/task_29_stage1.md`
- [ ] **8. 커밋**: `Task #29: 1단계 - dadb-ssh 크레이트`

---

## 2단계: core의 길과 드라이버

**파일**
- 수정: `crates/core/src/{connection.rs,error.rs}`, `crates/drivers/net/src/{lib.rs,tcp.rs}`, `crates/drivers/postgres/src/{lib.rs,cancel.rs}`, `crates/drivers/mysql/src/{lib.rs,handshake.rs,cancel.rs,stream.rs}`, `NetworkTarget`을 만드는 모든 곳
- 생성: `crates/drivers/net/src/dial.rs`, `crates/drivers/postgres/tests/tunnel.rs`, `crates/drivers/mysql/tests/tunnel.rs`(시험용 `Tunnel`은 실제 `dadb-ssh`를 dev-dependency로 쓴다)

**만드는 것**

```rust
// core
pub enum Route { Direct, Tunnel(Arc<dyn Tunnel>) } // Debug는 터널 내용을 보이지 않는다
pub struct NetworkTarget { /* 지금 칸 */ pub route: Route }
ConnectError::Ssh(SshFailure)
// dadb-driver-net
pub enum NetStream { Tcp(TcpStream), Tunnel(Box<dyn TunnelStream>) } // AsyncRead + AsyncWrite
pub struct CancelRoute; // 본 연결과 같은 길로 취소 연결을 연다
pub async fn dial(target: &NetworkTarget) -> Result<(NetStream, CancelRoute), ConnectError>;
impl CancelRoute { pub async fn open(&self) -> Result<NetStream, BoxError>; }
```

- [ ] **1. 실패하는 테스트 작성**
  - net: `direct_cancel_goes_to_connected_address`, `tunnel_uses_connect_and_connect_cancel`(가짜 `Tunnel`)
  - PostgreSQL `tests/tunnel.rs`(OpenSSH + `postgres:18-alpine`): `queries_and_streams_through_tunnel`, `open_result_can_be_cancelled_through_tunnel`(200만 행에서 1,000행 받고 취소, 1초 안), `running_query_is_cancelled_through_tunnel`, `cancel_returns_after_server_handled_it`(20회 이어서 다음 문장이 멈추지 않는다), `read_only_is_applied_through_tunnel`, `verify_full_works_through_tunnel`(DB 호스트 이름으로 검증), `dropping_connection_leaves_no_backend`(`pg_stat_activity`), `unreachable_database_is_reported`, `unix_path_does_not_bypass_tunnel`
  - MySQL `tests/tunnel.rs`: 같은 시험 가운데 실행·스트리밍, 열린 결과 취소, TLS 전체 검증
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-net` → `dial`이 없어 실패
- [ ] **3. 구현**
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-driver-net -p dadb-driver-postgres -p dadb-driver-mysql`(기존 시험 전부 포함). 측정용 `--ignored`: 터널로 10만 행 받는 시간, 취소 시간
- [ ] **5. 전체 확인, 단계 보고서(`task_29_stage2.md`), 커밋**: `Task #29: 2단계 - core의 길과 드라이버`

---

## 3단계: config

**파일**
- 수정: `crates/config/src/{profile.rs,file.rs,keychain.rs,lib.rs}`, `scripts/fixtures/measure_connections.toml`, 이 타입을 쓰는 app 코드(컴파일에 필요한 만큼)
- 생성: `crates/config/src/known_hosts.rs`, `crates/config/src/ssh.rs`

**만드는 것**

```rust
pub struct SshProfile { pub host: String, pub port: u16, pub user: String, pub auth: SshAuthProfile, pub secret: PasswordStorage }
pub enum SshAuthProfile { Password, KeyFile { path: PathBuf } }
pub enum SshAuthKind { Password, Key } // ALL, label()
NetworkProfile { /* 지금 칸 */ pub ssh: Option<SshProfile> }
pub struct SshInput { pub enabled: bool, pub host: String, pub port: String, pub user: String, pub auth: SshAuthKind, pub key_file: String, pub secret: PasswordStorage }
ProfileInput { /* 지금 칸 */ pub ssh: SshInput }
FieldError::{EmptySshHost, BadSshHost, BadSshPort, EmptySshUser, EmptyKeyFile, SocketWithSsh}; FieldError::is_ssh()
pub enum SecretKind { Password, SshPassword, SshPassphrase } // 키체인 항목 하나
Keychain::{get, set, delete}(id, SecretKind, …)
pub struct SecretChanges(…); pub fn secret_changes(previous: Option<&ConnectionProfile>, next: &ConnectionProfile, typed: &TypedSecrets) -> SecretChanges;
impl ConnectionProfile { pub fn ssh(&self) -> Option<&SshProfile>; pub fn ssh_config(&self, secret: Password) -> Option<SshConfig>; }
pub fn read_known_hosts(dir: &Path, home: Option<&Path>) -> Result<Vec<(PathBuf, String)>, io::Error>;
pub fn trust_host(dir: &Path, key: &HostKey) -> io::Result<()>;
```

- [ ] **1. 실패하는 테스트 작성**
  - `file.rs`: `round_trip_keeps_ssh`, `version_4_file_becomes_version_5`, `version_4_with_ssh_is_refused`, `file_entry_with_ssh_is_refused`, `ssh_key_file_only_with_key_auth`(있어야 할 때 없음, 없어야 할 때 있음), `socket_host_with_ssh_is_refused`, `ssh_secret_written_in_file_is_not_echoed`, `measurement_fixture_is_readable`
  - `profile.rs`: 검증 표(빈 호스트, `a@b`, `ssh://b`, 포트 0, 빈 사용자, 빈 키 파일, `/var/run` 호스트), `disabled_ssh_is_dropped`, `ssh_config_uses_secret`
  - `keychain.rs`: `ssh_entries_have_their_own_names`. `secret_changes` 표: 터널 끄기 → 두 SSH 항목 지움, 비밀번호 → 키 방식 → `ssh-password` 지우고 `ssh-passphrase` 씀, 비워 두면 그대로
  - `known_hosts.rs`: `missing_files_are_empty`, `unreadable_app_file_is_an_error`, `trust_host_appends_one_line`(기본 포트·다른 포트, 줄바꿈 없는 파일 끝), `trusted_host_is_known`(`dadb-ssh`의 판단으로 확인, dev-dependency)
- [ ] **2. 실패 확인 → 구현 → 통과 확인**: `cargo test -p dadb-config`
- [ ] **3. 전체 확인, 단계 보고서(`task_29_stage3.md`), 커밋**: `Task #29: 3단계 - 연결 파일과 키체인`

---

## 4단계: app 연결 흐름

**파일**
- 생성: `crates/app/src/tunnel.rs`(`TunnelOpener`, `SshOpener`, 시험용 `FakeOpener`), `crates/app/src/host_key_dialog.rs`
- 수정: `session.rs`, `catalog_session.rs`, `main_view.rs`, `main.rs`, `connection_dialog.rs`(비밀값 묻기), `connection_panel.rs`(에러·상태 문구), `connection_store.rs`, `fake_driver.rs`

**만드는 것**

```rust
#[async_trait] pub trait TunnelOpener: Send + Sync { async fn open(&self, config: SshConfig) -> Result<OpenedTunnel, SshFailure>; }
pub struct OpenedTunnel { pub editor: Arc<dyn Tunnel>, pub tree: Arc<dyn Tunnel>, pub ready: BoxFuture<Result<(), SshFailure>> }
pub struct TunnelRequest { pub opener: Arc<dyn TunnelOpener>, pub config: SshConfig }
pub async fn open(driver, config, tunnel: Option<TunnelRequest>, options) -> Result<Opened, ConnectError>;
pub enum ConnectPath { Direct, Ssh } // ConnectionStatus::Connected에 더한다
```

- [ ] **1. 실패하는 테스트 작성**
  - `session.rs`: `editor_and_tree_use_their_tunnels`, `control_login_failure_fails_connect`, `tunnel_opens_before_driver_connects`, `lost_tunnel_reason_replaces_cause`
  - `main_view.rs`(헤드리스): `ssh_connection_reads_both_secrets_from_keychain`, `missing_secrets_are_asked_together`, `only_ssh_secret_is_asked`, `unknown_host_key_asks_then_reconnects`, `cancelling_host_key_saves_nothing`, `enter_does_not_trust_host_key`, `trust_failure_is_reported`, `changed_host_key_has_no_trust_button`, `status_shows_ssh_tunnel`(TLS, 평문, 읽기 전용), `direct_connection_does_not_open_tunnel`
  - `connection_panel.rs`: 수행계획서 3.7절 표의 문구
- [ ] **2. 실패 확인 → 구현 → 통과 확인**: `cargo test -p dadb-app`
- [ ] **3. 실행 파일 크기와 콜드 스타트**: `main` 빌드와 견준다. 5 MB 넘게 늘거나 콜드 스타트가 눈에 띄게 늘면 멈추고 보고한다
- [ ] **4. 전체 확인, 단계 보고서(`task_29_stage4.md`), 커밋**: `Task #29: 4단계 - 연결 흐름과 호스트 키 확인`

---

## 5단계: app 대화상자

**파일**
- 수정: `connection_dialog.rs`(탭과 SSH 칸. 커지면 `connection_dialog/ssh.rs`로 나눈다), `connection_panel.rs`(연결 행), `main_view.rs`(테스트)

- [ ] **1. 실패하는 테스트 작성**: `tabs_are_shown_for_network_only`, `ssh_fields_follow_checkbox_and_auth`, `saving_ssh_connection_writes_file_and_keychain`, `error_in_hidden_tab_switches_to_it`, `turning_off_tunnel_removes_ssh`, `typed_ssh_values_survive_toggle`, `editing_ssh_keeps_secret_when_left_blank`, `connection_row_shows_ssh`
- [ ] **2. 실패 확인 → 구현 → 통과 확인**: `cargo test -p dadb-app`
- [ ] **3. 화면 확인**: 자식 세션에서 두 탭과 확인 창을 찍어 본다([안내](../manual/child_session.md))
- [ ] **4. 전체 확인, 단계 보고서(`task_29_stage5.md`), 커밋**: `Task #29: 5단계 - 연결 대화상자의 SSH 탭`

---

## 6단계: 확인, 측정, 문서

- [ ] **1. 실제 앱 확인**(자식 세션): 배스천 컨테이너 뒤의 PostgreSQL·MySQL에 연결해 실행, 열린 결과 취소, 트리, 호스트 키 확인, SSH 컨테이너 멈추기, 다시 연결
- [ ] **2. 한글 입력**: `check_ime.ps1`과 새 칸(SSH 사용자, 키 파일)
- [ ] **3. 측정**: 수행계획서 6절 표. 기준 빌드(`main`)와 같은 날 번갈아 잰다. 기준을 넘으면 멈추고 보고한다
- [ ] **4. 문서**: `mydocs/tech/architecture.md`, `mydocs/tech/tech_stack.md`(올릴 때 확인할 것 포함), `CLAUDE.md` 5절 크레이트 목록, `mydocs/README.md`
- [ ] **5. 전체 확인, 단계 보고서(`task_29_stage6.md`), 커밋**: `Task #29: 6단계 - 확인, 측정, 문서`

---

## 마무리: 최종 검토, 최종 보고서, PR

- [ ] **1. 최종 검토**: 새 검토자에게 브랜치 전체를 맡기고 반영한다. 커밋 `Task #29: 최종 검토 반영`
- [ ] **2. 최종 보고서**: `mydocs/report/task_29_report.md`, 커밋 `Task #29: 최종 보고서`
- [ ] **3. push와 PR 생성**: PR 템플릿, `closes #29`. CI가 통과하는지 본다(실패하면 고친다)
- [ ] **4. G5 게이트에서 멈추고 머지 승인을 요청한다**
- [ ] **5. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
