# Task #71 2단계 보고서: 드라이버와 세션

| 항목 | 값 |
|---|---|
| 이슈 | #71 |
| 브랜치 | `task/71-cell-edit-save` |
| 마일스톤 | P2 |
| 수행계획서 | [task_71.md](../plans/task_71.md) |
| 구현계획서 | [task_71_impl.md](../plans/task_71_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### MySQL `crates/drivers/mysql/src/capabilities.rs`

- `CLIENT_FOUND_ROWS`를 요청한다. 서버가 `UPDATE`의 영향받은 행을 맞은 행 수로 센다. 같은 값으로 고친 행도 1이라, 저장이 "키가 가리킨 행이 있었다"를 다른 DB와 같은 뜻으로 확인한다. 모듈 문서에 `INSERT … ON DUPLICATE KEY UPDATE`가 바꾼 것 없이 끝나면 1이 된다고 적었다.
- `tests/edit.rs`의 주석(같은 값은 세지 않는다)을 고쳤다.

### 세션 저장 `crates/app/src/session.rs`

- 명령 `Command::Save { run, statements }`, `SessionHandle::save(run, statements)`, 이벤트 `SessionEvent::Saved { run, result: Result<SaveOutcome, Box<SaveError>> }`.
- `SaveOutcome`: `Committed`(자동 커밋), `InTransaction`(수동 커밋이거나 이미 열린 트랜잭션).
- `SaveError { failure, undo }`
  - `SaveFailure`: `TransactionFailed`, `Cancelled`, `Wrap`, `Statement { index, error }`, `RowsAffected { index, rows }`, `Commit`, `CommitRolledBack`
  - `Undo`: `Nothing`, `RolledBack`, `ToSavepoint`, `WholeTransaction`, `Failed`
- 순수 함수 `save_wrap(상태, 커밋 방식)`: 트랜잭션 밖이면 `BEGIN`(자동 커밋이면 끝에 `COMMIT`, 수동이면 열어 둔다), 트랜잭션 안이면 `SAVEPOINT dadb_edit`(끝에 `RELEASE SAVEPOINT dadb_edit`), 실패한 트랜잭션이면 거절.
- `save`: 감싸기, 문장들, 커밋을 차례로 보낸다. 문장마다 영향받은 행이 `Some(1)`이어야 한다. 감싸기·문장·커밋은 `CancelGate::begin`(취소를 받는다)으로 보내므로 커밋 앞에서 취소를 한 번 더 본다.
- `undo_save`
  - 되돌리기(`ROLLBACK`, `ROLLBACK TO SAVEPOINT`, `RELEASE SAVEPOINT`)는 `begin_command`로 보낸다. 취소한 저장도 되돌려야 하기 때문이다(계획 검토에서 막는 문제로 찾은 것).
  - 보내기 전에 트랜잭션 상태를 다시 읽는다. 이미 트랜잭션이 없으면 보내지 않는다.
  - `ROLLBACK TO`가 실패하면(교착 상태로 저장점이 없어진 경우) 상태가 트랜잭션 안일 때 `ROLLBACK`을 보내고 `WholeTransaction`으로 알린다. 반쯤 저장한 트랜잭션이 나중에 커밋되지 않게 하려는 것이다.
- 열린 결과가 있으면 다른 명령처럼 닫기 규칙대로 닫은 뒤 저장한다(`execute`·`close_open`의 다음 명령에 `Save`를 더했다). 받아서 버리는 동안 줄 선 저장도 사용자의 취소에 바로 `Saved(Cancelled)`로 끝난다.
- 결과 패널과 실행 기록의 이벤트 `match`에 `Saved`를 더했다(지금은 하는 일 없음, 4단계에서 처리한다).

### 저장 알림 글 `crates/app/src/query_state.rs`

- `save_text(result, count)`: 성공은 건수와 트랜잭션에 남는지, 실패는 까닭과 되돌린 결과를 함께 말한다.

### 트리 연결 `crates/app/src/catalog_session.rs`, `crates/app/src/catalog_tree.rs`

- `LoadTarget::EditTarget { statement, columns, dialect }` → `Loaded::EditTarget(Result<EditTarget, NotEditable>)`.
- `fetch_edit_target`: core `edit` 모듈의 차례(출처 이름, `edit_relation`, 테이블 열, 제약, `row_keys`, `edit_target`). 방언은 요청에 든다(연결에는 방언을 읽는 길이 없다).
- 트리는 이 응답을 노드에 쓰지 않는다.

### 가짜 드라이버 `crates/app/src/fake_driver.rs`, `crates/app/src/fake_result.rs`

- 저장점 문장: `savepoint`·`release`는 트랜잭션 밖이면 25P01, 실패한 트랜잭션이면 25P02다. `rollback to`는 실패한 트랜잭션도 트랜잭션 안으로 되돌린다.
- `FakeState.write_results`(쓰기 문장마다 꺼내 쓸 `FakeWrite::Rows`·`Fail`·`Wait`·`Held`), `fail_commit`(커밋이 23503으로 실패하고 트랜잭션이 롤백된다), `fail_savepoint_rollback`(3B001), `fake_server_error`.
- `select * from fake_items …` 결과 열에 출처 `public.fake_items.<열>`을 둔다(`fake_item_columns`). `FakeCatalog::add_fake_items`가 그 열과 기본 키 `id`를 넣는다.

### 드라이버 통합 테스트 `crates/drivers/{postgres,mysql,sqlite}/tests/edit.rs`

- `save_wrappers_run_in_each_mode`: 세션이 보내는 감싸기 문장이 실제 DB에서 모드마다 돌고, 트랜잭션 상태와 다시 읽은 값이 맞다.
- MySQL `same_value_update_counts_matched_row`: 같은 값 `UPDATE`는 1, 없는 행은 0.

## 2. 계획과 달라진 점

- **저장 알림 글을 앞당김**: 구현계획서는 알림 글을 4단계에 두었다. 실패 까닭과 되돌린 결과의 모든 경우를 글로 확인하는 단위 테스트가 2단계의 타입을 빠짐없이 읽게 되어 2단계에 두었다.
- **에러를 `Box`로 감쌈**: `SaveError`가 에러 둘을 들어 168바이트라 clippy `result_large_err`에 걸렸다. `Result<SaveOutcome, Box<SaveError>>`로 둔다.
- **`FakeWrite::Held`와 `fake_savepoints_follow_postgres` 추가**: 커밋 앞에서 취소를 다시 보는지 확인하려면 마지막 문장이 끝나기 전에 취소가 서버에 닿아야 한다. 취소에 깨지 않고 테스트가 풀 때 끝나는 쓰기 결과를 더했다.
- **줄 선 저장에 `Queued`를 보내지 않음**: `Queued`는 화면이 지금 실행의 상태 줄에 쓰는 이벤트다. 저장은 지금 실행이 아니라서 보내지 않는다.
- 4단계까지 화면이 쓰지 않는 항목에는 `#[cfg_attr(not(test), expect(dead_code, reason = "…"))]`를 붙였다. 3·4단계에서 뺀다.

## 3. 테스트와 확인 결과

### 새 테스트

- 세션 `session::tests::save`(13개, 가짜 드라이버)
  - `save_wrap_follows_status_and_mode`(순수 함수)
  - `save_in_auto_commit_wraps_in_transaction`, `save_rolls_back_when_rows_affected_is_not_one`(0행·2행·모름), `save_rolls_back_on_server_error`
  - `save_in_manual_commit_leaves_transaction_open`, `save_in_open_transaction_uses_savepoint`, `save_refused_in_failed_transaction`, `save_closes_open_result_first`
  - `cancel_during_save_rolls_back`, `cancel_after_statements_rolls_back_before_commit`, `cancel_queued_save_while_draining`
  - `failed_save_skips_rollback_when_transaction_is_gone`, `failed_rollback_to_savepoint_reports_whole_rollback`
- 트리 연결 `catalog_session::tests::edit_target_load_runs_origin_key_steps`
- 알림 글 `query_state::tests::save_texts`
- 가짜 드라이버 `fake_driver::tests::fake_savepoints_follow_postgres`
- MySQL `capabilities::tests::found_rows_is_requested`
- 드라이버 통합 테스트(Docker): `save_wrappers_run_in_each_mode`(PostgreSQL, SQLite, MySQL·MariaDB 각 두 버전), MySQL·MariaDB `same_value_update_counts_matched_row`

### 실행 결과

| 확인 | 결과 |
|---|---|
| `cargo fmt --all` | 바뀐 것 없음 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 |
| 측정용 빌드 clippy(`--features frame-probe`) | 통과 |
| `cargo test -p dadb-driver-sqlite --test edit` | 7개 통과 |
| `cargo test -p dadb-driver-postgres --test edit` | 7개 통과 |
| `cargo test -p dadb-driver-mysql --test edit` | 4개 통과(MySQL 최신·이전, MariaDB 최신·이전) |
| `cargo test -p dadb-driver-mysql capabilities` | 4개 통과 |
| `cargo test --workspace -- --test-threads=4`(Docker 켬) | 58개 묶음, 1,904개 통과, 실패 0, 무시 21(측정용) |

### 변이 확인

테스트가 동작을 붙잡는지 보려고 코드를 하나씩 일부러 틀리게 바꿔 돌렸다. 모두 실패했고, 파일은 매번 원래대로 돌렸다(`cmp`로 확인).

| 바꾼 것 | 실패한 테스트 |
|---|---|
| M1 되돌리기(`ROLLBACK`)도 취소를 받게 함 | `cancel_during_save_rolls_back`, `cancel_after_statements_rolls_back_before_commit` |
| M2 커밋 앞에서 취소를 보지 않음 | `cancel_after_statements_rolls_back_before_commit` |
| M3 실패한 뒤 트랜잭션 상태를 다시 읽지 않음 | `failed_save_skips_rollback_when_transaction_is_gone` |
| M4 `ROLLBACK TO` 실패 뒤 `ROLLBACK`을 보내지 않음 | `failed_rollback_to_savepoint_reports_whole_rollback` |
| M5 줄 선 저장을 취소하지 않음 | `cancel_queued_save_while_draining` |
| M6 수동 커밋에서도 커밋함 | `save_wrap_follows_status_and_mode`, `save_in_manual_commit_leaves_transaction_open` |
| M7 영향받은 행 수를 보지 않음 | `save_rolls_back_when_rows_affected_is_not_one` |
| M8 `without_rows`가 뒤 번호를 당기지 않음 | `row_view_without_removed_rows` |
| M9 판별에서 키를 찾지 않음 | `edit_target_load_runs_origin_key_steps` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계는 `LoadTarget::EditTarget`을 그 연결의 트리 연결에 보내고, `Loaded::EditTarget`을 결과 패널에 넘긴다. 방언은 `CatalogModel::dialect()`를 넣는다.
- 4단계는 `SessionHandle::save`로 보내고 `Saved`를 그 결과 패널에 넘긴다. 알림은 `save_text`를 쓴다. 저장 중에는 그 연결이 바쁘다(다른 탭의 실행·취소가 `cancelled_upto`를 올려 저장을 끊지 않게).
- `dead_code` 예외(세션 `Saved`·`Save`·`save`·`SaveError`·`SaveFailure`·`Undo`, 트리 `EditTarget` 둘, `save_text`)를 쓰는 단계에서 뺀다.
