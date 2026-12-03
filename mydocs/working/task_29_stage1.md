# Task #29 1단계 보고서: `dadb-ssh` 크레이트

| 항목 | 값 |
|---|---|
| 이슈 | #29 |
| 브랜치 | `task/29-ssh-tunnel` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_29.md](../plans/task_29.md) |
| 구현계획서 | [task_29_impl.md](../plans/task_29_impl.md) |
| 작성일 | 2026-12-03 |
| 승인 | 작업지시자 지시 "승인 후 추천대로 쭉 진행"(2026-12-03)에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

- **core `tunnel.rs`**: `SshConfig`·`SshAuth`, `HostKey`, `SshFailure`·`KeyFileProblem`, `Tunnel`과 `TunnelStream` trait. `tokio`(기능 없음)의 `AsyncRead`·`AsyncWrite`만 쓴다.
- **새 크레이트 `dadb-ssh`**(`crates/ssh`)
  - `known_hosts.rs`: 파일 내용을 글로 받아 같은 키, 처음 보는 호스트, 바뀐 키(파일과 줄 번호)를 가린다. 감춘 이름(`|1|…`)을 읽고, 저장된 종류의 키를 서버에 먼저 요구한다.
  - `key_file.rs`: OpenSSH, PEM(PKCS#1, SEC1), PKCS#8, `.ppk`(버전 2·3)를 읽고 실패를 가른다.
  - `login.rs`: 세션 하나의 로그인. 비밀번호는 `none`으로 받는 방식을 먼저 묻고 `password`나 `keyboard-interactive`로 한다. 서버가 여는 채널은 모두 거절한다(`russh` 기본은 받아들인다).
  - `receive.rs`, `stream.rs`: 채널 하나의 스트림. 드라이버 쪽은 메모리 파이프이고 작업 하나가 채널과 옮긴다. 1 MiB까지 쌓고, 멈춘 동안 10초마다 256 KiB를 더 받으며 생존 신호를 보낸다.
  - `link.rs`, `lib.rs`: 세션 둘의 수명. 어느 쪽이든 끊기면 둘 다 닫고 까닭을 남긴다.
- **시험**: 프로세스 안 SSH 서버(`test_server.rs`)로 48개, 실제 OpenSSH 10.0 컨테이너로 8개(5분 멈춤은 `#[ignore]`). 시험용 키는 `crates/ssh/tests/keys/`에 있고 어느 서버에도 등록되어 있지 않다.

## 2. 계획과 달라진 점

1. **보내는 버퍼를 더했다**(`login.rs`의 `buffered`). `russh` 세션은 소켓에 쓰는 동안 읽지 않는다. 상대도 그런 서버(`russh`로 만든 서버)면 큰 데이터를 주고받다 서로 기다린다. 시험 서버로 재현했고(1.9 MB부터 멈춤), 보낼 것을 따로 보내는 버퍼를 두어 풀었다. 보내는 양은 SSH 창이 막으므로 버퍼가 끝없이 커지지 않는다. 대가는 세션마다 작업이 하나 느는 것이다.
2. **직접 의존성에 `bytes`를 더했다.** `russh`가 채널 데이터를 주는 타입이다. `tokio`가 이미 같은 버전을 써서 새 패키지는 아니다.
3. **큰 쓰기 시험은 한 방향씩 한다.** Docker Desktop의 포트 중계가 양방향으로 크게 주고받을 때 가끔 멈춘다. 양 끝이 받을 준비가 되어 있는데 중계가 데이터를 쥐고 있는 것을 바이트 수로 확인했다([기록](../troubleshootings/docker_desktop_relay.md)).
4. 실제 OpenSSH의 짧은 멈춤 시험은 `ClientAliveInterval 5`·`CountMax 3`, 35초로 했다(계획은 15·3, 60초). 더 엄한 설정이고 시험 시간이 짧다. 15·3은 5분 시험으로 확인했다.

## 3. 테스트와 확인 결과

구현 전 `cargo test -p dadb-ssh`: `unresolved imports crate::SshTunnel, crate::open`으로 컴파일 실패.

**합격 기준**(구현계획서 1단계 4)

| 항목 | 기준 | 결과 |
|---|---|---|
| `ClientAliveInterval 15`·`CountMax 3`에서 5분 멈춤 | 끊기지 않고 이어 받는다 | 끊기지 않았고 64 MiB를 더 받았다(release, 302.68초) |
| 멈춘 동안 다른 길의 왕복 | 1초 안 | 가장 느린 왕복 13.7 ms(5초마다 채널 둘을 새로 열어 잼) |
| 받는 작업이 쌓는 양 | 9 MiB 이하 | 5분·30번의 판단을 시험으로 고정했다(`five_paused_minutes_stay_under_nine_mebibytes`) |

```
cargo test -p dadb-ssh --release --test openssh -- --ignored --nocapture
300s 멈춤: 가장 느린 왕복 13.7184ms
test five_minutes_paused ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 302.68s

cargo fmt --all -- --check        # 종료 코드 0
cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile

cargo test --workspace --no-fail-fast   # 종료 코드 0, Docker 통합 테스트 포함
43 실행 파일 958 passed 0 failed 16 ignored
```

전체 테스트를 마친 뒤 `crates/core/src/lib.rs`의 `pub use` 한 줄을 `cargo fmt`로 맞추고 fmt·clippy와 core 테스트를 다시 돌렸다.

**기록**: `Cargo.lock`에 패키지 73개가 늘었다(`dadb-ssh` 포함, 대부분 RustCrypto의 암호 크레이트. 계획은 60여 개로 어림했다). 실행 파일 크기는 app이 이 크레이트를 쓰는 4단계에서 잰다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 드라이버 시험은 `crates/ssh/tests/common/mod.rs`의 OpenSSH 컨테이너를 `#[path]`로 가져다 쓴다. `start_with_hosts`로 DB 컨테이너의 이름과 IP를 알려 준다.
- `Tunnel::lost`의 까닭은 채널이 끝나기 전에 정해진다. 드라이버의 에러를 본 뒤 물으면 된다.
