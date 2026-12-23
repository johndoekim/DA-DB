# Task #122 구현계획서: PostgreSQL 트랜잭션 안의 큰 결과 기다림 없애기

| 항목 | 값 |
|---|---|
| 이슈 | #122 |
| 브랜치 | `task/122-savepoint-read` |
| 마일스톤 | P3 |
| 수행계획서 | [task_122.md](task_122.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자가 Phase 3 이슈를 머지까지 이어서 진행하라고 지시했다 |

**목표:** PostgreSQL 트랜잭션 안에서 되돌려도 잃을 것이 없는 읽기를 취소하면 그 읽기만 멈추고 트랜잭션은 남는다.

## 공통 제약

- 트랜잭션 밖의 실행은 바꾸지 않는다. 보내는 문장도 같다.
- 왕복 수를 늘리지 않는다.
- 모르면 지금 동작(취소하지 않고 받아서 버린다)이다.
- 취소가 아닌 에러는 PostgreSQL 그대로 트랜잭션을 실패로 둔다.

## 검토 시 주의할 점

1. 읽기로 보이지만 무언가를 남기는 문장(`FOR UPDATE`, 사용자 함수, `nextval`). 저장점을 두지 않는다 → 1단계 테스트
2. 사용자가 만든 저장점과 섞인다. `ROLLBACK TO`, `RELEASE`가 사용자가 뜻한 대로 된다 → 2단계 테스트
3. `COMMIT AND CHAIN` 뒤에는 앞 트랜잭션의 저장점이 없다. 없는 저장점을 풀다 새 트랜잭션을 깨지 않는다 → 2단계 테스트
4. 취소한 결과를 놓은 채 바로 `COMMIT`한다. 앞의 쓰기가 커밋된다 → 2단계 테스트(실패 상태가 늦게 닿는 프록시 포함)
5. 되돌리는 도중에 세션이 `next_chunk`를 버린다. 취소를 잃지 않고 되돌리기도 끝난다 → 2단계 테스트
6. 읽기가 0으로 나누기 같은 에러로 실패한다. 트랜잭션은 지금처럼 실패하고 화면에도 바로 그렇게 보인다 → 2단계 테스트

---

## 1단계: core와 앱

**파일**: 생성 `crates/core/src/sql_check/undo.rs`. 수정 `core/src/driver.rs`, 네 드라이버의 `lib.rs`, `app/src/{session,run_guard,main_view,fake_driver}.rs`

**내주는 것**: `dadb_core::is_undoable_read(sql: &str) -> bool`, `Driver::cancel_keeps_transaction(&self, sql: &str) -> bool`

- [x] **1. 판별**: 읽기 문장이고, 행을 잠그지 않고, 여는 괄호 앞의 이름이 모두 아는 내장 함수·타입·키워드면 참. `pg_catalog.`만 스키마로 받는다. `SET_CONFIG`, `PG_CANCEL_BACKEND`, `PG_TERMINATE_BACKEND`는 뺀다
- [x] **2. 단위 테스트**: 참인 문장과 거짓인 문장의 표. 창 함수, `FILTER`, `GROUPING SETS`, `TABLESAMPLE`, 별칭의 열 목록, `COPY`를 넣는다
- [x] **3. 드라이버 능력**: `read_cancel_keeps_transaction()`을 `cancel_keeps_transaction(sql)`로 바꾼다. 이 단계에서 PostgreSQL은 거짓을 돌려준다(저장점이 아직 없다)
- [x] **4. 앱**: `Session`과 `CloseRule`이 드라이버를 들고 문장마다 묻는다. 규칙(`run_guard`)은 바꾸지 않는다
- [x] **5. 확인과 커밋**: core·앱의 시험, 다른 드라이버의 시험, clippy → `Task #122: 1단계 - 문장마다 묻기`

## 2단계: 드라이버의 저장점

**파일**: 생성 `crates/drivers/postgres/src/read_point.rs`. 수정 `connection.rs`, `copy_out.rs`, `ready.rs`, `lib.rs`. 테스트 `tests/read_point.rs`, `tests/transaction.rs`, `tests/cancel.rs`

- [x] **1. 문장 앞에 보낼 것**: 순수 함수 `prelude(begin, point, undoable)`. 저장점 이름은 `dadb_read`다

  | `BEGIN` 필요 | 저장점 열림 | 되돌릴 수 있는 읽기 | 보내는 것 | 그 뒤 저장점 |
  |---|---|---|---|---|
  | 예 | — | 예 | `BEGIN; SAVEPOINT` | 열림 |
  | 예 | — | 아니요 | `BEGIN` | 없음 |
  | 아니요(트랜잭션 안) | 아니요 | 예 | `SAVEPOINT` | 열림 |
  | 아니요(트랜잭션 안) | 예 | 예 | `RELEASE; SAVEPOINT`(최종 검토에서 바꿈. 처음 계획은 앞의 것을 그대로 쓰기) | 열림 |
  | 아니요(트랜잭션 안) | 예 | 아니요 | `RELEASE SAVEPOINT` | 없음 |

  트랜잭션 밖이거나 실패했거나 상태를 알 수 없으면(경계를 잃음) 저장점을 두지 않고, 열린 표시는 지운다
- [x] **2. 이어 보내기**: 앞에 보낼 것과 `prepare`를 함께 보내고 앞의 에러를 먼저 본다. `COPY`는 기다린 뒤 보낸다
- [x] **3. 되돌리기**: `execute`와 `next_chunk`가 취소를 돌려주기 전에 `ROLLBACK TO SAVEPOINT`. 늦은 취소에 걸리면 세 번까지. 놓은 결과는 다음 문장 앞에서, 실패한 까닭을 가리지 않고 되돌린다
- [x] **4. 상태 칸**: 되돌릴 수 있는 읽기가 도는 동안 `ReadyLog`가 실패를 붙잡는다. 읽기가 끝나면 서버가 알린 상태를 그대로 보인다
- [x] **5. 능력**: `PostgresDriver::cancel_keeps_transaction`이 `is_undoable_read`를 돌려준다
- [x] **6. 통합 테스트**: 실행 중과 묶음 사이의 취소, 놓은 결과 뒤의 `COMMIT`, 수동 커밋의 첫 읽기, 사용자의 저장점, `COMMIT AND CHAIN`, `SET TRANSACTION`, `COPY`, 취소가 아닌 에러, 잠그는 읽기. 앞의 쓰기가 남았는지 다른 연결에서 본다
- [x] **7. 확인과 커밋**: 드라이버 시험 전체. 저장점을 끄면 새 시험이 실패하는지 본다 → `Task #122: 2단계 - 저장점으로 되돌리기`

## 3단계: 확인과 문서

- [x] **1. 실제 앱**(자식 세션): 트랜잭션 안에서 큰 결과를 연 채 커밋한다. 기다리지 않고 커밋된다
- [x] **2. 측정**(로컬 PostgreSQL, 바꾸기 전과 번갈아): 트랜잭션 안의 짧은 읽기, 첫 묶음, 10만 행 받기, 취소. 앱의 콜드 스타트와 대기 메모리
- [x] **3. 전체 확인**: fmt, clippy(측정용 빌드 포함), `cargo test --workspace`
- [x] **4. 문서**: `architecture.md`의 PostgreSQL 절과 Driver trait. 단계 보고서, 커밋 `Task #122: 3단계 - 확인과 문서`

## 마무리: 최종 보고서와 PR

- [ ] 최종 검토 → 최종 보고서 → Linux → push와 PR(`closes #122`) → CI → 머지
