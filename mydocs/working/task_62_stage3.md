# Task #62 3단계 보고서: P1 남은 일(연결 요청, 늦은 묻는 창, 결과 메모리 상한)

| 항목 | 값 |
|---|---|
| 이슈 | #62 |
| 브랜치 | `task/62-multiple-connections` |
| 마일스톤 | P2 |
| 수행계획서 | [task_62.md](../plans/task_62.md) |
| 구현계획서 | [task_62_impl.md](../plans/task_62_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 1.1 연결 요청을 연결마다(18-13)

- `MainView::pending`을 `HashMap<LiveKey, Task<()>>`로 바꿨다. 키체인 읽기와 호스트 키 저장을 연결마다 기다린다.
- 같은 연결을 다시 누르면 그 연결의 앞 요청만 버린다. 끊기·삭제는 그 연결의 요청만 버린다(`remove_live`). 세션을 버리는 일(`drop_session`: 다시 연결, 연결 끊김, 세션 종료)은 요청을 버리지 않는다.
- 삭제는 연결 행이 없어도(아직 연결 요청만 있는 연결) 그 연결의 요청을 버린다. 지운 연결로 나중에 연결되지 않는다.

### 1.2 늦은 묻는 창(18-14, 29-5)

- **비밀번호 묻기**(`connect_or_ask`): 키체인 읽기가 끝난 사이 다른 대화상자(연결 편집 등)가 떠 있으면 묻는 창을 띄우지 않는다. 그 연결이 열려 있지 않으면 "연결 실패: 다른 창이 떠 있어 비밀번호를 묻지 못했다. 그 창을 닫고 다시 연결한다"로 두고 요청한 탭이 그 연결을 쓴다(아래 상태 줄에 보인다). 열려 있으면(다시 연결 요청) 세션은 그대로 두고 요청한 탭의 알림 줄에 같은 문구를 남긴다(`request_blocked`).
- **호스트 키 확인**(`on_connected`): 연결 결과(처음 보는 SSH 서버)가 온 사이 다른 대화상자가 떠 있으면 호스트 키 창을 띄우지 않고 "다른 창이 떠 있어 처음 보는 SSH 서버를 믿을지 묻지 못했다. 그 창을 닫고 다시 연결한다"로 실패시킨다. 호스트 키는 저장하지 않는다.

### 1.3 결과 메모리 상한(22-10)

- `crates/app/src/result_budget.rs`(새 파일)
  - `ResultBudget`: 받은 묶음 크기의 합과 한도. 앱에 하나(GPUI 전역 `GlobalBudget`, 처음 부를 때 `RESULT_BUDGET_BYTES` = 1 GiB로 만든다).
  - `BudgetShare`: 결과 하나가 더한 몫. `clear`(결과를 비움)와 `Drop`(탭을 닫아 결과 패널을 버림)이 몫을 뺀다.
- `ResultTableDelegate`
  - 마지막 문장의 결과 표만 `share`를 든다. 앞 문장 탭은 첫 묶음 하나(탭 수 상한까지)라 세지 않는다. CSV로 이어 받는 행은 표에 붙이지 않아 세지 않는다.
  - 묶음을 받으면 `ResultChunk::approx_bytes`(1단계)를 더한다. `set_rows`(새 실행, 연결 바꾸기, 열 정보)가 뺀다.
  - `budget_held()`: 더 받을 행이 있는데 한도에 닿았다. 그동안 `has_more`가 거짓이라 표가 `load_more`를 부르지 않고, `request_more`도 요청하지 않는다. 상태 줄에 "결과 메모리 한도(1 GiB)에 닿아 더 받지 않는다. 다른 결과를 닫거나 다시 실행하면 이어 받는다"를 붙인다. 한도 아래로 내려가면 다음에 그릴 때 이어 받는다.

### 1.4 테스트

- `result_budget.rs`: `shares_add_up_and_release_on_clear_and_drop`
- 화면(`main_view/tests/multi.rs`)
  - `pending_request_survives_other_disconnect`(18-13): io 스레드를 붙잡아 `원격 PG`의 키체인 읽기를 기다리게 하고 `로컬 PG`를 끊은 뒤 놓으면 `원격 PG`가 연결된다. `drop_session`에 옛 동작(요청 모두 버리기)을 넣으면 실패하는 것을 확인했다.
  - `late_prompt_does_not_open_over_another_dialog`(18-14): 키체인 읽기를 붙잡은 사이 새 연결 대화상자를 열면, 읽기가 끝나도 묻는 창이 뜨지 않고 연결 실패 문구가 보인다. 대화상자는 그대로다.
  - `result_budget_holds_back_next_chunk`(22-10): 한도 1바이트로 첫 묶음만 받고 더 받지 않으며 상태 줄에 알린다. 한도를 풀면 이어 받는다. 다시 실행하면 앞 결과의 몫이 빠지고, 탭을 닫으면 그 탭의 몫이 빠진다.
- 화면(`main_view/tests/ssh.rs`): `host_key_is_not_asked_over_another_dialog`(29-5)

## 2. 계획과 달라진 점

- **기존 테스트의 기대를 바꾼 것**(18-13로 동작이 바뀌어서)
  - `later_connect_request_wins`: 키체인 읽기를 기다리는 A와 B를 잇달아 누르면 둘 다 연결된다. 고른 탭은 나중에 누른 B를 쓴다(읽기는 누른 차례로 끝난다). 연결 수는 4(연결마다 에디터·트리)다.
  - `prompt_request_drops_pending_keychain_read` → `prompt_request_keeps_other_pending_request`: B의 비밀번호를 묻는 동안 A의 읽기가 끝나면 A는 제 연결로 맺어진다. 답하면 고른 탭은 B를 쓴다. 옛 테스트가 막던 "상태 표시와 실제 세션이 어긋남"은 연결이 따로라 생기지 않는다.
- **결과 메모리 상한의 표시**: 계획은 "알린다"였다. 처음에는 요청을 거절한 표시(플래그)를 두었는데, 표가 `has_more`가 참인 동안 그릴 때마다 `load_more`를 다시 불러 바쁜 반복이 생겼다(테스트가 세션의 5분 유휴 닫기까지 멈춰 찾았다). `has_more`에서 막고 상태는 그때그때 계산하도록 바꿨다.

## 3. 테스트와 확인 결과

- `cargo test -p dadb-app multi::`: 11개 통과
- `cargo test -p dadb-app`: `test result: ok. 597 passed; 0 failed; 5 ignored`
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계: 측정 모드 연결 여러 개, 화면 확인(자식 세션), 측정(대기 메모리 연결 1·3·5, 콜드 스타트, 연결 100개 시드), 아키텍처·성능 측정 문서.
- 10만 행 스크롤 측정(`FetchMode::All`)은 10만 행이 1 GiB보다 훨씬 작아(대략 100 MB 안팎) 한도에 닿지 않는다.
