# Task #28 1단계 보고서: core SQLite 방언과 공통 규칙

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

core에 `SqlDialect::Sqlite`를 더했다. DB 없이 단위 테스트한다.

- **낱말 나누기**(`sql_check/lexer/sqlite.rs`, 새 파일): SQLite 토크나이저 규칙. 식별자 `"…"`·`` `…` ``·`[…]`, 문자열 `'…'`·`X'…'`, `\n`에서만 끝나는 `--` 주석, 중첩하지 않는 `/* */`. BOM은 공백으로 본다.
- **문장 나누기**(`sqlite_statement_ranges`): `CREATE [TEMP|TEMPORARY] TRIGGER`의 `BEGIN`이 본문을 열고 `;` 바로 뒤의 `END`가 닫는다. `EXPLAIN [QUERY PLAN]`이 앞에 붙은 것도 같다.
- **판별**: `UPDATE OR … t`, `ALTER TABLE … DROP [COLUMN]`(다른 방언의 예외 낱말 `IDENTITY`·`EXPRESSION`은 SQLite에서 열 이름이라 뺐다), 실행하지 않는 `EXPLAIN`, 읽는 `PRAGMA`와 쓰는 `PRAGMA`, 늘 거짓인 `lifts_read_only`(파일을 읽기 전용으로 열어 풀 길이 없다).
- **이름**: `"…"` 따옴표, 예약어 73개(`SQLITE_RESERVED`), 자동완성 키워드 147개(`SQLITE_COMPLETION_KEYWORDS`), ASCII 대소문자를 가리지 않는 이름 비교, `[…]` 이름 읽기.
- **에러 표시**(`error.rs`): SQLSTATE가 빈 글자면 쓰지 않는다. `near "x": syntax error (에러 1)`. 번호도 없으면 문구만이다. PostgreSQL·MySQL의 표시는 그대로다.
- **정렬**(`value/order.rs`): `Int`와 `Float`를 수로 비교한다. 정수를 실수로 바꾸지 않고 정수 부분과 소수 부분을 나눠 정확히 비교한다(2^53을 넘는 정수도 순서가 맞다). `Decimal`은 그대로다.

**키워드를 모은 방법**: 내장할 SQLite 3.54.1에서 `sqlite3_keyword_name`으로 147개를 모으고, 단어마다 따옴표 없이 별칭, 테이블 이름, 열 이름, 열 참조, `UPDATE … SET`, 테이블 별칭으로 써 보았다. 한 번이라도 문법 오류이거나 다른 뜻으로 읽힌 64개가 예약어다. 조인 낱말과 `WINDOW`·`INDEXED` 9개는 SQLite가 이름으로도 받지만, `FROM t LEFT JOIN u`의 `LEFT`를 `t`의 별칭으로 읽지 않게 더했다.

## 2. 계획과 달라진 점

없음.

## 3. 테스트와 확인 결과

구현 전 `cargo test -p dadb-core`: `no variant, associated function, or constant named 'Sqlite' found for enum 'SqlDialect'`로 컴파일 실패.

구현 뒤:

```
cargo test -p dadb-core
test result: ok. 171 passed; 0 failed; 2 ignored

cargo fmt --all -- --check        # 종료 코드 0
cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile

cargo test --workspace --no-fail-fast   # 종료 코드 0, Docker 통합 테스트 포함
30 실행 파일 826 passed 0 failed 12 ignored
```

전체 테스트를 시작한 뒤 문서 주석 다섯 줄의 낱말을 고쳤다(`doc_markdown`이 "SQLite는"처럼 조사를 붙인 제품 이름을 거른다). 코드는 그대로이고, 고친 뒤 fmt·clippy와 core 테스트를 다시 돌렸다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 드라이버는 `ServerError.sqlstate`를 빈 글자로 둔다.
- 키워드 목록이 내장 SQLite와 맞는지 2단계 `keywords.rs`가 확인한다.
