# Task #122 1단계 보고서: 문장마다 묻기

| 항목 | 값 |
|---|---|
| 이슈 | #122 |
| 브랜치 | `task/122-savepoint-read` |
| 마일스톤 | P3 |
| 수행계획서 | [task_122.md](../plans/task_122.md) |
| 구현계획서 | [task_122_impl.md](../plans/task_122_impl.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 1. 한 일

- **`core`**: 되돌려도 잃을 것이 없는 PostgreSQL 읽기인지 보는 `is_undoable_read`를 넣었다(`sql_check/undo.rs`). 읽기 문장이고, 행을 잠그지 않고, 부르는 함수가 모두 아는 내장 함수일 때만 참이다.
- **드라이버 능력**: `Driver::read_cancel_keeps_transaction()`을 문장을 받는 `Driver::cancel_keeps_transaction(sql)`로 바꿨다.
- **`app`**: 세션과 결과 닫기 규칙이 능력 값을 연결할 때 한 번 받지 않고, 문장마다 드라이버에 묻는다. 규칙(`run_guard.rs`)은 그대로다.

이 단계에서 PostgreSQL 드라이버는 늘 거짓을 돌려준다. 동작은 바뀌지 않고, 저장점은 2단계에서 넣는다.

## 2. 계획과 달라진 점

SQLite에서 하나가 달라졌다. 트랜잭션 안에서 도는 쓰기를 다시 실행으로 취소하려 할 때, 이제 트랜잭션도 잃는다고 함께 알린다. SQLite 엔진은 취소된 쓰기의 트랜잭션 전체를 되돌리므로 이쪽이 맞다. 전에는 능력이 읽기만 두고 한 말이라 쓰기에도 남는다고 답했다.

## 3. 테스트와 확인 결과

| 확인 | 결과 |
|---|---|
| `cargo fmt --all --check` | 통과 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 |
| `core`와 `app`의 시험(Windows) | 1,797 passed, 0 failed, 12 ignored |
| SQLite 드라이버의 시험 전체 | 107 passed, 0 failed, 3 ignored |
| MySQL·MariaDB 트랜잭션 시험(`tests/transaction.rs`, 서버 넷) | 4 passed |
| SQL Server 취소 시험(`tests/cancel.rs`, 2022) | 1 passed, 2 ignored(다른 판은 이미지가 커서 늘 건너뛴다) |

판별 함수의 단위 시험은 참이어야 할 문장 21개와 거짓이어야 할 문장 23개를 본다. 새 드라이버 능력은 네 드라이버의 시험이 확인한다(PostgreSQL은 2단계에서).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- `is_undoable_read`는 괄호 앞의 이름을 본다. 괄호 없이 부르는 함수(`행.함수`), 뷰, 연산자 뒤의 함수가 쓰는 것은 가리지 못한다. 수행계획서에 적은 한계다.
