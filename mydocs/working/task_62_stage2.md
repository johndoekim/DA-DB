# Task #62 2단계 보고서: 연결 여러 개와 탭마다 연결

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

### 1.1 연결 목록(`crates/app/src/live.rs`, 새 파일)

- `LiveKey`: `Saved(ConnectionId)`, `Probe(n)`. 같은 저장 연결은 하나만 연다.
- `LiveConnection`: 키, 이름·표시(`ConnectLabel`, `main_view.rs`에서 옮김), 연결 번호(`generation`), 세션, 트리 모델, 연결 작업, 이벤트 작업, 마지막 실행(`LastRun`, 옮김). 연결 상태 문구는 패널이 든다.
- 순수 함수: `connect_plan(open, tab_uses)`(연결 버튼에 할 일: 다른 탭이 쓰는 열린 연결이면 탭만 붙이고, 아니면 연결을 맺는다), `tab_counts`(연결마다 쓰는 탭 수).

### 1.2 `MainView`

- 세션 하나 대신 연결 목록(`lives`)을 든다. 실행 번호(`runs`)는 모든 연결에 걸쳐 늘기만 한다. 실행 번호가 연결마다 따로 늘면 늦게 온 이벤트가 다른 연결의 탭에 붙을 수 있어서다(구현계획서 "검토 시 주의할 점" 1).
- **실행**: 탭이 쓰는 연결로 확인(읽기 전용, 위험 SQL, 실행 중인 쓰기)하고 보낸다. 같은 연결의 다른 탭이 일하는 중이면 막고, 같은 연결의 열린 결과만 닫는다. 확인 창이 떠 있는 동안 탭의 연결이 바뀌었거나 그 연결을 다시 맺었으면(`generation`) 보내지 않는다.
- **연결 버튼·두 번 누르기**(`connect_saved`): 고른 탭이 그 연결을 쓰게 한다. 다른 탭이 쓰는 열린 연결이면 다시 연결하지 않고 탭만 붙인다. 고른 탭이 이미 쓰는 연결이면 다시 연결한다. 묻는 것: 다시 연결이면 그 연결의 잃는 작업, 탭을 옮기면 그 탭의 실행 중인 쓰기(떠나는 연결은 그대로라 트랜잭션은 묻지 않는다).
- **연결 맺기**(`start_connect`): 그 연결을 쓰는 탭의 결과를 비우고 그 연결의 세션만 버린다. 다른 연결은 그대로다. 연결 결과는 `generation`이 같을 때만 받는다.
- **탭 옮기기**(`attach_tab`): 탭의 결과 패널을 비운다(`ResultPanel::switch_connection`: 이전 연결의 실행에 취소를 보내고 이전 연결 이름으로 알림을 남긴다). 그래서 "탭의 결과 패널이 든 실행은 늘 그 탭의 연결 것"이 지켜진다.
- **끊기**(`confirm_disconnect`, 새 `PanelEvent::Disconnect`): 그 연결의 잃는 작업이 있으면 묻고(`RunningAction::Disconnect`, "취소하고 끊기"·"롤백하고 끊기") 목록에서 뺀다. 그 연결을 쓰던 탭은 연결이 없다. **삭제**도 그 연결만 뺀다.
- **연결 끊김·세션 종료**: 그 연결의 세션만 버리고 행은 남는다(상태 "연결 안 됨"·"연결 실패"). 탭은 계속 그 연결을 가리켜 다시 연결하면 그대로 쓴다.
- **창 닫기**: 모든 연결의 실행 중인 쿼리에 취소를 보내고 기다린다. 잃는 작업은 한 창에서 연결 이름과 함께 묻는다(`open_losing_works_confirm`, 연결이 하나면 지금 창 그대로).
- **고른 탭을 따르는 것**: 운영 띠(고른 탭 연결의 상태), 아래 상태 줄과 다시 연결 안내(패널), 자동완성(탭마다 그 연결의 트리), 미리 보기 `SELECT` 넣기의 문장 경계(고른 탭 연결의 방언, 없으면 트리의 방언).
- **에디터 위 줄 연결 선택 상자**(`tab-connection`): 고른 탭의 연결 이름(없으면 "연결 없음"). 누르면 "연결 없음"과 열린 연결(연결됨, 연결 중)을 고른다. 탭이 실행 중인 쓰기를 들고 있으면 먼저 묻는다.
- 작업 공간이 바뀔 때마다(고른 탭, 탭의 연결) 패널에 고른 탭의 연결과 연결마다의 탭 수를 알린다(`sync_tabs`).
- 측정 모드 연결은 `LiveKey::Probe(0)`이다(여러 개는 4단계).

### 1.3 작업 공간(`SqlWorkspace`, `SqlTab`)

- `SqlTab::connection: Option<LiveKey>`. 작업 공간 파일에 쓰지 않는다.
- 새 탭(새로, 파일 열기의 새 탭, 마지막 탭을 닫으면 남기는 빈 탭)은 고른 탭(닫은 탭)의 연결을 이어받는다. 되살리기가 끝나면 처음 빈 탭의 연결(측정 모드 연결)을 고른 탭이 이어받는다.
- 자동완성 트리를 연결마다 든다(`catalogs`). `set_catalog`, `clear_catalog`(세션을 버림, 탭은 그대로), `set_connection`, `forget_connection`(끊기·삭제, 탭은 연결 없음).

### 1.4 연결 패널(`ConnectionPanel`, `panel_rows`)

- 열린 연결 여러 개(`PanelLive`: 상태, 트리 모델, 펼친 자리, 쓰는 탭 수)를 든다. 연결마다 트리를 그 행 아래에 둔다. 트리 행은 몇 번째 트리인지(`live`)를 든다. 행 키도 연결 키를 든다.
- 행 문구: 연결됨 `● 이름`, 연결 중 `이름 연결 중…`, 쓰는 탭이 있으면 `탭 N`(`conn-tabs`).
- 아래 상태 줄은 고른 탭의 연결(`shown`)이다. 연결이 없으면 "연결 안 됨".
- 끊기 버튼(`conn-disconnect`)과 연결 행 메뉴의 "끊기"(연결, 편집, 삭제, 끊기, 새로고침 순서).
- 두 번 누르기·Enter: 고른 탭이 이미 쓰는 열린 연결이면 다시 연결하지 않는다(지금과 같다). 다른 탭이 쓰는 열린 연결이면 연결을 알려 고른 탭이 그 연결을 쓰게 한다.
- 요소 id: 첫 트리는 지금 이름·번호 그대로이고, 다음 트리부터는 번호 위쪽 자리에 트리 자리를 넣어 겹치지 않게 했다(`element_slot`, `slot_element`).
- `panel_rows`: `LiveTree`(행, 트리, 펼친 자리)의 목록을 받는다. `Spot`(트리 자리와 펼칠 곳). 측정 모드 연결 행은 번호 순서로 맨 앞이다. 연결 중·실패로 트리 모델이 없으면 펼침이 없다.

### 1.5 테스트

- `live.rs`: `connect_plan`, `tab_counts`, `LiveKey::saved`
- `panel_rows.rs`: 기존 테스트를 새 모양으로 고치고, 연결 여러 개의 트리(`each_live_connection_has_its_tree`), 트리 모델이 없는 연결, 측정 모드 연결 순서, 두 번째 트리의 ←·→(`navigation_uses_the_rows_tree`)를 더했다.
- 화면(`main_view/tests/multi.rs`, 새 파일)
  - `each_tab_runs_on_its_connection`: 탭마다 다른 연결로 실행, 연결 행의 탭 수
  - `connections_run_independently`: 한 연결이 실행 중이어도 다른 연결의 탭이 돈다. 실행 번호가 겹치지 않고, 취소한 실행이 다른 탭에 붙지 않는다(검토 주의 1)
  - `disconnect_frees_only_its_tabs`: 끊은 연결의 탭은 실행 중에 머물지 않고 연결이 없어진다. 다른 연결의 탭은 그대로다(검토 주의 2)
  - `disconnect_during_write_asks`: "취소하고 끊기"
  - `production_band_follows_selected_tab`: 운영 연결 탭과 다른 탭을 번갈아 고르면 운영 띠와 상태 줄이 바로 따른다(검토 주의 3)
  - `closing_asks_once_for_all_connections`: 두 연결의 트랜잭션을 연결 이름과 함께 한 창에서 묻는다(검토 주의 4)
  - `selector_switches_tab_connection`: 선택 상자로 연결 바꾸기, "연결 없음"
  - `switching_tab_connection_cancels_its_run`: 실행 중인 쓰기가 있는 탭을 옮기면 묻고, 이전 연결의 실행을 취소하고 알린다. 늦은 이벤트가 새 실행에 붙지 않는다
- `main_view.rs`: `reconnect_in_transaction_asks_then_reconnects`, `connecting_other_keeps_transaction`

## 2. 계획과 달라진 점

- **기존 테스트의 기대를 바꾼 것**(동작이 바뀌어서)
  - `connect_in_transaction_asks_then_switches`: 다른 연결로 연결해도 지금 연결의 트랜잭션은 남아 묻지 않는다. 같은 연결을 다시 연결할 때 묻는 테스트(`reconnect_in_transaction_asks_then_reconnects`)와 묻지 않는 테스트(`connecting_other_keeps_transaction`)로 나눴다.
  - `enter_does_not_confirm_transaction`, `running_write_in_transaction_shows_both_lines`: 같은 연결의 다시 연결(연결 버튼)로 확인 창을 띄운다.
  - `connection_row_menu_has_actions`: 메뉴에 "끊기"가 들어가 새로고침이 다섯째다.
  - `switch::retry_after_failed_connect_keeps_notice`: 열린 `로컬 PG`를 다시 누르면 다시 연결하지 않고 탭만 붙인다(연결 수가 늘지 않는 것을 본다).
- 18-13(연결 요청을 연결마다)은 3단계라, 이 단계에서는 세션을 버릴 때 기다리던 연결 요청을 지금처럼 버린다(`drop_session`의 주석).
- 아키텍처 문서는 계획대로 4단계에서 고친다.

## 3. 테스트와 확인 결과

- `cargo test -p dadb-app multi`: 새 화면 테스트 8개 통과
- `cargo test -p dadb-app`: `test result: ok. 592 passed; 0 failed; 5 ignored`
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과

처음 구현 뒤 기존 테스트 가운데 5개가 실패했고, 모두 위 2절의 "연결을 바꾸면 이전 연결을 버린다"는 옛 동작을 기대한 것이었다. 기대를 새 동작으로 바꿨다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계: 연결 요청(`pending`)을 `LiveConnection`으로 옮기고 `drop_session`에서 버리지 않는다(18-13). 묻는 창(비밀번호, 호스트 키)을 띄울 때 대화상자가 떠 있으면 그 연결을 실패로 둔다(18-14, 29-5).
- 4단계: `Probes::connect`를 여러 개로(`LiveKey::Probe(n)`), 화면 확인, 측정, 아키텍처 문서.
