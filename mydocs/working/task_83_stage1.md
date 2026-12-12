# Task #83 1단계 보고서: core - 형식별 값 쓰기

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

- `crates/core/src/export.rs`: CSV 구분자를 고를 수 있게 했다.
  - `CsvSeparator { Comma, Semicolon, Tab, Pipe }`(`ALL`, `char()`), `TextTable::Csv(CsvSeparator)`, 쉼표 CSV는 `TextTable::CSV`. 감싸는 규칙은 그대로이고 고른 글자가 든 칸만 감싼다. 앱의 CSV 쓰기는 `TextTable::CSV`로 바꿨다(동작 같음).
  - 하위 모듈 `json`, `sql`, `xlsx`와 테스트 `format_tests`를 두고 공개 함수를 `lib.rs`에서 내보낸다.
- `crates/core/src/export/json.rs`(새)
  - `write_json_value(out, 값, 시간대)`: NULL `null`, 불린, 정수, 유한한 실수(화면과 같은 글자, `6.02e+23`)는 수. 실수 NaN·무한대는 글자. 소수는 JSON 수 문법에 맞으면 받은 글자 그대로 수(자릿수 보존), 아니면 글자. JSON 열은 받은 글자를 그대로 넣는다(빈 글자면 글자). 그 밖은 `write_plain` 글자를 JSON 글자로.
  - `write_json_string`: `"`, `\`, `\n`·`\r`·`\t`·`\b`·`\f`, 그 밖의 U+0000~U+001F는 `\u00XX`.
  - `json_keys(이름들)`: 다시 나온 이름에 `_2`, `_3`, …. 붙인 이름이 다른 열 이름과 겹치면 다음 번호(`a`, `a`, `a_2` → `a`, `a_3`, `a_2`).
- `crates/core/src/export/sql.rs`(새)
  - `insert_prefix(테이블, 열 이름들, 방언)` → `INSERT INTO <테이블> (<열>, …) VALUES (`. 테이블 글자는 그대로, 열 이름은 `quote_identifier`.
  - `write_sql_literal(out, 값, 방언, 시간대)`: 수행계획서 3.6절대로. 글자 `'`는 `''`, MySQL은 `\`를 `\\`로·NUL을 `\0`으로. 바이트는 PostgreSQL `'\x…'`, MySQL·SQLite `X'…'`. 실수 NaN·무한대는 PostgreSQL·MySQL `'NaN'`·`'Infinity'`, SQLite `9e999`·`-9e999`·`NULL`. 날짜·`timestamptz`(PC 시간대 오프셋)·배열 등은 출력 글자를 따옴표로.
- `crates/core/src/export/xlsx.rs`(새)
  - 고정 부분: `XLSX_CONTENT_TYPES`(`.xml` 기본 형식이 워크시트라 시트 목록이 없다), `XLSX_ROOT_RELS`, `XLSX_STYLES`(0 기본, 1 굵게, 2 `yyyy-mm-dd`, 3 `yyyy-mm-dd hh:mm:ss`, 4 `hh:mm:ss`), `XLSX_SHEET_START`(첫 행 고정)·`XLSX_SHEET_END`, `xlsx_workbook(시트 이름)`, `xlsx_workbook_rels(시트 수)`.
  - `xlsx_column_name(번호)`: `A` … `XFD`.
  - `write_xlsx_cell(out, 열 이름, 행, 값, 시간대) -> XlsxCell { Empty, Written, Cut }`
    - 정수·소수: 지수 없는 10진 글자이고 유효 자릿수 15 이하, 정수 자리 308 이하면 수, 아니면 글자. 실수는 유한하면 수.
    - 불린 `t="b"`. 날짜는 1900-03-01~9999-12-31이면 일련번호(1970-01-01 = 25569), 아니면 글자. `timestamp`는 일련번호+하루의 몫, `timestamptz`는 PC 시간대 오프셋을 더한 시각, `time`은 하루의 몫(`24:00:00`은 글자).
    - 글자 칸은 `inlineStr`. `&<>`는 엔티티, CR과 XML에 쓸 수 없는 제어 문자·U+FFFE·U+FFFF는 `_xHHHH_`, 원래 글자의 `_xHHHH_`는 밑줄을 `_x005F_`로. 앞뒤가 공백이면 `xml:space="preserve"`. UTF-16 32,767단위를 넘으면 글자 경계에서 자르고 `Cut`.
  - `write_xlsx_header(out, 열 이름, 이름)`: 1행, 굵게.
- `crates/core/src/sql_check/source.rs`(새): `source_relation(문장, 방언) -> Option<&str>`. 문장 하나인 읽기 문장 `SELECT … FROM <이름> [[AS] 별칭] [WHERE|GROUP|HAVING|ORDER|LIMIT|OFFSET|FETCH|WINDOW|FOR|LOCK …]`과 `TABLE <이름>`에서 관계 이름 글자를 문장에 쓴 그대로(따옴표·스키마 포함) 돌려준다. 조인·쉼표·괄호(서브쿼리)·함수·`UNION`·`WITH`·`VALUES`·`FROM` 없음·여러 문장·쓰기는 `None`.
- `crates/core/src/value.rs`: `display_float`, `MICROS_PER_DAY`, `push_hex`를 크레이트 안에 열었다.

## 2. 계획과 달라진 점

- 테이블 이름 추정은 `export/sql.rs`가 아니라 `sql_check/source.rs`에 두고 이름을 `source_relation`으로 했다. 문장 판정 도구(`Statement`, `same_depth`, `is_read`)가 `sql_check` 안에 있어서다.
- `write_xlsx_cell`은 칸 위치를 글자(`B3`) 대신 열 이름과 행 번호로 받는다. 앱이 열 이름을 시트마다 한 번 만들고 행 번호만 바꿔 쓴다.
- 테스트는 `export.rs`의 기존 `tests`와 따로 `export/format_tests.rs`에 두었다.

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-core format_tests
test export::format_tests::csv_separators_quote_only_their_own_character ... ok
test export::format_tests::insert_prefix_quotes_column_names_only ... ok
test export::format_tests::json_keys_rename_repeated_names ... ok
test export::format_tests::json_number_grammar ... ok
test export::format_tests::json_values_keep_numbers_and_escape_text ... ok
test export::format_tests::source_relation_reads_single_relation ... ok
test export::format_tests::sql_literals_follow_dialect ... ok
test export::format_tests::xlsx_column_names ... ok
test export::format_tests::xlsx_dates_are_serial_numbers ... ok
test export::format_tests::xlsx_long_text_is_cut_at_cell_limit ... ok
test export::format_tests::xlsx_numbers_keep_their_digits ... ok
test export::format_tests::xlsx_text_is_escaped ... ok
test export::format_tests::xlsx_workbook_lists_sheets_and_styles ... ok

$ cargo test -p dadb-core
test result: ok. 302 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 1.64s

$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 882 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 184.55s

$ cargo fmt --all
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 25.31s
```

처음 돌렸을 때 `24:00:00`을 `Time::from_hms_micro(24, …)`로 만들려다 `None`이라 실패했다(그 함수는 23시까지). 테스트를 `Time::from_micros(86_400_000_000)`로 고쳤다. clippy는 `doc_markdown`(제품 이름 뒤 조사), `maybe_infinite_iter`·`missing_panics_doc`(`json_keys`의 끝없는 번호, `xlsx_column_name`의 `expect`)을 냈고 고쳤다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계 쓰는 작업은 줄 하나를 `String`에 모아 쓴다. XLSX는 행 하나(`<row>` … `</row>`)를 모아 압축기에 넣는다. 열 이름(`A`, `B`, …)은 시트를 열 때 한 번 만든다.
- XLSX 칸이 `Cut`이면 2단계가 센다. 시트 한도(`XLSX_MAX_ROWS`)는 열 이름 행을 포함한다.
- SQL `INSERT`의 방언은 결과를 낸 연결의 것이다(3단계에서 고정 탭에 방언을 든다).
