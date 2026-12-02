# Task #27 구현계획서: DB 고르기와 MySQL/MariaDB 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #27 |
| 브랜치 | `task/27-mysql-driver` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_27.md](task_27.md) |
| 작성일 | 2026-12-02 |
| 승인 | G1 때의 지시 "응 A로 쭉 진행하자 푸쉬 전까지 ㅇㅇ"에 따라 G2·G3에서 멈추지 않는다(작업 절차 1절 예외). 실행 방식: 이 세션에서 직접 실행(AI 추천안). 최종 보고서를 쓴 뒤 푸시·PR 생성 전에 멈춘다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 연결 화면에서 DB를 고르고(네트워크 DB·파일 DB 두 모양), MySQL/MariaDB에 PostgreSQL과 같은 약속(취소, 스트리밍, 값, 읽기 전용, 트리, 자동완성)으로 연결한다(수행계획서 3절).

**구성**
- 1단계: core MySQL 방언과 DB 고유 에러 번호. DB 없이 단위 테스트.
- 2단계: 공용 네트워크 크레이트, MySQL 연결 계층(통신 확인). 막히면 멈추고 보고한다.
- 3단계: MySQL `Driver`·`Connection` 구현(실행, 스트리밍, 값, 에러, 메타데이터 조회).
- 4단계: 취소와 읽기 전용.
- 5단계: 카탈로그와 이름 규칙을 서버로 확인, 저장 프로그램 만들기, 1만 테이블 조회 시간.
- 6단계: 연결 설정의 두 모양(core·config), 드라이버의 이름과 모양.
- 7단계: DB 고르기 화면(app)과 레지스트리 등록.
- 8단계: 실제 앱 확인, 측정, 문서.

**수행계획서와 다른 점**
- **core 방언을 1단계로, 통신 확인을 2단계로 바꾼다.** 방언은 어느 통신 방식을 쓰든 필요하다. 통신이 막혀 A안으로 돌아가도 버리는 일이 없다. 그리고 `Driver::dialect()`가 `SqlDialect::MySql`을 돌려줘야 3단계에서 `Driver`를 구현할 수 있다.
- **메타데이터 조회 구현을 3단계에 둔다.** `Connection` trait을 구현하려면 다섯 메서드가 다 있어야 한다. 빈 구현을 두지 않으려고 조회 SQL도 3단계에 넣고, 5단계는 서버로 확인하는 일(시스템 DB, 종류, 키, 이름 규칙, 1만 테이블)을 한다.
- **core 이름**: 수행계획서 3.2절의 `ConnectionForm`은 app 대화상자의 `ConnectionForm`과 이름이 겹친다. core 쪽을 `TargetForm`으로 한다(`Driver::target_form`).

**도구:** Rust 1.100.1(stable, MSVC), gpui-kit 0.10.0, tokio 1, rustls 0.23.46(ring), tokio-rustls 0.26.6, mysql_common 0.38.2, Docker(`mysql:9.7`, `mysql:8.4`, `mariadb:12.3`, `mariadb:11.8`), PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성**: `mysql_common = { version = "=0.38.2", default-features = false }`(드라이버 크레이트만), `tokio-rustls`(이미 `Cargo.lock`에 있는 0.26), `testcontainers-modules`의 `mysql`·`mariadb` 기능(dev). 이 밖의 직접 의존성은 더하지 않는다. `mysql_common`이 끌고 오는 새 패키지는 2단계 보고서에 목록과 실행 파일 크기 변화로 남긴다. C 빌드 도구가 필요한 패키지(예: `libz-sys`)가 들어오면 멈추고 보고한다.
- **안전 장치**
  - MySQL 연결은 `CLIENT_MULTI_STATEMENTS`, `CLIENT_LOCAL_FILES`를 켜지 않는다. 테스트로 고정한다.
  - 비밀번호는 `Password` newtype으로만 든다. 에러 문구, `Debug`, 로그에 넣지 않는다.
  - 서버가 보낸 LOCAL INFILE 요청에 파일을 읽지 않는다.
- **app은 드라이버 크레이트를 직접 의존하지 않는다.** app 코드에 `mysql`, `MySQL`, `postgres` 같은 드라이버 이름 분기를 새로 만들지 않는다(테스트의 가짜 드라이버 이름은 괜찮다).
- **UI 스레드에서 DB I/O를 하지 않는다.** 결과는 지금처럼 묶음으로 당긴다. 값은 `Value`로 두고 그릴 때 문자열로 바꾼다(CLAUDE.md 5절).
- **고정 이름**

  | 항목 | 이름 |
  |---|---|
  | 방언(1) | `SqlDialect::MySql`(MySQL과 MariaDB) |
  | 에러 번호(1) | `ServerError.native_code: Option<i32>`. `Display`는 `{message} (SQLSTATE {sqlstate})`, 번호가 있으면 `{message} (SQLSTATE {sqlstate}, 에러 {n})` |
  | MySQL 낱말 나누기(1) | 새 파일 `core/src/sql_check/lexer/mysql.rs`. `pub(super) fn lex_mysql(sql: &str) -> Lexed`. `lexer.rs`의 `lex`가 방언으로 고른다. 백틱 식별자는 `TokenKind::QuotedIdent`, `'…'`·`"…"`는 `TokenKind::Str { body }` |
  | 문장 나누기(1) | `statement_ranges(sql, tokens, dialect)`로 방언을 받는다 |
  | 예약어·키워드(1) | `core/src/ident/keywords.rs`에 `pub(crate) const MYSQL_RESERVED: &[&str]`, `core/src/complete/keywords.rs`에 `pub(crate) const MYSQL_COMPLETION_KEYWORDS: &[&str]`. 둘 다 소문자 정렬(`binary_search`), 파일 첫 주석에 만든 방법(서버, 버전, SQL) |
  | 이름 비교(1) | core `complete.rs`의 `pub fn same_name(written: &str, stored: &str, dialect: SqlDialect) -> bool`. PostgreSQL은 지금 규칙(따옴표 없는 이름은 소문자로 접어 같은지), MySQL은 ASCII 대소문자 무시 |
  | 공용 네트워크(2) | `crates/drivers/net`, 패키지 `dadb-driver-net`. `tcp.rs`: `pub async fn connect_tcp(host: &str, port: u16) -> io::Result<(TcpStream, SocketAddr)>`, `pub async fn open_tcp(addr: SocketAddr) -> io::Result<TcpStream>`. `tls.rs`: `pub fn client_config(mode: &TlsMode) -> Result<rustls::ClientConfig, TlsFailure>`, `pub fn certificate_failure(err: &rustls::Error, host: &str) -> Option<TlsFailure>`, `pub fn other_failure(err: impl fmt::Display, mode: &TlsMode) -> TlsFailure` |
  | MySQL 크레이트(2) | `crates/drivers/mysql`, 패키지 `dadb-driver-mysql`, `pub struct MySqlDriver;`, `pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);`, `pub const CANCEL_TIMEOUT: Duration = Duration::from_secs(4);`, `const PROGRAM_NAME: &str = "DA-DB";`, `const NET_WRITE_TIMEOUT_SECS: u32 = 600;` |
  | MySQL 모듈(2~4) | `stream.rs`(평문·TLS 스트림), `packet.rs`(`pub(crate) struct Packets`: 3바이트 길이 + 순번, 16 MiB 넘는 패킷 잇기), `handshake.rs`(`pub(crate) async fn establish(config: &ConnectionConfig) -> Result<Established, ConnectError>`, `pub(crate) struct Established { pub packets: Packets, pub connection_id: u32, pub transport: Transport, pub capabilities: CapabilityFlags, pub addr: SocketAddr }`), `auth.rs`(순수), `capabilities.rs`(`pub(crate) fn client_capabilities(server: CapabilityFlags, tls: bool, database: bool) -> CapabilityFlags`), `command.rs`(`pub(crate) async fn run_command(packets: &mut Packets, sql: &str) -> Result<CommandOk, QueryError>`: 결과 없는 문장 하나), `error.rs`, `columns.rs`(`pub(crate) struct ColumnDef`), `decode.rs`(순수 값 변환), `result.rs`(`MySqlResultStream`), `connection.rs`(`MySqlConnection`), `catalog.rs`, `cancel.rs`(`MySqlCancelHandle`) |
  | 연결 설정(6) | core: `pub struct ConnectionConfig { pub target: Target, pub access: AccessMode }`, `pub enum Target { Network(NetworkTarget), File(FileTarget) }`, `pub struct NetworkTarget { pub host: String, pub port: u16, pub user: String, pub password: Password, pub database: String, pub tls: TlsMode }`, `pub struct FileTarget { pub path: PathBuf }`, `pub enum TargetKind { Network, File }`, `Target::kind(&self) -> TargetKind` |
  | 드라이버 모양(6) | `Driver::name(&self) -> &'static str`, `Driver::target_form(&self) -> TargetForm`, `pub enum TargetForm { Network(NetworkDefaults), File }`, `pub struct NetworkDefaults { pub port: u16, pub user: &'static str, pub database: &'static str }`, `TargetForm::kind(&self) -> TargetKind`, `Transport::Local`, `ConnectError::UnsupportedTarget`(`"이 드라이버로 열 수 없는 연결 대상입니다"`) |
  | 프로필(6) | config: `ConnectionProfile { id, name, driver, target: ProfileTarget, access, tag }`, `pub enum ProfileTarget { Network(NetworkProfile), File { path: PathBuf } }`, `pub struct NetworkProfile { pub host: String, pub port: u16, pub user: String, pub database: String, pub password: PasswordStorage, pub tls: TlsMode }`, `ProfileTarget::kind(&self) -> TargetKind`, `ConnectionProfile::config(&self, password: Option<Password>) -> ConnectionConfig`(파일 모양은 비밀번호를 받지 않고, 네트워크 모양의 `None`은 빈 비밀번호), `ProfileInput.kind: TargetKind`, `ProfileInput.path: String`, `FieldError::EmptyPath`, `FORMAT_VERSION = 4` |
  | 화면(7) | 대화상자 `conn-form-driver`(DB 선택), `conn-form-driver-fixed`(편집 때 DB 이름 `Label`), `conn-form-path`(경로 입력), `conn-form-browse`(찾아보기 버튼). app `pub struct DriverChoice { pub id: &'static str, pub name: &'static str, pub form: TargetForm }`(대화상자에 넘기는 목록) |

- **화면 문구** (그대로 쓴다. 안내 문구는 해라체다)

  | 자리 | 문구 |
  |---|---|
  | 대화상자 DB 칸 이름 | `DB` |
  | 경로 칸 이름 / 버튼 | `파일` / `찾아보기` |
  | `FieldError::EmptyPath` | `파일 경로를 입력한다` |
  | 연결 행 둘째 줄 | `{Driver::name} · {연결 대상}`. 읽기 전용이면 앞에 `읽기 전용 · ` |
  | 모양 불일치 | `연결 설정이 드라이버와 맞지 않는다: {driver}` |
  | 상태 줄(`Transport::Local`) | `연결됨: {이름}`(암호화 표시 없음) |

## 검토 시 주의할 점

1. **큰 결과를 연 채 1분 넘게 둔다**: 서버 `net_write_timeout`(기본 60초)에 끊기지 않아야 한다. 연결 뒤 `@@SESSION.net_write_timeout`이 600인지 본다(3단계 `session_settings_are_applied`).
2. **쉬는 연결이나 문장 사이에 늦게 닿은 KILL**: 다음 문장이 멈추지 않아야 한다(4단계 `late_kill_does_not_stop_next_statement`).
3. **서버가 LOCAL INFILE 요청을 보낸다**(악의적이거나 잘못된 서버): 파일을 읽지 않고, 빈 응답을 보내고, 에러로 끝낸다(2단계 `local_infile_request_is_refused_without_reading`, 메모리 스트림으로 흉내 낸다).
4. **4바이트 UTF-8(이모지)과 한글 값·이름**: 값과 트리 이름이 깨지지 않는다(3단계 `utf8mb4_text_round_trips`, 5단계 `korean_names_are_listed`).
5. **손으로 고친 연결 목록**: 파일 모양 프로필이 네트워크 드라이버를 가리키면 연결 버튼이 꺼지고 이유가 보인다(7단계 `mismatched_target_cannot_connect`).

---

## 1단계: core MySQL 방언

**파일**
- 생성: `crates/core/src/sql_check/lexer/mysql.rs`
- 수정: `crates/core/src/sql_check/mod.rs`, `sql_check/lexer.rs`, `sql_check/tests.rs`, `crates/core/src/ident.rs`, `ident/keywords.rs`, `crates/core/src/complete.rs`, `complete/site.rs`, `complete/keywords.rs`, `complete/tests.rs`, `crates/core/src/error.rs`, `crates/drivers/postgres/src/error.rs`(`native_code: None`), app의 `ServerError` 만드는 곳(가짜 드라이버, 테스트), `crates/app/src/completion_items.rs`(이름 비교를 `same_name`으로)

**만드는 것**
- 낱말 나누기(수행계획서 3.9절): `'…'`·`"…"`(백슬래시 이스케이프, 겹친 따옴표), `` `…` ``, `#`·`-- `(뒤에 공백·제어 문자) 줄 주석, `/* */`, 실행 주석 `/*!`·`/*!NNNNN`·`/*M!`은 여는 표시와 `*/`만 주석으로 두고 안을 코드로 낱말로 나눈다. `_charset'…'`, `X'…'`, `B'…'`, `N'…'`는 문자열 하나다.
- 문장 나누기: 최상위 `;`. `CREATE … PROCEDURE|FUNCTION|TRIGGER|EVENT` 문장 안의 `BEGIN`과 문장을 시작하는 `BEGIN NOT ATOMIC`이 본문을 연다. 본문 안에서 `BEGIN`·`CASE`는 열고 `END`가 닫는다(`END CASE`는 한 번). `END IF|LOOP|WHILE|REPEAT`는 세지 않는다.
- `find_risks`, `is_read_only_sql`, `lifts_read_only`, `client_copy`(MySQL은 `None`): 수행계획서 3.9절 그대로. `PREPARE 이름 FROM '…'`은 문자열 안을 MySQL로 다시 판별한다.
- `quote_identifier`(MySQL): `[A-Za-z_][A-Za-z0-9_$]*`이고 `MYSQL_RESERVED`에 없으면 그대로, 아니면 백틱(안의 백틱은 둘로). `preview_select`는 같은 꼴에 백틱.
- 예약어·키워드 목록: 컨테이너 네 개(`mysql:9.7`, `mysql:8.4`, `mariadb:12.3`, `mariadb:11.8`)에서 `information_schema.KEYWORDS`를 모은다. 예약어는 MySQL의 `RESERVED = 1`과, MariaDB에서 따옴표 없이 열 별칭(`SELECT 1 AS 단어`)과 열 이름(`CREATE TEMPORARY TABLE t (단어 INT)`)으로 쓸 수 없는 단어의 합집합이다. 만드는 SQL을 파일 첫 주석에 적는다.
- 자동완성: `completion_keywords(MySql)`, `completion_site`가 백틱·`#` 주석을 알아본다. 따옴표 없는 이름을 MySQL에서는 접지 않는다(`same_name`으로 비교). 관계 자리 키워드에 `STRAIGHT_JOIN`, `DESCRIBE`, `DESC`, `REPLACE INTO`를 더한다.

- [ ] **1. 실패하는 테스트 작성** (`sql_check/tests.rs`, `ident.rs`, `complete/tests.rs`, `error.rs`)
  - `mysql_backtick_and_hash_comment`: ``split_statements("SELECT `a;b` # x;\nFROM t; SELECT 2", MySql)`` → 두 문장, 첫 문장은 `FROM t`까지
  - `mysql_backslash_escape_keeps_string`: `"SELECT 'a\\';b'; SELECT 2"` → 두 문장
  - `mysql_double_quote_is_string`: `"DELETE FROM t WHERE x = \"a;b\""` → 한 문장, 위험 없음
  - `mysql_dash_dash_needs_space`: `"SELECT 1--1; SELECT 2"` → 두 문장(첫 문장 `SELECT 1--1`)
  - `mysql_executable_comment_is_code`: `"/*!40101 DROP TABLE t */"` → `RiskKind::Drop`, `/*+ hint */`는 주석
  - `mysql_procedure_body_is_one_statement`: `CREATE PROCEDURE p() BEGIN DECLARE x INT; IF x THEN SET x = 1; END IF; CASE x WHEN 1 THEN SET x = 2; END CASE; SELECT CASE WHEN x THEN 1 END; END; SELECT 2` → 두 문장
  - `mysql_begin_not_atomic_block`, `mysql_begin_transaction_is_not_block`(`BEGIN; UPDATE t SET a = 1 WHERE b = 1; COMMIT` → 세 문장)
  - `mysql_multi_table_update_without_where`(`UPDATE a, b SET a.x = b.x` → `UpdateWithoutWhere`), `mysql_delete_join_without_where`(`DELETE a FROM a JOIN b ON a.id = b.id` → `DeleteWithoutWhere`), `mysql_drop_column_variants`(`ALTER TABLE t DROP c` → `DropColumn`, `DROP INDEX i`·`DROP PRIMARY KEY`·`DROP FOREIGN KEY f` → 없음, `DROP PARTITION p0` → `Drop`), `mysql_prepare_from_string_is_checked`(`PREPARE s FROM 'DELETE FROM t'` → `DeleteWithoutWhere`), `mariadb_analyze_statement_runs`(`ANALYZE DELETE FROM t` → `DeleteWithoutWhere`, `ANALYZE TABLE t` → 없음)
  - `mysql_read_only_statements`(`SHOW TABLES`, `DESC t`, `SELECT 1`, `EXPLAIN SELECT 1` → 읽기, `SELECT 1 INTO OUTFILE '/tmp/x'`, `EXPLAIN ANALYZE SELECT 1` → 아님), `mysql_lifts_read_only`(`SET SESSION TRANSACTION READ WRITE`, `START TRANSACTION READ WRITE`, `SET tx_read_only = 0`, `SET @@transaction_read_only = OFF` → 참, `SHOW VARIABLES LIKE 'tx_read_only'` → 거짓)
  - `mysql_quote_identifier`(`users`→`users`, `Users`→`Users`, `select`→`` `select` ``, `` a`b ``→``` `a``b` ```, `1abc`→`` `1abc` ``, `한글`→`` `한글` ``), `mysql_preview_select`(``SELECT * FROM `shop`.`order` LIMIT 200;``), `mysql_keyword_lists_are_sorted_lowercase`
  - `mysql_completion_in_backtick_has_no_candidates`, `mysql_completion_after_hash_comment_has_no_candidates`, `same_name_rules`(PG: `Users`와 `users` 같음, `"Users"`와 `users` 다름. MySQL: `Users`와 `users` 같음)
  - `server_error_shows_native_code`(`ServerError { native_code: Some(1064), .. }` → `… (SQLSTATE 42000, 에러 1064)`, `None`이면 지금 문구)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core` → `SqlDialect::MySql`, `native_code`, `same_name`이 없어 컴파일 실패
- [ ] **3. 구현**: 위 "만드는 것". `match dialect`는 모두 갈래를 쓴다(`_` 없이). 목록은 컨테이너로 만든다(`docker run --rm -d -e MYSQL_ROOT_PASSWORD=… mysql:9.7` 등, 만든 뒤 컨테이너를 지운다).
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`, `cargo test -p dadb-app completion`
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_27_stage1.md`(예약어·키워드 수와 만든 방법)
- [ ] **7. 커밋**: `Task #27: 1단계 - core MySQL 방언`

---

## 2단계: 공용 네트워크 크레이트와 MySQL 연결(통신 확인)

**파일**
- 생성: `crates/drivers/net/{Cargo.toml, src/lib.rs, src/tcp.rs, src/tls.rs}`, `crates/drivers/mysql/{Cargo.toml, src/lib.rs, src/stream.rs, src/packet.rs, src/handshake.rs, src/auth.rs, src/capabilities.rs, src/command.rs, src/error.rs, src/tests.rs, src/test_support.rs}`
- 수정: 루트 `Cargo.toml`(멤버, `[workspace.dependencies]`에 `mysql_common`, `tokio-rustls`, `testcontainers-modules` 기능), `crates/drivers/postgres/{Cargo.toml, src/tls.rs, src/net.rs}`(공용 크레이트를 쓰고 tokio-postgres 연결 부분만 남긴다)

**만드는 것**
- `dadb-driver-net`: PostgreSQL `net.rs` 전체와 `tls.rs`의 검증기(`NoVerification`, `CaChainOnly`, OS 검증), CA 읽기, 에러 바꾸기를 옮긴다. PostgreSQL `connector(mode)`는 `MakeRustlsConnect::new(dadb_driver_net::client_config(mode)?)`가 된다.
- `establish`: TCP(`connect_tcp`) → 서버 인사 해석 → `client_capabilities` → 모드별 TLS(`Prefer`는 서버 능력이 없으면 평문, `Require` 이상은 `TlsFailure::ServerRefused`) → 인증 응답 → 인증 전환·`caching_sha2_password` 이어 가기(빠른 인증 성공, 전체 인증: TLS면 비밀번호 그대로, 평문이면 공개키 요청 뒤 `mysql_common::crypto::encrypt`) → OK. 연결 속성 `program_name=DA-DB`. 문자셋 `utf8mb4_general_ci`(45). `/`로 시작하는 호스트는 `ConnectError::Unreachable`.
- `client_capabilities`: `PROTOCOL_41 | SECURE_CONNECTION | PLUGIN_AUTH | PLUGIN_AUTH_LENENC_CLIENT_DATA | TRANSACTIONS | MULTI_RESULTS | DEPRECATE_EOF | CONNECT_ATTRS`, TLS면 `SSL`, DB 이름이 있으면 `CONNECT_WITH_DB`. 서버가 갖지 않은 것은 뺀다. `MULTI_STATEMENTS`·`LOCAL_FILES`는 늘 없다.
- 인증 방식: `mysql_native_password`, `caching_sha2_password`. 그 밖(`mysql_clear_password` 포함)은 `AuthFailure::UnsupportedMethod { supported: "mysql_native_password, caching_sha2_password" }`(core 타입 모양에 맞춘다).
- `run_command`: `COM_QUERY` 하나를 보내 OK·ERR를 받는다. 열이 오면 남은 결과를 받아 버리고 `QueryError::Unexpected`. LOCAL INFILE 요청(0xFB)이 오면 빈 패킷을 보내 끝내고 응답을 받은 뒤 에러.
- 에러 대응(수행계획서 3.4절 표). 서버 에러의 번호를 `native_code`에 넣는다.
- 시험 도우미(`test_support.rs`, `#[cfg(test)]`): `pub const MYSQL_LATEST: &str = "9.7"; MYSQL_PREVIOUS = "8.4"; MARIADB_LATEST = "12.3"; MARIADB_PREVIOUS = "11.8";`, 서버 종류 `enum Server { MySql(&'static str), MariaDb(&'static str) }`, `async fn start(server: Server) -> (컨테이너, ConnectionConfig)`(사용자 `dadb`, 비밀번호 `dadb-test-pw`, DB `dadb`), TLS 서버는 `rcgen` CA·서버 인증서를 넣어 띄운다(PostgreSQL `tests/common/tls.rs`와 같은 방식).

- [ ] **1. 실패하는 테스트 작성**
  - `capabilities.rs`: `never_multi_statements_or_local_files`(서버가 모든 능력을 알려도 두 플래그 없음), `ssl_and_db_flags_follow_inputs`
  - `auth.rs`: `native_password_scramble_matches_known_vector`(`mysql_common` 함수와 같은 값), `clear_password_is_unsupported`
  - `command.rs`(메모리 스트림 `tokio::io::duplex`): `local_infile_request_is_refused_without_reading`(0xFB + 파일 이름을 받으면 빈 패킷을 쓰고 에러, 파일을 열지 않음)
  - `tests.rs`(컨테이너): `connects_to_each_server`(네 버전에서 `run_command(“DO 1”)` 성공, `connection_id` > 0), `server_refuses_multi_statements`(`run_command("DO 1; DO 2")` → `QueryError::Server`, `native_code == Some(1064)`), `server_refuses_local_infile`(`LOAD DATA LOCAL INFILE 'x' INTO TABLE t` → 서버 에러), `tls_modes`(`Disable`→`Plain`, `Prefer`→`Tls`, `Require`→`Tls`, `VerifyCa`(맞는 CA)→`Tls`, `VerifyFull`(맞는 CA, `localhost`)→`Tls`), `tls_failures`(모르는 CA → `TlsFailure::UnknownIssuer`, 이름 다름 → `NameMismatch`, TLS 끈 서버에 `Require` → `ServerRefused`, `Prefer` → `Plain`), `caching_sha2_full_and_fast_auth`(MySQL 9.7: 첫 평문 연결은 RSA 전체 인증, 두 번째는 빠른 인증, TLS 전체 인증도 성공), `native_password_auth`(MariaDB 12.3), `wrong_password_is_rejected`(`ConnectError::Rejected`, `native_code == Some(1045)`, 문구에 비밀번호 없음), `kill_query_from_other_connection`(한 연결에서 `DO SLEEP(30)`을 보내고 다른 연결로 `KILL QUERY {id}` → 첫 연결이 1초 안에 1317 에러)
  - PostgreSQL: 기존 `tests/tls.rs`, `tests/connect.rs`가 그대로 통과(공용 크레이트로 옮긴 뒤)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-mysql` → 모듈이 없어 컴파일 실패
- [ ] **3. 구현**: 위 "만드는 것". `mysql_common`에서 필요한 것이 공개되지 않았거나 맞지 않으면 그 부분만 직접 짜고 보고서에 적는다(수행계획서 위험 2).
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-driver-mysql`, `cargo test -p dadb-driver-postgres`
- [ ] **5. 판정**: 네 버전 모두에서 연결·TLS 다섯 모드·두 인증·KILL이 되는가. 안 되면 멈추고 보고한다(수행계획서 위험 1).
- [ ] **6. 크기**: `cargo build --release -p dadb-app` 전후 실행 파일 크기, `Cargo.lock`에 새로 생긴 패키지 목록. 이 단계에서는 드라이버를 레지스트리에 넣지 않으므로 앱 크기는 공용 크레이트 이동만 반영된다. 드라이버 몫은 `cargo build --release -p dadb-driver-mysql`의 rlib 크기와 7단계 등록 뒤 앱 크기로 본다.
- [ ] **7. 전체 확인**, **8. 단계 보고서** `task_27_stage2.md`, **9. 커밋** `Task #27: 2단계 - 공용 네트워크 크레이트와 MySQL 연결`

---

## 3단계: MySQL 드라이버 - 실행과 값

**파일**
- 생성: `crates/drivers/mysql/src/{columns.rs, decode.rs, result.rs, connection.rs, catalog.rs}`, `crates/drivers/mysql/tests/{common/mod.rs, query.rs, streaming.rs, types.rs}`
- 수정: `crates/drivers/mysql/src/lib.rs`(`impl Driver for MySqlDriver`), `error.rs`

**만드는 것**
- `MySqlDriver`: `id()` = `"mysql"`, `dialect()` = `SqlDialect::MySql`. `connect`: `establish` → `SET SESSION net_write_timeout = 600` → (읽기 전용은 4단계) → `MySqlConnection`. 전체 `CONNECT_TIMEOUT`.
- `execute`: 열린 결과가 남았으면 먼저 받아 버린다. `COM_QUERY` → 열 수 패킷이면 열 정의를 읽고 `Execution::Rows(MySqlResultStream)`, OK면 `Command { rows_affected: Some(n) }`.
- `MySqlResultStream::next_chunk(limit)`: 행 패킷을 `limit.rows`(0이면 1)나 값 바이트 합 `limit.bytes`까지 읽는다. 끝(OK/EOF)에서 `SERVER_MORE_RESULTS_EXISTS`면 남은 결과 집합을 받아 버리고 `finished()`를 참으로 한다. 결과를 버리면(`Drop`) 연결에 "받을 것이 남음"을 표시하고 다음 명령 전에 받아 버린다.
- `decode`: 수행계획서 3.6절 표. `pub(crate) fn column_kind(column: &ColumnDef) -> ColumnKind`, `pub(crate) fn decode_text(column: &ColumnDef, bytes: &[u8]) -> Result<Value, DecodeError>`, `pub(crate) fn type_name(column: &ColumnDef) -> Box<str>`(소문자 `DATA_TYPE` 꼴 + ` unsigned`). 값이 없는 셀(NULL, 0xFB)은 `Value::Null`.
- 메타데이터 조회(`catalog.rs`): 수행계획서 3.10절의 SQL을 상수 `SCHEMAS_SQL`, `RELATIONS_SQL`, `COLUMNS_SQL`, `SEARCH_PATH_SQL`로 두고, 이름은 SQL 문자열에 넣지 않고 `quote_literal`(이 크레이트의 순수 함수, 백슬래시와 `'`를 이스케이프)로 넣는다.
- 에러: 실행 중 소켓이 닫히면 `ConnectionLost`, 열 값 해석 실패는 `Decode { column, source }`.

- [ ] **1. 실패하는 테스트 작성**
  - `decode.rs` 단위: `integers`(`-128`, `18446744073709551615` → `Decimal`, `9223372036854775807` → `Int`), `zero_date_is_other`, `time_out_of_day_is_other`(`25:00:00`, `-01:00:00` → `Other`), `datetime_fraction`(`2026-12-02 10:20:30.500000` → `Timestamp`, 표시 `…30.5`), `binary_charset_is_bytes`, `json_is_json`, `bit_is_bytes`, `geometry_is_other`, `type_names`
  - `tests/query.rs`(네 버전): `select_returns_rows`, `command_returns_affected_rows`, `syntax_error_has_native_code`(1064), `unfinished_result_is_drained_before_next_query`, `call_returns_first_result_set`(두 결과 집합을 내는 프로시저 → 첫 결과의 행만, 다음 `SELECT 1` 정상), `session_settings_are_applied`(`SELECT @@SESSION.net_write_timeout` → 600), `connection_lost_when_server_kills_session`(관리 연결로 `KILL {id}` → `ConnectionLost`)
  - `tests/streaming.rs`(최신 두 버전): `chunks_respect_row_limit`, `chunks_respect_byte_limit`, `finished_after_last_chunk`, `hundred_thousand_rows_receive_time`(`#[ignore = "측정용 …"]`, 10만 행 받는 시간 출력)
  - `tests/types.rs`(최신 두 버전): 수행계획서 3.6절 타입마다 서버 문자열(`CAST(… AS CHAR)`)과 `display_text`가 같은지, 다른 목록(소수 초, ZEROFILL, `YEAR 0000`, 지수 표기)은 정한 규칙대로인지. `utf8mb4_text_round_trips`(한글, 이모지)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-mysql` → `MySqlDriver`가 `Driver`를 구현하지 않아 실패
- [ ] **3. 구현**: 위 "만드는 것"
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-driver-mysql`, 측정: `cargo test -p dadb-driver-mysql --release -- --ignored hundred_thousand_rows_receive_time --nocapture`
- [ ] **5. 전체 확인**, **6. 단계 보고서** `task_27_stage3.md`(서버와 다르게 보이는 값 목록, 10만 행 시간), **7. 커밋** `Task #27: 3단계 - MySQL 실행과 값`

---

## 4단계: 취소와 읽기 전용

**파일**
- 생성: `crates/drivers/mysql/src/cancel.rs`, `crates/drivers/mysql/tests/{cancel.rs, read_only.rs}`
- 수정: `connection.rs`, `lib.rs`, `error.rs`

**만드는 것**
- `MySqlCancelHandle { config: ConnectionConfig, connection_id: u32, requested: AtomicBool }`(`Debug`에 비밀번호가 나오지 않는다). `reset`은 표시를 지운다. `cancel`은 표시를 세우고 `CANCEL_TIMEOUT`(4초) 안에 `establish` → `run_command("KILL QUERY {id}")` → 닫기. 시간을 넘기면 연결을 버리고 `CancelError::Unreachable`.
- 실행 중 1317이 오고 표시가 서 있으면 `QueryError::Cancelled`, 아니면 `Server`.
- 읽기 전용: `connect`에서 `SET SESSION TRANSACTION READ ONLY` → `SELECT @@SESSION.transaction_read_only`가 `1`이 아니면 `ConnectError::ReadOnlyNotApplied`.

- [ ] **1. 실패하는 테스트 작성**
  - `tests/cancel.rs`(네 버전): `cancel_stops_sleep`(`SELECT SLEEP(30)` 실행 중 취소 → `Cancelled`, 1초 안), `cancel_while_streaming`(큰 결과를 받는 중 취소), `cancel_on_idle_connection_is_harmless`, `late_kill_does_not_stop_next_statement`(문장이 끝난 뒤 KILL을 보내고 돌아온 뒤 `reset` → 다음 `SELECT SLEEP(1)`이 정상 끝남, 20회 되풀이), `server_timeout_is_not_cancelled`(`SET max_execution_time = 100; SELECT SLEEP(2)`는 MySQL에서 `Server`(3024), MariaDB는 `max_statement_time`), `cancel_round_trip_time`(`#[ignore = "측정용 …"]`, 평문·TLS 중앙값), `cancel_handle_debug_hides_password`
  - `tests/read_only.rs`(네 버전): `read_only_is_applied`(`@@SESSION.transaction_read_only` = 1), `writes_are_refused`(수행계획서 3.8절 "약속" 묶음 각각 → `Server`, 1792 또는 서버가 주는 번호), `server_admin_statements_are_recorded`(3.8절 "기록" 묶음을 실행해 거절 여부를 출력하고 실패로 보지 않는다), `temporary_table_dml_is_allowed`(한계 확인), `read_write_connection_can_write`
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-mysql --test cancel` 등
- [ ] **3. 구현**: 위 "만드는 것"
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 판정**: "약속" 묶음 가운데 거절되지 않는 문장이 있거나 늦은 KILL이 다음 문장을 멈추면 멈추고 보고한다(수행계획서 위험 4·5).
- [ ] **6. 전체 확인**, **7. 단계 보고서** `task_27_stage4.md`(기록 묶음 결과 표, 취소 왕복 시간), **8. 커밋** `Task #27: 4단계 - MySQL 취소와 읽기 전용`

---

## 5단계: 카탈로그와 이름 규칙 확인

**파일**
- 생성: `crates/drivers/mysql/tests/{catalog.rs, keywords.rs, catalog_timing.rs}`
- 수정: 필요하면 `catalog.rs`, core 키워드 목록

- [ ] **1. 테스트 작성**
  - `tests/catalog.rs`(최신 두 버전): `system_databases_are_hidden`, `relations_have_kinds`(테이블, 뷰. MariaDB 시스템 버전 테이블 → `Table`, 시퀀스 → 빠짐), `columns_in_definition_order_with_keys`(`int unsigned`, `varchar(20)`, NOT NULL, PK), `search_path_is_current_database`(DB 없이 연결하면 빈 목록), `korean_names_are_listed`, `missing_schema_is_empty`, `catalog_query_can_be_cancelled`
  - `tests/keywords.rs`(네 버전): `reserved_list_matches_server`(`information_schema.KEYWORDS`의 단어 가운데 `MYSQL_RESERVED`에 없는 것은 모두 따옴표 없이 별칭과 열 이름으로 쓸 수 있다. 있는 것은 `quote_identifier`로 감싼 이름으로 테이블을 만들 수 있다), `completion_keywords_cover_server`
  - `stored_program_is_created_through_split`(최신 두 버전): `statements_to_run`으로 나눈 `CREATE PROCEDURE … BEGIN … END`와 `CREATE TRIGGER`를 실행해 서버에 생긴다
  - `tests/catalog_timing.rs`: `#[ignore = "측정용 …"]`, 테이블 1만 개 DB의 `relations` 시간(최신 두 버전)
- [ ] **2. 실행과 고치기**: 실패하면 드라이버 SQL이나 core 목록을 고친다.
- [ ] **3. 전체 확인**, **4. 단계 보고서** `task_27_stage5.md`(1만 테이블 시간), **5. 커밋** `Task #27: 5단계 - MySQL 카탈로그와 이름 규칙 확인`

---

## 6단계: 연결 설정의 두 모양(core·config)

**파일**
- 수정: `crates/core/src/{connection.rs, driver.rs, error.rs, lib.rs}`, `crates/config/src/{profile.rs, file.rs, lib.rs}`, `scripts/fixtures/measure_connections.toml`, `crates/drivers/postgres/src/{lib.rs, cancel.rs}`, `crates/drivers/postgres/tests/common/mod.rs`, `crates/drivers/mysql/src/*`, `crates/drivers/mysql/tests/common/mod.rs`, app의 `ConnectionConfig`·`ConnectionProfile`을 만드는 곳(`probe_connect.rs`, `main_view.rs`, `connection_dialog.rs`, `fake_driver.rs`, `session.rs` 테스트)

**만드는 것**
- 고정 이름 표의 "연결 설정", "드라이버 모양", "프로필". PostgreSQL: `name` = `PostgreSQL`, `target_form` = `Network { 5432, "postgres", "postgres" }`. MySQL: `MySQL/MariaDB`, `Network { 3306, "root", "" }`.
- 두 드라이버는 `Target::File`을 받으면 `ConnectError::UnsupportedTarget`.
- 연결 목록 파일 형식 4(수행계획서 3.11절). 형식 3은 그대로 네트워크 항목으로 읽는다. `path`와 네트워크 칸을 섞으면 `LoadError::Format("{n}번째 연결: path와 host를 함께 쓸 수 없다")`. 파일 항목에 `password`, `tls`가 있어도 같은 에러다.
- 연결 라벨: 파일 모양은 경로(`Path::display`), 네트워크 모양은 DB 이름이 비면 `사용자@호스트:포트`.
- app은 컴파일되고 지금처럼 동작한다(네트워크 모양만 만든다). 화면은 7단계.

- [ ] **1. 실패하는 테스트 작성**
  - core: `password_is_hidden_in_debug`(새 모양), `target_kind_matches_form`
  - config `profile.rs`: `file_profile_needs_path`(빈 경로 → `EmptyPath`), `file_profile_label_is_path`, `network_label_without_database`(`root@localhost:3306`), `file_config_has_no_password`
  - config `file.rs`: `version_3_file_becomes_version_4`, `version_4_file_with_file_entry_is_read`, `mixed_entry_is_refused`, `file_entry_with_password_is_refused`, `newer_version_is_refused`(`version = 5`), 측정 예시 파일 테스트(형식 4)
  - 드라이버: `file_target_is_unsupported`(두 드라이버)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core -p dadb-config` → 컴파일 실패
- [ ] **3. 구현**
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`(PostgreSQL·MySQL 통합 테스트 포함, 동작이 바뀌지 않았는지)
- [ ] **5. 전체 확인**, **6. 단계 보고서** `task_27_stage6.md`, **7. 커밋** `Task #27: 6단계 - 연결 설정의 두 모양`

---

## 7단계: DB 고르기 화면과 등록

**파일**
- 수정: `crates/drivers/registry/{Cargo.toml, src/lib.rs}`, `crates/app/src/{connection_dialog.rs, connection_panel.rs, main_view.rs, fake_driver.rs, main.rs}`, 상태 줄을 만드는 곳

**만드는 것**
- 레지스트리: `mysql = ["dep:dadb-driver-mysql"]`, `default = ["postgres", "mysql"]`, 목록 순서 PostgreSQL, MySQL.
- `MainView`가 드라이버 목록으로 `Vec<DriverChoice>`를 만들어 대화상자에 넘긴다. 새 연결은 `conn-form-driver` `Select`로 고르고, 편집은 `conn-form-driver-fixed` `Label`로 보인다.
- 모양대로 칸: 네트워크는 지금 칸, 파일은 `conn-form-path`와 `conn-form-browse`(`cx.prompt_for_paths`로 파일 하나). 앞 드라이버 기본값 그대로인 칸만 바꾼다(수행계획서 3.12절). 저장은 `ProfileInput.kind`를 드라이버 모양으로 채워 `build_profile`.
- 연결 흐름: 프로필 모양과 드라이버 모양이 다르면 연결하지 않는다(버튼 끔, 패널 문구). 파일 모양은 비밀번호를 얻지 않고 `profile.config(None)`.
- 연결 행 둘째 줄과 상태 줄: 화면 문구 표.
- 가짜 드라이버: `FakeDriver`에 이름과 `TargetForm`을 줄 수 있게 한다(`FakeDriver::with_form(id: &'static str, name: &'static str, form: TargetForm)`).

- [ ] **1. 실패하는 테스트 작성**(헤드리스, `main_view.rs`·`connection_dialog.rs` 테스트)
  - `driver_select_lists_drivers_in_order`, `changing_driver_updates_untouched_defaults`(포트를 고치지 않았으면 3306으로, 고쳤으면 그대로), `file_driver_shows_path_field`(호스트 칸이 없고 `conn-form-path`가 있음), `empty_path_is_refused`, `edit_shows_fixed_driver`, `file_connection_does_not_ask_password`(가짜 파일 드라이버로 연결 → 비밀번호 대화상자 없이 연결됨, 상태 줄 `연결됨: 이름`), `mismatched_target_cannot_connect`, `row_shows_driver_name`
  - 레지스트리: `drivers_are_registered_in_order`(`["postgres", "mysql"]`)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app`
- [ ] **3. 구현**
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`, `cargo test -p dadb-drivers`
- [ ] **5. 화면 확인**: `cargo run -p dadb-app`로 새 연결 대화상자(DB 바꾸기, 칸 바뀜)를 찍어 본다(자식 세션 `scripts/` 경로가 있으면 그것으로).
- [ ] **6. 전체 확인**, **7. 단계 보고서** `task_27_stage7.md`(화면 사진 경로), **8. 커밋** `Task #27: 7단계 - DB 고르기 화면과 등록`

---

## 8단계: 확인, 측정, 문서

- [ ] **1. 실제 앱 확인**: MySQL 9.7·MariaDB 12.3 컨테이너에 앱으로 연결해 실행, 큰 결과 스크롤, 취소, 트리, 자동완성(백틱 이름), 읽기 전용(쓰기 거절 문구), 운영 표시, 위험 SQL 확인 창(WHERE 없는 `DELETE`)을 본다. 결과를 표로 남긴다.
- [ ] **2. 측정**(수행계획서 7절): `cargo build --release -p dadb-app` 뒤 `measure_startup.ps1`, `measure_memory.ps1 -Connect`(PostgreSQL), 측정용 빌드로 `measure_scroll.ps1`(1280×800, 2560×1440), `check_cancel.ps1`. MySQL 연결 상태의 메모리(작업 집합)를 한 번 잰다. 실행 파일 크기. 기준을 넘으면 멈추고 보고한다.
- [ ] **3. IME**: `pwsh scripts/check_ime.ps1`, 대화상자 입력란(이름, 호스트, 경로)을 [IME 체크리스트](../manual/ime_checklist.md)로 본다.
- [ ] **4. 문서**
  - [아키텍처](../tech/architecture.md): 크레이트 구조(`net`, `mysql`), Driver trait(`name`, `target_form`), 연결 설정(두 모양, `Transport::Local`), 에러(`native_code`, `UnsupportedTarget`), 연결 저장(형식 4, MySQL 취소의 비밀번호 예외), 안전 장치(MySQL 방언, 읽기 전용, 한계), 새 절 "MySQL 드라이버의 연결과 실행", "MySQL 드라이버의 타입 대응"
  - [기술 스택](../tech/tech_stack.md): MySQL 줄(`mysql_common` + 직접 연결, 이유, 크기), SQLite 줄(후보만 남김), TLS 줄(공용 크레이트)
  - [GPUI 작업 시 주의](../manual/gpui_guide.md): 새로 알게 된 것이 있으면
  - [mydocs/README.md](../README.md): 문서 목록이 바뀌면
- [ ] **5. 전체 확인**, **6. 단계 보고서** `task_27_stage8.md`, **7. 커밋** `Task #27: 8단계 - 확인, 측정, 문서`

---

## 마무리: 최종 보고서

- [ ] **1. 최종 보고서**: `mydocs/report/task_27_report.md`
- [ ] **2. 커밋**: `Task #27: 최종 보고서`
- [ ] **3. 푸시 전에 멈춘다.** 작업지시자에게 최종 보고서와 함께 push·PR 생성 승인을 요청한다(G4, 작업지시자 "푸쉬 전까지").
- [ ] **4. (승인 뒤) push와 PR 생성**: PR 템플릿을 따르고 `closes #27`로 끝낸다. CI 통과를 확인하고, MySQL·MariaDB 컨테이너로 늘어난 CI 시간을 PR과 최종 보고서에 더한다(푸시 전에는 잴 수 없다).
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
