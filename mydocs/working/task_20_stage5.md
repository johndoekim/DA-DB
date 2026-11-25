# Task #20 5단계 보고서: 실행 전 확인

| 항목 | 값 |
|---|---|
| 이슈 | #20 |
| 브랜치 | `task/20-safety-guards` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_20.md](../plans/task_20.md) |
| 구현계획서 | [task_20_impl.md](../plans/task_20_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "쭉 진행" 지시(2026-11-25)로 멈추지 않고 진행 |

## 1. 한 일

- **`run_guard.rs`**(새 파일, 순수 함수)
  - `check_run(sql, dialect, access, running) -> RunCheck`
    - 결과: `Go`, `Blocked`(읽기 전용을 푸는 문장), `Ask { running_write, risks }`
    - 읽기 전용 연결은 확인 창을 띄우지 않고 읽기 전용을 푸는 문장만 막는다.
  - `running_write`: 실행 중인 문장이 읽기 문장이 아니면 그 미리 보기
  - `risk_text`: 판정 문구. 대상을 알면 `: {대상}`
  - `statement_preview`: 앞 3줄, 줄마다 120글자, 넘치면 `…`, 제어 문자는 공백
- **`confirm_dialog.rs`**(새 파일)
  - 위험 확인 창 `open_risk_confirm`
    - 첫 줄은 `{이름}에서 실행한다`이고, 운영 연결이면 앞에 `운영` 표시를 붙인다.
    - 판정마다 문구와 문장 미리 보기를 보인다.
    - 버튼은 [취소], [실행]이다.
  - 실행 중인 쓰기 확인 창 `open_running_write_confirm`
    - 본문 다음에 실행 중인 문장의 미리 보기를 보인다.
    - 버튼은 [계속 기다림], [취소하고 실행]이다. 연결을 바꿀 때는 [취소하고 연결]이다.
  - **Enter 처리**: GPUI Kit 대화상자는 Enter를 `on_ok`로 보낸다. 두 창의 `on_ok`는 아무것도 하지 않고 창을 닫지 않는다. 실행·취소는 버튼 클릭에서만 한다. Esc는 닫는다.
- **`MainView`**
  - 에디터의 실행 요청(Ctrl+Enter)은 `request_run`을 거친다.
    - `Go`면 보낸다. `Blocked`면 보내지 않고 상태 줄에 문구를 보인다.
    - `Ask`면 `confirm_then_run`으로 창을 차례로 띄운다. 순서는 실행 중인 쓰기, 그다음 위험한 SQL이다.
    - 마지막 확인에서만 `run`을 부른다. 이전 실행의 취소는 `run`이 새 실행을 보내며 한다.
    - 그래서 둘째 창에서 멈추면 이전 쓰기는 그대로 돈다.
  - `connect_saved`: 실행 중인 쓰기가 있으면 비밀번호를 얻기 전에 묻는다. 확인하면 지금의 연결 흐름(`connect_saved_now`)으로 간다.
  - `confirm_delete`: 연결된 항목이고 실행 중인 쓰기가 있으면 삭제 확인 창에 `실행 중인 쓰기 문장이 취소된다`를 더한다. 창은 하나다.
  - "실행 중"은 결과 패널의 취소 버튼이 보이는 상태(`can_cancel`)이고, 그 SQL은 마지막 실행의 SQL이다.
  - `MainView::run`은 확인 없이 보내는 길로 남겼다. 측정 모드와 테스트가 쓴다.
- **`QueryState::ReadOnlyBlocked`**: 상태 문구는 `읽기 전용 연결이다. 쓰려면 연결 편집에서 읽기 전용을 끈다`이다. `ResultPanel::show_read_only_blocked`
- **삭제 확인 창**: `open_delete_confirm`에 `running_write` 인자를 더했다.
- **세션**: `Session::dialect()`를 화면이 쓰기 시작해 2단계의 임시 lint 예외를 모두 지웠다.
- **가짜 드라이버**
  - 받은 SQL을 `FakeState.executed`에 남긴다.
  - 앞의 `select `를 떼고 처리한다.
  - `update fake sleep where true`는 쓰기 문장으로 분류되는 잠자기다.
  - 첫 단어가 쓰기 단어인 문장은 `Command`를 돌려준다. 읽기 전용 연결이면 서버처럼 `25006`을 돌려준다.
- **연결 패널**: 목록의 읽기 전용 표시를 연결 대상 앞에 둔다(2절).

## 2. 계획과 달라진 점

- **목록의 읽기 전용 표시 위치**
  - 계획(수행계획서 3.7절)은 연결 대상 뒤 ` · 읽기 전용`이었다. 바꾼 뒤에는 앞의 `읽기 전용 · `이다.
  - 이유: 실제 앱에서 패널 폭(240px) 때문에 긴 연결 대상(`postgres@localhost:55440/postgres`)의 끝이 잘려 표시가 보이지 않았다.
  - 테스트(`list_shows_production_and_read_only`)를 먼저 고쳐 실패를 확인한 뒤 고쳤다.
- **위험 확인 창의 처음 포커스**
  - 계획은 [취소]에 두는 것이었다. 실제로는 창(대화상자)에 둔다.
  - GPUI Kit 대화상자는 열릴 때 포커스를 쥐고, 버튼 하나에 포커스를 줄 API가 없다.
  - 계획의 목적은 Enter·Ctrl+Enter로 실행되지 않는 것이다. 이것은 테스트와 실제 앱에서 확인했다.
  - Tab으로 [실행]에 간 뒤 Enter를 누르면 실행된다. 사용자가 일부러 고른 경우다.
- **"창이 떠 있는 동안 Ctrl+Enter 무시"는 따로 코드를 두지 않았다.**
  - 창이 포커스를 쥐고 있어 Ctrl+Enter가 에디터에 닿지 않는다.
  - 처음에는 `has_active_dialog` 검사를 넣었다. 빼도 `enter_and_ctrl_enter_do_not_run_risky_sql`이 통과해 중복이라 뺐다.
  - `on_ok`를 빼면 이 테스트가 실패하므로, Kit의 처리가 바뀌면 이 테스트가 알린다.
- **요소 id**
  - 미리 보기는 `risk-preview` 하나 대신 `("risk-preview", i)`다. 위험한 문장이 여럿이면 줄마다 있다.
  - 운영 표시는 `risk-tag`다.
- **테스트 더함**
  - `preview_shows_only_the_risky_statement`: 여러 문장 가운데 위험한 문장만 미리 보인다.
  - `delete_while_idle_does_not_mention_cancel`
  - `check_run_follows_the_rules`에 한 경우를 더했다. 읽기 전용 연결에서는 실행 중 SQL이 있어도 묻지 않는다.

## 3. 테스트와 확인 결과

**실패 확인** (구현 전)

```
$ cargo test -p dadb-app --no-run
error[E0432]: unresolved imports `super::RiskLine`, `super::RunCheck`, `super::check_run`, `super::risk_text`, `super::statement_preview`
error[E0599]: no variant, associated function, or constant named `ReadOnlyBlocked` found for enum `QueryState` in the current scope
error[E0609]: no field `executed` on type `&FakeState`
error: could not compile `dadb-app` (bin "dadb-app" test) due to 3 previous errors
```

**통과**

```
$ cargo test -p dadb-app
test result: ok. 134 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.05s
```

- 새 테스트 15개
  - `run_guard` 4개: `check_run_follows_the_rules`, `preview_shows_only_the_risky_statement`, `risk_texts`, `statement_preview_limits_lines_and_width`
  - `main_view` 11개
    - `risky_sql_asks_before_running`, `enter_and_ctrl_enter_do_not_run_risky_sql`, `risk_dialog_shows_production_connection`
    - `read_only_connection_runs_risky_sql_without_asking`, `read_only_lifting_is_blocked`
    - `rerun_during_write_asks_first`, `rerun_during_read_does_not_ask`, `declining_second_dialog_keeps_running_write`
    - `switching_connection_during_write_asks_before_password`
    - `delete_during_write_mentions_cancel`, `delete_while_idle_does_not_mention_cancel`
- 기존 테스트 손질: 실행 중에 다시 실행하는 `rerun_cancels_previous_and_shows_new_result`와 `start_sleep`이 `select fake sleep`을 쓴다. 그 밖의 기존 테스트는 고치지 않고 통과했다.

**변이 확인**
- 위험 확인 창의 `on_ok`를 빼면 `enter_and_ctrl_enter_do_not_run_risky_sql`이 실패한다. Kit 기본값이 Enter로 창을 닫는다.
- `has_active_dialog` 검사를 빼도 통과한다. 그래서 코드에서 뺐다(2절).

**실제 앱 확인**
- 조건
  - release 빌드, 로컬 Docker `postgres:18-alpine`, 표 `t`에 3행
  - 임시 설정 폴더에 연결 둘(둘 다 운영, 하나는 읽기 전용)
- 방법: 작업용 UI Automation 스크립트(저장소에 넣지 않음)가 목록 항목을 두 번 눌러 연결한다. 비밀번호를 치고, 에디터에 SQL을 쳐서 Ctrl+Enter를 누른다. 행 수는 컨테이너에서 `psql`로 셌다.
- 결과: 17항목 모두 통과. 캡처는 `target/measure/check20-20261125-102544/`에 있다.

| 확인 | 결과 |
|---|---|
| 목록: 운영 표시, `읽기 전용 · postgres@…`, "안전 장치 없음" 안내 없음 | 통과(첫 회차에서 읽기 전용 표시가 잘리는 것을 보고 2절처럼 고친 뒤 다시 돌렸다) |
| 운영 + 읽기 전용 연결: 상태 줄 `연결됨: 운영 RO · 암호화 안 됨 · 읽기 전용`, 띠 `운영 · 운영 RO · 읽기 전용` | 통과 |
| 읽기 전용 연결의 `delete from t`: 확인 창 없이 보내고 서버가 거절(`오류: cannot execute DELETE in a read-only transaction (SQLSTATE 25006)`), 3행 그대로 | 통과 |
| 운영 + 읽기·쓰기 연결: 상태 줄, 띠 `운영 · 운영 RW · 쓰기 가능` | 통과 |
| `delete from t`: 위험 확인 창(`운영 RW에서 실행한다`, `WHERE 없는 DELETE라 모든 행을 지운다: t`) | 통과 |
| 확인 창에서 Enter, Ctrl+Enter(실제 키 입력): 창이 남고 3행 그대로 | 통과 |
| Esc: 창이 닫히고 보내지 않음(3행) | 통과 |
| `update t set a = a where pg_sleep(3) is null` 실행 중 `select 1`: 실행 중인 쓰기 확인 창 | 통과 |
| [계속 기다림]: 이전 실행이 남고 끝까지 돈다(`완료: 영향받은 행 0`) | 통과 |

- 캡처에서 본 것(이번 범위 밖)
  - 다른 연결로 바꿔도 결과 패널의 상태 줄은 이전 실행의 결과를 그대로 보인다.
    - 예: 읽기 전용 연결의 거절 문구가 읽기·쓰기 연결로 바꾼 뒤에도 남는다.
    - #9부터의 동작이다. 결과 패널을 연결과 함께 비울지는 결과 표 기능(#23)이나 실행 정책(#22)에서 본다.
  - 연결 패널의 상태 줄은 폭 때문에 두 줄로 바뀐다(`연결됨: 운영 RW · 암호화 안` / `됨`). #19부터의 동작이다.

**전체 확인**
- `cargo fmt --all`
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
  - 처음에는 클로저 끝의 `;`(`semicolon_if_nothing_returned`)에 걸렸고, 고쳤다.
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- `cargo test --workspace`(Docker): 모두 통과, 실패 0
  - app 134, config 52, core 35(+1 무시), 드라이버 단위 17, 드라이버 목록 1
  - 통합 테스트: 취소 6, 연결 5, 쿼리 9, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 2

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 한글 입력 확인
  - 편집 대화상자에 체크 상자 두 개가 생겼다. 입력란의 Tab 순서는 그대로다.
  - 대화상자가 길어졌다. `check_ime.ps1`이 입력란을 찾는 데 문제가 없는지 본다.
- 6단계 문서: 아키텍처 "안전 장치" 절에 확인 흐름과 순서, Enter 처리, 한계를 적는다.
- 이 단계의 실제 앱 확인으로 4단계의 표시 확인도 끝났다.
