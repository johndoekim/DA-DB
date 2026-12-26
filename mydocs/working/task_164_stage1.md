# Task #164 1단계 보고서: core와 드라이버 시험

| 항목 | 값 |
|---|---|
| 이슈 | #164 |
| 브랜치 | `task/164-generate-sql` |
| 마일스톤 | P4 |
| 수행계획서 | [task_164.md](../plans/task_164.md) |
| 구현계획서 | 수행계획서 5절 |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- `statement_template`이 테이블의 열로 `INSERT`, `UPDATE`, `DELETE` 틀을 만든다. 값 자리는 `:열이름`이고, 조건은 기본 키다. 기본 키가 없으면 비운 `WHERE`로 끝난다.
- `in_list`가 값들을 `IN` 목록으로 쓴다. 겹치는 값과 NULL은 빼고, 뺀 NULL의 수를 함께 돌려준다.
- 셀 편집의 `EditTarget`에 `select_rows_sql`(행들을 읽는 `SELECT`)과 `settable`(고칠 수 있는 열인지)을 더했다. 조건을 쓰는 코드는 셀 편집의 `UPDATE`·`DELETE`와 같은 것이다.
- Markdown 칸을 쓰는 함수를 `export/markdown.rs`에 두었다. 표가 깨지거나 모양이 바뀌는 글자를 막는다.
- 네 드라이버가 함께 쓰는 시험 `made_sql_hits_its_rows`를 두었다.

## 2. 계획과 달라진 점

- 넣을 값이 하나도 없는 테이블(열이 자동 번호뿐)의 `INSERT`는 `DEFAULT VALUES`로 쓴다. MySQL은 `() VALUES ()`다. 셀 편집의 새 행과 같다.
- SQLite의 자동 번호 열은 `INSERT` 틀에 들어간다. SQLite는 그 열에 값을 직접 줄 수 있다. 필요 없으면 지운다.

## 3. 테스트와 확인 결과

```text
$ cargo test -p dadb-core
test result: ok. 541 passed; 0 failed; 6 ignored
$ cargo test -p dadb-driver-{sqlite,postgres,mysql,sqlserver} --test edit
모두 통과(실패 0)
$ cargo clippy --workspace --all-targets -- -D warnings
통과
```

드라이버 시험은 테이블 셋(자동 번호 키, 두 열 키, 글자 키)에 틀의 자리를 값으로 채운 문장을 보내, 그 행만 들어가고 바뀌고 지워지는 것을 본다. `select_rows_sql`과 `IN` 목록도 서버에서 고른 행만 읽는다. SQLite, PostgreSQL, MySQL, MariaDB, SQL Server에서 돌렸다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 틀은 열을 알아야 만든다. 화면은 트리 연결에 열을 물어야 한다.
