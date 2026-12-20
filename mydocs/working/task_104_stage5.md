# Task #104 5단계 보고서: 측정, 문서, 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #104 |
| 브랜치 | `task/104-add-rows` |
| 마일스톤 | P2 |
| 수행계획서 | [task_104.md](../plans/task_104.md) |
| 구현계획서 | [task_104_impl.md](../plans/task_104_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **새 행 입력란의 접근성 이름**: 새 행 칸의 입력란은 `새 행 값 편집`이다(`NEW_ROW_EDITOR_LABEL`). 받은 행의 칸(`셀 값 편집`)과 화면 낭독기가 구별하고, 한글 입력 확인 스크립트가 따로 찾는다.
- **한글 입력 확인**(`scripts/check_ime.ps1`): 대상 `새 행 값 편집`을 더했다. 셀 값 편집과 같은 결과(`dadbime`)에서 셀을 눌러 표에 포커스를 주고 Alt+Insert로 새 행을 더한다. 입력란이 `id` 칸에서 열리므로 Esc로 닫고 오른쪽 `name` 칸에서 F2로 연다. 칸 입력란의 C3 판정을 "입력란이 닫히고 `한글` 셀이 하나 늘었다"로 바꿨다(받은 행 칸이 이미 `한글`일 수 있다).
- **문서**
  - [아키텍처](../tech/architecture.md#셀-편집) "셀 편집"에 "행 추가"를 더했다(표의 새 행, 문장 차례, 다시 읽기, 반영).
  - [로드맵](../tech/roadmap.md)에 #104 메모를 더했다.
  - [IME 체크리스트](../manual/ime_checklist.md)에 새 행 칸 대상을 적었다.
  - 아키텍처 "셀 편집"의 한계에 새 행의 한계 셋(빈 글, PostgreSQL 행 수준 보안·규칙, MySQL 키 `0`·트리거)을 더했다(최종 검토 5·6·10).
- **화면 캡처 스크립트**(`scripts/capture_app.ps1`): 키 이름 `insert`·`delete`를 더했다(Alt+Insert). 단계 `last:`를 더했다. 같은 이름 중 누를 수 있는 마지막 요소를 누른다. 저장 확인 창의 [저장]은 뒤 화면의 툴바 [저장]과 이름이 같아, 앞 요소를 고르는 이름 단계로는 툴바 단추를 눌렀다.
- **최종 검토 반영**(3절 표)
  - 고칠 대상 판별의 `relation_details`는 MySQL 방언에서만 읽고, 실패하면 자동 번호를 모르는 것으로 둔다(`catalog_session.rs`).
  - 다음 묶음을 요청해 둔 동안(취소 중 포함)에는 행을 더하지 않는다(`QueryState::chunk_pending`, 알림 `받는 중인 행이 온 뒤 행을 더한다`).
  - 새 행이 든 저장 뒤에는 고른 것을 푼다.
  - `RETURNING`이 행 하나를 돌려주지 않으면 `SaveFailure::NotReturned`로 따로 알린다.
  - 복사 작업에는 받은 행의 변경만 넘긴다(`EditBuffer::received_only`).
  - 가짜 드라이버: `hold_later_chunks`(모든 `fake rows` 꼴 결과가 다음 묶음을 붙잡음), `FakeWrite::ReturnedThenWait`(행을 낸 뒤 취소를 기다림), `select * from fake_items calc limit N`(마지막 열이 식 열).
  - 테스트 다섯을 더하고(`edit_target_skips_details_outside_mysql`, `add_row_waits_for_requested_chunk`, `cancel_while_reading_returned_rows`, `saved_new_row_blanks_expression_column`, 문구 표의 `NotReturned`) 셋을 고쳤다(`edit_target_marks_auto_key`에 상세 조회 실패, MySQL 저장 둘에 고른 것 풀림, `open_result_stops_fetching_with_new_rows`가 요청하지 않았는지를 바로 봄).

## 2. 계획과 달라진 점

- **캡처 스크립트를 고침**: 계획의 파일 목록에 없었다. 새 행을 Alt+Insert로 더하고 확인 창의 [저장]을 누르려고 고쳤다(1절).
- **최종 검토 반영**: 1절과 3절 표. 고칠 대상 판별의 상세 조회는 수행계획서 3.3절이 "MySQL만 쓴다"고 정했는데 구현은 모든 방언에서 읽었다. 계획대로 고쳤다.
- **빠졌던 테스트**: 구현계획서 2단계의 `cancel_while_reading_returned_rows`가 2단계에서 빠졌다. 최종 검토가 찾아 이 단계에서 더했다.

## 3. 테스트와 확인 결과

### 한글 입력(자식 세션, `check_ime.ps1 -Targets '셀 값 편집','셀 값','새 행 값 편집' -Connect postgres@localhost:55432/postgres -Container dadb-measure`)

```
새 행 입력란을 열었다
새 행 값 편집 C1: 통과 '한글 '
새 행 값 편집 C2: 통과 '한글 입력 '
새 행 값 편집 C3: 통과 (Enter로 적용, 셀 '한글')
새 행 값 편집 C4: 통과 '한글,'
새 행 값 편집 C5: 통과 '한글;'
새 행 값 편집 C6: 통과 '한글''
새 행 값 편집 C7: 통과 'SELECT '한글 입력 테스트', 이름 FROM 사용자;'
새 행 값 편집 C8: 통과 '韓'
판정(값 비교 케이스): 모두 통과
```

- 같은 실행의 `셀 값 편집`(C3 판정을 "`한글` 셀이 하나 늘었다"로 바꿈)과 `셀 값`도 C1~C8 모두 통과했다.
- 캡처(`target/measure/ime-20261214-074107`): C1(`새 행 값 편집-C1-gks.png`)에는 새 행(초록 바탕, `id` 칸 `기본값`)의 `name` 칸 입력란에 조합 중인 `한`이 보인다. C8(`새 행 값 편집-C8-hanja.png`)에는 한자 후보 창이 칸 바로 아래에 뜬다. 체크리스트 1번(조합 표시)과 5번(후보창 위치) 통과.

### 측정(자식 세션, `main`과 번갈아)

`main`(193ec72)은 `target/wt-main` 작업 트리에서 `--target-dir ../wt-main-target`으로 따로 빌드했다. 측정한 브랜치 실행 파일은 최종 검토 반영 전 코드다. 반영한 것(첫 고치기의 카탈로그 조회, 행 더하기 거절, 저장 뒤 고른 것 풀기, 복사에 넘기는 변경, 저장 실패 글)은 시작 경로와 결과 표 그리기를 건드리지 않는다. 자식 세션 값이라 원래 세션 기준값과 비교하지 않는다.

**10만 행 스크롤**(`scratchpad/scroll104.ps1`: `measure_scroll.ps1 -Runs 1 -Window 2560x1440`, 측정용 빌드 `dadb-app-fp.exe`, 세 묶음, 앞서는 쪽을 묶음 2에서 바꿈)

- 자식 세션 2560×1440(배율 100%), 화면 갱신 32 Hz. 판마다 다른 프로세스 CPU가 198~312%로 판정 기준(150%)을 넘어 판정용으로는 무효다. #71처럼 판마다 두 번씩 잰 작업 중앙값을 `main`과 견준다.
- 이 브랜치는 결과 표의 행 수(받은 행 + 새 행), 행 바탕(새 행), 칸 그리기(새 행 칸이면 따로)를 바꿨다. 새 행이 없을 때 칸마다 더하는 일은 행 번호가 받은 행 수보다 큰지 보는 비교 하나다.

작업 중앙값(ms, 시도마다)

| 묶음 | 조건 | S1(막대 끌기) | S2(휠) | S3(끝과 앞 오가기) | 다른 프로세스 CPU |
|---|---|---|---|---|---|
| 1 | `main` | 14.14, 15.47 | 11.03, 12.24 | 13.70, 19.34 | 257%, 307% |
| 1 | 브랜치 | 15.63, 15.34 | 10.06, 10.74 | 13.28, 13.43 | 295%, 312% |
| 2 | 브랜치 | 15.02, 14.03 | 10.26, 10.00 | 11.95, 12.28 | 250%, 223% |
| 2 | `main` | 15.05, 13.78 | 9.98, 10.62 | 12.20, 14.48 | 211%, 198% |
| 3 | `main` | 14.51, 14.37 | 9.89, 9.81 | 12.52, 11.92 | 205%, 220% |
| 3 | 브랜치 | 14.79, 13.79 | 9.90, 10.67 | 12.17, 13.12 | 211%, 207% |

- 여섯 시도의 가운데 값: S1 `main` 14.44 / 브랜치 14.91 ms, S2 10.30 / 10.16 ms, S3 13.11 / 12.70 ms.
- S1의 차이는 묶음 1 브랜치(다른 프로세스 CPU 295%·312%, 여섯 판 중 가장 높음)가 끌어올렸다. 묶음 2·3은 두 쪽이 겹친다(15.02·14.03 / 15.05·13.78, 14.79·13.79 / 14.51·14.37). 브랜치의 모든 값(13.79~15.63)이 `main`의 범위(13.78~15.47)와 거의 같다. S2·S3은 브랜치가 낮거나 같다. 범위를 넘어 늘지 않았다. **통과**.
- 놓친 갱신(S1, 32 Hz 기준)은 `main` 6, 21, 15, 8, 7, 7 / 브랜치 27, 18, 11, 17, 12, 5다. S2는 `main` 1, 0, 0, 1, 0, 0 / 브랜치 0, 0, 0, 1, 0, 0이다. 부하 아래라 판정에 쓰지 않는다.
- 적재 뒤 메모리(Private Bytes): `main` 227.8~233.6 MB, 브랜치 227.7~229.9 MB. 적재 시간은 `main` 475~626 ms, 브랜치 502~697 ms.

**콜드 스타트와 대기 메모리**(`scratchpad/measure104.ps1`: 콜드 스타트는 묶음마다 20회(앞 1회 버림) 빈 설정 폴더 4묶음, 대기 메모리는 연결한 상태(`postgres@localhost:55432/postgres`, 컨테이너 `dadb-measure`)로 묶음마다 5회 2묶음. 앞서는 쪽을 묶음마다 바꿨다. 각자 자기 저장소의 측정 스크립트로 쟀다)

| 지표 | `main` | 브랜치 | 판정 |
|---|---|---|---|
| 실행 파일 크기(release) | 57,075,200 B | 측정한 빌드 57,150,976 B(+75,776 B, +0.13%), 검토 반영 뒤 57,119,744 B(+44,544 B, +0.08%). 새 의존성 없음 | 적음 |
| 콜드 스타트 중앙값(묶음 1~4) | 339, 307.5, 303.5, 304 ms | 327, 308, 301, 294 ms | 겹친다. 1초 미만 통과 |
| 같은 측정의 최댓값 | 401, 365, 396, 333 ms | 362, 338, 357, 336 ms | 1초 넘는 회 없음 |
| 대기 메모리 Private Bytes 중앙값(연결함, 묶음 1~2) | 100.8, 100.7 MB | 100.3, 100.8 MB | 같다. 150 MB 미만 통과 |

### 화면 캡처(자식 세션, `capture_app.ps1 -Seed scripts/fixtures/edit_seed`, `scratchpad/capture104.ps1`)

SQLite `items`(`id INTEGER PRIMARY KEY`, `name TEXT NOT NULL`, `qty`, `memo`) 다섯 행을 읽은 뒤 찍었다. 찍을 때 메모리(Private Bytes) 102.4~109.3 MB.

| 캡처 | 단계 | 본 것 |
|---|---|---|
| `p104-new-row` | 도구 막대 `행 추가` | 받은 행 뒤에 초록 바탕의 새 행. 모든 칸이 흐린 `기본값`이고 첫 열(`id`)에 입력란(안내 글 `기본값`)이 열렸다. 변경 줄 `변경 1건` |
| `p104-alt-insert` | 셀을 누른 뒤 Alt+Insert, `name` 칸에서 F2로 `melon` | 새 행 `name`만 `melon`, 나머지는 `기본값` |
| `p104-confirm` | `배`→`pear`, `귤` 행 지우기, 새 행 `melon`, Ctrl+S | `편집 확인에 변경 3건을 저장한다`. `UPDATE main.items SET name = 'pear' WHERE id = 2;`, `DELETE FROM main.items WHERE id = 3;`, `INSERT INTO main.items (name) VALUES ('melon') RETURNING id, name, qty, memo;` 차례 |
| `p104-saved` | 위에서 `last:저장` | `변경 3건을 저장했다`. `귤` 행이 빠지고 끝에 `6 melon NULL NULL`(서버가 정한 `id`). 5행 × 4열. 새 행 바탕과 변경 줄이 사라졌다 |
| `p104-failed` | 값을 주지 않은 새 행만 저장 | `1번째 문장이 실패했다: NOT NULL constraint failed: items.name (에러 1299). 저장하지 않고 되돌렸다`. 새 행과 `변경 1건`이 남았다 |

### 최종 검토(새 서브에이전트, `git diff main...HEAD`와 작업 트리, 읽기만)

깨끗하다고 본 곳: `RETURNING` 열 목록·`reread_columns`·`read_back`의 차례와 같은 열 규칙, 쌍둥이 열과 식 열, `DEFAULT VALUES`·`() VALUES ()`, MySQL 다시 읽기 고르기(준 키, `LAST_INSERT_ID()`, 읽지 않음), 문장 차례, `Saved.rows`와 `NewRowRead`의 짝, 실패·취소한 저장의 새 행 유지, 결과가 바뀐 뒤 온 저장 답 버림, `with_appended`와 `rows_changed`, 테스트 밖 `unwrap` 없음, UI 스레드의 DB I/O 없음, PowerShell 스크립트.

| # | 지적 | 심각도 | 반영 |
|---|---|---|---|
| 1 | 고칠 대상 판별이 모든 방언에서 `relation_details`를 읽고 실패를 판별 실패로 올린다. PostgreSQL의 상세 조회는 테이블 크기(`pg_table_size` 등)를 재느라 테이블 잠금을 기다려, 같은 테이블을 잠근 트랜잭션이 열린 동안(수동 커밋에서 `TRUNCATE` 뒤 F2) 판별이 끝나지 않는다. #71의 고치기까지 막힌다 | 중요 | 고침. MySQL 방언에서만 읽고 실패하면 자동 번호를 모르는 것으로 둔다. 테스트 하나를 더하고 하나에 실패 경우를 더함 |
| 2 | 다음 묶음을 요청해 둔 동안 행을 더하면 그 묶음이 새 행 앞에 붙는다. 고른 칸(보이는 번호)이 받은 행을 가리켜 Delete가 받은 행에 지울 표시를 한다 | 중요 | 고침. 요청해 둔 묶음이 있으면(취소 중 포함) 더하지 않고 알린다. 테스트 하나 |
| 3 | 새 행이 든 저장 뒤 고른 것을 풀지 않는다. 읽지 못한 행이 빠지면 고른 칸이 다른 행이나 표 밖을 가리킨다 | 사소 | 고침. 지운 행처럼 푼다. MySQL 저장 테스트 둘에 확인을 더함 |
| 4 | `RETURNING`이 행 하나를 돌려주지 않을 때 글이 "그 행이 바뀌었거나 지워졌을 수 있다"라 `INSERT`에 맞지 않는다 | 사소 | 고침. `SaveFailure::NotReturned`, 글 `N번째 문장(새 행)이 0개 행을 돌려줬다(1개여야 한다). 트리거나 규칙이 넣을 행을 바꿨을 수 있다` |
| 5 | MySQL 자동 번호 키에 `0`을 주면 서버가 새 번호를 정해 읽지 못한 행으로 알린다. `BEFORE INSERT` 트리거가 키를 정하면 `LAST_INSERT_ID()`가 다른 행을 가리킬 수 있다 | 사소 | 한계로 적었다. 드문 모양이고, 막으려면 서버의 `sql_mode`와 트리거를 읽어야 한다 |
| 6 | PostgreSQL `RETURNING`은 SELECT 정책(행 수준 보안)도 지나야 하고, `RETURNING` 없는 `DO INSTEAD` 규칙이 걸린 테이블에서는 실패한다 | 사소 | 한계로 적었다. 실패하면 저장 전체를 되돌리고 서버 글을 보인다 |
| 7 | 복사 작업에 변경 목록을 넘길 때 새 행 값까지 베낀다 | 사소 | 고침. `EditBuffer::received_only` |
| 8 | 저장 중에도 표 메뉴에 `행 추가`가 있다(도구 막대 단추는 숨는다) | 사소 | 두었다. 메뉴의 다른 편집 항목(고치기, NULL로 바꾸기)도 저장 중에 누르면 `변경을 저장하는 중이다`로 알린다. 같은 모양이다 |
| 9 | `SAVE_LIMIT` 주석이 "문장 수"인데 MySQL에서 다시 읽는 새 행은 문장이 둘이다 | 사소 | 고침 |
| 10 | 새 행 칸에 빈 글(`''`)을 줄 수 없다 | 사소 | 한계로 적었다. 빈 입력란을 기본값으로 두는 것은 3단계에서 정한 동작이다 |
| 11 | 가짜 드라이버의 `rereads_fake_items`가 `… from public.fake_items where …` 꼴의 SELECT를 모두 쓰기 결과로 본다 | 사소 | 두었다. 테스트 전용이고 그 꼴을 쓰는 것은 다시 읽는 SELECT뿐이다. 가짜 드라이버의 규칙 표에 적혀 있다 |
| 12 | 구현계획서 2단계의 `cancel_while_reading_returned_rows`가 없다 | 테스트 | 더함(`FakeWrite::ReturnedThenWait`) |
| 13 | 식 열 알림을 보는 화면 테스트가 없다 | 테스트 | 더함(`saved_new_row_blanks_expression_column`) |
| 14 | `open_result_stops_fetching_with_new_rows`가 50 ms 기다림으로만 "받지 않음"을 본다 | 테스트 | 스크롤 직후 다음 묶음을 요청하지 않았는지(`chunk_pending`)를 바로 본다 |

### 변이 확인(`scratchpad/mut104.sh`, 코드를 하나씩 바꿔 테스트가 잡는지 보고 되돌림)

1~4단계에서 테스트를 구현 뒤에 써서, 이 단계에서 고친 코드 18곳을 바꿔 봤다. 17곳은 바로 잡혔다. 하나(`반영: 행 수`)는 살아남았다. 저장 뒤 표의 행 수는 테스트가 봤지만 상태 줄의 행 수(`QueryState::Done { rows }`)는 보지 않았다. `saved_new_row_is_read_back`에 상태 확인을 더하고 다시 바꿔 보니 잡혔다.

| 바꾼 곳 | 바꾼 내용 | 잡은 테스트 |
|---|---|---|
| core `with_column_sources` | 자동 번호가 아닌 키 열도 자동 번호로 | `column_sources_mark_only_single_auto_key` |
| core `insert_row_sql` | `RETURNING` 빼기 | `insert_returning_reads_table_columns` |
| `EditBuffer::statements` | `RETURNING` 문장 확인을 `OneRow`로 | `statements_put_inserts_last` |
| `read_back` | 열 차례를 하나 밀기 | `read_back_spreads_twins_and_blanks_expressions` |
| `RowView::with_appended` | 거른 보기에 붙인 행을 넣지 않기 | `appended_rows_show_last` |
| 세션 `checked` | 다시 읽기가 행을 내지 않으면 실패로 | `reread_without_one_row_is_not_failure` |
| `has_more` | 새 행이 있어도 더 받기 | `open_result_stops_fetching_with_new_rows` |
| Shift+방향키 범위 | 새 행까지 넓히지 않기 | `delete_removes_new_rows_and_marks_received` |
| `apply_saved` | 상태 줄에 붙인 행을 더하지 않기 | 처음엔 살아남음 → `saved_new_row_is_read_back`(상태 확인을 더함) |
| 지우기 | 고른 새 행을 빼지 않기 | `delete_removes_new_rows_and_marks_received` |
| 저장 알림 | 읽지 못한 행 하나를 알리지 않기 | `reread_finding_no_row_is_not_failure` |
| `fetch_edit_target` | 상세 조회 결과를 쓰지 않기 | `edit_target_marks_auto_key` |
| `fetch_edit_target` | 모든 방언에서 상세 조회 | `edit_target_skips_details_outside_mysql` |
| `fetch_edit_target` | 상세 조회 실패를 판별 실패로 | `edit_target_marks_auto_key` |
| `add_row` | 받는 중에도 더하기 | `add_row_waits_for_requested_chunk` |
| `save_finished` | 새 행만 저장했을 때 고른 것을 두기 | `reread_finding_no_row_is_not_failure` |
| 저장 알림 | 식 열 알림 빼기 | `saved_new_row_blanks_expression_column` |
| 세션 저장 | `RETURNING`이 행 하나가 아니면 `NotReturned` 대신 다른 실패로 | `returning_must_give_one_row` |

### 확인(최종 코드)

```text
$ cargo fmt --all -- --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
59 suites, 2227 passed, 0 failed, 23 ignored
```

- 4단계 끝(2223 통과)보다 테스트 넷이 늘었다(최종 검토로 더한 넷. `NotReturned` 글은 기존 문구 표 테스트에 넣었다).
- 전체 테스트 뒤에 변이 확인으로 `saved_new_row_is_read_back`에 상태 확인 한 줄을 더했다. 그 뒤 `cargo test -p dadb-app -- add_row_save`(7 통과)와 workspace clippy·fmt를 다시 돌렸다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서와 PR로 간다.
