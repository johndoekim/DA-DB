# Task #36 구현계획서: 연결을 바꾸면 결과 패널 비우기

| 항목 | 값 |
|---|---|
| 이슈 | #36 |
| 브랜치 | `task/36-clear-results-on-switch` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_36.md](task_36.md) |
| 작성일 | 2026-12-07 |
| 승인 | 2026-12-07 작업지시자의 "쭉 진행해" 지시로 G2에서 멈추지 않고 진행. 이 세션에서 직접 실행하고, 끝에 새 검토자가 브랜치 전체를 본다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이번 작업은 "쭉 진행" 지시를 받아 PR 생성까지 멈추지 않는다. 판정을 통과하지 못하면 멈춘다.

**목표:** 새 연결을 시작하면(같은 연결로 다시 연결 포함) 결과 패널을 결과 없음 상태로 비운다. 실행 중이던 실행을 끊었으면 알림 줄에 이전 연결 이름과 진행을 남긴다. 연결 끊김, 세션 종료, 삭제는 지금처럼 결과와 에러를 남긴다.

**구성**
- 1단계: 결과 패널과 화면, 헤드리스 테스트
- 2단계: 실제 앱 확인, 쿼리 취소 확인, 문서

## 공통 제약

- Rust stable, edition 2024. **새 의존성 없음.** core와 드라이버는 고치지 않는다(app만 바뀐다).
- 코드 규칙은 CLAUDE.md 8절과 [Rust 스타일](../manual/rust_style.md)을 따른다. 테스트 밖 `unwrap()` 금지, lint 예외는 `#[expect(lint, reason = "...")]`, 상태 `match`에 `_` 갈래를 두지 않는다.
- **인터페이스**

  ```rust
  // crates/app/src/query_state.rs
  /// 연결을 바꾸며 버린 일을 알리는 문구. `previous`는 이전 연결 이름, `state`와 `progress`는 바꾸기 직전의
  /// 실행 상태다. 알릴 것이 없으면 `None`.
  pub fn connection_switched_text(previous: &str, state: &QueryState, progress: Progress) -> Option<String>;

  // crates/app/src/result_panel.rs
  impl ResultPanel {
      /// 새 연결을 시작한다. 이전 연결의 결과를 비우고, 버린 일이 있으면 알림 줄에 남긴다. 세션을 버리기 전에
      /// 부른다(끊는 실행을 알아야 한다). 세션은 화면이 버리면서 취소한다.
      pub fn clear_for_new_connection(&mut self, previous: &str, cx: &mut Context<Self>);
  }
  ```

- **고정값**(`connection_switched_text`)

  | 바꾸기 직전 상태 | 문구 |
  |---|---|
  | 취소 버튼이 보임(`can_cancel`), 문장 하나 | `이전 연결({이름})의 실행을 취소했다` |
  | 같은 상태, 여러 문장의 `n`번째(앞 `k`개 실행됨, `k > 0`) | `이전 연결({이름})의 실행을 문장 {n}/{count}에서 취소했다(앞 {k}개는 실행됨)` |
  | 같은 상태, 여러 문장의 첫 문장 | `이전 연결({이름})의 실행을 문장 1/{count}에서 취소했다` |
  | 이어 받으며 내보내는 중(`Exporting`) | 위 문구 뒤에 ` · CSV 내보내기를 취소했다. 파일은 남기지 않았다` |
  | 파일을 끝내는 중(`ExportFinishing`) | `CSV 내보내기를 취소했다. 파일은 남기지 않았다` |
  | 그 밖(결과 없음, 다 받음, 완료, 실패, 취소됨, 막힘, 닫힘, 내보냄) | 없음 |

  - 내보내기 문구는 지금 상수 `EXPORT_CANCELLED_TEXT`를 그대로 쓴다.
  - 비운 뒤 상태 줄은 지금 `Idle` 문구 `결과 없음. Ctrl+Enter로 실행한다`다.

- **비우는 것**(`clear_for_new_connection`): 이어 받던 내보내기(그만두고 `.part`를 지운다. 다시 실행할 때와 같다), `generation`(올린다), 앞 문장 탭, 넘친 결과 수, 보이는 탭(마지막 결과), 알림, 우클릭 메뉴, 탭 이름, 기다리는 동안 다시 그리기 작업, 마지막 결과의 행과 열(정렬 포함), 실행 상태(`Idle`), 진행(`Progress::ONE`), 시작 시각과 걸린 시간, 세션 핸들. 표는 맨 위로 돌리고 `refresh`한다.
  - 세션 핸들로 취소를 보내지 않는다. 화면이 바로 뒤에 세션을 버리고, 세션이 버려질 때 취소를 보낸다. 두 번 보내지 않는다.
  - `run`과 겹치는 앞부분(내보내기, `generation`, 탭, 알림, 메뉴)은 비공개 함수 하나로 묶어 둘이 함께 쓴다.
- **부르는 곳**: `MainView::start_connect`에서 `disconnect` 바로 앞. 이전 연결 이름은 `connected_label`의 이름이다. `disconnect`의 `detach_session`은 비운 뒤라 할 일이 없다(실행 상태 `Idle`, 내보내기 없음).

## 검토 시 주의할 점

- **에러 문구를 남겨야 하는 길**(1단계): 연결 끊김(`on_session_event`), 세션 종료(`on_session_ended`), 삭제(`delete_saved`), 호스트 키 저장 실패(`trust_and_connect`)는 `start_connect`를 지나지 않으므로 비우지 않는다. 연결 끊김 뒤 다시 연결하면 그때 비운다. 테스트로 둘 다 본다.
- **연결하지 않고 끝난 길**(1단계): 비밀번호 묻기를 취소하거나 잃는 작업 확인에서 돌아가면 `start_connect`에 닿지 않는다. 결과가 그대로인지 테스트로 본다.
- **취소 요청 수**(1단계): 실행 중에 연결을 바꿔도 가짜 드라이버의 `cancels`는 지금과 같아야 한다(세션을 버릴 때 한 번). 비우기가 핸들로 취소를 더 보내지 않는지 본다.
- **늦게 오는 것들**(1단계): 버린 세션의 이벤트는 이벤트 작업을 버려 오지 않고, 와도 실행 상태가 `Idle`이라 버린다. 떠 있던 저장 창은 `generation`으로 내보내지 않는다. 정렬 작업의 늦은 결과는 `set_rows`가 버린다. 받은 행만 쓰는 내보내기는 행 복사본으로 끝까지 쓰고 끝나면 알린다.
- **측정 모드 연결**(2단계): 앱을 띄울 때의 측정 연결도 `start_connect`를 지난다. 결과가 비어 있을 때라 할 일이 없다. 쿼리 취소 확인 스크립트가 그대로 도는지 본다.

---

## 1단계: 결과 패널과 화면

**파일**
- 수정: `crates/app/src/query_state.rs`(`connection_switched_text`와 단위 테스트), `crates/app/src/result_panel.rs`(`clear_for_new_connection`, `run`과 함께 쓰는 비공개 함수), `crates/app/src/main_view.rs`(`start_connect`, 테스트 모듈에 `mod switch;`, 바뀐 기존 테스트)
- 생성: `crates/app/src/main_view/tests/switch.rs`(연결을 바꿀 때의 결과 패널 테스트)

- [ ] **1. 실패하는 테스트 작성**
  - 단위(`query_state.rs`) `connection_switched_texts`: 위 고정값 표의 모든 줄. 이름은 `로컬 PG`. 받는 중(`Streaming { more: true }`), 취소 중, 다 받은 `Streaming { more: false }`(없음), `Cancelled`(없음, 사용자가 이미 취소했다)를 넣는다.
  - 화면(`switch.rs`). 연결은 `connected`로 `로컬 PG`에 붙은 뒤 `save_profile`로 `원격 PG`(키체인 `pw`)를 더해 `double_click(cx, handle, 1)`로 바꾼다.
    - `read_only_rejection_is_cleared_by_switch`(이슈의 예): `add_marked_connection`으로 읽기 전용 연결을 만들어 연결하고 `delete from t`를 실행한다. 상태 줄이 `오류: …`인 것을 본 뒤 읽기·쓰기 연결로 바꾸면 상태 줄은 `결과 없음. Ctrl+Enter로 실행한다`, 알림 줄은 없다.
    - `switch_drops_rows_and_tabs`: `fake rows 10; fake rows 5`를 모두 실행해 탭 둘을 만든 뒤 바꾸면 `tab_labels`가 비고, `row_count`가 0, 탭 줄이 없고, 실행 상태가 `Idle`이다.
    - `failed_connect_also_clears`: `fake rows 10` 뒤 비밀번호가 `wrong`인 연결로 바꾸면 연결 상태는 실패이고 결과는 비어 있다.
    - `reconnecting_same_connection_clears`: `fake rows 10` 뒤 `connect_with`로 같은 연결에 다시 연결하면 비어 있다.
    - `lost_connection_keeps_error_until_next_connect`: `fake lost` 뒤 상태 줄이 `오류: 연결이 끊겼습니다. 다시 연결한다`로 남고, 다시 연결하면 `결과 없음. Ctrl+Enter로 실행한다`다.
    - `cancelled_prompt_keeps_results`: `fake rows 10` 뒤 묻기 연결(`PasswordStorage::Ask`)을 두 번 눌러 비밀번호 창을 띄우고 `conn-prompt-cancel`을 누르면 `row_count`가 10, 실행 상태가 `Done { rows: 10 }`이다.
    - `kept_running_write_keeps_results`: 쓰기 잠자기 중 다른 연결을 눌러 `losing-keep`을 누르면 실행 상태가 `Running`이고 알림 줄이 없다.
    - `switch_mid_script_reports_progress`: `fake update; select fake sleep; fake update`를 모두 실행해 둘째 문장이 실행 중일 때 바꾸면 알림 줄이 `이전 연결(로컬 PG)의 실행을 문장 2/3에서 취소했다(앞 1개는 실행됨)`, 실행 상태 `Idle`, `cancels`는 1이다.
    - `save_dialog_open_during_switch_skips_export`: `fake rows 10` 뒤 저장 창을 띄운 채 바꾸고 경로를 고르면 파일이 없고 알림 줄이 `결과가 바뀌어 CSV로 내보내지 않았다`다.
    - `switch_while_export_finishes_removes_file`: `fake held rows 2000`을 내보내 1,000행을 쓴 뒤 `deliver_end`로 파일을 끝내는 중일 때 바꾸면 파일과 `.part`가 없고 알림 줄이 `CSV 내보내기를 취소했다. 파일은 남기지 않았다`다.
  - 기존 테스트 고치기(`main_view.rs`)
    - `reconnect_while_running_ends_previous_run`: 실행 상태 `Idle`, 알림 줄 `이전 연결(로컬 PG)의 실행을 취소했다`, 취소 버튼 없음, `cancels` 1.
    - `reconnect_during_export_removes_file`: 실행 상태 `Idle`, 알림 줄 `이전 연결(로컬 PG)의 실행을 취소했다 · CSV 내보내기를 취소했다. 파일은 남기지 않았다`, 파일과 `.part` 없음.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app switch` 등. 단위 테스트는 함수가 없어 컴파일 실패, 화면 테스트는 이전 결과가 남아 실패한다.
- [ ] **3. 구현**: 공통 제약의 인터페이스와 "비우는 것", "부르는 곳"대로.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_36_stage1.md`
- [ ] **7. 커밋**: `Task #36: 1단계 - 연결을 바꾸면 결과 패널 비우기`
- [ ] **8. G3**: "쭉 진행" 지시로 멈추지 않는다.

---

## 2단계: 확인, 측정, 문서

**파일**
- 수정: `mydocs/tech/architecture.md`(세션 절의 "세션을 버리면 결과 패널은 취소됨으로 끝낸다"에 연결을 바꿀 때 비우기를 더한다), 문서 목록의 `last_verified`가 바뀌면 `mydocs/README.md`
- 생성: `mydocs/working/task_36_stage2.md`

- [ ] **1. 실제 앱 확인**(release 빌드, 측정 컨테이너, 자식 세션 `capture_app.ps1`): 읽기 전용 연결에서 `delete from t`의 거절 문구를 보고 읽기·쓰기 연결로 바꾼 뒤 상태 줄이 `결과 없음. Ctrl+Enter로 실행한다`인지 캡처로 본다. 실행 중(`select pg_sleep(30)`)에 연결을 바꾼 뒤의 알림 줄도 본다. 연결 파일은 측정용 임시 폴더에 두고, 끝나면 컨테이너를 지운다.
- [ ] **2. 쿼리 취소 확인**: `check_cancel.ps1`을 자식 세션에서 5회. 판정은 [성능 측정](../manual/perf_measurement.md) 1절(다음 프레임에 취소 상태, 1초 안에 서버 쿼리 멈춤, 연결 유지, 5회 모두).
- [ ] **3. 문서**: 아키텍처 세션 절.
- [ ] **4. 전체 확인**: 1단계와 같다.
- [ ] **5. 단계 보고서와 커밋**: `Task #36: 2단계 - 확인, 측정, 문서`
- [ ] **6. G3**: "쭉 진행" 지시로 멈추지 않는다.

---

## 마무리: 최종 검토, 최종 보고서와 PR

- [ ] **1. 최종 검토**: 새 검토자(서브에이전트)가 브랜치 전체를 본다. 반영한 것은 `Task #36: 최종 검토 반영`으로 커밋한다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_36_report.md`
- [ ] **3. 커밋**: `Task #36: 최종 보고서`
- [ ] **4. G4**: "쭉 진행" 지시로 멈추지 않는다.
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #36`으로 끝낸다. 콜드 스타트, 대기 메모리, 스크롤을 재지 않은 이유를 적는다. PR 머리 커밋의 CI 통과를 확인한다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
