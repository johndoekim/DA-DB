# Task #162 1단계 보고서: core

| 항목 | 값 |
|---|---|
| 이슈 | #162 |
| 브랜치 | `task/162-sql-format` |
| 마일스톤 | P4 |
| 수행계획서 | [task_162.md](../plans/task_162.md) |
| 구현계획서 | 수행계획서 5절 |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- `core`에 `format_sql`을 두었다. 글과 고른 곳, 방언, 키워드 대소문자를 받아 바꿀 구간 하나와 넣을 글, 바꾼 뒤의 고른 곳을 돌려준다. 하지 못하면 까닭(`FormatGap`)을 돌려준다.
- 정리한 글을 다시 나눠 토큰과 주석의 글자·차례, 문장 나눔이 처음과 같은지 확인한다. 하나라도 다르면 바꾸지 않는다.
- T-SQL은 `;` 없이 이어 쓴 문장과 블록 안의 문장을 따로 정리한다. 블록의 틀(`IF`, `BEGIN … END`)은 그대로 둔다.
- 드라이버 넷의 시험에 처음 글과 정리한 글을 서버에 보내 결과를 견주는 `formatted_sql_gives_the_same_rows`를 더했다.

## 2. 계획과 달라진 점

- 결과를 `Result`가 아니라 `FormatOutcome`으로 돌려준다. 이미 정리된 글은 실패가 아니라서 따로 가린다.
- 낱말을 늘어놓는 코드가 커져 `atoms.rs`로 나눴다.
- 연결이 없을 때 대소문자를 네 방언 모두의 예약어만 맞춘다. 처음에는 `PostgreSQL` 예약어를 모두 바꿨는데, 다시 읽다가 `user`가 `MySQL`에서는 테이블 이름일 수 있고 Linux의 `MySQL`은 그 대소문자를 가린다는 것을 찾았다. 고치기 전에 실패하는 시험(`unknown_dialect_keeps_words_that_may_be_names`)을 먼저 썼다.

## 3. 테스트와 확인 결과

```text
$ cargo test -p dadb-core
test result: ok. 512 passed; 0 failed; 5 ignored
test result: ok. 2 passed; 0 failed; 0 ignored    (translations)
$ cargo test -p dadb-driver-sqlite --test query formatted_sql
test result: ok. 1 passed; 0 failed
```

PostgreSQL, MySQL, MariaDB, SQL Server에서 견준 결과는 전체 확인에서 보고 최종 보고서에 적는다.

**걸린 시간**(2026-12-26, release, `large_format_time` 세 번씩. 다른 시험이 함께 돌고 있었다)

| 글 | 시간 |
|---|---|
| 짧은 문장 여럿, 1 MB | 110~151 ms |
| `INSERT` 하나에 4만 행, 817 KB | 88~116 ms |

보통 쓰는 몇 KB 글은 이 비율이면 1 ms 안팎이다. 1 MB 글에서는 키를 누른 뒤 화면이 약 0.15초 멈춘다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 화면은 `FormatOutcome`의 세 갈래만 다룬다. 바꾸는 순서는 줄 주석(#156)과 같다.
