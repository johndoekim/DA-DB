# Task #184 구현계획서: SOCKS5 프록시

| 항목 | 값 |
|---|---|
| 이슈 | #184 |
| 브랜치 | `task/184-socks-proxy` |
| 마일스톤 | P4 |
| 수행계획서 | [task_184.md](task_184.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** 연결마다 SOCKS5 프록시를 거쳐 DB나 첫 SSH 서버에 닿는다.

**구조:** `dadb-ssh`가 SOCKS5로 연결을 맺고, 프록시만 쓰는 길을 `Tunnel`로 내준다. SSH 터널은 첫 서버에 닿을 때 같은 코드를 쓴다. 드라이버는 고치지 않는다.

## 전체에 적용할 것

- 프록시의 비밀번호를 로그, 오류, `Debug`에 남기지 않는다.
- 프록시를 켠 연결이 프록시 없이 나가지 않는다.
- 화면 문구는 두 언어로 쓰고 [문구 지침](../manual/ui_copy.md)을 따른다.

## 빠뜨리기 쉬운 입력

- 프록시가 답을 여러 조각으로 나눠 보내거나, 답 바로 뒤에 DB의 첫 인사를 이어 보내는 때(1단계)
- 255바이트가 넘는 호스트 이름, 사용자, 비밀번호. SOCKS5에 담을 수 없다(1단계)
- 계정을 적었는데 프록시가 로그인을 요구하지 않는 때와 그 반대(1단계)
- 사용자는 비었는데 비밀번호를 친 때(2단계)
- IPv6 주소로 적은 프록시와 DB(1단계)

---

## 1단계: 프록시로 연결하기 (core, ssh)

**파일**
- 새로: `crates/ssh/src/socks.rs`, `crates/ssh/src/proxy.rs`
- 수정: `crates/core/src/{tunnel,lib}.rs`, `crates/ssh/src/{lib,login}.rs`
- 수정: `crates/app/src/tunnel.rs`(오류 글, 여는 쪽), `diagnostics/error_kind.rs`

**내보내는 것**
- core `struct ProxyConfig { host, port, login: Option<ProxyLogin> }`, `struct ProxyLogin { user: String, password: Password }`
- core `SshConfig::proxy: Option<ProxyConfig>`, `enum TunnelConfig { Proxy(ProxyConfig), Ssh(SshConfig) }`
- core `SshFailure::Proxy(ProxyFailure)`, `enum ProxyFailure { Unreachable(BoxError), NotSocks5, LoginRequired, LoginRejected, NoAnswer, Refused { host, port, reason: ProxyRefusal }, TooLong }`
- `async fn socks::connect(proxy: &ProxyConfig, host: &str, port: u16) -> Result<TcpStream, ProxyFailure>`
- `fn dadb_ssh::through_proxy(proxy: ProxyConfig) -> Arc<dyn Tunnel>`

- [ ] **1. 테스트**: 시험용 프록시로 계정 없이, 계정으로 연결한다. 이름은 그대로, IP 주소는 주소로 보낸다. 답이 한 바이트씩 와도, DB의 인사가 답에 붙어 와도 잃지 않는다. 프록시가 없음, SOCKS5가 아님, 로그인 필요, 로그인 거절, 거절한 까닭마다, 답 없음, 너무 긴 이름을 나눠 알린다. 본 연결이 막혀도 취소 연결이 열린다. SSH와 점프 서버가 프록시를 거치고, 프록시의 실패가 SSH의 실패와 섞이지 않는다
- [ ] **2. 구현**
- [ ] **3. 실제 프록시로 드라이버 셋의 연결과 취소를 본다. 확인, 단계 보고서, 커밋**

## 2단계: 연결 파일과 가져오기 (config)

**파일**
- 새로: `crates/config/src/proxy.rs`
- 수정: `profile.rs`, `keychain.rs`, `file.rs`(형식 11), `dbeaver/{plan,credentials}.rs`, 이들의 테스트

**내보내는 것**
- `struct ProxyProfile { host, port, login: Option<ProxyLoginProfile> }`, `struct ProxyLoginProfile { user, secret: PasswordStorage }`, `NetworkProfile::proxy`
- `SecretKind::ProxyPassword`(항목 이름 `proxy-password`)
- `ConnectionProfile::tunnel_config(&Secrets) -> Option<TunnelConfig>`
- 연결 파일의 `[connections.proxy]`: `host`, `port`, `user`, `secret`

- [ ] **1. 테스트**: 저장하고 다시 읽으면 같다. 형식 10까지의 파일에 이 표가 있으면 읽지 않는다. 사용자가 없는데 `secret`이 있으면 읽지 않는다. 계정을 지우면 키체인의 비밀번호도 지운다. DBeaver의 `socks_proxy`(주소, 포트, 계정)를 옮기고, 주소가 없으면 막는다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 화면과 문서 (app)

**파일**
- 새로: `crates/app/src/connection_dialog/proxy.rs`
- 수정: `connection_dialog.rs`, `connection_dialog/connection_test.rs`, `tunnel.rs`, `connection_panel.rs`, `main_view.rs`, 시험
- 문서: `README.md`, `mydocs/tech/{architecture,roadmap,dbeaver_gap}.md`

**내보내는 것**
- `ProxyForm`: 켜기, 주소, 포트, 사용자, 비밀번호, 키체인에 저장할지
- `ConnectPath::Proxy`

- [ ] **1. 테스트**: 저장하면 주소는 파일에, 비밀번호는 키체인에 있다. `묻기`면 연결할 때 묻는다. 연결 테스트에 쓰인다. 연결을 복제하면 비밀번호도 따라간다. 상태 줄이 프록시를 거친 것을 보이고, TLS를 쓰지 않으면 평문이라고 알린다. 파일 DB에는 탭이 없다. 실패 갈래마다 안내가 다르다
- [ ] **2. 구현**
- [ ] **3. 화면을 PNG로 뽑아 두 테마로 본다. 실행 파일 크기, 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #184`), 머지
