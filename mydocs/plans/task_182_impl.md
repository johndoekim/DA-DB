# Task #182 구현계획서: TLS 클라이언트 인증서

| 항목 | 값 |
|---|---|
| 이슈 | #182 |
| 브랜치 | `task/182-client-cert` |
| 마일스톤 | P4 |
| 수행계획서 | [task_182.md](task_182.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** PostgreSQL과 MySQL/MariaDB에 클라이언트 인증서로 연결한다.

**구조:** core의 `NetworkTarget`이 인증서와 키의 경로, 키 암호를 담는다. 파일을 읽고 푸는 일은 두 드라이버가 함께 쓰는 `dadb-driver-net`이 한다. 연결 파일에는 경로만, 키 암호는 키체인에 둔다.

## 전체에 적용할 것

- 키 암호와 키의 내용을 로그, 오류, `Debug`에 남기지 않는다.
- `app`은 드라이버 이름으로 가르지 않는다. 받는지는 `NetworkDefaults`로 안다.
- 화면 문구는 두 언어로 쓰고 [문구 지침](../manual/ui_copy.md)을 따른다.

## 빠뜨리기 쉬운 입력

- 인증서 파일에 중간 인증서가 이어진 때. 모두 보낸다(1단계)
- 키 파일을 인증서 칸에, 인증서를 키 칸에 넣은 때(1단계)
- 암호가 없는 키인데 암호를 친 때. 암호를 무시한다(1단계)
- 드라이버를 PostgreSQL에서 SQL Server로 바꾼 때. 인증서를 저장하지 않고, 되돌리면 친 값이 남아 있다(3단계)
- `~`로 시작하는 경로와 상대 경로(2단계)

---

## 1단계: 인증서로 연결하기 (core, 드라이버)

**파일**
- 수정: core `connection.rs`, `driver.rs`, `error.rs`, `backup.rs`
- 새로: `crates/drivers/net/src/client_cert.rs`
- 수정: `crates/drivers/net/{Cargo.toml, src/lib.rs, src/tls.rs}`, `crates/drivers/{postgres,mysql}/src/{lib,error,backup}.rs`와 TLS를 만드는 곳
- 테스트: `client_cert.rs`, `crates/drivers/{postgres,mysql}/tests/client_cert.rs`

**내보내는 것**
- `struct ClientCert { cert_file: PathBuf, key_file: PathBuf, passphrase: Password }`, `NetworkTarget::client_cert: Option<ClientCert>`
- `enum ClientCertSupport { Unsupported, Supported }`, `NetworkDefaults::client_cert`
- `TlsFailure::{ClientCertFile { path, reason }, ClientKeyFile { path, problem: ClientKeyProblem }, ClientCertRefused { reason: ClientCertRefusal }}`
- `async fn client_config(mode: &TlsMode, client_cert: Option<&ClientCert>) -> Result<ClientConfig, TlsFailure>`
- `ToolRefusal::EncryptedClientKey`

- [ ] **1. 테스트**: PEM과 DER의 키 셋(PKCS#8, PKCS#1, SEC1)과 PBES2로 암호를 건 키를 읽는다. 없는 파일, 인증서가 아닌 파일, 암호가 없거나 틀린 때, 옛 암호 방식, 짝이 다른 키를 나눠 알린다. 인증서를 요구하는 서버 셋(PostgreSQL, MySQL, MariaDB)에 연결되고 쿼리를 취소할 수 있다. 인증서가 없거나 다른 CA의 것이면 서버의 거절이 보인다. 도구의 명령에 경로가 들고, 키 암호가 있으면 거절한다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 연결 파일과 가져오기 (config)

**파일**
- 수정: `profile.rs`, `file.rs`(형식 9), `keychain.rs`, `path.rs`, `dbeaver/plan.rs`, 이들의 테스트

**내보내는 것**
- `struct ClientCertProfile { cert_file, key_file, secret: PasswordStorage }`, `NetworkProfile::client_cert: Option<ClientCertProfile>`
- `SecretKind::ClientKeyPassphrase`(항목 이름 `client-key-passphrase`)
- `ConnectionProfile::config(ConfigSecrets)`: DB 비밀번호와 키 암호를 함께 받는다
- 연결 파일의 `[connections.client_cert]` 표: `cert_file`, `key_file`, `secret`
- `FieldError::{EmptyClientCert, EmptyClientKey, RelativeClientCert, RelativeClientKey, ClientCertWithoutTls}`

- [ ] **1. 테스트**: 저장하고 다시 읽으면 같다. 형식 8까지의 파일에 이 표가 있으면 읽지 않는다. TLS가 `끔`인데 표가 있으면 읽지 않는다. `~`를 풀고 상대 경로를 거절한다. DBeaver의 새 이름과 옛 이름을 모두 옮기고, 키 저장소 방식은 옮기지 못했다고 알린다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 화면과 문서 (app)

**파일**
- 새로: `crates/app/src/connection_dialog/client_cert.rs`
- 수정: `connection_dialog.rs`, `connection_dialog/connection_test.rs`, `connection_store.rs`, `main_view.rs`, `connection_panel.rs`, `diagnostics/error_kind.rs`, `backup_dialog.rs`
- 문서: `README.md`, `mydocs/tech/{architecture,roadmap,tech_stack}.md`

**내보내는 것**
- `ClientCertForm`: 켜기, 인증서 파일, 키 파일, 키 암호, 키체인에 저장할지

- [ ] **1. 테스트**: 탭은 받는 드라이버에만 있다. 저장하면 경로는 파일에, 암호는 키체인에 있다. `묻기`면 연결할 때 묻는다. 연결 시험에 쓰인다. 연결을 복제하면 키 암호도 따라가고, 지우면 키체인에서 없어진다. TLS를 끄고 저장하면 알린다. 실패 갈래마다 안내가 다르다
- [ ] **2. 구현**
- [ ] **3. 화면을 PNG로 뽑아 두 테마로 본다. 실행 파일 크기, 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #182`), 머지
