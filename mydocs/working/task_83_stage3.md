# Task #83 3단계 보고서: 앱 - 내보내기 창

| 항목 | 값 |
|---|---|
| 이슈 | #83 |
| 브랜치 | `task/83-export-formats` |
| 마일스톤 | P2 |
| 수행계획서 | [task_83.md](../plans/task_83.md) |
| 구현계획서 | [task_83_impl.md](../plans/task_83_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/app/src/export_dialog.rs`(새): 내보내기 창.
  - `ExportChoice { format, separator, encoding, table }`와 `spec(방언) -> Option<ExportSpec>`. SQL `INSERT`는 방언을 모르거나 테이블 이름이 비면 `None`이다.
  - `ExportForm`: 형식(`CSV`, `JSON`, `SQL INSERT`, `XLSX(엑셀)`) 선택 상자. CSV면 구분자·인코딩 선택 상자, SQL `INSERT`면 테이블 이름 칸이 보인다. 아래에 형식 설명 한 줄(`export-help`)이 있다. SQL `INSERT` 설명은 방언을 적는다("값과 열 이름은 PostgreSQL 문법으로 쓰고, 테이블 이름은 넣은 그대로 쓴다").
  - `open_export_dialog`: 제목 "내보내기", [취소](`export-cancel`)와 [저장 위치 고르기…](`export-save`). 테이블 이름이 비면 저장 단추를 막는다. Enter는 아무것도 하지 않는다(테이블 이름 칸의 한글 조합을 확정하는 Enter로 저장 창이 뜨지 않게).
- `result_panel.rs`
  - 상태 줄 단추 `CSV로 내보내기`(`export-csv`)를 `내보내기`(`export-open`)로, 셀 메뉴 `CSV로 내보내기…`를 `내보내기…`로 바꿨다. 동작 이름은 `ExportResult`.
  - `open_export`: 창을 띄우고, `저장 위치 고르기…`를 누르면 고른 것을 패널이 기억(`export_choice`, 앱을 끌 때까지)하고 저장 창을 띄운다. 창을 연 때의 결과 번호와 탭을 들고 가서, 그새 결과나 탭이 바뀌었으면 저장 창을 띄우지 않고 `결과가 바뀌어 …로 내보내지 않았다`를 알린다.
  - 결과 탭마다 결과를 낸 문장의 방언과 관계 이름(`ResultSource`)을 든다. 마지막 문장의 결과는 `sort_base`(서버에서 정렬했어도 원래 문장)에서, 앞 문장 탭은 그 문장에서, 고정 탭은 고정할 때 보이던 탭의 것을 든다. 그래서 고정 탭은 연결을 바꿔도 고정할 때의 방언으로 쓴다.
  - 앞 문장 탭이 자기 문장을 찾도록 실행의 문장 목록을 `Arc<[String]>`으로 세션과 나눠 가진다(글을 복사하지 않는다).
- `session.rs`: `SessionHandle::execute`가 `impl Into<Arc<[String]>>`을 받는다. 세션은 문장을 빌려 실행하므로 동작은 같다.
- `dadb-core`: `SqlDialect::label()`(`PostgreSQL`, `MySQL·MariaDB`, `SQLite`). 창의 설명이 방언 이름을 앱에서 따로 두지 않게 했다.
- `fake_driver.rs`: `select * from fake_items limit N`(관계 하나를 읽는 꼴의 `fake rows N`)과 `FakeState.mysql_dialect`(연결 전에 켜면 드라이버 방언이 `MySQL`). 길어진 `run`에서 `fake rows` 꼴 판별을 `fake_rows`로 뺐다.
- 테스트 도우미: `click_export`가 `내보내기` → 창의 처음 값(CSV)으로 `저장 위치 고르기…`를 누른다. 지금 내보내기 테스트는 그대로 돈다.

## 2. 계획과 달라진 점

- 2단계를 커밋하기 전에 3단계 구현을 시작했다. 단계마다 커밋하도록, 3단계 파일을 따로 두고 3단계 변경을 되돌린 트리로 2단계를 커밋한 뒤(그 트리로 clippy와 내보내기 테스트를 다시 돌렸다) 3단계 변경을 되살렸다.
- 테이블 이름의 처음 값: 문장에서 추정한 이름이 없으면 지난번에 넣은 이름을 둔다. 같은 대상 테이블로 조인 결과를 여러 번 내보낼 때 다시 넣지 않게 했다. 칸에 보이므로 다른 이름이면 고친다.
- 계획의 "앞 문장 탭의 테이블 이름"은 따로 적지 않았지만 같은 규칙으로 넣었다(`earlier_tab_guesses_its_own_table`).
- 창이 떠 있는 동안 결과가 바뀌는 경우 테스트를 더했다(`result_changed_while_export_dialog_open_skips_export`).

## 3. 테스트와 확인 결과

새 테스트(`crates/app/src/main_view/tests/export.rs`):

- `export_dialog_writes_chosen_format`: 창에서 JSON을 고르면 CSV 선택지가 사라지고, 쓴 파일이 `serde_json`으로 읽히는 10행 배열이다. 알림 `JSON으로 10행을 내보냈다`.
- `csv_options_apply_and_are_remembered`: 세미콜론·CP949로 쓴 파일에 BOM이 없고 CP949로 읽히며 한글이 `?`가 아니다. 다시 열면 그 선택이 처음 값이다. [취소]로 닫힌다.
- `sql_insert_uses_guessed_table`: `select * from fake_items limit 3`의 테이블 이름 처음 값이 `fake_items`이고 설명이 PostgreSQL 문법이다. 공백만 넣으면 저장 단추가 막혀 창이 그대로다. `copy_t`로 쓴 파일이 `INSERT INTO copy_t (id, name_ko, …) VALUES (1, '…');` 세 문장이다. 추정할 수 없는 다음 결과에서는 지난번 이름 `copy_t`가 처음 값이다.
- `xlsx_export_notes_cut_cells`: `fake big`(1 MiB 글자·JSON·바이트열)을 XLSX로 쓰면 `XLSX로 1행을 내보냈다 · 32,767자를 넘는 칸 3개를 잘랐다`.
- `pinned_tab_exports_with_its_dialect`: PostgreSQL 연결에서 고정한 탭은 MySQL 연결로 바꾼 뒤에도 바이트열을 `'\x…'`로, 지금 결과는 `X'…'`로 쓴다.
- `earlier_tab_guesses_its_own_table`: 앞 문장 탭은 자기 문장의 관계 이름이 처음 값이다. [취소]하면 고른 것을 기억하지 않는다.
- `result_changed_while_export_dialog_open_skips_export`: 창이 떠 있는 동안 다시 실행하면 저장 창을 띄우지 않고 알린다.

바꾼 테스트: `click_export` 도우미(창을 거친다), `export-csv` → `export-open`, 셀 메뉴 이름(`filter.rs`), `right_click_menu_exports_shown_tab`(메뉴가 창을 띄우고 저장 단추 뒤에 저장 창이 뜬다).

```
$ cargo test -p dadb-app -- main_view::tests::export::
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 900 filtered out

$ cargo test -p dadb-core
test result: ok. 302 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 1.69s

$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 900 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 194.63s

$ cargo fmt --all --check
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 12s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 22.76s
```

처음 돌렸을 때 실패한 것:

- `sql_insert_uses_guessed_table`: 가짜 결과의 메모 값에 줄바꿈이 있어 파일 줄 수가 문장 수와 달랐다. 문장 수를 `INSERT INTO`로 시작하는 줄로 세게 고쳤다.
- `right_click_menu_exports_shown_tab`: 메뉴가 저장 창 대신 내보내기 창을 띄운다. 테스트를 창을 거치게 고쳤다.
- clippy `too_many_lines`: 가짜 드라이버의 `run`이 101줄이 됐다. `fake rows` 꼴 판별을 `fake_rows`로 뺐다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계는 이 창에 범위(`보이는 행`, `다시 실행해 모든 행`)를 더한다. 범위는 마지막 문장의 결과이고 그 문장이 읽기일 때만 고를 수 있다. `ExportChoice`에 범위를 더하되 다시 실행은 기억하지 않는다(다음 창은 늘 `보이는 행`).
- 테이블 이름 칸의 한글 입력은 5단계에 실제 앱에서 본다.
