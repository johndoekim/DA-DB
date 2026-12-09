# Task #65 4단계 보고서: 큰 스크립트에서 커서 문장만 나누기

| 항목 | 값 |
|---|---|
| 이슈 | #65 |
| 브랜치 | `task/65-completion-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_65.md](../plans/task_65.md) |
| 구현계획서 | [task_65_impl.md](../plans/task_65_impl.md) |
| 작성일 | 2026-12-09 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **core `complete/statement_index.rs`**(`StatementIndex`, `CursorStatement`, 내보냄)
  - 커서의 문장(커서 앞 마지막 `;` 뒤부터 뒤 첫 `;`까지)을 글 전체를 나누지 않고 찾는다.
  - **검사점**: 문장 시작 자리(`;` 바로 뒤, 낱말 나누기가 깨끗한 자리)를 64 KiB마다 하나 기억한다. 10 MB 글이면 160개 안팎이다.
  - **찾기**: 커서 앞의 가장 가까운 검사점부터 커서 뒤 16 KiB까지만 나눈다. 커서 뒤의 `;`를 찾지 못하면(긴 문장, 닫히지 않은 문자열) 네 배씩 넓힌다.
    - 범위 끝에서 잘린 토큰은 그 뒤의 `;`를 삼킨다. 그래서 찾은 `;`는 글 전체를 나눈 결과와 늘 같다.
  - **글이 바뀌면**: `keep_prefix(same)`로 바뀌지 않은 앞부분 안의 검사점만 남긴다.
- **app**
  - `completion_items::suggest_in(text, cursor, trigger, names, index)`
    - 커서 문장만 문자열로 꺼내 맥락을 판정하고, 자리를 글 전체의 자리로 되돌린다.
    - 전에는 키마다 글 전체를 문자열로 바꾸고(`Rope::to_string`) 처음부터 나눴다.
    - `suggest`는 검사점 없이 부르는 테스트용이다(`#[cfg(test)]`).
  - `SqlCompletion`은 지난 글(`Rope`, 조각을 나눠 들어 싸다)과 검사점을 든다. 키마다 `same_prefix`로 지난 글과 같은 앞부분 길이를 구해 검사점을 맞춘다. 방언이 바뀌면 새로 만든다.
  - `completion::same_prefix(old, new)`: 고친 글은 고치지 않은 조각을 지난 글과 함께 쓰므로, 같은 조각은 주소만 보고 넘어간다. 글 크기만큼 바이트를 비교하지 않는다.

## 2. 계획과 달라진 점

- 계획은 core에 "같은 앞부분" 계산을 두는 것처럼 적었다. 로프(`Rope`)는 GPUI Kit 타입이라 그 계산은 app(`completion.rs`)에 두고, core는 `keep_prefix(바이트 수)`만 받는다.
- 문장 범위에 끝의 `;`를 넣는다. 커서 바로 뒤가 `;`면 공백을 붙이지 않는 규칙(`needs_space_after`)이 전과 같게 동작한다.

## 3. 테스트와 확인 결과

### 3.1 측정(release, 헤드리스 측정 테스트)

`cargo test -p dadb-app --release -- --ignored big_script_suggest_time ten_thousand_relations_suggest_time --nocapture`

- 글: `INSERT … VALUES (…); -- 주문` 줄을 1 MB·10 MB가 되게 잇고, 맨 끝에 `SELECT u. FROM users u`를 둔다. 커서는 `u.` 뒤다.
- 고치기 전(3단계 커밋, 처음부터 나눔)

| 글 | 중앙값 | 최대 |
|---|---|---|
| 1 MB | 9.18 ms | 10.61 ms |
| 10 MB | 88.51 ms | 103.11 ms |
| 관계 1만 개(`SELECT * FROM t`) | 1.43 ms | 2.02 ms |

- 고친 뒤
  - 같은 실행 안에서 검사점 없이(처음부터) 부른 것과, 에디터처럼 검사점을 들고 맨 끝 문장에서 글자를 하나씩 40번 친 것을 비교했다.
  - 이번 실행은 PC가 더 바빴다. 관계 1만 개 측정이 1.43 → 3.70 ms로 늘었다. 그래서 고치기 전 실행과 절댓값을 비교하지 않고 같은 실행 안에서 비교한다.

| 글 | 검사점 없이(처음부터) 중앙값 | 검사점, 키마다 중앙값 | 검사점, 키마다 최대 |
|---|---|---|---|
| 1 MB | 22.72 ms | 1.29 ms | 35.63 ms |
| 10 MB | 145.22 ms | 1.38 ms | 183.22 ms |

- 판단
  - 키마다의 비용이 글 크기와 상관없어졌다(1 MB와 10 MB가 1.3 ms 안팎).
  - 최대는 첫 키다. 검사점이 없어 글을 한 번 끝까지 나눈다. 파일을 연 뒤나 맨 앞을 고친 뒤 맨 끝에서 처음 칠 때 한 번 생긴다.
  - 관계 1만 개 측정(3.70 ms)은 같은 실행의 부하 탓이다. 3단계 커밋에서 잰 값은 1.43 ms로 #25(1.4 ms)와 같았다. 범위 판정(2·3단계)이 늘린 비용은 없다.

### 3.2 테스트

- core `statement_index`
  - `statement_around_cursor`: 문자열·주석 안의 `;`
  - `matches_full_lexing_after_random_edits`: 400 KB 글을 무작위로 200번 고치며(넣기·지우기, 문자열·주석·달러 따옴표 안팎) 검사점으로 찾은 문장이 글 전체를 나눈 결과와 같다.
  - `long_statement_widens_window`: 범위를 넘는 문자열
- app `completion::tests::same_prefix_stops_at_first_change`: 고친 자리, 같은 글, 짧은 글, 글자 중간
- `cargo test -p dadb-app -- completion`: 35개, `cargo test -p dadb-core --lib complete`: 47개 통과
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test -j 4 --workspace --no-fail-fast`(Docker 켬): 통과 1,419, 실패 0, 제외 19(측정 테스트 하나가 늘었다)
  - MySQL `read_only` 묶음의 5개가 컨테이너 시작 시간 초과로 실패했다. `--test-threads=1`로 다시 돌려 8개 모두 통과했다(위 수에 넣었다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 에디터마다 지난 글(`Rope`) 하나를 더 든다. 고친 조각 밖은 지금 글과 나눠 들어 작다. 글 전체를 바꾸면(파일 열기) 다음 후보를 만들 때까지 옛 글을 든다.
- 5단계 화면 확인과 문서(아키텍처 "자동완성" 절의 성능)에 이 값을 적는다.
