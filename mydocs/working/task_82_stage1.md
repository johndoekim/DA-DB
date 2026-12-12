# Task #82 1단계 보고서: core - COPY 해석, 읽기 판정, 서버 정렬 SQL

| 항목 | 값 |
|---|---|
| 이슈 | #82 |
| 브랜치 | `task/82-result-table-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_82.md](../plans/task_82.md) |
| 구현계획서 | [task_82_impl.md](../plans/task_82_impl.md) |
| 작성일 | 2026-12-12 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/core/src/copy_out.rs`(새): `COPY … TO STDOUT`이 보내는 줄을 값으로 푼다.
  - `CopyFormat { Text, Csv }`, `CopyOptions { format, delimiter, null, header, quote, escape }`(`CopyOptions::defaults(형식)`: text는 탭·`\N`, csv는 쉼표·빈 칸·`"`).
  - `CopyLayout { Columns(CopyOptions), Lines, Binary }`. `Lines`는 선택지를 읽지 못해 줄 하나를 한 칸에 보인다.
  - `decode_copy_line(줄 바이트, 모양, 값 목록)`: 끝 `\n`을 떼고 값을 더한다.
    - text: 구분자로 나누고(이스케이프한 구분자는 값), 풀기 전 글자가 NULL 글자와 같으면 NULL. `\b \f \n \r \t \v`, 8진수 세 자리, `\x` 16진수 두 자리를 바이트로 푼다(바이트 여러 개가 UTF-8 글자 하나가 된다).
    - csv: 따옴표 안의 구분자·줄바꿈은 값, 이스케이프 글자 뒤의 따옴표는 따옴표 글자. 따옴표 없는 칸이 NULL 글자와 같으면 NULL, 따옴표로 감싼 빈 칸은 빈 글자.
    - 잘못된 UTF-8 바이트는 대체 글자다.
- `crates/core/src/sql_check/copy.rs`(새): `COPY` 문장 읽기.
  - `Statement::copy_layout`: `TO STDOUT` 뒤의 선택지. 새 문법 `[WITH] ( 이름 [값] [, …] )`과 옛 문법(`BINARY`, `DELIMITER [AS] 'c'`, `NULL [AS] 's'`, `CSV`, `HEADER`, `QUOTE [AS] 'c'`, `ESCAPE [AS] 'c'`, `FORCE QUOTE …`), 아주 옛 문법 `COPY BINARY t`를 읽는다. 값은 단어·숫자·문자열(`'…'`, `E'…'`, 달러 따옴표)이다. 구분자·따옴표·이스케이프는 한 바이트 글자만 받는다. 출력 모양에 영향이 없는 선택지(`FREEZE`, `FORCE_QUOTE`, `ENCODING`, `ON_ERROR` 등)는 건너뛰고, 모르는 선택지나 값이면 `Lines`다. 이스케이프를 따로 정하지 않으면 따옴표를 따라간다(서버와 같다).
  - `Statement::copy_source`: 같은 열을 내는 조회. `COPY (쿼리)` → 그 쿼리, `COPY t (a, b)` → `SELECT a, b FROM t`, `COPY t` → `SELECT * FROM t`. 이름 뒤 괄호가 열 목록 모양(이름과 쉼표가 번갈아 옴)이 아니거나 뒤에 `TO`가 없으면 `None`이다. 드라이버가 이 조회를 준비하다 실패하면 그 에러를 알리므로, 잘못 만든 조회가 서버의 `COPY` 문법 오류를 가리지 않게 한다.
  - `Statement::copy_reads`: `COPY t TO STDOUT`과 `COPY (읽기 쿼리) TO STDOUT`은 읽기다.
- `crates/core/src/sql_check/sort.rs`(새): `server_sort_sql(문장, 방언, 열 정보, 결과 열, 방향)`.
  - 문장 하나인 읽기 문장 중 `SELECT`·`VALUES`·`TABLE`과 이들을 본문으로 하는 `WITH`만 `SELECT * FROM (\n문장\n) AS dadb_sorted ORDER BY 번호 ASC|DESC`로 감싼다.
  - `SELECT … INTO`, 괄호 안의 쓰기, 행을 잠그는 `FOR UPDATE`·`FOR NO KEY UPDATE`·`FOR SHARE`·`FOR KEY SHARE`·MySQL `LOCK IN SHARE MODE`, `EXPLAIN`·`SHOW`·`PRAGMA`·`COPY`, 문장 여럿, 결과 밖의 열은 `None`이다.
  - MySQL 서버는 감싼 조회에서 열 이름이 겹치면(대소문자 무시) 거절하므로 그때도 `None`이다.
  - 범위는 실행 주석(`/*! … */`)의 닫는 표시까지 넣는다. 끝 줄 주석은 문장 밖이고, 가운데 줄 주석이 `)`를 삼키지 않게 줄을 바꿔 감싼다.
- `crates/core/src/sql_check/mod.rs`
  - `ClientCopy::BinaryToStdout`. `client_copy`는 `binary` 형식의 `COPY … TO STDOUT`이면 이것을 돌려준다.
  - 공개 함수 `copy_layout(sql)`, `copy_source_query(sql)`(처음 찾은 `COPY … TO STDOUT` 문장을 본다).
  - `is_read_at`: 문장 처음의 `COPY`는 `copy_reads`로 판정한다. 괄호 안의 쓰기는 지금처럼 `is_read`가 먼저 막는다.
  - `is_read_only_sql` 설명에 `COPY … TO STDOUT`을 더했다.
- `crates/core/src/lib.rs`: `CopyFormat`, `CopyLayout`, `CopyOptions`, `decode_copy_line`, `copy_layout`, `copy_source_query`, `server_sort_sql`을 내보낸다.
- 테스트: `crates/core/src/copy_out/tests.rs`(6개), `crates/core/src/sql_check/copy_sort_tests.rs`(11개).

## 2. 계획과 달라진 점

- **줄은 바이트로 받는다.** 계획은 `decode_copy_line(line: &str, options: &CopyOptions, …)`이었다. 서버가 보내는 것은 바이트이고, text 형식의 8진·16진 이스케이프는 바이트라서 풀고 나서 UTF-8로 읽어야 한다. `line: &[u8]`, `layout: &CopyLayout`을 받는다. 구분자·따옴표·이스케이프도 `char`가 아니라 `u8`이다(서버도 한 바이트 글자만 받는다).
- **`CopyLayout`에 `Binary`를 두었다.** 계획의 `copy_layout(sql) -> CopyLayout`은 `Option<CopyLayout>`이다. `COPY … TO STDOUT` 문장이 아니면 `None`이다. `binary`를 판별하는 곳이 한 군데(`copy_layout`)라서 `client_copy`도 이것으로 `BinaryToStdout`를 정한다.
- **`server_sort_sql`이 열 정보를 받는다.** MySQL에서 열 이름이 겹치는지 보려면 결과 열이 필요하다. 화면이 따로 보지 않고 이 함수가 판정한다.
- 실패를 먼저 확인하지 않았다. 테스트와 구현을 같은 차례에 쓰고 함께 돌렸다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-core: 287 passed; 0 failed; 3 ignored  (1단계 전 270)
  copy_out::tests: text_splits_on_tab_and_reads_null, text_unescapes_backslashes,
    text_with_custom_delimiter_and_null, csv_reads_quotes_and_null,
    csv_with_escape_other_than_quote, lines_keep_whole_line
  sql_check::copy_sort_tests: copy_layout_reads_defaults_and_old_syntax,
    copy_layout_reads_option_list, copy_layout_finds_binary,
    unknown_copy_options_keep_whole_lines, copy_layout_is_none_without_stdout,
    copy_source_query_matches_copy_columns, copy_to_stdout_of_reads_is_read,
    server_sort_wraps_reads, server_sort_refuses_other_statements,
    mysql_refuses_duplicate_column_names, mysql_executable_comment_stays_whole
cargo fmt --all: 적용
cargo clippy --workspace --all-targets -- -D warnings: 통과
```

```
cargo test --workspace -- --test-threads=4 (Docker 켬)
  "test result:" 줄 50개: 1,701 passed; 0 failed; 21 ignored
```

전체 실행 뒤 `copy_source`가 열 목록을 더 엄격히 보게 고쳤다(이름과 쉼표가 번갈아 와야 한다, `COPY f(1, 3) TO STDOUT`은
`None`). 그 뒤 `cargo test -p dadb-core`(287 passed)와 core clippy를 다시 돌렸다. 바뀐 함수는 아직 core 밖에서 쓰지 않는다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계 드라이버는 `client_copy`가 `ToStdout`일 때 `copy_layout`(없으면 `Lines`)과 `copy_source_query`로 열을 정한다. `BinaryToStdout`와 `FromStdin`은 지금처럼 실행 전에 거절한다.
- 지금 PostgreSQL 드라이버는 `COPY … TO STDOUT`을 아직 거절한다. 읽기 판정만 바뀌어 읽기 전용 연결에서도 같은 거절 문구가 나온다. 2단계에서 결과로 바뀐다.
