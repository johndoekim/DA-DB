# Task #70 최종 보고서: 셀 편집 1 - 결과 열의 출처와 바꾸는 SQL

| 항목 | 값 |
|---|---|
| 이슈 | #70 |
| 브랜치 | `task/70-result-column-source` |
| 마일스톤 | P2 |
| 수행계획서 | [task_70.md](../plans/task_70.md) |
| 구현계획서 | [task_70_impl.md](../plans/task_70_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12, "여기부터 시작해서 올라와있는 모든 이슈를 다 처리할떄까지 계속 머지를 해가면서 쭉 진행해줘")로 G4(최종 보고서, push, PR 생성)까지 진행. G5(머지)도 같은 지시로 CI 통과 뒤 진행 |

## 1. 결과 요약

셀 편집(#71)의 바탕을 core와 드라이버에 만들었다. 앱은 아직 쓰지 않는다.

- **결과 열의 출처**: `ColumnInfo::origin`, `Connection::column_origins`
  - PostgreSQL 드라이버: 실행할 때 테이블 OID와 열 번호를 둔다. 이름은 물을 때 카탈로그 조회 한 번으로 찾는다. 실행할 때 늘어나는 왕복은 없다.
  - MySQL 드라이버: 열 정의의 원래 스키마·테이블·열 이름을 쓴다.
  - SQLite 드라이버: 열 메타데이터 C 함수를 쓴다.
  - 식·집계·상수 열은 출처가 없다. PostgreSQL 상속 부모 테이블의 열도 출처가 없다.
- **고칠 수 있는 결과 판별**: `edit_relation`, `row_keys`, `edit_target`
  - 문장이 테이블 하나만 읽고, 결과 열 자리에 서브쿼리가 없어야 한다.
  - 출처가 모두 그 테이블이어야 한다.
  - 행을 가리킬 키가 결과에 모두 있어야 한다. 키는 기본 키, 다음은 열이 모두 NOT NULL인 고유 제약이다.
  - 고칠 수 없으면 화면에 보일 까닭(`NotEditable`)을 준다.
- **바꾸는 SQL**: `EditTarget::update_sql`·`delete_sql`·`insert_sql`
  - `WHERE`는 늘 키의 원래 값이다. 빈 키로 대상을 만들 수 없다.
  - 값은 서버 설정(`standard_conforming_strings`, `NO_BACKSLASH_ESCAPES`)과 상관없이 같은 뜻으로 쓴다.
  - SQLite 글자 키는 바이트로 견준다(`COLLATE BINARY`).
- **같이 고친 것**: 모두 키가 기대는 곳이다.
  - MySQL 기본 키·고유 제약의 열을 인덱스(`STATISTICS`)에서 읽는다. 함수 키 부분이 빠지던 것을 고쳤다.
  - PostgreSQL 기본 키 열은 `INCLUDE` 열을 빼고 본다.
  - MySQL 0000년 날짜는 `'0000-…'`로 쓴다. 내보내기도 같다.
- 드라이버 통합 테스트가 화면(#71)이 밟을 차례를 그대로 밟는다.
  - 대상: SQLite, PostgreSQL 18, MySQL 9.7·8.4, MariaDB 12.3·11.8
  - 만든 문장을 실행해 영향받은 행이 1인지 보고, 다시 읽은 값이 준 값과 같은지 본다.

## 2. 계획 대비 변경 사항

- **2단계**: 드라이버 테스트 파일 이름을 `tests/origin.rs`가 아니라 `tests/edit.rs`로 했다. 4단계의 실행 테스트도 같은 파일에 둔다.
- **2단계**: MySQL 서버는 `KEY_COLUMN_USAGE`에 함수 키 부분을 넣지 않는다. 그래서 기본 키·고유 제약의 열을 `STATISTICS`에서 읽게 고쳤다. 계획의 "MySQL 함수 키 부분" 항목대로다.
- **3단계**
  - `EditTarget`의 칸을 비공개로 했다. 빈 키로 대상을 만들면 `WHERE` 없는 `UPDATE`가 나올 수 있어서다.
  - 판별 코드는 `edit/target.rs`로 나누지 않고 `edit.rs`에 두었다.
  - 따옴표를 벗기는 함수는 `complete`에서 `sql_check/lexer.rs`로 옮겼다.
- **4단계**
  - 값 표기 enum 이름은 `TextEscapes`가 아니라 `Escapes`로 했다. 바이트열도 가르기 때문이다.
  - 기본 키 테이블의 `UPDATE`는 엄격한 설정에서만 실행한다. 두 설정 모두에서 실행하는 것은 고유 제약 키 테이블 쪽이 맡는다.
- **5단계**: 최종 검토가 다른 행을 바꾸는 경우 둘과 작은 것 여럿을 찾았다. 고친 것은 다음과 같다.
  - SQLite 결과 열 자리 서브쿼리
  - PostgreSQL 상속
  - SQLite 정렬
  - MySQL 0000년
  - PostgreSQL `INCLUDE`
  - MySQL 빈 열 칸

  이 가운데 #68(트리의 기본 키 표시, 제약 열)과 #83(내보내기의 MySQL 0000년)의 코드도 조금 바뀌었다. SQLite `temp` 뷰가 테이블을 가리는 경우는 한계로 두고 #71에 넘겼다([5단계 보고서](../working/task_70_stage5.md) 1절 표).

## 3. 테스트와 성능 측정값

- `cargo test --workspace -- --test-threads=4`(Docker)
  - 58묶음: 통과 1870, 실패 0, 무시 21
  - 그 뒤 PostgreSQL 확인 하나를 더하고 그 테스트만 다시 돌려 통과했다.
- `cargo clippy --workspace --all-targets -- -D warnings`와 frame-probe clippy는 경고가 없다.
- 변이 확인으로 판별·문장 테스트가 규칙을 잡는지 봤다. 단계마다 일부러 망가뜨린 11가지를 모두 테스트가 잡았다(3·4·5단계 보고서).
- **실행 파일 크기**(release `dadb-app.exe`, 앱은 띄우지 않음): `main` 55,557,632 → 브랜치 55,646,208바이트(+88,576, +0.16%)
- **콜드 스타트, 대기 메모리**: 해당 없음. 시작할 때 하는 일이 없다.
- **10만 행 스크롤**: 측정하지 않았다(수행계획서 6절).
  - `ColumnInfo`는 결과마다 `Arc<[ColumnInfo]>` 하나다.
  - 그리는 경로는 새 칸을 읽지 않는다.
  - 앱 코드는 바꾸지 않았다.
- **쿼리 취소**: 바뀐 곳이 없다. `column_origins`의 PostgreSQL 조회는 다른 카탈로그 조회와 같이 취소 핸들을 따른다.

## 4. 남은 일

#71(셀 편집 2 - 편집 화면과 저장)이 이어받는다. [아키텍처](../tech/architecture.md#셀-편집-준비) "셀 편집 준비"의 "#71이 알아야 할 것"을 본다.

- 저장은 트랜잭션 안에서 하고, 영향받은 행이 1이 아니면 되돌린다.
- MySQL은 같은 값으로 고친 `UPDATE`의 영향받은 행이 0이다.
- SQLite `temp` 뷰가 테이블을 가리는 경우
- MySQL 임시 테이블
- 계산 열과 `IDENTITY` 열
