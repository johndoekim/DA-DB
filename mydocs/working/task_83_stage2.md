# Task #83 2단계 보고서: 앱 - 형식별 파일 쓰기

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

- `crates/app/src/csv_export.rs`를 `crates/app/src/export.rs`로 옮기고(`git mv`) 형식마다 쓰도록 나눴다.
  - `ExportFile`(이전 `CsvFile`): `create(경로, .part, &ExportSpec)`, `write_header`, `write_rows`, `write_chunk`, `finish() -> (경로, WriteNotes)`, `abandon`. 안은 `Body::Text(TextBody)` 또는 `Body::Xlsx(XlsxBody)`이고, 떨어뜨리면(`Drop`) `.part`를 지운다.
  - 쓰는 작업 `start(경로, ExportSpec, 열, 보이는 열, 필터, executor)`. 끝나면 `FromWriter::Done { path, rows, notes }`.
- `export/format.rs`(새): 형식과 선택지.
  - `ExportFormat { Csv, Json, Sql, Xlsx }`: 확장자, 창에 보일 이름(`CSV`, `JSON`, `SQL INSERT`, `XLSX(엑셀)`), 알림 이름과 조사(`CSV로`, `JSON으로`, `SQL INSERT를`, `XLSX로`).
  - `CsvEncoding { Utf8Bom, Utf8, Cp949 }`, `separator_label`, `ExportSpec { Csv { separator, encoding }, Json, Sql { table, dialect }, Xlsx }`.
  - `WriteNotes { replaced, cut, sheets }`, `default_file_name(시각, 형식)` → `result_20261126_090503.json`.
  - 창(3단계)에서 쓰는 것이라 지금은 모듈에 `#[expect(dead_code, reason = …)]`을 붙였다.
- `export/text.rs`(새): CSV·JSON·SQL 줄을 `String` 하나에 모아 쓴다.
  - CSV: 고른 구분자, UTF-8 BOM이면 BOM을 먼저 쓴다. CP949이면 줄을 `encoding_rs` EUC-KR 인코더로 바꾸고, 바꿀 수 없는 글자는 `?`로 쓰고 센다.
  - JSON: `[`, 행마다 `{"열":값,…}` 한 줄, 끝 `]`. 행이 없으면 `[]`. 열 이름은 `json_keys`로 겹치지 않게 한다.
  - SQL: 행마다 `insert_prefix` + `write_sql_literal` 값 + `);`.
- `export/zip.rs`(새): 스트리밍 ZIP 쓰기 `ZipWriter`. 항목마다 로컬 머리를 크기·CRC 없이 쓰고(일반 플래그 3번 비트) 압축한 뒤 데이터 서술자로 CRC와 크기를 쓴다. 압축은 `flate2::Compress`(raw deflate, 빠른 단계), CRC는 `flate2::Crc`. 끝에 중앙 디렉터리. 항목 크기나 파일 위치가 4 GiB를 넘으면 에러다(`ZIP64` 없음). 날짜는 내보낸 시각의 DOS 형식.
- `export/xlsx.rs`(새): `XlsxBody`. 고정 부분(`[Content_Types].xml`, `_rels/.rels`, `xl/styles.xml`)을 먼저 쓰고 시트를 하나씩 연다. 행이 `XLSX_MAX_ROWS`(머리글 포함)에 닿거나 시트 XML이 4 GiB 가까이 되면 다음 시트(`결과 2`, …)를 머리글부터 연다. 끝에 `xl/workbook.xml`과 그 관계 파일을 쓴다. 16,384열을 넘으면 에러다. 잘린 칸과 시트 수를 `WriteNotes`로 돌려준다.
- `query_state.rs`: 알림 문구가 형식 이름을 쓴다(`JSON으로 1,500행을 내보냈다`, `SQL INSERT를 쓰지 못했다: …`, `XLSX 내보내기를 취소했다`). 내보내는 상태(`Exporting`, `ExportFinishing`, `ExportFailed`)가 형식을 든다. `WriteNotes`를 덧붙인다: `· CP949로 바꿀 수 없는 글자 N개를 ?로 썼다`, `· 32,767자를 넘는 칸 N개를 잘랐다`, `· 시트 N개로 나눴다`.
- `result_panel.rs`: 지금 메뉴(`CSV로 내보내기…`)는 `ExportSpec::CSV`로 같은 길을 탄다. 파일 이름 기본값과 알림이 형식을 따른다.
- 의존성: 앱에 `flate2`(이미 GPUI의 resvg와 MySQL 드라이버가 같은 버전·순수 Rust 백엔드로 실행 파일에 넣고 있다). 개발 전용으로 `zip`(쓴 XLSX를 다른 구현으로 읽어 본다, flate2 백엔드만)과 `serde_json`.
- 드라이버 왕복 테스트: `crates/drivers/{postgres,mysql,sqlite}/tests/query.rs`에 `insert_statements`(결과를 앱과 같은 `insert_prefix`·`write_sql_literal`로 `INSERT` 글로 바꾼다)와 `insert_export_round_trips`를 넣었다. 같은 정의의 빈 테이블에 실행한 뒤 원래 테이블과 행을 견준다.
  - PostgreSQL: 글자(`'`·`\`·줄바꿈·한글), `bytea`(빈 것 포함), `float8`·`float4`의 NaN·±Infinity, `numeric` 큰 수·NaN, `bool`, 기원전 날짜, `timestamp`의 infinity, `timestamptz`(+09로 씀)·-infinity, `time`, `timetz`, 음수 `interval`, `uuid`, `jsonb`·`json`(공백 보존), `int[]`·`text[]`(따옴표, 쉼표, NULL, `"NULL"`, 빈 글자), `int4range`(empty 포함), `inet`, 예약어 열 `"select"`, `char(3)`, `bigint` 끝값.
  - MySQL·MariaDB(최신·이전 넷): 글자(`'`·`\`·줄바꿈·한글·NUL), `BLOB`·`VARBINARY`(빈 것 포함), `DOUBLE` 1e308, `FLOAT`, `DECIMAL(30,10)`, `BOOL`, `DATE`·`DATETIME(6)`·`TIMESTAMP(6)`, 음수와 838시간 `TIME(6)`, `YEAR`, `JSON`, `ENUM`, `SET`, `BIT(8)`, 예약어 열 `` `select` ``, `BIGINT UNSIGNED` 끝값.
  - SQLite: 글자, `BLOB`(빈 것 포함), `REAL` ±무한대(`9e999`), `DECIMAL`, 예약어 열, 타입 없는 열(정수·글자·바이트).

## 2. 계획과 달라진 점

- 드라이버 왕복 테스트는 새 파일 `insert_export.rs` 대신 각 드라이버의 `tests/query.rs`에 넣었다. PostgreSQL은 테스트마다 컨테이너를 띄우고 MySQL은 `checks`가 서버 넷을 한 번씩 띄우므로, 새 테스트 바이너리와 컨테이너를 늘리지 않으려고 했다. MySQL은 `checks`의 하위 검사로 들어갔다.
- 형식 이름은 `ExportFormat::SqlInsert` 대신 `ExportFormat::Sql`로 했다. 화면과 알림 글자는 계획대로 `SQL INSERT`다.
- PostgreSQL 왕복 테스트에서 `macaddr`·`varbit`를 뺐다. 드라이버가 해석하지 않는 타입은 화면처럼 `(macaddr)` 같은 타입 이름 글자가 값이고(기존 동작), 내보내기도 그 글자를 쓴다. SQL `INSERT`에서는 그 글자를 넣는 문장이 서버 에러로 실패해 조용히 틀린 값이 들어가지 않는다. 최종 보고서의 남은 일에 적는다.

## 3. 테스트와 확인 결과

```
$ cargo test -p dadb-app export
test result: ok. 63 passed; 0 failed; 0 ignored; 0 measured; 837 filtered out

$ cargo test -p dadb-driver-sqlite --test query insert_export
test insert_export_round_trips ... ok

$ cargo test -p dadb-driver-postgres --test query insert_export
test insert_export_round_trips ... ok

$ cargo test -p dadb-driver-mysql --test query -- mysql_latest mariadb_latest
test mariadb_latest ... ok
test mysql_latest ... ok
$ cargo test -p dadb-driver-mysql --test query -- mysql_previous mariadb_previous
test result: ok. 2 passed; 0 failed

$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 893 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 181.17s

$ cargo fmt --all --check
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 17.92s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 07s

$ cargo test --workspace -- --test-threads=4    (Docker)
test result: ok. 893 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 197.04s   (dadb-app)
test result: ok. 302 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 2.59s     (dadb-core)
테스트 묶음 55개, 1,777개 통과, 실패 0, 무시 21
```

처음 PostgreSQL 왕복 테스트는 `macaddr` 열에서 `invalid input syntax for type macaddr: "(macaddr)"`로 실패했다(2절). clippy는 `doc_markdown`(`ZIP64`, `GiB` 뒤 조사), `format_push_string`(알림 덧붙이기를 `write!`로), 테스트의 `assert!(…is_empty())`와 10진 비트 연산을 냈고 고쳤다. 2단계 테스트가 `set_sheet_rows`·`set_max_rows`를 써서 그 dead code 경고는 없어졌다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 창은 `ExportSpec`을 만들어 지금의 `export_to(경로, spec, …)`에 넘긴다. `format` 모듈의 `dead_code` 예외는 3단계에서 지운다.
- SQL `INSERT` 방언은 결과를 낸 연결의 것이어야 한다. 3단계에서 고정 탭이 방언을 들게 한다.
- 4단계 다시 실행 내보내기도 같은 `ExportFile`과 `start`를 쓴다.
