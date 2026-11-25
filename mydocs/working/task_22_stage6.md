# Task #22 6단계 보고서: 창을 닫을 때

| 항목 | 값 |
|---|---|
| 이슈 | #22 |
| 브랜치 | `task/22-run-result-policy` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_22.md](../plans/task_22.md) |
| 구현계획서 | [task_22_impl.md](../plans/task_22_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G3, "응 진행해") |

## 1. 한 일

- **창 닫기 훅**(`MainView::new`에서 `window.on_window_should_close`): `MainView::should_close`
  - 닫는 중이면 `false`
  - 취소 버튼이 보이는 실행이 없으면 `true`(바로 닫는다)
  - 실행 중인 쓰기가 있으면 #20의 실행 중인 쓰기 확인 창(`RunningAction::Close`, 버튼 `취소하고 닫기`)을 띄우고 `false`. 확인하면 `begin_close`. 아니요면 창이 남는다.
  - 그 밖(읽기 실행 중)은 `begin_close` 뒤 `false`
- **`begin_close`**: 닫는 중으로 두고 상태 줄을 `취소를 보내는 중…`으로 바꾼다(`ResultPanel::show_closing`). `SessionHandle::cancel_and_wait(run, CLOSE_WAIT)`을 기다린 뒤 `window.remove_window()`로 닫는다. 그사이 실행이 끝났으면 바로 닫는다.
- **앱 종료 훅**(`MainView::new`에서 `cx.on_app_quit`): 창 닫기가 아닌 길로 앱이 끝날 때 실행 중이면 같은 취소를 기다린다. GPUI가 200 ms에서 끊는다. 이미 닫는 중이면 하지 않는다.
- **세션**: `SessionHandle::cancel_and_wait(run, limit)`. 취소를 보내고 tokio에서 `CancelGate::wait_idle(limit)`(나가 있는 취소가 0이 되거나 `limit`이 지날 때까지)을 기다리는 future를 돌려준다.
- **상수**: `query_state::CLOSE_WAIT`(1초)

## 2. 계획과 달라진 점

- **훅을 `main.rs`가 아니라 `MainView::new`에서 건다.** 테스트가 여는 창에도 같은 훅이 걸려, GPUI 테스트 도구의 `VisualTestContext::simulate_close`(등록된 닫기 훅을 그대로 부른다)로 확인할 수 있다. 실제 앱 동작은 같고 `main.rs`는 바뀌지 않았다.
- **`cancel_and_wait`의 반환 타입에 `use<>`를 붙였다.** Rust 2024에서는 `impl Future`가 `&self`의 수명까지 잡아, 세션 핸들을 임시로 꺼내 쓰는 자리에서 컴파일되지 않는다. 반환한 future는 아무 것도 빌리지 않는다.
- **`closing_during_read_cancels_and_closes`에 걸린 시간 확인을 더했다.** 창이 닫히면 세션이 버려지며 취소를 또 보내므로, 취소 횟수만으로는 "취소가 닿기를 기다렸는지"를 알 수 없다(변이 확인에서 찾음). 취소가 닿는 데 300 ms 걸리게 하고, 닫히기까지 250 ms 이상 걸렸는지 본다.

## 3. 테스트와 확인 결과

**Windows 확인**(구현계획서 6단계 1번, 코드 전에): `main.rs`의 창 만드는 곳에 임시 코드를 넣었다. 닫기 훅이 처음에 `false`를 돌려주고 0.5초 뒤 `remove_window()`를 부르며, 각 지점을 임시 파일에 남긴다. debug 빌드를 띄우고 PowerShell `CloseMainWindow()`(WM_CLOSE)를 보냈다.

```
close_sent=True exited=True after_ms=626
open
should_close
remove_window
app_quit
```

닫기를 멈췄다가 코드로 닫을 수 있고, 마지막 창이 닫히면 앱 종료 훅까지 불리고 프로세스가 끝난다. 임시 코드는 버렸다. 구현 뒤 같은 방법으로 실행 중이 아닐 때 닫으면 121 ms에 끝났다(`close_sent=True exited=True after_ms=121`). 쿼리 실행 중에 닫는 실제 앱 확인은 구현계획서대로 7단계에서 테스트 컨테이너로 한다.

**새 테스트**(`main_view.rs`): `closing_while_idle_closes_at_once`, `closing_during_write_asks_first`, `confirming_close_cancels_then_closes`, `closing_during_read_cancels_and_closes`, `close_wait_is_capped`(취소가 닿지 않으면 1초 뒤 닫힘, 0.9~2초)

**RED 확인**: 테스트를 먼저 쓰고 돌렸다. 훅이 없어 5개 모두 동작으로 실패했다(`simulate_close`가 `false`, 창이 닫히지 않음).

```
test main_view::tests::closing_while_idle_closes_at_once ... FAILED
test main_view::tests::closing_during_read_cancels_and_closes ... FAILED
test main_view::tests::close_wait_is_capped ... FAILED
test main_view::tests::closing_during_write_asks_first ... FAILED
test main_view::tests::confirming_close_cancels_then_closes ... FAILED
test result: FAILED. 181 passed; 5 failed; 1 ignored; 0 measured; 0 filtered out; finished in 6.61s
```

**변이 확인**: `begin_close`가 취소를 기다리지 않고 바로 닫게 바꿨다. 되돌린 뒤 모두 통과한다.

```
test main_view::tests::close_wait_is_capped ... FAILED
test main_view::tests::closing_during_read_cancels_and_closes ... FAILED
test result: FAILED. 4 passed; 2 failed; 0 ignored; 0 measured; 181 filtered out; finished in 0.46s
```

기존 `closing_window_cancels_running_query`(훅을 거치지 않고 `remove_window()`를 바로 부른다)도 그대로 통과한다. 세션을 버릴 때 취소를 보내는 길은 남아 있다.

**흔들림 확인**: `cargo test -p dadb-app`를 3번 돌려 모두 186개 통과했다.

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings                        → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace                                                       → 모두 통과, 실패 0
  app 186(+1 무시), config 52, core 60(+1 무시), 드라이버 단위 33, 드라이버 목록 1
  드라이버 통합: 취소 8, 연결 7, 쿼리 15, 읽기 전용 4, 스트리밍 6(+2 무시), TLS 16, 타입 7
cargo test -p dadb-app --features frame-probe                                → 211 통과(+1 무시)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 7단계 실제 앱 확인: `SELECT pg_sleep(60)` 실행 중 창을 닫고 서버 백엔드가 1초 안에 `active`를 벗어나는지 5회 본다. 쓰기 실행 중에는 확인 창이 뜨는지도 본다.
- 7단계 아키텍처 문서: "창을 닫을 때의 취소는 보내기만 하고 기다리지 않는다"를 이번 동작으로 고친다. 판정 문서 3절 "확인하지 못한 것"의 창 닫기 취소에 결과를 덧붙인다.
