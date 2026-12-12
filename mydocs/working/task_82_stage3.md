# Task #82 3단계 보고서: 앱 - 서버에서 다시 정렬

| 항목 | 값 |
|---|---|
| 이슈 | #82 |
| 브랜치 | `task/82-result-table-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_82.md](../plans/task_82.md) |
| 구현계획서 | [task_82_impl.md](../plans/task_82_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/app/src/live.rs`
  - `RunOrigin { Editor, ServerSort(ServerSort) }`: 실행한 글이 어디서 왔는지. `ServerSort { base, notice }`는 감싼 원래 문장과 결과에 보일 안내다.
  - `ServerSortRequested { sql, sort }`: 결과 패널이 서버에서 정렬해 달라고 내는 이벤트.
  - `LastRun.origin`. 에디터 글일 때만 서버 에러 위치로 커서를 옮긴다.
- `crates/app/src/result_panel.rs`
  - `sort_base`(감쌀 문장, 방언, 서버에서 정렬해 받은 결과면 그 안내)를 실행마다 정한다. 에디터 실행이면 마지막 문장이고, 서버 정렬 실행이면 원래 문장이다. 그래서 서버에서 정렬한 결과를 다시 정렬해 맡기면 감싼 글을 또 감싸지 않는다.
  - 탭 안내 옆 `서버에서 정렬` 단추(`server-sort`). 보이는 탭이 마지막 결과이고, 받은 행으로 정렬했고, 실행 중(첫 응답 대기, 취소 중, CSV로 이어 받는 중)이 아니고, `server_sort_sql`이 감쌀 수 있다고 할 때만 있다. 감쌀 수 있는지는 결과마다(`rows_generation`) 한 번만 문장을 읽어 판단한다. 표는 스크롤할 때 프레임마다 다시 그리므로 그릴 때마다 문장을 읽지 않는다.
  - 누르면 정렬한 결과 열과 방향으로 `server_sort_sql`을 만들어 `ServerSortRequested`를 낸다. 열은 보이는 열이 아니라 결과 열 번호다(열을 옮겨도 같다).
  - 서버에서 정렬해 받은 결과는 받은 행 정렬이 없는 동안 탭 안내에 `서버에서 정렬했다(id 내림차순)`를 보인다.
  - `ResultPanel::run`이 `origin`을 받는다.
- `crates/app/src/sql_workspace.rs`: `WorkspaceEvent::ServerSort(탭, 요청)`으로 넘긴다.
- `crates/app/src/main_view.rs`
  - `run_server_sort`: 감싼 글 전체를 고른 것으로 `request_run`에 보낸다. 읽기 전용 판정, 다른 탭 실행 중 알림, 실행 중인 쓰기·트랜잭션을 잃는 확인, 위험한 SQL 확인을 에디터 실행과 같게 거친다.
  - `request_run`·`confirm_then_run`·`run_as`가 `RunOrigin`을 넘긴다. `confirm_then_run`은 실행 내용을 묶음 `(글, 범위, 출처)`로 받아 `too_many_arguments` 예외를 지웠다. 공개 `run`은 에디터 출처로 `run_as`를 부른다(측정 모드와 테스트가 쓴다).
  - `move_cursor_to_error`: 에디터 출처가 아니면 커서를 옮기지 않는다.
- `crates/app/src/session.rs`: `SessionHandle`이 연결 방언을 든다(`dialect()`). 결과 패널이 감쌀 글을 만들 때 쓴다.
- 가짜 드라이버(`fake_driver.rs`, `fake_result.rs`): 감싼 `fake rows`를 알아보고 `DESC`면 `id` 내림차순 행을 낸다(`fake_chunk_descending`). `refuse_server_sort`를 켜면 감싼 글을 위치가 있는 문법 에러로 거절한다.
- 테스트 `crates/app/src/main_view/tests/server_sort.rs`(새, 5개)
  - `server_sort_reruns_wrapped_statement`: 정렬하지 않으면 단추가 없다. 정렬하면 단추가 있고, 누르면 감싼 글(`ORDER BY 1 DESC`)이 실행되어 첫 행이 `2500`, 탭 안내가 `서버에서 정렬했다(id 내림차순)`, 단추는 사라지고 에디터 글은 그대로다. 다시 3열로 정렬해 맡기면 원래 문장을 감싼다(`ORDER BY 3 ASC`).
  - `server_sort_uses_result_column_after_move`: `id`를 보이는 2열로 옮겨 정렬해도 `ORDER BY 1`.
  - `server_sort_is_offered_only_for_wrappable_last_result`: `SELECT`로 시작하지 않는 문장, 앞 문장 탭에는 단추가 없다.
  - `read_only_connection_sorts_on_server`: 읽기 전용 연결에서도 된다.
  - `failed_server_sort_keeps_editor_cursor`: 감싼 글이 위치가 있는 에러로 실패해도 커서는 그대로다. 출처 확인을 빼면 커서가 `(0, 0)`으로 옮겨 실패한다(뒤집어 확인함).

## 2. 계획과 달라진 점

- **탭 안내 문구는 `result_panel.rs`에 두었다.** 계획은 `query_state.rs`였다. 단추·안내가 결과 패널 안에서만 쓰여 그 옆에 둔다.
- **이벤트 이름.** 계획의 `ResultPanelEvent::ServerSort`, `WorkspaceEvent::RunSql` 대신 `ServerSortRequested`(결과 패널이 내는 기존 `RunRequested`와 같은 꼴)와 `WorkspaceEvent::ServerSort`다.
- **방언은 `SessionHandle`에서 얻는다.** 결과 패널이 이미 받는 손잡이에 방언을 얹어 `ResultPanel::run`의 인자를 늘리지 않았다.
- **다른 탭 실행 중·트랜잭션 안 열린 결과의 확인은 따로 테스트하지 않았다.** 서버 정렬은 `request_run`을 그대로 거치므로 그 확인들은 기존 테스트(`tabs.rs`의 다른 탭 실행 중, `commit.rs`의 트랜잭션 확인)가 덮는다. 서버 정렬만의 갈림(출처에 따른 커서, 읽기 전용)은 위 테스트가 본다.
- **실행 기록에는 감싼 글이 남는다.** 서버에 보낸 글이 그것이기 때문이다. 계획과 같다.
- 실패를 먼저 확인하지 않았다. 커서 규칙은 뒤집어 실패를 확인했다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-app server_sort: 5 passed; 0 failed
cargo test -p dadb-app -- --test-threads=4: 851 passed; 0 failed; 7 ignored (2단계 846)
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
```

이 단계는 `app` 크레이트만 바꿨다. core·드라이버를 다시 돌리는 Docker 전체 실행은 하지 않았고 7단계 최종 검토에서 돈다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 범위 선택: 서버에서 정렬한 결과도 새 결과라 범위를 푼다(새 결과가 범위를 푸는 규칙과 같다).
- 6단계 실제 앱 확인: PostgreSQL에서 받은 행 정렬 뒤 `서버에서 정렬`을 눌러 화면을 찍는다.
