# Task #19 구현계획서: TLS 연결

| 항목 | 값 |
|---|---|
| 이슈 | #19 |
| 브랜치 | `task/19-tls-connection` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_19.md](task_19.md) |
| 작성일 | 2026-11-24 |
| 승인 | 2026-11-25 (G2, 실행 방식: 이 세션에서 직접 실행) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).
>
> 이 작업에는 그 예외가 적용된다. 작업지시자가 "쭉 진행"을 지시했다(2026-11-24). 이 계획서가 승인되면(G2) G3와 G4(최종 보고서, push, PR 생성)에서 멈추지 않고 G5(머지 승인)에서 멈춘다. 다만 범위나 규칙을 바꿔야 하거나 판정을 통과하지 못하면 그때도 멈춘다. 예: 3.3절의 크기 기준, 측정 목표, 테스트 실패.

**목표:** PostgreSQL 연결에 TLS 모드 다섯 가지와 CA 파일을 두고, 검증 실패를 알아들을 수 있는 문구로 보이며, 연결이 실제로 암호화됐는지 상태 줄에 보인다.

**구성**
- 1~2단계: core 타입과 드라이버. TLS를 켠 테스트 컨테이너로 통합 테스트한다.
- 3단계: 연결 파일 형식 2(`dadb-config`). GPUI 없이 단위 테스트한다.
- 4단계: 화면. 가짜 드라이버로 헤드리스 테스트하고 실제 앱으로 확인한다.
- 5단계: 한글 입력 확인, 측정, 문서

**도구:** Rust 1.96(stable, MSVC), gpui-kit 0.10.0, Docker 29, PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성** (이 밖의 크레이트는 넣지 않는다)
  - 워크스페이스 `[workspace.dependencies]`
    - `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }`
    - `tokio-postgres-rustls = { version = "0.14", features = ["ring"] }`
    - `rustls-platform-verifier = "0.7"`
    - `rcgen = "0.14"`(기본 기능이 `ring`이다)
  - 드라이버 `dadb-driver-postgres`: 위 셋. dev: `rcgen`, `tempfile`
  - core, config, app에는 TLS 크레이트를 넣지 않는다. 드라이버 크레이트의 타입을 core 공개 타입에 드러내지 않는다.
  - 단계마다 `cargo tree -i aws-lc-rs`가 "did not match any packages"인지 확인한다.
- **rustls 쓰는 법**
  - 공급자는 `rustls::crypto::ring::default_provider()`를 `ClientConfig::builder_with_provider`에 직접 넘긴다. `CryptoProvider::install_default`는 부르지 않는다.
  - 프로토콜은 `with_safe_default_protocol_versions()`(TLS 1.2와 1.3)
  - TLS 설정은 연결할 때 만든다. 앱을 띄울 때 만들지 않는다.
- **고정값**

  | 항목 | 값 |
  |---|---|
  | core 모드 | `TlsMode::{Disable, Prefer, Require, VerifyCa { ca_file: PathBuf }, VerifyFull { ca_file: Option<PathBuf> }}` |
  | 파일 값 | `disable`, `prefer`, `require`, `verify-ca`, `verify-full` |
  | 파일 칸 | `tls`(형식 2에서 반드시 있음), `tls_ca_file`(검증 모드에서만) |
  | 형식 버전 | `FORMAT_VERSION = 2`. 형식 1은 `tls = "disable"`로 바꿔 읽는다 |
  | 새 연결 기본 모드 | `prefer`(`TlsKind::NEW_CONNECTION`) |
  | 측정 모드 TLS 환경변수 | `DADB_PROBE_TLS`(값은 파일 값. 없으면 `disable`. `verify-ca`는 받지 않는다) |
  | 측정 스크립트 매개변수 | `-Tls <파일 값>`(`measure_memory.ps1`, `check_cancel.ps1`) |

- **화면 문구** (그대로 쓴다)

  | 쓰는 곳 | 문구 |
  |---|---|
  | 모드 이름 | `끔`, `가능하면`, `필수`, `인증서 검증(CA만)`, `인증서 검증(전체)` |
  | 모드 설명 | `암호화하지 않는다` / `서버가 받으면 암호화한다. 인증서는 검증하지 않는다` / `암호화한다. 인증서를 검증하지 않아 가로채기는 막지 못한다` / `CA 파일로 인증서를 검증한다. 호스트 이름은 보지 않는다` / `인증서와 호스트 이름을 검증한다` |
  | CA 파일 안내(입력란 placeholder) | `CA만`: `CA 파일(PEM)이 필요하다`, `전체`: `비우면 OS 인증서 저장소로 검증한다` |
  | 검증 오류 | `CA만 검증하려면 CA 파일을 지정한다`(`FieldError::CaFileRequired`) |
  | 연결 상태 | `연결됨: {이름} · TLS`, `연결됨: {이름} · 암호화 안 됨` |
  | `ServerRefused` | `서버가 TLS를 지원하지 않는다. 서버에서 TLS를 켜거나 TLS 모드를 "가능하면"으로 바꾼다` |
  | `UnknownIssuer` | `서버 인증서를 발급한 기관을 믿을 수 없다. 그 서버의 CA 파일을 지정하거나, 암호화만 하려면 TLS 모드를 "필수"로 바꾼다` |
  | `NameMismatch` | `서버 인증서가 이 호스트({host}) 것이 아니다.` + (이름을 알면) ` 인증서에 적힌 이름: {이름, 쉼표로}.` + ` IP나 터널로 연결한다면 "인증서 검증(CA만)"을 쓴다` |
  | `Expired` | `서버 인증서의 유효 기간이 끝났다` + (날짜를 알면) `({YYYY-MM-DD})` |
  | `NotYetValid` | `서버 인증서의 유효 기간이 아직 시작되지 않았다` + (날짜를 알면) `({YYYY-MM-DD}부터)` |
  | `Revoked` | `서버 인증서가 폐기되었다` |
  | `CaFile` | `CA 파일을 읽지 못했다: {경로}: {이유}`. 이유는 `파일이 없다`, `PEM 인증서가 없다`, 그 밖에는 io 에러 문구 |
  | `Other` | `TLS 연결에 실패했다: {원인}. 서버의 TLS 설정을 확인하거나, 암호화 없이 연결하려면 TLS 모드를 "끔"으로 바꾼다` |

- **요소 id**
  - TLS 선택 상자: `conn-form-tls`(접근성 이름 `TLS`)
  - 모드 설명: `conn-form-tls-help`(`Label`)
  - CA 파일 입력란: `conn-form-ca-file`(접근성 이름 `CA 파일`)
  - 찾아보기 버튼: `conn-form-ca-browse`(문구 `찾아보기…`)
- **GPUI Kit API는 소스로 확인한 것만 쓴다.**
  - 선택 상자: `gpui-component-0.10.0/src/select.rs`
    - 상태: `SelectState::new(SearchableVec<&'static str>, Some(IndexPath::new(i)), window, cx)`, `selected_index(cx)`, `set_selected_index`
    - 이벤트: `SelectEvent::Confirm`
    - 요소: `Select::new(&state).accessibility_label(..).disabled(..)`
    - 사용 예: `gpui-kit-0.10.0/tests/integration/controls.rs`
  - 파일 선택 창: `gpui-pre`의 `App::prompt_for_paths(PathPromptOptions)`. `Cargo.lock`에 있는 버전의 `src/app.rs`에서 필드를 확인한다.
- **테스트 컨테이너**(`postgres:18-alpine`)
  - 인증서는 `ImageExt::with_copy_to`로 `/tmp/tls/`에 넣는다.
  - 초기화 스크립트 `/docker-entrypoint-initdb.d/10-tls.sh`는 postgres 사용자로 돈다. 이 스크립트가 다음을 한다.
    - `server.crt`·`server.key`를 `$PGDATA`로 복사한다. 복사한 파일은 postgres 사용자 것이 된다.
    - 키에 `chmod 600`을 건다.
    - `postgresql.conf`에 `ssl = on`(TLS 1.2 서버는 `ssl_max_protocol_version = 'TLSv1.2'`도)을 덧붙인다.
  - `testcontainers`에는 시작 명령(entrypoint)을 바꾸는 기능이 없고, 복사한 파일의 소유자를 정할 수 없다. 그래서 이 방법을 쓴다.
- **비밀값**: TLS 실패 문구와 `Debug`에 비밀번호가 나오지 않는다. CA 파일 경로와 인증서 이름은 공개 정보라 보여도 된다.
- **확인 명령**
  - 단계마다 커밋 전에 통과한다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)
  - app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
  - 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- **커밋**
  - 메시지: `Task #19: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
  - 단계 보고서는 같은 커밋에 넣는다. 보고서의 `승인` 칸에는 "쭉 진행" 지시(2026-11-24)를 적는다.

## 검토 시 주의할 점

1. **호스트가 IP 주소인 "전체" 연결.** 인증서에 그 IP 항목이 있으면 붙어야 한다. 호스트 이름처럼 다루면 늘 `NameMismatch`가 난다. → 2단계 `verify_full_accepts_ip_address_in_certificate`
2. **CA 파일 내용이 기대와 다른 경우.**
   - 경우: 빈 파일, DER(바이너리) 파일, 인증서가 여러 개(중간과 루트)인 파일
   - 앞의 둘은 `CaFile`과 이유로 알려야 한다.
   - 여러 개면 모두 읽어야 한다. RDS 묶음 파일이 이 모양이다.
   - → 1단계 `ca_file_errors_name_the_problem`, `ca_file_with_several_certificates_is_read`
3. **경로에 한글, 공백, 역슬래시, 따옴표가 든 CA 파일.** Windows 경로는 역슬래시투성이다. TOML 왕복에서 깨지면 다음 실행에 파일을 못 읽는다. → 3단계 `round_trip_keeps_tls_fields`
4. **"가능하면"으로 TLS 없는 서버에 붙은 연결의 취소.**
   - 취소 요청도 같은 커넥터로 가므로, 거기서 TLS를 강요하면 취소가 실패한다.
   - 기존 통합 테스트 전부를 "가능하면"으로 돌리고(`common::start_postgres`), TLS 연결 취소는 따로 확인한다.
   - → 1단계 `common` 변경, `cancel_works_over_tls`
5. **대화상자에서 모드를 바꿨다가 돌아온 경우.**
   - 친 CA 파일 경로가 대화상자를 닫기 전까지 남아야 한다.
   - 검증 모드가 아닌 채로 저장하면 경로를 버려야 한다. 그래야 파일에 `tls_ca_file`이 남아 다음 실행에 못 읽는 일이 없다.
   - → 3단계 `build_profile_builds_tls_mode`, 4단계 `switching_mode_keeps_typed_ca_file`

---

## 1단계: core 타입과 TLS 연결

**파일**
- 수정: `Cargo.toml`, `Cargo.lock`
- 수정: core `src/connection.rs`, `src/error.rs`, `src/lib.rs`
- 수정: 드라이버 `Cargo.toml`, `src/lib.rs`, `src/cancel.rs`, `src/connection.rs`
- 생성: 드라이버 `src/tls.rs`
- 수정: 드라이버 `tests/common/mod.rs`
- 생성: 드라이버 `tests/common/tls.rs`, `tests/tls.rs`
- 수정: config `src/profile.rs`(`config()`가 임시로 `TlsMode::Disable`. 3단계에서 프로필 값으로 바꾼다)
- 수정: app `src/connection_panel.rs`(`connect_error_text`), `src/probe_connect.rs`(`Disable`), `src/session.rs`·`src/main_view.rs` 테스트의 `ConnectionConfig`
- 수정: `mydocs/tech/tech_stack.md`(TLS 행)
- 생성: `mydocs/working/task_19_stage1.md`

**다른 단계와 주고받는 것** (만드는 것)
- core `connection.rs`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum TlsMode`: 공통 제약의 다섯 갈래
  - `ConnectionConfig`에 `pub tls: TlsMode`를 더한다.
- core `error.rs`
  - `#[derive(Debug)] pub enum TlsFailure`
    - `ServerRefused`, `UnknownIssuer`, `Revoked`
    - `NameMismatch { host: String, presented: Vec<String> }`
    - `Expired { not_after: Option<Date> }`, `NotYetValid { not_before: Option<Date> }`
    - `CaFile { path: PathBuf, reason: String }`
    - `Other(BoxError)`
  - `ConnectError::Tls(TlsFailure)`, `#[error("TLS 연결에 실패했습니다")]`
  - 이 단계에서 드라이버가 만드는 것은 `CaFile`과 `Other`뿐이다. 나머지는 2단계가 만든다.
- 드라이버 `tls.rs`(모두 `pub(crate)`)
  - `fn ssl_mode(mode: &TlsMode) -> tokio_postgres::config::SslMode`
  - `fn connector(mode: &TlsMode) -> Result<MakeRustlsConnect, TlsFailure>`: 모드별 검증기는 수행계획서 3.4절 표대로 고른다.
    - `Disable`: 검증하지 않는 설정. `ssl_mode`가 `Disable`이라 쓰이지 않는다.
    - `Prefer`, `Require`: `NoVerification`
    - `VerifyCa`: `CaChainOnly`
    - `VerifyFull`: CA 파일이 있으면 `WebPkiServerVerifier`, 없으면 `rustls_platform_verifier::Verifier::new(provider)`
  - `fn load_ca_roots(path: &Path) -> Result<RootCertStore, TlsFailure>`: `CertificateDer::pem_file_iter`로 읽는다. 인증서가 하나도 없으면 `CaFile { reason: "PEM 인증서가 없다" }`, 파일이 없으면 `"파일이 없다"`
  - `struct NoVerification(Arc<CryptoProvider>)`: `verify_server_cert`는 늘 통과한다. TLS 1.2·1.3 서명 확인은 `rustls::crypto::verify_tls12_signature`/`verify_tls13_signature`에 맡긴다.
  - `struct CaChainOnly { roots: Arc<RootCertStore>, provider: Arc<CryptoProvider> }`: `rustls::client::verify_server_cert_signed_by_trust_anchor`로 체인과 유효 기간만 본다. 이름은 보지 않는다.
- 드라이버 `lib.rs`: `pg_config.ssl_mode(ssl_mode(&config.tls))`, `connect(connector.clone())`. `CaFile` 실패는 `ConnectError::Tls`로 돌려준다. 그 밖의 연결 에러는 지금처럼 `connect_error`.
- 드라이버 `cancel.rs`
  - `PgCancelHandle::new(token: CancelToken, tls: MakeRustlsConnect)`
  - `cancel_query(self.tls.clone())`
- 테스트 도우미 `tests/common/tls.rs`
  - `pub struct TestCa`: `TestCa::new(name: &str) -> Self`, `fn pem(&self) -> String`, `fn write_pem(&self, dir: &Path) -> PathBuf`, `fn issue(&self, names: &[&str], validity: Validity) -> ServerCert`
    - `names`가 IP 모양이면 IP 항목으로 넣는다.
  - `pub enum Validity { Current, Expired }`
  - `pub struct ServerCert { pub cert_pem: String, pub key_pem: String }`
  - `pub async fn start_tls_postgres(cert: &ServerCert, protocol: TlsProtocol) -> (ContainerAsync<Postgres>, ConnectionConfig)`
    - `TlsProtocol::{Any, Tls12Only}`
    - 돌려주는 설정의 모드는 `Prefer`다.
  - `pub async fn ssl_in_use(conn: &mut dyn Connection) -> bool`: 드라이버 연결로 `SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()`
- `tests/common/mod.rs`
  - `start_postgres`가 돌려주는 설정의 모드는 `Prefer`(검토 4번)
  - `observer`는 지금처럼 `NoTls`

- [ ] **1. 기준 측정**: 이 단계 변경 전 빌드를 잰다.
  - 명령: `cargo build --release -p dadb-app`, `pwsh scripts/measure_startup.ps1`
  - 기록: 실행 파일 크기, 콜드 스타트 10회 중앙값
- [ ] **2. 실패하는 테스트 작성**
  - 드라이버 `tls.rs` 단위 테스트(DB 없음, 임시 폴더)
    - `ca_file_errors_name_the_problem`: 없는 경로 → `CaFile`, 이유 `파일이 없다`. 빈 파일과 DER 바이트 → `PEM 인증서가 없다`. 경로가 그대로 담긴다.
    - `ca_file_with_several_certificates_is_read`: 인증서 두 개를 이어 붙인 PEM → 루트 두 개
    - `ssl_mode_follows_tls_mode`: `Disable` → `Disable`, `Prefer` → `Prefer`, 나머지 셋 → `Require`
  - `tests/tls.rs`(Docker)
    - `disable_mode_connects_in_plaintext`: TLS 서버에 `Disable` → `ssl_in_use == false`
    - `prefer_uses_tls_when_server_offers_it`: TLS 서버에 `Prefer` → `true`
    - `prefer_falls_back_to_plaintext_without_server_tls`: `common::start_postgres` 서버에 `Prefer` → 연결되고 `false`
    - `require_accepts_self_signed_certificate`: 테스트 CA가 발급한 인증서, CA 파일 없음, `Require` → `true`
    - `verify_full_with_ca_file_connects`: 이름 `localhost`, `VerifyFull { ca_file: Some(CA 파일) }` → `true`
    - `verify_ca_accepts_other_name_with_ca_file`: 이름 `db.example.test`, `VerifyCa { ca_file }` → `true`
    - `missing_ca_file_is_ca_file_error`: `VerifyFull { ca_file: Some(없는 경로) }` → `ConnectError::Tls(TlsFailure::CaFile { .. })`
    - `cancel_works_over_tls`: `Require`로 `SELECT pg_sleep(30)` 실행 중 취소 → 1초 안에 `QueryError::Cancelled`, 이어서 `SELECT 1`이 된다.
  - app `connection_panel.rs`: `tls_failure_texts`. 공통 제약의 문구표와 같다.
    - `NameMismatch`: 이름이 있을 때와 없을 때
    - `Expired`: 날짜가 있을 때와 없을 때
    - 문구에 비밀번호(설정의 `s3cr3t-pw`)가 없다.
- [ ] **3. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres`, `cargo test -p dadb-app connection_panel`. 컴파일 에러(없는 타입·함수)로 실패한다.
- [ ] **4. 구현**: 위 "만드는 것"대로 한다. 기존 `ConnectionConfig`를 만드는 곳은 모두 `tls`를 채운다.
  - app `connect_error_text`는 `ConnectError::Tls`의 모든 갈래를 `_` 없이 다룬다.
  - core `Driver::connect` 문서 주석의 `# Errors`에 `ConnectError::Tls`를 더한다.
  - 날짜는 core `Date`의 `Display`(`YYYY-MM-DD`)를 쓴다.
- [ ] **5. 테스트 통과 확인**: `cargo test --workspace`. 새 테스트와 기존 통합 테스트(이제 `Prefer`)가 모두 통과한다.
- [ ] **6. 크기와 콜드 스타트**: `cargo build --release -p dadb-app`, `pwsh scripts/measure_startup.ps1`, `cargo tree -i aws-lc-rs`
  - 늘어난 크기가 미리 잰 값(1,689,088 B)보다 1 MB 넘게 크면 멈추고 보고한다.
  - 콜드 스타트 중앙값이 1단계 처음 값보다 눈에 띄게 늘면(10% 넘게) 멈추고 보고한다.
- [ ] **7. 기술 스택**: TLS 행을 "rustls 0.23(ring) + tokio-postgres-rustls + rustls-platform-verifier"로 고친다. 고른 이유, 미리 잰 값, 실제 증가분, native-tls와의 비교를 적는다. C1~C4.
- [ ] **8. 전체 확인**: 공통 제약의 확인 명령
- [ ] **9. 단계 보고서**: `mydocs/working/task_19_stage1.md`. 테스트 컨테이너 방식이 계획대로 됐는지도 적는다.
- [ ] **10. 커밋**: `Task #19: 1단계 - core 타입과 TLS 연결`

---

## 2단계: 실패 분류와 암호화 여부

**파일**
- 수정: core `src/driver.rs`, `src/lib.rs`
- 수정: 드라이버 `src/tls.rs`, `src/error.rs`, `src/lib.rs`, `src/connection.rs`
- 수정: 드라이버 `tests/tls.rs`
- 수정: app `src/fake_driver.rs`, `src/session.rs`
- 생성: `mydocs/working/task_19_stage2.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 1단계의 `TlsFailure`, `connector`, 테스트 도우미
- 만드는 것
  - core
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Transport { Plain, Tls }`
    - `Connection` trait에 `fn transport(&self) -> Transport;`
  - 드라이버 `tls.rs`
    - `pub(crate) struct TrackedConnect { inner: MakeRustlsConnect, progress: Arc<HandshakeProgress> }`: `MakeTlsConnect<Socket>`를 구현한다. 연결마다 새로 만든다.
    - `HandshakeProgress`는 `NotStarted → Started → Done`을 원자적으로 기록한다. 커넥터의 `connect`가 시작될 때 `Started`, `Ok`로 끝날 때 `Done`이다.
    - `pub(crate) fn certificate_failure(err: &rustls::Error, host: &str) -> Option<TlsFailure>`
      - `InvalidCertificate`의 `UnknownIssuer` → `UnknownIssuer`
      - `NotValidForName`, `NotValidForNameContext { presented, .. }` → `NameMismatch`
      - `Expired`, `ExpiredContext { not_after, .. }` → `Expired`(`not_after`는 `UnixTime`의 초를 `Date::from_days(초 / 86_400)`로 바꾼다)
      - `NotValidYet`, `NotValidYetContext` → `NotYetValid`
      - `Revoked` → `Revoked`
      - 그 밖에는 `None`
  - 드라이버 `error.rs`
    - `pub(crate) fn connect_failure(err: tokio_postgres::Error, mode: &TlsMode, progress: &HandshakeProgress, host: &str) -> ConnectError`
    - 순서
      1. 원인 체인에서 `rustls::Error`를 찾는다. `io::Error::get_ref`를 거쳐 내려간다. 찾아서 `certificate_failure`가 갈래를 주면 그 갈래로 `Tls`
      2. 모드가 `Require` 이상인데 `progress`가 `NotStarted`이고 서버 에러가 아니면 `Tls(ServerRefused)`
      3. `progress`가 `Started`면 `Tls(Other(err))`
      4. 그 밖에는 지금의 `connect_error`
  - `PgConnection::new(client, tls, transport)`: `transport`는 연결이 끝났을 때 `progress`가 `Done`이면 `Tls`, 아니면 `Plain`
  - app
    - `FakeConnection::transport`: 설정의 모드가 `Disable`이면 `Plain`, 아니면 `Tls`
    - `Session::transport(&self) -> Transport`: `session::connect`가 연결의 값을 받아 둔다.

- [ ] **1. 실패하는 테스트 작성**
  - 드라이버 `tls.rs` 단위 테스트: `certificate_errors_map_to_failures`. 위 표의 rustls 에러를 직접 만들어 갈래를 확인한다. `presented` 이름이 `NameMismatch.presented`로, `not_after`가 날짜로 간다. 모르는 갈래(예: `BadSignature`)는 `None`이다.
  - `tests/tls.rs`
    - `require_fails_when_server_has_no_tls`: `common::start_postgres`에 `Require` → `Tls(ServerRefused)`
    - `verify_full_without_ca_file_rejects_unknown_issuer`: 테스트 CA 인증서, `VerifyFull { ca_file: None }` → `Tls(UnknownIssuer)`(OS 검증기 경로)
    - `verify_full_rejects_other_name`: 이름 `db.example.test`, CA 파일 있음 → `Tls(NameMismatch { host: "localhost", presented })`, `presented`에 `db.example.test`가 있다.
    - `verify_full_rejects_expired_certificate`: `Validity::Expired`, CA 파일 있음 → `Tls(Expired { not_after: Some(_) })`
    - `verify_ca_rejects_certificate_from_other_ca`: 다른 `TestCa`의 CA 파일 → `Tls(UnknownIssuer)`
    - `verify_full_accepts_ip_address_in_certificate`(검토 1번): 이름 `127.0.0.1`, 호스트 `127.0.0.1`, CA 파일 있음 → 연결된다.
    - `tls12_only_server_is_accepted`: `TlsProtocol::Tls12Only` 서버에 `Require` → 연결되고 `ssl_in_use`
    - `transport_reports_actual_encryption`
      - TLS 서버에 `Prefer` → `Tls`
      - TLS 없는 서버에 `Prefer` → `Plain`
      - TLS 서버에 `Disable` → `Plain`
  - app `session.rs`: `session_keeps_connection_transport`. 가짜 드라이버, `Disable` → `Plain`, `Prefer` → `Tls`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres --test tls`, `cargo test -p dadb-app session`. 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다. `lib.rs`의 연결 에러는 `connect_failure`로 바꾼다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령, `cargo tree -i aws-lc-rs`
- [ ] **6. 단계 보고서**: `mydocs/working/task_19_stage2.md`
- [ ] **7. 커밋**: `Task #19: 2단계 - 실패 분류와 암호화 여부`

---

## 3단계: 연결 파일 형식 2

**파일**
- 수정: config `src/profile.rs`, `src/file.rs`, `src/lib.rs`
- 수정: `scripts/fixtures/measure_connections.toml`(형식 2, 모두 `tls = "disable"`)
- 생성: `mydocs/working/task_19_stage3.md`

**다른 단계와 주고받는 것**
- 쓰는 것: core `TlsMode`
- 만드는 것
  - `profile.rs`
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum TlsKind { Disable, Prefer, Require, VerifyCa, VerifyFull }`
      - `pub const ALL: [TlsKind; 5]`(화면 순서), `pub const NEW_CONNECTION: TlsKind = TlsKind::Prefer`
      - `pub fn label(self) -> &'static str`, `pub fn description(self) -> &'static str`(공통 제약 문구)
      - `pub fn of(mode: &TlsMode) -> TlsKind`
      - `pub fn uses_ca_file(self) -> bool`
    - `ConnectionProfile`
      - `pub tls: TlsMode`를 더한다.
      - serde derive는 뗀다(파일 형식은 `file.rs`가 맡는다).
      - `config()`는 `tls: self.tls.clone()`
    - `ProfileInput`에 `pub tls: TlsKind`, `pub ca_file: String`
    - `build_profile`
      - `ca_file`의 앞뒤 공백을 지운다.
      - 검증 모드가 아니면 버린다.
      - `VerifyFull`에서 비면 `None`, `VerifyCa`에서 비면 `Err(FieldError::CaFileRequired)`
    - `FieldError::CaFileRequired`(문구는 공통 제약)
  - `file.rs`
    - `FORMAT_VERSION = 2`
    - 파일 한 줄(연결 하나)을 `ProfileRecord`로 읽고 쓴다.
      - 칸: 지금 칸들과 `tls: TlsFileValue`, `tls_ca_file: Option<PathBuf>`
      - `#[serde(deny_unknown_fields)]`, `TlsFileValue`는 `#[serde(rename_all = "kebab-case")]`
    - `TryFrom<ProfileRecord> for ConnectionProfile`
      - 검증 모드가 아닌데 `tls_ca_file`이 있으면 `Format`
      - `verify-ca`에 `tls_ca_file`이 없으면 `Format`
    - `fn upgrade_v1(table: &mut toml::Table) -> Result<(), LoadError>`
      - 연결마다 `tls`나 `tls_ca_file`이 이미 있으면 `Format`(형식 1에는 없는 칸이다)
      - 없으면 `tls = "disable"`을 넣는다.
    - `parse_connections`는 `version`이 1이면 `upgrade_v1`을 거친 뒤 읽는다.

- [ ] **1. 실패하는 테스트 작성**
  - `profile.rs`
    - `build_profile_builds_tls_mode`(검토 5번)
      - 다섯 종류 × CA 입력(`""`, `"  C:\ca.pem  "`)의 결과 모드를 확인한다.
      - `Require` + CA 입력이면 CA를 버린다.
      - `VerifyCa` + `""`이면 `CaFileRequired`
    - `tls_kind_of_mode_round_trips`: `TlsKind::of`가 다섯 모드와 맞는다.
    - `field_error_texts`에 `CaFileRequired`를 더한다.
  - `file.rs`
    - `round_trip_keeps_tls_fields`(검토 3번): 다섯 모드. CA 경로 `C:\인증서 폴더\ca "1".pem`
    - `version_1_file_becomes_disable`: 지금의 형식 1 예시(`ONE_PROFILE`)를 읽으면 `TlsMode::Disable`. 다시 쓰면 `version = 2`, `tls = "disable"`
    - `missing_tls_is_refused`, `unknown_tls_value_is_refused`(`tls = "on"`): 형식 2. `Format`
    - `ca_file_outside_verify_is_refused`: `tls = "require"` + `tls_ca_file` → `Format`
    - `verify_ca_without_ca_file_is_refused` → `Format`
    - `version_1_with_tls_field_is_refused` → `Format`
    - 기존 `rendered_file_starts_with_notice_and_version`은 `version = 2`, `newer_version_is_refused`는 `version = 3`으로 고친다.
    - 기존 `measurement_fixture_is_readable`은 고친 예시 파일로 통과한다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config`. 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
  - app의 `ConnectionForm`은 이 단계에서 TLS 값을 그대로 넘기기만 한다. 화면은 4단계에서 한다.
    - 편집이면 프로필의 `TlsKind::of(&profile.tls)`와 CA 경로를 들고 있다가 `input()`에 그대로 넣는다.
    - 새 연결이면 `TlsKind::NEW_CONNECTION`과 빈 문자열을 넣는다.
  - 그래서 중간 커밋에서 편집해도 저장된 모드가 바뀌지 않는다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령
- [ ] **6. 단계 보고서**: `mydocs/working/task_19_stage3.md`
- [ ] **7. 커밋**: `Task #19: 3단계 - 연결 파일 형식 2`

---

## 4단계: 화면

**파일**
- 수정: app `src/connection_dialog.rs`, `src/connection_panel.rs`, `src/main_view.rs`, `src/fake_driver.rs`
- 생성: `mydocs/working/task_19_stage4.md`

**다른 단계와 주고받는 것**
- 쓰는 것: 2단계 `Session::transport`, 3단계 `TlsKind`, `ProfileInput.tls`/`ca_file`, `FieldError::CaFileRequired`
- 만드는 것
  - `ConnectionForm`
    - 칸: `tls: Entity<SelectState<SearchableVec<&'static str>>>`, `ca_file: Entity<InputState>`
    - 선택 상자 항목은 `TlsKind::ALL`의 `label()`이다.
      - 새 연결은 `TlsKind::NEW_CONNECTION`, 편집은 `TlsKind::of(&profile.tls)`를 고른다.
      - 편집할 때 CA 입력란은 프로필의 경로로 채운다.
    - `SelectEvent::Confirm`을 구독한다. 고른 종류에 따라 CA 입력란을 쓸 수 있게 하거나 막고, placeholder와 설명을 바꾼다.
    - 다른 모드로 바꿔도 CA 입력란의 값은 지우지 않는다.
    - "찾아보기…"는 `prompt_for_paths`(파일 하나)로 고른 경로를 입력란에 넣는다. 검증 모드에서만 누를 수 있다.
    - 테스트용(`#[cfg(test)]`)
      - `FormField::CaFile`
      - `fn set_tls(&mut self, kind: TlsKind, window, cx)`
      - `fn ca_file_enabled(&self, cx) -> bool`
  - `ConnectionStatus::Connected { name: String, transport: Transport }`
  - `status_text`: 공통 제약의 `연결됨: … · TLS` / `· 암호화 안 됨`
  - `FakeState`
    - `last_tls: Mutex<Option<TlsMode>>`
    - 호스트가 `tls-untrusted`이면 `ConnectError::Tls(TlsFailure::UnknownIssuer)`. 모듈 주석의 표에 더한다.

- [ ] **1. 실패하는 테스트 작성**(헤드리스, `main_view.rs` 테스트의 도우미를 쓴다)
  - `new_connection_defaults_to_prefer`: 새 연결 대화상자의 선택값이 `가능하면`. CA 입력란은 막혀 있다.
  - `ca_file_enabled_only_for_verify_modes`: 다섯 종류를 차례로 고르면 CA 입력란과 "찾아보기…"가 `VerifyCa`·`VerifyFull`에서만 쓸 수 있다. 설명(`conn-form-tls-help`)이 바뀐다.
  - `verify_ca_without_ca_file_shows_error_and_keeps_dialog`: `conn-form-error`가 `CA만 검증하려면 CA 파일을 지정한다`. 대화상자가 열려 있다. 연결 상태는 바뀌지 않는다.
  - `switching_mode_keeps_typed_ca_file`(검토 5번)
    - `VerifyFull`에서 경로를 친다 → `Require` → `VerifyFull`로 돌아오면 경로가 그대로다.
    - `Require`로 저장하면 연결 파일에 `tls_ca_file`이 없다.
  - `saved_tls_mode_reaches_driver`: `VerifyFull` + 경로로 저장하고 연결 → `FakeState.last_tls`가 `VerifyFull { ca_file: Some(경로) }`
  - `edit_dialog_shows_saved_tls_mode`: 저장한 연결을 편집하면 선택값과 CA 경로가 저장한 대로다.
  - `status_shows_tls_or_plain`
    - `Disable` 연결의 상태가 `연결됨: {이름} · 암호화 안 됨`
    - `Prefer` 연결의 상태가 `연결됨: {이름} · TLS`
  - `tls_failure_is_shown_in_status`: 호스트 `tls-untrusted` → 상태가 `연결 실패: 서버 인증서를 발급한 기관을 믿을 수 없다…`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`. 컴파일 에러나 단언으로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"대로 한다.
  - 대화상자 배치는 수행계획서 3.6절 그림을 따른다.
  - 대화상자 너비는 늘어난 줄에 맞게 필요하면 넓힌다(지금 480px).
  - 상태 문구가 길면 패널 너비에서 줄을 바꾼다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 실제 앱 확인**
  - 준비: 1단계 도우미와 같은 방식(테스트 CA, 초기화 스크립트)으로 TLS 컨테이너를 손으로 띄운다. 명령은 단계 보고서에 적는다.
  - 다섯 모드로 연결하고, 상태 줄과 실패 문구(발급 기관, 이름, CA 파일 없음)를 캡처한다. 캡처는 `target/measure/`에 둔다.
  - OS 검증기가 성공하는 경로(공인 CA 서버, "전체", CA 파일 없음)
    - 작업지시자가 쓸 원격 DB가 있는지 이 단계에서 묻는다.
    - 없으면 확인하지 못한 것으로 보고서에 남긴다. 실패 경로는 2단계 `verify_full_without_ca_file_rejects_unknown_issuer`가 확인한다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령(frame-probe clippy 포함)
- [ ] **7. 단계 보고서**: `mydocs/working/task_19_stage4.md`
- [ ] **8. 커밋**: `Task #19: 4단계 - 화면`

---

## 5단계: 확인·측정·문서

**파일**
- 수정: app `src/probe_connect.rs`, `src/main.rs`
- 수정: `scripts/check_ime.ps1`, `scripts/measure_memory.ps1`, `scripts/check_cancel.ps1`
- 수정: `mydocs/tech/architecture.md`, `mydocs/tech/tech_stack.md`, `mydocs/manual/perf_measurement.md`, `mydocs/manual/ime_checklist.md`
- 수정: `mydocs/README.md`(새 문서가 생겼을 때만)
- 생성: `mydocs/working/task_19_stage5.md`

**다른 단계와 주고받는 것**
- 만드는 것: `pub fn parse_probe_tls(text: Option<&str>) -> Option<TlsMode>`(`probe_connect.rs`)
  - `None` → `Some(Disable)`
  - `disable`·`prefer`·`require`·`verify-full` → 그 모드. `verify-full`은 CA 파일 없음
  - 그 밖에는 `None`. 이때 측정 연결을 하지 않는다. 연결 대상 모양이 틀렸을 때와 같다.

- [ ] **1. 측정 모드 TLS**
  - 테스트 `parse_probe_tls_reads_file_values`: 위 규칙. `verify-ca`와 `on`은 `None`
  - 구현: `main.rs`가 `DADB_PROBE_TLS`를 읽어 측정 연결 설정에 넣는다.
  - `measure_memory.ps1`·`check_cancel.ps1`
    - `-Tls`를 받아 환경변수로 넘긴다. 기본은 넘기지 않음(`disable`).
    - 앞서 이 환경변수를 지우는 목록에 `DADB_PROBE_TLS`를 더한다.
- [ ] **2. 한글 입력**
  - `check_ime.ps1`의 대상에 `CA 파일`을 더한다.
  - 대화상자를 연 뒤 `TLS` 선택 상자를 누르고 `인증서 검증(전체)` 항목을 누른다. 버튼처럼 UI Automation으로 누르고, 안 되면 마우스로 누른다.
  - C3의 Enter 저장은 `tls_ca_file = '한글'` 줄로 센다. `Measure-Saved`는 홑따옴표 값도 센다.
  - `cargo build --release -p dadb-app` 뒤 `pwsh scripts/check_ime.ps1`. 모든 대상이 통과하고 캡처(1번, 5번)를 확인한다.
  - 스크립트로 모드를 바꾸지 못하면 CA 파일 칸만 [IME 체크리스트](../manual/ime_checklist.md)대로 손으로 확인한다. 바꾸지 못한 이유는 보고서에 남긴다.
- [ ] **3. 측정**(release, [성능 측정](../manual/perf_measurement.md) 2절 조건)
  - 측정용 TLS 컨테이너: `postgres:18`(Debian 이미지)의 자체 서명 인증서(`ssl-cert-snakeoil`)로 `-c ssl=on`을 켠다. 명령은 `perf_measurement.md`에 적는다.

    | 지표 | 명령 | 기준 |
    |---|---|---|
    | 콜드 스타트 | `measure_startup.ps1` 10회 | 1단계 처음 값, #18 227 ms |
    | 대기 메모리(평문) | `measure_memory.ps1 -Connect … -Container dadb-measure` 5회 | #18 105.6 MB |
    | 대기 메모리(TLS) | 같은 명령에 `-Tls require`, TLS 컨테이너 | 평문 값과 비교 |
    | 쿼리 취소 | `check_cancel.ps1` 평문과 `-Tls require` 각 5회 | 다음 프레임, 1초 안, 연결 유지 |
    | 실행 파일 크기 | – | 1단계 처음 값 |

  - 스크롤은 재지 않는다(수행계획서 7절). 이유를 보고서에 적는다.
  - 목표(CLAUDE.md 3절)를 넘으면 멈추고 보고한다.
- [ ] **4. 문서**
  - 아키텍처: Driver trait 절(`TlsMode`, `ConnectionConfig.tls`, `Connection::transport`, `ConnectError::Tls`/`TlsFailure`), 연결 저장 절(형식 2와 이전 규칙)
  - 기술 스택: TLS 행의 측정값 보완
  - 성능 측정: TLS 측정 컨테이너, `DADB_PROBE_TLS`, `-Tls`
  - IME 체크리스트: CA 파일 칸
  - 각 문서의 `last_verified`를 고친다. C1~C4.
- [ ] **5. #29 이슈**: `gh issue comment 29`로 적어 둔다. 내용: 터널로 붙으면 호스트가 `localhost`라 "인증서 검증(전체)"이 이름 검증에 실패하므로 "인증서 검증(CA만)"과 CA 파일을 쓰게 된다. 수행계획서 5절 링크를 붙인다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_19_stage5.md`(측정값 표, 기기 사양)
- [ ] **8. 커밋**: `Task #19: 5단계 - 확인·측정·문서`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 브랜치 전체를 새 리뷰어(서브에이전트)가 읽는다. 나온 지적은 반영하거나 반영하지 않은 이유를 적는다. 반영하면 `Task #19: 최종 검토 반영`으로 커밋한다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_19_report.md`
- [ ] **3. 커밋**: `Task #19: 최종 보고서`
- [ ] **4. G4**: "쭉 진행" 지시로 멈추지 않는다. 보고서의 `승인` 칸에 그 지시를 적는다.
- [ ] **5. push와 PR 생성**
  - PR 템플릿을 따르고 `closes #19`로 끝낸다.
  - 측정값 표와, 스크롤을 재지 않은 이유를 넣는다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
