# Task #64 1단계 보고서: core 비밀값 가리기

| 항목 | 값 |
|---|---|
| 이슈 | #64 |
| 브랜치 | `task/64-run-history` |
| 마일스톤 | P2 |
| 수행계획서 | [task_64.md](../plans/task_64.md) |
| 구현계획서 | [task_64_impl.md](../plans/task_64_impl.md) |
| 작성일 | 2026-12-09 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `dadb_core::mask_secrets(sql, dialect) -> Cow<str>`(`sql_check/secrets.rs`). 실행 기록에 남기기 전에 비밀값일 수 있는 문자열 값을 `'***'`(`MASKED_VALUE`)로 바꾼다.
  - 비밀번호 낱말이 있는 문장은 그 문장의 모든 문자열 값(달러 따옴표, MySQL 큰따옴표 문자열 포함)을 바꾼다.
    - 모든 방언: `PASSWORD`, `…_PASSWORD`
    - MySQL: `IDENTIFIED`
    - SQLite: `PRAGMA key`·`rekey`·`hexkey`·`hexrekey`, `ATTACH … KEY`
  - 그 밖의 문장은 연결 문자열처럼 보이는 값만 바꾼다. `password=`·`pwd=`(사이 공백 허용)가 들었거나 `scheme://user:secret@host` 꼴인 값이다.
  - 문장은 `;`마다 따로 본다. 낱말은 낱말 나누기(`lexer`)의 단어 토큰만 보므로 문자열·주석·따옴표 식별자 안의 낱말은 보지 않는다.
  - 바꿀 것이 없으면 빌린 글을 그대로 돌려준다(할당 없음).
- 한계를 모듈 문서에 적었다.
  - 낱말 없이 값만 넘기는 비밀(`SELECT set_secret('…')`)과 주석 안의 비밀번호는 가리지 않는다.
  - `password` 열을 읽는 문장은 값을 지나치게 가린다. 안전한 쪽이다.

## 2. 계획과 달라진 점

- `scheme://user:secret@host` 꼴의 주소를 더했다. 계획에는 `password=`만 있었는데, PostgreSQL `dblink`와 FDW는 URI 연결 문자열도 받는다.
- SQLite의 `key`는 흔한 열 이름이라 `PRAGMA`·`ATTACH` 문장에서만 본다(테스트로 고정).

## 3. 테스트와 확인 결과

- `sql_check/secrets_tests.rs`: 7개 테스트(PostgreSQL 비밀 문장, 연결 문자열, 가리지 않는 경우, 여러 문장, MySQL, SQLite, 빌림)
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace --no-fail-fast`(Docker 켬): 통과 1339, 실패 0, 제외 18

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계 기록 파일은 가린 글을 받는다. 가리기는 3단계 상태 기계가 기록을 만들 때 부른다.
