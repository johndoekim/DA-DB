# Task #82 7단계 보고서: 문서와 최종 검토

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

### 문서

- `mydocs/tech/architecture.md`
  - "결과 메모리 상한": 고정 탭을 센다. 고정 상한(`PINNED_BUDGET_BYTES`, 256 MiB)과 `PinnedShare`를 적었다.
  - "결과 표": 탭 줄 순서(고정 탭, 앞 문장 탭, 마지막 결과), 서버에서 정렬(단추가 있는 때, 실행 길과 확인, 커서·탭 이름·실행 기록), collation 정렬을 서버 정렬로 대신한 까닭, 범위 선택(키, 덮개, 복사, 푸는 때), 고정 탭(나눠 가짐, 이름과 안내, 5개, 풀기, 메모리 측정)을 더했다. 복사 알림은 `복사하는 중…`이다.
  - `ClientCopy` 표, "안전 장치"의 판별 함수(`client_copy`, `copy_layout`·`copy_source_query`, `server_sort_sql`), "PostgreSQL 드라이버의 연결과 실행"(`COPY … TO STDOUT`을 결과로 받음, 열 이름, 막는 경우, 실제 앱 확인 값).
- `mydocs/tech/roadmap.md`: Phase 2 범위의 collation 정렬을 "서버 정렬로"라고 고쳤다. #82에서 한 일과 #83·#71에 미치는 점을 적었다.
- `mydocs/manual/child_session.md`: `sclick:` 단계, 이름에 `|`가 든 요소와 이름이 겹치는 메뉴 항목을 누르는 방법, 측정 연결이 첫 편집 탭에만 붙는 것, `extras_seed`.
- `mydocs/manual/gpui_guide.md`: 표의 범위 선택과 셀 선택 모드의 End·Home, 헤드리스 테스트의 Shift+클릭(`click_with_modifiers`가 효과를 처리하기 전에 수정 키를 되돌림).

### 최종 검토와 고친 것

바뀐 코드(`git diff e3f4b2a..HEAD -- crates/`)를 서브에이전트가 처음부터 읽었다. 넷을 받아 모두 코드로 확인하고 고쳤다.

| 검토 | 확인 | 고친 것 |
|---|---|---|
| (중요) 생성 열이 있는 표의 `COPY t TO STDOUT`이 첫 묶음에서 실패한다. 서버는 생성 열을 빼고 보내는데 이름을 얻는 `SELECT *`는 넣어, 이름 수와 칸 수가 다르다 | 맞다. 이름 수를 첫 줄과 견주지 않았다(계획 2절은 다르면 번호 이름) | `copy_out.rs`: 준비한 조회의 열 수가 첫 줄의 칸 수와 다르면 `1`, `2`, …를 붙인다. 통합 테스트 `table_copy_without_generated_columns_is_numbered` |
| `ENCODING`을 출력에 영향 없는 선택지로 건너뛰는데, 서버는 그 인코딩으로 바꿔 보낸다. EUC_KR은 대체 글자가 되고 SJIS 등은 칸을 잘못 나눌 수 있다 | 맞다 | core `CopyLayout::OtherEncoding`, `ClientCopy::OtherEncodingToStdout`. UTF8(`UTF-8`, `utf8`, `Unicode`, 서버처럼 영문자·숫자만 견줌)이 아니면 드라이버가 보내기 전에 막고 `UTF8이 아닌 ENCODING의 COPY 결과는 글자로 보일 수 없다. ENCODING을 빼고 COPY한다`를 보인다. 단위 테스트 `copy_layout_refuses_other_encodings`, 통합 테스트(막은 뒤 연결 유지) |
| 정렬·거르기 작업이 도는 동안 고른 범위가, 작업이 끝나 순서가 바뀐 뒤에도 남는다 | 맞다. 작업을 시작할 때만 풀었다 | `finish_view`가 받아들일 때 범위를 푼다. 단위 테스트 `range_chosen_while_sorting_clears_when_order_lands` |
| (사소) 서버에서 정렬한 결과의 탭 이름이 감싼 글(`1: SELECT * FROM ( …`)이라 고정 탭끼리 가릴 수 없다 | 맞다 | 서버 정렬 실행은 원래 문장으로 이름을 짓는다. `server_sort_reruns_wrapped_statement`에 확인을 더했다 |
| (테스트 공백) 감싼 정렬 글을 실제 DB에서 돌리는 테스트가 없다 | 맞다. 문자열 테스트와 가짜 드라이버, 6단계 수동 확인(PostgreSQL)뿐이었다 | 드라이버마다 통합 테스트: PostgreSQL(`SELECT`, `VALUES`, `TABLE`, `WITH`, 가운데 줄 주석), MySQL·MariaDB 넷(`SELECT`, `WITH`, MySQL `TABLE`·`VALUES ROW`, MariaDB `VALUES`), SQLite(`SELECT`, `VALUES`, `WITH`). NULL 순서가 DB 기본값인 것도 본다 |

- 문서를 쓰다 찾은 것: 범위를 복사할 때도 알림이 `열을 복사하는 중…`이었다. `복사하는 중…`으로 바꿨다(`COPYING_TEXT`).
- 검토가 문제없다고 본 것: 서버 정렬이 읽기 전용·위험 SQL·잃는 작업 확인을 거침, 범위의 행·열 번호 바꾸기, 고정 몫 세기와 놓기, COPY 취소와 에러 뒤 `ReadyForQuery` 기다리기, 규칙(UI 스레드 I/O, `unwrap`, 행마다 복사, 드라이버 직접 의존).

## 2. 계획과 달라진 점

- **UTF8이 아닌 `ENCODING`은 막는다.** 1단계는 `ENCODING`을 출력에 영향이 없는 선택지로 보았다. 줄 통째로 보이는 길(`Lines`)도 있지만 대체 글자가 된 값을 복사할 수 있어, 까닭을 알리고 실행하지 않는다.
- **드라이버 통합 테스트를 더했다.** 계획의 7단계는 문서와 검토였다. 서버 정렬 글을 세 DB가 받는다는 계획 3.3절의 판단을 테스트로 고정했다.

## 3. 테스트와 확인 결과

검토 전(6단계 커밋 9d9cae2) Docker 전체 실행:

```
cargo test --workspace: 55개 테스트 바이너리, 1746 passed; 0 failed; 21 ignored (exit 0)
```

고친 뒤 바뀐 크레이트:

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과
cargo test -p dadb-core: 289 passed; 0 failed; 3 ignored (5단계 288)
cargo test -p dadb-driver-sqlite --test query: 17 passed; 0 failed
cargo test -p dadb-driver-postgres --test copy_out --test query: 10 passed, 16 passed; 0 failed
cargo test -p dadb-driver-mysql --test query: 5 passed; 0 failed (MySQL 둘, MariaDB 둘, 파일 대상)
cargo test -p dadb-app -- --test-threads=4: 882 passed; 0 failed; 7 ignored (5단계 881)
```

- 실패 확인: `finish_view`의 범위 풀기를 빼면 `range_chosen_while_sorting_clears_when_order_lands`가, 열 수 견주기를 빼면 `table_copy_without_generated_columns_is_numbered`가 실패했다(뒤집어 확인하고 되돌림).
- MySQL은 `TABLE t`와 `VALUES ROW(…)`를 감싼 파생 테이블도 받는다(계획 3.3절의 판단이 맞았다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서와 PR. 6단계 측정 컨테이너(`dadb-measure`)와 `main` 작업 트리(`target/wt-main`)를 치운다.
