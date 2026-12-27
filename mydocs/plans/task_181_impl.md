# Task #181 구현계획서: SQL Server Windows 인증과 명명된 인스턴스

| 항목 | 값 |
|---|---|
| 이슈 | #181 |
| 브랜치 | `task/181-windows-login` |
| 마일스톤 | P4 |
| 수행계획서 | [task_181.md](task_181.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 지킬 것

- `app`은 드라이버 크레이트를 모른다. 받는 인증 방식과 인스턴스 이름은 core의 `NetworkDefaults`로 안다.
- 토큰, 비밀번호, 계정 이름을 로그와 오류에 넣지 않는다.
- `unsafe` 블록마다 `SAFETY` 주석을 단다. `unsafe`는 `sspi.rs` 하나에 모은다.
- 막힐 수 있는 Windows 호출은 `spawn_blocking`에서 부른다.

## 1단계: Windows 계정으로 로그인 (core, 드라이버)

**파일**
- 수정: core `connection.rs`(`LoginMethod`), `driver.rs`(`NetworkDefaults::logins`), 네 드라이버의 `lib.rs`
- 새로: `crates/drivers/sqlserver/src/sspi.rs`(Windows만), `tests/windows_login.rs`(Windows만)
- 수정: `crates/drivers/sqlserver/{Cargo.toml, src/login.rs, src/handshake.rs, src/packet.rs, src/token.rs}`

**내보내는 것**
- `enum LoginMethod { Password, WindowsAccount }`, `NetworkTarget::login`
- `NetworkDefaults::logins: &'static [LoginMethod]`. SQL Server는 Windows에서만 둘, 나머지는 `Password` 하나
- `sspi::Context::{new(spn), step(server_token) -> token}`

- [ ] **1. 테스트**: 가짜 TDS 서버가 SSPI의 서버 쪽으로 토큰을 확인하면 지금 계정의 이름이 나온다. 로그인 메시지에 사용자와 비밀번호 칸이 비어 있다. 서버가 거절하면 서버의 글이 보인다. 맞지 않는 토큰은 로그인 실패다. PostgreSQL·MySQL 드라이버는 `WindowsAccount`를 연결하기 전에 거절한다
- [ ] **2. 구현**: `LOGIN7`의 `fIntSecurity`와 SSPI 자리, 응답 토큰 `0xED`, SSPI 메시지 `0x11`. SPN은 `MSSQLSvc/{호스트의 전체 이름}:{포트}`
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 명명된 인스턴스 (core, 드라이버)

**파일**
- 새로: `crates/drivers/sqlserver/src/browser.rs`
- 수정: core `connection.rs`(`split_instance`), `driver.rs`(`NetworkDefaults::instances`), 드라이버 `lib.rs`, `handshake.rs`

**내보내는 것**
- `split_instance(host) -> (&str, Option<&str>)`
- `browser::port_of(host, instance) -> Result<u16, ConnectError>`: UDP 1434에 `CLNT_UCAST_INST`(0x04)를 보내고 답(`0x05`, 길이, `이름;값;…`)에서 `tcp`를 읽는다. 1초씩 세 번

- [ ] **1. 테스트**: 답 해석(포트, `tcp`가 없는 인스턴스, 잘린 답, 다른 인스턴스). 가짜 Browser가 알려 준 포트로 실제 SQL Server에 연결된다. 답이 없으면 포트를 적으라고 알린다. 터널에서는 묻지 않고 알린다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 연결 창과 파일 (config, app)

**파일**
- 수정: config `profile.rs`, `file.rs`(형식 8), `dbeaver/plan.rs`, app `connection_dialog.rs`, 연결의 주소를 보이는 곳
- 문서: `README.md`, `mydocs/tech/{architecture,roadmap}.md`

**내보내는 것**
- `NetworkProfile::login`. Windows 계정이면 사용자와 비밀번호를 저장하지 않고 묻지 않는다
- 연결 파일의 `login = "windows"`. 없으면 비밀번호 로그인이다. 이 칸이 있으면 `user`와 `password` 칸은 없어야 한다

- [ ] **1. 테스트**: 인증을 `Windows 계정`으로 바꾸면 사용자와 비밀번호 칸이 꺼지고, 저장한 뒤 연결할 때 비밀번호를 묻지 않는다. 다른 드라이버에는 상자가 없다. 드라이버를 바꾸면 처음 값으로 돌아온다. 호스트에 `\`를 적으면 포트 칸이 꺼진다. 터널과 함께 쓰면 저장할 때 알린다. 옛 형식의 파일을 읽는다. DBeaver의 Windows 인증과 포트 없는 인스턴스를 옮긴다
- [ ] **2. 구현**
- [ ] **3. 화면을 PNG로 뽑아 두 테마로 본다. 실행 파일 크기, 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #181`), 머지
