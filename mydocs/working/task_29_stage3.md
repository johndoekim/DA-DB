# Task #29 3단계 보고서: 연결 파일과 키체인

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

- **`ssh.rs`**(새 파일): `SshProfile`, `SshAuthProfile`, `SshAuthKind`, 편집 입력값 `SshInput`과 검증.
- **`profile.rs`**: `NetworkProfile`에 `ssh`, `FieldError`의 SSH 갈래 여섯 개와 `is_ssh`(화면이 열 탭), `ssh_config`, 종류마다 키체인에 할 일을 정하는 `secret_changes`.
- **`file.rs`**: 형식 5. 네트워크 항목에 `[connections.ssh]` 표. 형식 4 이하에 `ssh`가 있거나 파일 항목에 있거나 소켓 경로와 함께 쓰면 읽지 않는다. `secret`에 비밀값을 직접 써도 오류 문구에 나오지 않는다.
- **`keychain.rs`**: 비밀값의 종류 `SecretKind`(DB 비밀번호, SSH 비밀번호, SSH 키 암호)로 읽고 쓰고 지운다. DB 비밀번호의 항목 이름은 그대로다.
- **`known_hosts.rs`**(새 파일): 앱의 파일과 `~/.ssh/known_hosts`를 읽고, 믿은 키를 앱의 파일에 한 줄 더한다. 앱의 파일을 읽지 못하면 실패다(저장된 키를 모르는 채로 묻지 않는다).
- **core `Route::Unopened`**: 터널을 쓰는 프로필의 연결 설정은 이 길로 시작한다. 터널을 열어 길을 바꾸지 않으면 드라이버가 연결하지 않는다.
- **app**: 연결을 지우면 세 종류의 항목을 모두 지운다. 측정 예시 파일을 형식 5로 올렸다.

## 2. 계획과 달라진 점

1. **`dadb-ssh`의 소켓을 받는 방향도 늘 비우게 했다**(1단계 코드 수정, `login.rs`의 `buffered`). 2단계까지 통과하던 `paused_channel_survives_server_keepalive`가 이 단계의 전체 시험에서 한 번 실패했다.
   - **까닭**: 앱은 생존 신호를 제때 보냈는데, 받는 방향이 막히자 Docker Desktop의 포트 중계가 보내는 방향까지 붙잡아 `sshd`가 시간 초과로 끊었다. 컨테이너의 `tcpdump`와 중계 앞 프록시의 기록으로 확인했다([기록](../troubleshootings/docker_desktop_relay.md) 2절).
   - **고침**: 소켓에서 받는 작업을 따로 두어 막히지 않게 했다. 양은 SSH 창(2 MiB)이 막는다. 같은 시험 30번이 모두 통과했다(고치기 전에는 16번 중 2번, 프록시를 끼우면 5번 중 4번 실패).
   - **대가**: 멈춘 결과 하나의 메모리 상한이 약 12 MiB에서 약 14 MiB로 는다(계산값). 전에는 같은 양이 OS 소켓 버퍼에 있었다.
2. `Route::Unopened`는 구현계획서에 없던 갈래다. "터널이 있는 연결은 터널 없이 연결하지 않는다"는 공통 제약을 타입으로 지킨다.

## 3. 테스트와 확인 결과

구현 전 `cargo test -p dadb-config`: `unresolved import crate::ssh` 등 80개 오류로 컴파일 실패.

5분 멈춤 시험을 고친 코드로 다시 돌렸다(release).

```
cargo test -p dadb-ssh --release --test openssh -- --ignored --nocapture
5분 멈춤: 그동안 가장 느린 왕복 6.7647ms
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 302.64s
```

```
cargo fmt --all -- --check        # 종료 코드 0
cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile

cargo test --workspace --no-fail-fast   # 종료 코드 0, Docker 통합 테스트 포함
45 실행 파일 997 passed 0 failed 17 ignored
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- app은 `Route::Unopened`를 터널의 길로 바꾼 뒤 드라이버에 넘긴다.
- 편집 대화상자는 아직 SSH 칸이 없어, 손으로 쓴 SSH 연결을 편집해 저장하면 SSH 설정이 빠진다. 5단계에서 칸을 넣는다.
