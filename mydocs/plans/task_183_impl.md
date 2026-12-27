# Task #183 구현계획서: SSH 에이전트와 점프 서버

| 항목 | 값 |
|---|---|
| 이슈 | #183 |
| 브랜치 | `task/183-ssh-agent-jump` |
| 마일스톤 | P4 |
| 수행계획서 | [task_183.md](task_183.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** 에이전트의 키로 SSH 서버에 로그인하고, 점프 서버를 거쳐 SSH 서버에 닿는다.

**구조:** core의 `SshConfig`가 거칠 서버를 순서대로 담는다. `dadb-ssh`는 서버마다 로그인하고, 앞 서버의 포워딩 채널을 다음 서버의 소켓으로 쓴다. 데이터와 제어 세션은 저마다 이 길을 따로 만든다. 연결 파일에는 점프 서버의 주소와 번호를, 비밀값은 그 번호를 이름에 넣은 키체인 항목에 둔다.

## 전체에 적용할 것

- 비밀값과 서명할 데이터를 로그, 오류, `Debug`에 남기지 않는다.
- 시험은 이 PC의 실제 에이전트를 쓰지 않는다. 에이전트의 자리를 넘겨받게 하고, 시험은 자기가 띄운 것만 가리킨다.
- 드라이버와 백업 도구는 바뀌지 않는다. 터널 뒤의 일이다.
- 화면 문구는 두 언어로 쓰고 [문구 지침](../manual/ui_copy.md)을 따른다.

## 빠뜨리기 쉬운 입력

- 처음 보는 호스트 키가 점프 서버와 SSH 서버에 하나씩 있는 때. 차례로 묻고, 묻는 동안 친 비밀값을 다시 묻지 않는다(1단계, 3단계)
- 에이전트의 첫 키는 거절되고 뒤의 키가 통하는 때(1단계)
- 에이전트가 서명을 거절한 때. 다음 키로 넘어간다(1단계)
- 점프 서버를 지우고 새로 더한 때. 새 서버가 옛 비밀값을 받지 않는다(2단계, 3단계)
- 에이전트 방식에는 비밀값이 없다. 비밀번호 방식에서 바꾸면 키체인의 항목을 지운다(2단계)

---

## 1단계: 에이전트와 점프 서버로 로그인하기 (core, ssh)

**파일**
- 수정: `crates/core/src/{tunnel,lib}.rs`
- 새로: `crates/ssh/src/agent.rs`
- 수정: `crates/ssh/src/{lib,login}.rs`, 시험 서버와 시험, `crates/ssh/tests/{openssh.rs, common/mod.rs}`
- `SshConfig`를 만드는 곳(config, app, 드라이버 시험)

**내보내는 것**
- `struct SshServer { host, port, user, auth }`, `struct SshConfig { jumps: Vec<SshServer>, server: SshServer }`
- `SshAuth::Agent`
- `SshFailure::Agent(AgentProblem)`, `SshFailure::AtJump { host, port, failure: Box<SshFailure> }`
- `enum AgentProblem { NotRunning, NoKeys, TooManyKeys { offered: usize }, NoAnswer, Failed(String) }`
- `dadb_ssh::AGENT_TIMEOUT`(60초)

- [ ] **1. 테스트**: 시험용 에이전트(Windows는 이름 있는 파이프, Linux는 유닉스 소켓)의 키로 로그인한다. 거절된 키 다음의 키가 통한다. 서명을 거절한 키를 건너뛴다. 두 번째 로그인은 통한 키를 먼저 내민다. 에이전트가 없거나, 키가 없거나, 답하지 않으면 나눠 알린다. 점프 서버 하나와 둘을 거쳐 두 길이 모두 통하고, 한쪽이 막혀도 다른 쪽이 통한다. 점프 서버의 호스트 키를 확인하고, 그 뒤 서버에는 아직 닿지 않는다. 점프 서버의 실패에는 주소가 있다. 터널을 버리면 모든 서버의 세션이 닫힌다. 점프 서버가 끊기면 이유에 그 주소가 있다. 실제 OpenSSH 서버 둘과 실제 `ssh-agent`로도 확인한다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 연결 파일과 가져오기 (config)

**파일**
- 수정: `ssh.rs`, `profile.rs`, `keychain.rs`, `file.rs`(형식 10), `path.rs`, `dbeaver/{plan,credentials}.rs`, 이들의 테스트

**내보내는 것**
- `struct JumpSlot`(1~5), `MAX_JUMPS`
- `struct SshServerProfile { host, port, user, auth, secret }`, `SshProfile { server: SshServerProfile, jumps: Vec<JumpProfile> }`, `JumpProfile { slot: JumpSlot, server: SshServerProfile }`
- `SshAuthProfile::Agent`, `SshAuthKind::Agent`
- `SecretKind::{JumpPassword(JumpSlot), JumpPassphrase(JumpSlot)}`(항목 이름 `jump-{번호}-password`, `jump-{번호}-passphrase`)
- 연결 파일의 `[[connections.ssh.jumps]]`: `slot`, `host`, `port`, `user`, `auth`, `key_file`, `secret`

- [ ] **1. 테스트**: 저장하고 다시 읽으면 순서와 번호가 같다. 형식 9까지의 파일에 점프 서버나 `auth = "agent"`가 있으면 읽지 않는다. 번호가 겹치거나 1~5 밖이거나 여섯이면 읽지 않는다. 순서를 바꾸면 비밀값은 그대로고, 지우면 그 번호의 항목만 지우고, 새로 더한 서버는 옛 값을 이어받지 않는다. 키 경로의 `~`를 풀고 상대 경로를 거절한다. DBeaver의 에이전트 인증과 점프 서버(수, 켜짐, 이름, 비밀값)를 옮긴다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 화면과 문서 (app)

**파일**
- 새로: `crates/app/src/connection_dialog/{ssh_server,jumps}.rs`
- 수정: `connection_dialog.rs`, `connection_dialog/{ssh,connection_test}.rs`, `tunnel.rs`, `main_view.rs`, `connection_store.rs`, `diagnostics/error_kind.rs`, 시험
- 문서: `README.md`, `mydocs/tech/{architecture,roadmap,tech_stack}.md`

**내보내는 것**
- `SshServerFields`: 주소, 사용자, 인증 방식, 키 파일, 비밀값 칸. SSH 탭과 점프 서버 창이 함께 쓴다
- 점프 서버 목록: 추가, 편집, 삭제, 위로, 아래로

- [ ] **1. 테스트**: 에이전트를 고르면 비밀값 칸이 없고 안내가 있다. 점프 서버를 더하고, 고치고, 순서를 바꾸고, 지운 뒤 저장하면 파일과 키체인이 맞는다. 다섯이면 더 추가할 수 없다. 묻는 창과 연결 테스트가 서버의 주소로 어느 비밀번호인지 알린다. 처음 보는 서버 둘을 차례로 믿으면 연결된다. 실패 갈래마다 안내가 다르다. 연결을 복제하면 점프 서버의 비밀값도 따라간다
- [ ] **2. 구현**
- [ ] **3. 화면을 PNG로 뽑아 두 테마로 본다. 실행 파일 크기, 확인, 단계 보고서, 커밋**

---

## 마무리: 최종 보고서와 PR

- [ ] 전체 확인(Windows, Linux), 최종 보고서, push와 PR(`closes #183`), 머지
