# Task #28 2단계 보고서: SQLite 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #28 |
| 브랜치 | `task/28-sqlite-driver` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_28.md](../plans/task_28.md) |
| 구현계획서 | [task_28_impl.md](../plans/task_28_impl.md) |
| 작성일 | 2026-12-03 |
| 승인 | 작업지시자 지시 "추천대로 쭉 진행"(2026-12-03)에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

새 크레이트 `dadb-driver-sqlite`(`crates/drivers/sqlite`)를 만들었다. 아직 레지스트리에 등록하지 않았다(3단계).

| 파일 | 내용 |
|---|---|
| `lib.rs` | `SqliteDriver`. 연결마다 스레드(`dadb-sqlite`, 스택 8 MiB)를 띄우고 최대 10초 기다린다 |
| `open.rs` | 절대 경로로 열기, 없는 파일 거절, 외래 키 켜기, 파일 확인, 읽기 전용 확인, 취소를 보는 잠금 대기(5초)와 진행 처리기 |
| `worker.rs` | 요청 처리, 문장 실행, 열린 결과와 미리 읽기 |
| `ahead.rs` | 미리 읽은 행(16 MiB 한도) |
| `cancel.rs` | 문장 번호에 묶은 취소 |
| `connection.rs` | `Connection`, `ResultStream` |
| `value.rs`, `error.rs`, `catalog.rs` | 값과 열, 에러, 스키마 트리 조회 |

- 새 외부 패키지는 `rusqlite` 0.43.0, `libsqlite3-sys` 0.40.0(SQLite 3.54.1), `fallible-iterator` 0.3, `fallible-streaming-iterator`, `vcpkg`(빌드 때만)다. 이미 쓰던 패키지의 버전은 바뀌지 않았다.
- 드라이버 소스에 `unsafe`는 없다. 키워드를 내장 SQLite와 맞춰 보는 테스트만 C 함수를 직접 부른다.
- core `CancelHandle::cancel`의 문서 주석에 "`reset` 뒤 아직 시작하지 않은 문장은 할 수 있으면 멈춘다"를 더했다(동작은 그대로다).

## 2. 계획과 달라진 점

- **연결 스레드의 스택을 8 MiB로 정했다(계획에 없던 것).** SQLite는 `LIKE`·`GLOB` 패턴의 `%`·`*`마다 재귀한다. Rust 스레드 기본값(2 MiB)에서는 허용하는 가장 긴 패턴 하나로 프로세스 전체가 죽었다(`STATUS_STACK_OVERFLOW`, 테스트로 재현). 4 MiB에서는 debug·release 모두 넘치지 않아 두 배로 두었다. 괄호나 `CASE`를 깊이 겹친 SQL은 SQLite가 스스로 `Recursion limit`로 거절한다.
- **읽기 전용 거절 목록에서 `BEGIN IMMEDIATE`를 뺐다.** 읽기 전용 DB에서는 SQLite가 읽기 트랜잭션으로 시작한다. 쓰기가 아니다.
- **테스트 이름**: `big_result_holds_lock_until_closed`는 `big_result_holds_lock_until_dropped`, `dropped_result_releases_lock`은 `dropped_result_releases_lock_before_next_write`로 했다. `rows_come_in_order`, `lock_is_waited_for`, `two_connections_see_each_other`, `longest_patterns_do_not_overflow_the_stack`을 더했다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-driver-sqlite
10(단위) + 9(취소) + 4(카탈로그) + 13(연결) + 2(키워드) + 12(실행) + 4(읽기 전용) + 8(스트리밍) = 62 passed, 0 failed, 3 ignored(측정용)
```

**시험이 실제로 잡는지**: 구현을 하나씩 일부러 망가뜨려 보았다. 확인한 뒤 되돌렸다.

| 망가뜨린 것 | 실패한 시험 |
|---|---|
| 미리 읽지 않음 | `small_result_releases_lock` |
| 시작 전 취소를 보지 않음 | `cancel_before_start_stops_the_statement` |
| 잠금 대기가 취소를 보지 않음 | `cancel_while_waiting_for_lock` |
| 연결을 버릴 때 멈추지 않음 | `dropping_connection_stops_running_statement` |
| 버린 결과를 닫지 않음 | `big_result_holds_lock_until_dropped` |
| `reset`이 앞 문장의 취소를 지움 | `request_cancels_sent_statements_only_until_reset` |
| 취소가 다음 문장까지 걸림 | `cancel_does_not_stop_next_statement` 등 8개 |
| 연결할 때 파일을 읽지 않음 | `non_database_file_is_rejected` |
| 경로를 절대 경로로 바꾸지 않음 | `special_names_are_plain_files` |
| 외래 키를 끔 | `foreign_keys_are_on` |
| 스택 기본값 | `longest_patterns_do_not_overflow_the_stack`(프로세스가 죽음) |

**측정**(release, `--test timing -- --ignored`)

| 항목 | 값 |
|---|---|
| 정수 열 하나 10만 행 | 중앙값 17.1 ms |
| 여섯 열 10만 행 | 중앙값 56.4 ms |
| 취소부터 문장이 끝날 때까지(20회) | 중앙값 0.10 ms, 최대 0.34 ms |
| 1만 테이블 관계 목록(연결 뒤 첫 조회) | 중앙값 31.2 ms |

**전체 확인**

```
cargo fmt --all -- --check                                # 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings      # 경고 없음
cargo test --workspace --no-fail-fast                      # 종료 코드 0. 40개 실행 파일, 888 passed, 0 failed, 15 ignored(Docker 통합 테스트 포함)
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 레지스트리에 등록하고 app이 그대로인지 본다.
- 실제 앱에서 볼 것: 파일 모양의 경로 칸과 찾아보기(실제 앱에서 처음), 미리 읽기와 다른 프로그램의 쓰기, 에러 문구(`(에러 N)`).
