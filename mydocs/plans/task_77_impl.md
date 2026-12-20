# Task #77 구현계획서: SQL Server 드라이버 2 (카탈로그·DDL·편집·수동 커밋)

| 항목 | 값 |
|---|---|
| 이슈 | #77 |
| 브랜치 | `task/77-sqlserver-catalog` |
| 마일스톤 | P2 |
| 수행계획서 | [task_77.md](task_77.md) |
| 작성일 | 2026-12-20 |
| 승인 | 2026-12-19 작업지시자의 이어서 진행 지시("Phase2 남은 이슈들을 머지까지 계속 해 가면서 쭉 진행해줘")로 진행한다 |

> 각 단계가 끝나면 단계 보고서를 쓰고 커밋한다. 이어서 진행하는 지시가 있어 G3에서 멈추지 않는다. 판정에 실패하거나 범위를 바꿔야 하면 멈춘다.

**목표:** SQL Server 연결에서 트리, DDL, 객체 정보, 셀 편집, 수동 커밋, 자동완성이 다른 세 DB처럼 된다.

## 공통 제약

- 새 외부 의존성을 넣지 않는다.
- `app`은 1단계의 트랜잭션 문장 옮기기와 `DdlGap`의 새 글 말고는 고치지 않는다. 더 고쳐야 하면 보고서에 적는다.
- 카탈로그 조회는 특별한 권한이 없는 로그인으로도 된다(볼 수 있는 객체만 나온다). `VIEW DATABASE STATE`가 필요한 뷰는 쓰지 않는다.
- 이름은 SQL에 `N'…'` 리터럴로 넣고, 바이트로 견준다(`COLLATE Latin1_General_100_BIN2`). 대소문자만 다른 이름을 가른다.
- 트리 연결은 쓰지 않는다(읽기만 한다). 읽기 전용 연결에서도 같은 조회가 된다.
- 단계마다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, 바뀐 크레이트의 테스트, 단계 보고서, 커밋. 전체 테스트는 6단계에서 돌린다. 중요한 것마다 변이 확인을 한다.

## 검토 시 주의할 점

| 입력이나 상황 | 확인하는 단계 |
|---|---|
| 수동 커밋에서 저장하면 트랜잭션이 둘 겹쳐, 커밋 단추를 한 번 눌러도 저장되지 않는다 | 1, 4 |
| `SET NOCOUNT ON`이 켜진 세션의 저장 | 1, 4 |
| `USE`로 다른 DB에 간 에디터의 편집 | 4 |
| 트리거가 다른 테이블에 넣는 테이블의 행 추가, `INSTEAD OF` 트리거 | 4 |
| `XACT_ABORT ON`에서 저장이 실패하면 서버가 트랜잭션 전체를 되돌린다 | 4 |
| 이름의 `]`, `'`, 공백, 한글, 대소문자만 다른 이름(대소문자를 가르는 DB) | 2, 3, 4 |
| `QUOTED_IDENTIFIER OFF`로 만든 프로시저, 암호화된 프로시저 | 3 |
| 줄 주석으로 끝나는 뷰의 글 | 3 |
| 이름을 주지 않은 제약(`DF__t__a__1A2B`)을 다시 만들 때 | 3 |
| 읽기 전용 연결의 트리 | 2 |

---

## 1단계: core

**파일**
- 수정: `crates/core/src/transaction.rs`, `catalog.rs`, `result.rs`, `driver.rs`, `edit/sql.rs`, `edit.rs`, `crates/app/src/session.rs`, `crates/app/src/object_panel.rs`
- 테스트: 같은 파일의 단위 시험, `edit/tests.rs`, 앱 세션 시험

- [ ] `EditTransaction`(방언과 커밋 방식으로 정하는 문장 묶음): `begin`, `savepoint`, `release: Option`, `rollback_to`

  | 방언 | 여는 문장 | 저장점 | 해제 | 저장점까지 되돌리기 |
  |---|---|---|---|---|
  | PostgreSQL, MySQL, SQLite | `BEGIN` | `SAVEPOINT dadb_edit` | `RELEASE SAVEPOINT dadb_edit` | `ROLLBACK TO SAVEPOINT dadb_edit` |
  | SQL Server(자동) | `SET NOCOUNT OFF; BEGIN TRAN` | `SET NOCOUNT OFF; SAVE TRAN dadb_edit` | 없음 | `ROLLBACK TRAN dadb_edit` |
  | SQL Server(수동) | 위와 같되 `BEGIN TRAN`을 `SET IMPLICIT_TRANSACTIONS OFF`와 `ON` 사이에 둔다 | 위와 같다 | 없음 | 위와 같다 |

- [ ] `Ddl::from_statements`: SQL Server는 문장을 고치지 않고 `GO` 줄로 가른다. `DdlGap::Encrypted`
- [ ] `ColumnOrigin::Described { statement, column }`: 문장의 글과 DB 이름을 나눠 든다(`Arc`). `Debug`에는 글을 넣지 않는다(비밀값)
- [ ] `insert_row_sql`: SQL Server는 `MySQL`과 같은 길로 `SCOPE_IDENTITY()`를 쓴다. `with_column_sources`를 읽는 조건도 넓힌다

## 2단계: 카탈로그

**파일**
- 생성: `crates/drivers/sqlserver/src/catalog.rs`, `tests/catalog.rs`
- 수정: `connection.rs`

- [ ] 스키마: `sys.schemas`에서 `sys`, `INFORMATION_SCHEMA`, `guest`와 고정 역할(`db_*`, `principal_id >= 16384`)을 뺀다
- [ ] 관계: 테이블, 외부 테이블, 뷰. `is_ms_shipped`는 뺀다
- [ ] 열: 타입 글은 T-SQL 그대로(`nvarchar(50)`, `decimal(18,2)`, `varchar(max)`, 별칭 타입은 `스키마.이름`)
- [ ] 기본 스키마: `SCHEMA_NAME()`, 그다음 `dbo`
- [ ] 묶음

  | 자리 | 묶음 |
  |---|---|
  | 스키마 | 함수(CLR·집계 포함), 프로시저, 시퀀스 |
  | 테이블 | 제약, 인덱스, 트리거 |
  | 뷰 | 인덱스, 트리거 |
  | 외부 테이블 | 없음 |

- [ ] 이름 범위: 함수·프로시저·시퀀스·트리거는 스키마, 인덱스·제약은 관계
- [ ] 시험: 버전마다 트리 전체, 권한이 적은 로그인, 읽기 전용 연결, 대소문자를 가르는 DB, 특수한 이름, 관계 1만 개의 시간(`#[ignore]`)

## 3단계: DDL과 관계 정보

**파일**
- 생성: `crates/drivers/sqlserver/src/ddl.rs`(글 짓기는 순수 함수), `tests/ddl.rs`

- [ ] 테이블: 열(타입, 정렬 규칙, `IDENTITY`, 계산 열, `SPARSE`, `ROWGUIDCOL`, `NULL`, 기본값), 제약(기본 키, 고유, 검사, 외래 키), 인덱스(`INCLUDE`, `WHERE`, 채우기 비율), 주석, 트리거
  - 서버가 지은 제약 이름은 쓰지 않는다. 쓰면 다시 만들 때 이름이 굳는다
  - 다루지 않는 속성(임시 시스템 버전, 메모리 최적화, 파티션, 열 저장, 원장, 그래프)이 있으면 글 앞에 주석으로 알린다
- [ ] 글이 있는 객체: `sys.sql_modules.definition`. `QUOTED_IDENTIFIER`나 `ANSI_NULLS`가 꺼진 채 만든 것이면 `SET`을 앞뒤에 붙인다. 암호화면 `Encrypted`, 볼 권한이 없으면 `NoPrivilege`
- [ ] 시퀀스, 인덱스, 제약: 카탈로그로 짓는다
- [ ] 관계 정보: 행 수(`sys.partitions`), 크기(`sys.allocation_units`), 저장 방식(`HEAP`, `CLUSTERED`), 주석
- [ ] 시험: 지우고 글로 다시 만든 뒤 카탈로그를 견준다

## 4단계: 편집과 수동 커밋

**파일**
- 수정: `crates/drivers/sqlserver/src/connection.rs`(실행한 DB 이름을 `ENVCHANGE`로 든다, `column_origins`)
- 생성: `tests/edit.rs`, `tests/commit_mode.rs`

- [ ] 첫 결과의 열에 출처를 적는다. 뒤 결과에는 적지 않는다
- [ ] `column_origins`: `sys.dm_exec_describe_first_result_set`. 숨긴 열은 빼고 순서로 맞춘다. 실패하거나, 열 수·DB가 다르면 출처 없음
- [ ] 시험: 타입마다 키로 찾아 고치고 다시 읽기, 세션 설정(`LANGUAGE`, `DATEFORMAT`, `NOCOUNT`, `XACT_ABORT`)마다 저장, 위 "주의할 점"
- [ ] 수동 커밋: 저장 뒤 커밋 한 번으로 남는지, 롤백하면 사라지는지

## 5단계: 자동완성

**파일**
- 수정: `crates/core/src/complete/{builtins,statement_index}.rs`
- 생성: `crates/drivers/sqlserver/tests/keywords.rs`

- [ ] 내장 함수와 인자 안내. 이름이 서버에 있는지 세 버전에서 확인한다
- [ ] 커서 문장: "빈 줄 + 문장을 시작하는 예약어"를 경계로 본다. 글 전체를 나눈 결과와 같은지 무작위 시험으로 본다
- [ ] 예약어를 이름으로 쓸 때의 따옴표가 서버와 맞는지 확인한다

## 6단계: 마무리

- [ ] 자식 세션에서 앱 화면 확인: 트리, DDL, 객체 정보, 셀 편집과 저장, 자동완성
- [ ] 전체 테스트, 드라이버의 모든 서버 버전, 실행 파일 크기
- [ ] 문서: `architecture.md`, `roadmap.md`
- [ ] 최종 검토: 서브에이전트에 변경 전체를 보이고 고친다

---

## 마무리: 최종 보고서와 PR

- [ ] 최종 보고서 `mydocs/report/task_77_report.md`, 커밋 `Task #77: 최종 보고서`
- [ ] push와 PR(`closes #77`), CI 통과 확인
- [ ] 머지: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
