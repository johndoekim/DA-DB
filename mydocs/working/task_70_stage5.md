# Task #70 5단계 보고서: 측정, 문서, 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #70 |
| 브랜치 | `task/70-result-column-source` |
| 마일스톤 | P2 |
| 수행계획서 | [task_70.md](../plans/task_70.md) |
| 구현계획서 | [task_70_impl.md](../plans/task_70_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 실행 파일 크기

`cargo build --release -p dadb-app`의 `dadb-app.exe`를 비교했다. 앱은 띄우지 않았다.

- `main`(cc0ec07)은 별도 작업 트리에서 빌드했다.
- 브랜치는 4단계 커밋(58c02a8)을 빌드했다.

| 빌드 | 바이트 |
|---|---|
| `main` | 55,557,632 |
| 브랜치(4단계) | 55,646,208 |
| 차이 | +88,576 (+0.16%) |

- 늘어난 것은 드라이버가 출처를 채우는 코드, `column_origins`, MySQL 제약 조회, SQLite 열 메타데이터 함수다.
- core의 판별·문장 함수는 앱이 아직 부르지 않아 링커가 버린다.
- 최종 검토 뒤의 수정은 SQL 글자와 분기 몇 개다. 크기에 주는 영향은 무시할 만하다.

### 문서

- `mydocs/tech/architecture.md`
  - Driver trait 블록에 `column_origins`를 넣었다.
  - "결과 열의 출처" 항목을 더하고, `ColumnInfo` 설명에 `origin`을 더했다.
  - 새 절 "셀 편집 준비"
    - 화면이 밟을 차례
    - 출처
    - 고칠 수 있는 결과
    - 키
    - 바꾸는 SQL
    - #71이 알아야 할 것
  - 드라이버 셋의 "연결과 실행"에 출처를 채우는 방법을 적었다.
  - MySQL 카탈로그의 제약 열 설명을 고쳤다(`STATISTICS`).
  - 내보내기의 SQL `INSERT`에 MySQL 0000년 표기를 적었다.
- `mydocs/tech/roadmap.md`: #70 메모를 남겼다. #71은 "셀 편집 준비"의 "#71이 알아야 할 것"을 본다.

### 최종 검토

서브에이전트에게 브랜치 전체(`git diff main...HEAD`)를 맡겼다.

- 기능의 뜻과 "다른 행을 바꾸는 것이 가장 나쁜 버그"라는 기준만 주었다. 내 결론은 주지 않았다.
- 서브에이전트는 SQLite로 따로 만든 확인 프로그램에서 일부를 실행해 확인했다.

| # | 지적 | 처리 |
|---|---|---|
| 1 | SQLite 엔진은 결과 열 자리의 스칼라 서브쿼리(`(SELECT name FROM e x WHERE x.id = e.id + 1)`)에도 `e.name`을 출처로 준다. 그 열을 고치면 다른 행(`WHERE id = 1`)이 바뀐다 | **고침.** core `source_relation_name`이 맨 바깥 `FROM` 앞에 `SELECT`가 또 있으면 `None`이다(`NotOneRelation`). PostgreSQL·MySQL·MariaDB 서버는 출처를 주지 않는 것도 테스트로 확인했다 |
| 2 | PostgreSQL 상속 부모를 읽으면 자식 행도 나오고, 부모의 기본 키는 자식 행을 가리지 못한다. `UPDATE`·`DELETE`가 두 행을 바꾼다 | **고침.** `column_origins`가 `relkind = 'r' AND relhassubclass`인 테이블의 이름을 찾지 않는다(출처 없음, `NoTableColumns`). 선언적 파티션 부모는 고칠 수 있다(테스트) |
| 3 | SQLite `temp` 뷰가 같은 이름의 `main` 테이블을 가리면 판별이 통과한다 | **한계로 둠.** 3단계부터 문서에 적은 한계다. #71이 저장할 때 에디터 연결에서 `pragma_table_list`로 볼 수 있다고 적었다 |
| 4 | SQLite에서 열은 `NOCASE`이고 고유 제약은 `COLLATE BINARY`면, `WHERE code = 'abc'`가 `'ABC'` 행까지 지운다 | **고침.** SQLite 방언의 글자 키 값에 `COLLATE BINARY`를 붙인다 |
| 5 | MySQL `0000-01-01`은 드라이버가 천문 연도 0년으로 읽어 `'0001-01-01 BC'`로 쓴다. MySQL 서버는 이를 0001년으로 읽는다 | **고침.** MySQL 방언에서 천문 연도 0년은 `'0000-…'`로 쓴다(내보내기도 같다). 고치기 전에는 MariaDB가 0001년 행을 고쳤고 MySQL은 에러였다(변이 확인) |
| 6 | 단정밀도 실수 키는 맞는 행이 없다 | 다른 행을 고치지 않고 0행이다. 문서의 "실수·시각 키"에 있다 |
| 7 | PostgreSQL 기본 키 열을 인덱스의 열(`indkey`)로 봐 `INCLUDE` 열도 키가 된다 | **고침.** 제약의 열(`conkey`)로 본다. #68부터 트리의 기본 키 표시도 그랬다 |
| 8 | MySQL 제약 열 칸이 빈 키 부분(식 글자를 읽지 못한 서버)은 키를 짧게 만든다 | **고침.** 그런 기본 키·고유 제약은 내지 않는다(단위 테스트) |
| 9 | MySQL 임시 테이블이 테이블을 가림, `TIMESTAMP` 서머타임, PostgreSQL 에디터 연결의 커밋하지 않은 DDL | "#71이 알아야 할 것"에 적었다 |
| 권고 | #71은 저장을 트랜잭션 안에서 하고, 영향받은 행이 1이 아니면 되돌린다 | "#71이 알아야 할 것"의 첫 줄로 적었다 |

더한 테스트:

- core
  - 결과 열 자리 서브쿼리 둘은 고칠 수 없다.
  - `WHERE`의 서브쿼리는 고칠 수 있다.
  - SQLite 글자 키의 `COLLATE BINARY`
  - MySQL 0000년 날짜·시각 표기
- SQLite
  - 서브쿼리 열의 출처(엔진 동작을 고정)와 `NotOneRelation`
  - `text_keys_compare_bytes`
- PostgreSQL
  - 상속 부모 → `NoTableColumns`, 자식 → `NoKey`
  - `partitions_and_included_columns`
- MySQL(네 서버)
  - 서브쿼리 열의 출처는 없다.
  - 서브쿼리 → `NotOneRelation`
  - 0000년 날짜 키
  - `edits`가 100줄을 넘어 고칠 수 없는 결과를 `cannot_be_edited`로 나눴다.
- MySQL 단위 테스트: 열 칸이 빈 고유 제약은 내지 않는다.

변이 확인. 고친 곳을 되돌리고 테스트를 돌린 뒤 원본으로 되돌렸다(`cmp`로 같음을 확인).

```
M7: 결과 열 자리 서브쿼리 검사 끄기 → SQLite results_that_cannot_be_edited FAILED
M8: COLLATE BINARY 빼기 → SQLite text_keys_compare_bytes FAILED
M9: relhassubclass 조건 빼기 → PostgreSQL results_that_cannot_be_edited FAILED
M10: 기본 키 열을 indkey로 → PostgreSQL partitions_and_included_columns FAILED
M11: MySQL 0000년 표기 끄기 → MySQL 9.7·8.4(에러), MariaDB 12.3·11.8(0001년 행을 고침) FAILED
```

## 2. 계획과 달라진 점

- 최종 검토로 #68·#83의 코드도 조금 고쳤다.
  - PostgreSQL 기본 키 열 조회: 트리의 기본 키 표시도 바뀐다.
  - MySQL 제약 열의 빈 칸 처리
  - MySQL 방언의 0000년 표기: 내보내기도 바뀐다.
  - 모두 #70의 키와 문장이 기대는 곳이다.
- 실행 파일 크기는 최종 검토 수정 전(4단계 커밋)에서 쟀다. 수정이 작아서다.

## 3. 테스트와 확인 결과

```
$ cargo fmt --all
$ cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings   # 경고 없음
$ cargo test --workspace -- --test-threads=4   # Docker
test result 58묶음: 통과 1870, 실패 0, 무시 21

# 전체 실행 뒤 PostgreSQL 서브쿼리 열의 출처 확인(joins_and_views)을 더하고 그 테스트만 다시 돌렸다
$ cargo test -p dadb-driver-postgres --test edit joins
test result: ok. 1 passed; 0 failed
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서, push, PR(`closes #70`)
- #71은 [아키텍처](../tech/architecture.md#셀-편집-준비) "셀 편집 준비"의 "#71이 알아야 할 것"에서 시작한다.
