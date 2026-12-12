# Task #83 구현계획서: 내보내기 넓히기

| 항목 | 값 |
|---|---|
| 이슈 | #83 |
| 브랜치 | `task/83-export-formats` |
| 마일스톤 | P2 |
| 수행계획서 | [task_83.md](task_83.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시("…계속 머지를 해가면서 쭉 진행해줘")로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 결과를 CSV(구분자·인코딩 선택), JSON, SQL `INSERT`, XLSX로 내보내고, 마지막 문장을 다시 실행해 표에 받지 않고 파일로 바로 쓴다.

## 공통 제약

- 값 → 글자 규칙(JSON 값, SQL 리터럴, XLSX 칸, 테이블 이름 추정)은 core 순수 함수다. 앱은 파일, 압축, 인코딩, 작업만 다룬다.
- 새 의존성은 없다. 앱이 워크스페이스의 `flate2`(순수 Rust 백엔드)를 직접 의존한다. 개발 의존성으로 `zip`(읽기, deflate만)을 더해 XLSX를 독립 구현으로 읽어 본다. `serde_json`이 이미 잠금 파일에 있으면 JSON 확인에 개발 의존성으로 쓴다.
- 쓰는 작업은 행 하나 분량의 버퍼를 되쓴다. 메모리는 묶음 하나와 압축기 상태보다 늘지 않는다.
- 다 쓴 뒤 이름 바꾸기(`.part`)와 그만둘 때 지우기는 모든 형식에 같다.
- 문구는 `query_state.rs`의 순수 함수·상수로 둔다. CSV 문구("CSV로 N행을 내보냈다")는 그대로다.
- 상태는 `bool` 대신 enum으로 든다.

## 검토 시 주의할 점

- JSON: 글자 안의 `"`, `\`, U+0000~U+001F 이스케이프, 실수 NaN·무한대(글자), `Decimal` `NaN`, 소수 글자가 JSON 수 문법이 아니면 글자, 열 이름 겹침(`a`, `a`, `a_2`)(1단계).
- SQL: 작은따옴표, MySQL 백슬래시와 NUL, 빈 바이트열, 음수 0, 실수 NaN·무한대, 방언별 불린, `timestamptz`의 PC 시간대 오프셋(1단계). 실제 DB에 넣어 같은 값이 되는지(2단계).
- 테이블 이름 추정: `SELECT … FROM s.t AS x WHERE …`, `FROM "My T"`, 조인·쉼표·서브쿼리·`UNION`·`WITH`이면 추정하지 않는다, `TABLE t`(1단계).
- XLSX: 15자리 넘는 정수·소수는 글자, 1900-03-01 앞 날짜는 글자, `24:00:00`, `timestamptz`의 오프셋, 32,767자 자르기(UTF-16 단위, 서로게이트 쌍 가운데서 자르지 않는다), `_x0041_` 같은 원래 글자, 앞뒤 공백(`xml:space="preserve"`)(1단계). 1,048,576행에서 다음 시트(2단계).
- ZIP: 항목 크기·CRC·오프셋, 항목 이름 순서, 데이터 서술자 서명(2단계). 엑셀이 고치기 창 없이 연다(5단계).
- CP949: 바꿀 수 없는 글자가 줄 끝·여러 바이트 글자 가운데 있을 때, 셈(2단계).
- 내보내기 창이 떠 있는 동안 결과가 바뀌면 지금처럼 내보내지 않는다(3단계).
- 다시 실행해 내보내기: 문장이 실패·취소·행 없음이면 `.part`를 남기지 않는다. 다른 탭이 같은 연결로 실행 중이거나 결과를 내보내는 중이면 기존 확인을 거친다. 서버 정렬한 결과는 감싼 문장을 다시 실행한다(4단계).

---

## 1단계: core - 형식별 값 쓰기

**파일**
- 생성: `crates/core/src/export/json.rs`, `crates/core/src/export/sql.rs`, `crates/core/src/export/xlsx.rs`, `crates/core/src/export/tests.rs`
- 수정: `crates/core/src/export.rs`(구분자), `crates/core/src/lib.rs`, `crates/app/src/csv_export.rs`·`result_panel.rs`(`TextTable::Csv` 바뀐 이름만)
- 테스트: `crates/core/src/export/tests.rs`

- [ ] **1. 실패하는 테스트 작성**
  - 구분자: `TextTable::Csv(CsvSeparator::Semicolon)`은 `;`가 든 칸만 감싸고 쉼표는 그대로, 탭·세로 막대도 같다
  - JSON: `write_json_value`가 `Int(-5)`→`-5`, `Float(1.5)`→`1.5`, `Float(NaN)`→`"NaN"`, `Decimal("12.50")`→`12.50`, `Decimal("NaN")`→`"NaN"`, `Bool`→`true`, `Null`→`null`, `Json("{\"a\": [1]}")`→그대로, `Text("a\"b\\c\n\u{1}")`→`"a\"b\\c\n\u0001"`, `Date`→`"2026-12-13"`, `Bytes`→`"\\x0102"`; `json_keys(["a","a","a_2"])`→`["a","a_3","a_2"]`처럼 겹치지 않는 이름
  - SQL: `write_sql_literal`이 방언마다 위 값을 쓴다. `Text("it's")`→`'it''s'`, MySQL `Text("a\\b")`→`'a\\\\b'`, MySQL NUL→`'\0'`, PostgreSQL `Bytes([1,255])`→`'\x01ff'`, MySQL·SQLite→`X'01ff'`, 빈 바이트, SQLite `Float(inf)`→`9e999`, `Float(NaN)`→`NULL`; `insert_prefix("t", ["a", "select"], Postgres)`→`INSERT INTO t (a, "select") VALUES (`
  - 테이블 이름 추정: `insert_table_guess("SELECT * FROM public.users u WHERE id > 1", Postgres)`→`public.users`, `"SELECT a FROM \"My T\""`→`"My T"`, MySQL 백틱, `TABLE t`→`t`, 조인·쉼표·서브쿼리·`UNION`·`WITH`·`VALUES`·`FROM` 없음→`None`
  - XLSX: `xlsx_column_name(0)`→`A`, `25`→`Z`, `26`→`AA`, `16_383`→`XFD`; `write_xlsx_cell`이 `Int(42)`→`<c r="B3"><v>42</v></c>`, 16자리 정수→인라인 글자, `Decimal("0.1")`→수, 16자리 소수→글자, `Bool(true)`→`t="b"`, `Date(2026-12-13)`→일련번호 46369와 날짜 스타일, 1900-02-28→글자, `Timestamp` 정오→`.5`, `Time(24:00:00)`→`1`, `TimestampTz`는 오프셋을 더한 PC 시각, `Null`→아무것도 쓰지 않음, `Text("<&>")`→이스케이프, 제어 문자→`_x0001_`, `_x0041_`→`_x005F_x0041_`, 앞뒤 공백→`xml:space="preserve"`, 32,768자→32,767자로 자르고 잘랐다고 돌려준다(서로게이트 쌍은 쌍째로)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core export` (컴파일 에러)
- [ ] **3. 구현**
  - `pub enum CsvSeparator { Comma, Semicolon, Tab, Pipe }`, `TextTable::Csv(CsvSeparator)`
  - `pub fn write_json_value(out: &mut String, value: &Value, zone: &dyn UtcOffsetSource)`, `pub fn write_json_string(out: &mut String, text: &str)`, `pub fn json_keys<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String>`
  - `pub fn write_sql_literal(out: &mut String, value: &Value, dialect: SqlDialect, zone: &dyn UtcOffsetSource)`, `pub fn insert_prefix<'a>(table: &str, names: impl IntoIterator<Item = &'a str>, dialect: SqlDialect) -> String`, `pub fn insert_table_guess(statement: &str, dialect: SqlDialect) -> Option<String>`(sql_check 렉서로 최상위 토큰을 읽는다)
  - `pub fn xlsx_column_name(index: usize) -> String`, `pub fn write_xlsx_cell(out: &mut String, reference: &str, value: &Value, zone: &dyn UtcOffsetSource) -> XlsxCell`(`XlsxCell::{Empty, Written, Cut}`), `pub fn write_xlsx_text_cell(out, reference, text, style) -> XlsxCell`, 스타일 번호 상수와 `XLSX_STYLES`(styles.xml), `xlsx_content_types()`, `xlsx_root_rels()`, `xlsx_workbook(sheets: &[String])`, `xlsx_workbook_rels(count)`, `xlsx_sheet_start()`/`xlsx_sheet_end()`
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-core`
- [ ] **5. 전체 확인**: fmt, clippy(두 구성), `cargo test -p dadb-core`, `cargo test -p dadb-app`
- [ ] **6. 단계 보고서**: `mydocs/working/task_83_stage1.md`
- [ ] **7. 커밋**: `Task #83: 1단계 - core 형식별 값 쓰기`
- [ ] **8. G3**: 이어서 진행 지시로 멈추지 않는다.

---

## 2단계: 앱 - 형식별 파일 쓰기

**파일**
- 이름 바꿈: `crates/app/src/csv_export.rs` → `crates/app/src/export.rs`(파일·작업)
- 생성: `crates/app/src/export/format.rs`(형식과 선택지), `crates/app/src/export/text.rs`(CSV·JSON·SQL 줄과 인코딩), `crates/app/src/export/zip.rs`(스트리밍 ZIP), `crates/app/src/export/xlsx.rs`(시트 나누기)
- 수정: `crates/app/Cargo.toml`(`flate2.workspace`, 개발 `zip`), `result_panel.rs`(`start` 인자, `Done` 알림), `query_state.rs`(형식 이름 문구)
- 테스트: 위 파일들의 `tests`, `crates/drivers/{postgres,mysql,sqlite}/tests/insert_export.rs`

- [ ] **1. 실패하는 테스트 작성**
  - `ExportFormat::extension`, `default_file_name(at, format)` → `result_20261126_090503.json`
  - CSV: 세미콜론 + UTF-8(BOM 없음), CP949(`"가,똠"` → CP949 바이트, `"😀"` → `?`와 바꾼 글자 1)
  - JSON: 두 행과 묶음 하나를 쓴 파일이 `serde_json`으로 읽히고 값이 맞다. 행이 없으면 `[]`
  - SQL: `INSERT INTO t (a, b) VALUES (1, 'x');` 줄
  - ZIP: 항목 셋(작은 것, 빈 것, 1 MiB)을 쓴 뒤 `zip` 크레이트로 열어 이름·내용이 같다
  - XLSX: 쓴 파일을 `zip`으로 열어 `[Content_Types].xml`, `xl/workbook.xml`, `xl/worksheets/sheet1.xml`이 있고, 시트에 머리글·값이 있다. 시트 행 한도를 작게 넣은 시험용 생성자로 행이 넘치면 `sheet2.xml`과 `결과 2`가 생기고 둘 다 머리글로 시작한다. 32,767자 넘는 값은 잘렸다고 알린다
  - 작업: `start`가 형식마다 `Done { path, rows, notes }`를 보내고, 그만두면 `.part`가 없다(지금 테스트를 형식마다)
  - 드라이버(Docker, SQLite는 파일): 여러 타입 값(글자에 `'`·`\`·줄바꿈·한글, 바이트, NULL, 불린, 실수, 소수, 날짜·시각, PostgreSQL 배열·JSON·`timestamptz`)을 조회해 받은 `Value`로 `INSERT`를 만들고, 같은 정의의 빈 테이블에 실행한 뒤 두 테이블이 같은지(`EXCEPT` 또는 행 비교) 본다. MySQL·MariaDB 둘 다
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app export`(컴파일 에러)
- [ ] **3. 구현**
  - `pub enum ExportFormat { Csv, Json, SqlInsert, Xlsx }`, `pub enum CsvEncoding { Utf8Bom, Utf8, Cp949 }`, `pub enum ExportSpec { Csv { separator, encoding }, Json, SqlInsert { table: String, dialect: SqlDialect }, Xlsx }`
  - `ExportFile`(지금 `CsvFile`): `create(path, part, spec)`, `write_header`, `write_rows`, `write_chunk`, `finish() -> io::Result<(PathBuf, WriteNotes)>`, `abandon`. 안에 `Body::{Text(TextBody), Xlsx(XlsxBody)}`
  - `WriteNotes { replaced: usize, cut: usize, sheets: usize }`, `FromWriter::Done { path, rows, notes }`
  - `ZipWriter<W: Write>`: `start_entry(name)`, `Write`, `finish_entry()`, `finish()`. 오프셋이 `u32`를 넘으면 에러
  - `query_state.rs`: 문구 함수에 `ExportFormat`을 받는다(`JSON으로`, `XLSX로`, `SQL INSERT로`). `WriteNotes`를 덧붙이는 함수
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app export`, 드라이버 `insert_export`
- [ ] **5. 전체 확인**: fmt, clippy(두 구성), `cargo test --workspace`(Docker)
- [ ] **6. 단계 보고서**: `mydocs/working/task_83_stage2.md`
- [ ] **7. 커밋**: `Task #83: 2단계 - 형식별 파일 쓰기`
- [ ] **8. G3**: 이어서 진행 지시로 멈추지 않는다.

---

## 3단계: 앱 - 내보내기 창

**파일**
- 생성: `crates/app/src/export_dialog.rs`
- 수정: `result_panel.rs`(`export_csv` → `open_export`, 단추·메뉴 이름, 고른 것 기억, 고정 탭 방언), `main_view.rs` 테스트 도우미
- 테스트: `crates/app/src/main_view/tests/export.rs`(새), 지금 내보내기 테스트(도우미만 바꾼다)

- [ ] **1. 실패하는 테스트 작성**
  - `export_dialog_writes_chosen_format`: 단추 → 창에서 JSON → 저장 위치 → 파일이 JSON, 알림 `JSON으로 10행을 내보냈다`
  - `csv_options_apply_and_are_remembered`: 세미콜론·CP949로 내보낸 뒤 다시 열면 그 선택이 남아 있다
  - `sql_insert_uses_guessed_table`: `SELECT … FROM fake` 결과 → 테이블 이름 칸에 추정 이름, 바꾼 이름으로 쓴다. 빈 이름이면 저장 단추를 누를 수 없다
  - `xlsx_export_notes_cut_cells`: 긴 값이 든 가짜 결과 → 알림에 자른 칸 수
  - `pinned_tab_exports_with_its_dialect`: 고정 탭의 SQL은 고정할 때의 방언
  - 메뉴 이름 `내보내기…`(`filter.rs` 테스트 갱신)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app export_dialog`
- [ ] **3. 구현**
  - `open_export_dialog(window, cx, ExportChoice, ExportScopes, on_choose)`: 형식·구분자·인코딩·범위는 `Select`, 테이블 이름은 `Input`. `저장 위치 고르기…`(`export-save`), `취소`
  - `ResultPanel::open_export(window, cx)` → 창 → `choose_path(choice)` → `export_to(path, spec, …)`. `ExportChoice`를 패널이 기억한다
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 전체 확인**: fmt, clippy(두 구성), `cargo test -p dadb-app`
- [ ] **6. 단계 보고서**: `mydocs/working/task_83_stage3.md`
- [ ] **7. 커밋**: `Task #83: 3단계 - 내보내기 창`
- [ ] **8. G3**: 이어서 진행 지시로 멈추지 않는다.

---

## 4단계: 앱 - 다시 실행해 내보내기

**파일**
- 수정: `live.rs`(`RunOrigin::Export`, `RerunExportRequested`), `result_panel.rs`(범위, 열 정보가 오면 쓰기로 넘김), `main_view.rs`(요청 받기), `query_state.rs`(문구)
- 테스트: `main_view/tests/export.rs`

- [ ] **1. 실패하는 테스트 작성**
  - `rerun_export_writes_all_rows_without_table_rows`: 2,500행 가짜 결과를 받은 행만 보이다가 다시 실행해 내보내기 → 파일 2,500행, 표 0행(열만), 알림 `CSV로 2,500행을 내보냈다`, 실행 기록에 남는다
  - `rerun_export_is_only_for_read_statements`: 쓰기 문장의 결과는 범위를 고를 수 없다
  - `rerun_export_keeps_filters_and_notes_sort`: 거르기는 적용, 정렬은 알림에 적는다
  - `rerun_export_cancel_leaves_no_part`: 쓰는 도중 취소 → `.part` 없음, 알림
  - `rerun_export_without_rows_leaves_no_file`: 다시 실행이 실패하면 파일이 없고 실패가 보인다
  - `rerun_export_of_server_sorted_result_reruns_wrapped_sql`
- [ ] **2. 테스트 실패 확인**
- [ ] **3. 구현**
  - `RunOrigin::Export(RerunExport { path, spec, file: FileRows })`, 패널이 `RerunExportRequested { sql, export }`를 낸다. 화면은 `run_server_sort`처럼 `request_run`으로 보낸다
  - `ResultPanel::run`이 `pending_export`를 들고, `Columns`가 오면 이어 받기 내보내기(`start_live_export`)를 시작한다. 그 전에 실패·취소·명령으로 끝나면 버리고 알린다
  - `SortBase`에 실제로 실행한 문장을 더한다(서버 정렬이면 감싼 글)
- [ ] **4. 테스트 통과 확인**
- [ ] **5. 전체 확인**: fmt, clippy(두 구성), `cargo test -p dadb-app`
- [ ] **6. 단계 보고서**: `mydocs/working/task_83_stage4.md`
- [ ] **7. 커밋**: `Task #83: 4단계 - 다시 실행해 내보내기`
- [ ] **8. G3**: 이어서 진행 지시로 멈추지 않는다.

---

## 5단계: 실제 앱 확인과 측정

**파일**
- 수정: 필요하면 `scripts/capture_app.ps1`(저장 창 단계), `scripts/fixtures/`
- 생성: `mydocs/working/task_83_stage5.md`

- [ ] **1. 화면**: 내보내기 창(밝게·어둡게, 형식마다 선택지)
- [ ] **2. 파일**: 10만 행 PostgreSQL 결과를 형식마다 다시 실행해 내보내고, 엑셀 COM으로 XLSX·CP949 CSV를 열어 행 수와 몇 칸을 읽는다(고치기 창이 없어야 한다). JSON은 `ConvertFrom-Json`, SQL은 `psql`로 넣어 행 수
- [ ] **3. 측정**(자식 세션, `main`과 번갈아): 실행 파일 크기, 콜드 스타트, 내보내는 동안 메모리(Private Bytes), 다시 실행해 내보내기 도중 취소
- [ ] **4. 한글 입력**: 테이블 이름 칸에 한글을 넣어 SQL 파일에 그대로 나오는지
- [ ] **5. 단계 보고서와 커밋**: `Task #83: 5단계 - 실제 앱 확인과 측정`

---

## 6단계: 문서와 최종 검토

- [ ] **1. 문서**: `architecture.md`(결과 표의 내보내기, 형식·다시 실행), `roadmap.md`(#83 메모), `dbeaver_gap.md`(내보내기 줄), 필요하면 `child_session.md`
- [ ] **2. 최종 검토**: 서브에이전트에 변경 전체를 맡겨 읽게 하고(결론을 주지 않는다), 맞는 지적은 고친다
- [ ] **3. 전체 확인**: fmt, clippy(두 구성), `cargo test --workspace`(Docker)
- [ ] **4. 단계 보고서와 커밋**: `Task #83: 6단계 - 문서와 최종 검토`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_83_report.md`
- [ ] **2. 커밋**: `Task #83: 최종 보고서`
- [ ] **3. G4**: 이어서 진행 지시에 push와 PR 생성이 들어 있다.
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #83`으로 끝낸다.
- [ ] **5. G5**: 작업지시자가 머지까지 지시했다("계속 머지를 해가면서"). PR의 CI가 통과한 뒤 머지한다.
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
