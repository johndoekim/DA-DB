# Task #117 1·2단계 보고서: 바꿔 쓰는 층과 드라이버에 넣기

| 항목 | 값 |
|---|---|
| 이슈 | #117 |
| 브랜치 | `task/117-pgbouncer-run` |
| 마일스톤 | P3 |
| 수행계획서 | [task_117.md](../plans/task_117.md) |
| 구현계획서 | [task_117_impl.md](../plans/task_117_impl.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 1. 한 일

- **`unnamed.rs`**(새 모듈): 나가는 이름 있는 준비 문장을 이름 없는 문장으로 바꾸고, 실행 앞에 준비를 다시 끼우고, 그 응답을 뺀다. 메시지를 바꾸는 상태 기계(`Renamer`)는 I/O가 없고, 스트림(`Unnamed`)이 감싼다.
- **`lib.rs`, `tls.rs`**: 관찰기 아래에 이 층을 둔다. 평문 소켓과 복호화된 TLS 스트림 두 곳이다.
- **`connection.rs`**: 실행을 `run`으로 뺐다. 준비한 뒤 결과 열이 바뀌었으면 에러로 끝낸다.
- **`tests/pgbouncer.rs`**: 준비 문장을 따라가지 않는 설정에서 에디터가 하는 일을 본다.

## 2. 계획과 달라진 점

없음

## 3. 테스트와 확인 결과

**PostgreSQL 드라이버의 시험 전체**(단위와 통합): 242 passed, 0 failed, 6 ignored. 연결, TLS, 터널, 취소, 트랜잭션, 묶음 받기 시험이 모두 새 층을 지난다.

**새 통합 시험**(PgBouncer `max_prepared_statements = 0`, transaction 모드, 서버 연결 셋). 층을 끄고 돌린 결과와 견주었다.

| 시험 | 층을 끄면 | 켜면 |
|---|---|---|
| 에디터 실행 세 바퀴: enum·money 열, 쓰기, 트랜잭션 안의 편집, `COPY`, 매개변수 거절, 서버 에러 | `prepared statement "s253" does not exist` | 통과 |
| 2만 행을 묶음으로 받기, 받다가 놓기 | `prepared statement "s29" does not exist` | 통과 |
| 취소(1초 안에 멈추고 연결은 그대로) | 실패 | 통과 |
| 다른 프로그램이 만든 `s0`~`s299`가 있을 때 | `prepared statement "s254" already exists` | 통과 |
| 준비와 실행 사이에 다른 세션이 `ALTER TABLE`(직접 연결) | 서버의 `cached plan must not change result type` | 열이 바뀌었다고 알린다 |

**단위 시험** 9개: 바이트를 1~40개씩 나눠 넣어도 결과가 같다. 이어 보낸 요청, 에러와 알림, 닫은 문장, 바꾸지 않는 메시지, TLS로 바뀔 때, 7바이트씩만 주고받는 소켓을 본다.

`cargo fmt`, 드라이버의 `cargo clippy --all-targets -- -D warnings` 통과.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 측정용 시험 `tests/run_timing.rs`를 넣었다(실행할 때만 돈다). 3단계에서 바꾸기 전의 빌드와 번갈아 돌린다.
