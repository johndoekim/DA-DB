# Task #29 4단계 보고서: 연결 흐름과 호스트 키 확인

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

- **`tunnel.rs`**(새 파일): 터널을 여는 쪽(`TunnelOpener`, 실제 구현 `SshOpener`), 터널 실패의 화면 문구(수행계획서 3.7절 표), 연결 끊김의 원인을 터널의 까닭으로 바꾸는 `explain_lost`, 상태에 보일 길 `ConnectPath`.
- **`session.rs`, `catalog_session.rs`**: `session::open`이 터널을 먼저 열고, 에디터 연결과 두 번째 로그인을 함께 한다. 둘 다 되어야 연결됨이다. 트리 연결은 자기 길로 간다. 터널이 끊기면 에디터와 트리 모두 터널의 까닭을 원인으로 보인다.
- **`main_view.rs`**: 필요한 비밀값(DB 비밀번호, SSH 비밀번호나 키 암호)을 키체인에서 한 번에 읽고, 없는 것만 한 대화상자에서 묻는다. 처음 보는 SSH 서버면 지문을 보이고, 믿으면 호스트 키를 저장한 뒤 같은 값으로 다시 연결한다. 저장하지 못하면 연결하지 않는다.
- **`host_key_dialog.rs`**(새 파일): 호스트 키 확인 창. Enter로는 믿지 않는다.
- **`connection_dialog.rs`**: 비밀번호 묻기가 비밀값 여럿을 묻는 `SecretPrompt`가 되었다.
- **상태 줄**: `연결됨: 이름 · SSH 터널 · TLS`, 평문이면 `SSH 터널 · DB 구간 암호화 안 됨`.
- **시험용**: `fake_tunnel.rs`(여는 순서와 실패를 정하는 가짜), `main_view/tests/ssh.rs`(화면 흐름 12개). 가짜 드라이버는 길이 터널이면 실제 드라이버처럼 그 터널을 쓴다.

## 2. 계획과 달라진 점

- `TunnelOpener`를 넘기는 자리는 `Storage`다(설정 폴더의 `known_hosts`를 읽으므로 함께 둔다). 측정 모드 연결은 터널을 쓰지 않는다(범위 밖).
- `async-trait`이 app의 일반 의존성이 되었다(전에는 테스트만). 이미 트리에 있고 컴파일할 때만 쓴다.
- 두 번째 로그인이 실패하는 시험(`second_login_failure_is_shown`)과 연결하는 도중 터널이 끊기는 시험(`tunnel_lost_while_connecting_is_reported`)을 더했다.

## 3. 테스트와 확인 결과

구현 전 `cargo check -p dadb-app --all-targets`: `unresolved import crate::tunnel`, `crate::fake_tunnel` 등 38개 오류.

**실행 파일 크기와 콜드 스타트**(수행계획서 위험 6. 기준: 크기 5 MB, 콜드 스타트 1초와 눈에 띄는 증가 없음). `main`(15e7b6a)과 번갈아 쟀다. `pwsh scripts/measure_startup.ps1`, 10회씩 3번.

| 항목 | `main` | 작업 | 차이 |
|---|---|---|---|
| 실행 파일 | 48,048,128 B | 51,903,488 B | +3,855,360 B(+3.9 MB, 8.0%) |
| 콜드 스타트 중앙값 | 178.5, 181, 177 ms | 184, 180.5, 178 ms | 편차 범위 |

두 기준 모두 통과했다.

```
cargo fmt --all -- --check        # 종료 코드 0
cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile

cargo test --workspace --no-fail-fast   # 종료 코드 0, Docker 통합 테스트 포함
45 실행 파일 1017 passed 0 failed 17 ignored
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 5단계에서 편집 대화상자에 SSH 탭을 넣는다. 그전까지는 연결 파일에 직접 쓴 SSH 설정으로만 터널을 쓸 수 있다.
