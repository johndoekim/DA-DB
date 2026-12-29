# Task #186 구현계획서: DuckDB 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #186 |
| 브랜치 | `task/186-duckdb` |
| 마일스톤 | P4 |
| 수행계획서 | [task_186.md](task_186.md) |
| 작성일 | 2026-12-29 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다. 2026-12-29에 남은 이슈를 이어서 처리하라고 다시 지시했다 |

**목표:** DuckDB 파일을 열어 SQL을 실행하고, 묶음으로 받고, 취소하고, 스키마를 둘러보고, 셀을 고친다.

**구조:** 새 크레이트 `dadb-driver-duckdb`가 공식 라이브러리(v2.0.1)를 첫 연결 때 불러 C API를 부른다. 연결마다 스레드 하나가 엔진을 부르는 것은 SQLite 드라이버와 같다. 방언의 규칙과 되지 않는 기능은 core가 안다. 화면은 DB의 이름을 보지 않는다.

## 전체에 적용할 것

- `unsafe`는 `ffi.rs`, `engine.rs`, `vector.rs`에만 둔다. 부르는 자리마다 지켜야 할 조건을 적는다.
- 라이브러리는 실행 파일이 있는 폴더의 절대 경로로만 부른다. 개발 빌드만 `target/duckdb/v2.0.1/`도 본다.
- 앱이 사용자가 시키지 않은 네트워크 요청을 하지 않게 한다(`autoinstall_known_extensions=false`).
- 새 외부 의존성은 이미 `Cargo.lock`에 있는 `libloading`뿐이다.
- 화면 문구는 두 언어로 쓰고 [문구 지침](../manual/ui_copy.md)을 따른다.

## 빠뜨리기 쉬운 입력

- 못 쓰게 된 트랜잭션의 `COMMIT`. 엔진은 성공이라고 답하지만 되돌린다(3단계)
- 스트리밍 결과를 다 받지 않았는데 다음 문장을 실행할 때. 엔진이 거절한다(3단계)
- 매개변수가 든 문장(`$1`, `?`). 값을 주지 않으면 실행하지 못한다(3단계)
- 열이 0개인 결과, 이름이 겹치거나 빈 열, `NULL`만 있는 열, 2,048행 경계(3단계)
- 중첩 주석, `0x1F`(숫자가 아니라 0과 별칭 `x1F`), `E'…'`, `$$…$$`(1단계)
- `FROM t`로 시작하는 조회, `COPY … TO`(DB는 바꾸지 않지만 파일을 쓴다), `ATTACH`, `INSTALL`(1단계)
- 파일이 DuckDB의 것이 아니거나 더 새 버전으로 만든 것일 때(2단계)

---

## 1단계: 방언 (core, app)

**파일**
- 새로: `crates/core/src/sql_check/duckdb.rs`, `crates/core/src/sql_check/duckdb_tests.rs`, `crates/core/src/complete/builtins/duckdb.rs`
- 수정: #185의 1단계가 고친 방언 갈래(`sql_check/*`, `ident*`, `complete*`, `export/sql.rs`, `edit*`, `find_value.rs`, `format*`, `outline.rs`, `plan.rs`, `import/*`, `table_design*`, `transaction.rs`, `compare/text.rs`)

**내보내는 것**
- `SqlDialect::DuckDb`
- `SqlDialect::has_savepoints(self) -> bool`: 거짓이면 열린 트랜잭션 안에서 셀을 저장하지 않는다
- `EditTransaction`의 저장점은 `Option`이다. 저장점이 없는 DB는 열린 트랜잭션이 있으면 저장하지 않는다(`SaveFailure::NoSavepoint`)
- 트랜잭션을 열고 닫는 문장은 엔진이 문장의 종류로 알려 준다. core에 판별 함수를 두지 않는다

- [ ] **1. 테스트**: 문장을 엔진처럼 나눈다. 위험한 문장과 읽기 문장을 가린다. 이름과 값을 엔진이 그대로 읽게 쓴다. 테이블 고치기가 되지 않는 것(외래 키 더하기, 제약 지우기)을 미리 알린다. 열린 트랜잭션에서 셀 저장을 거절한다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 라이브러리와 연결 (새 크레이트)

**파일**: `crates/drivers/duckdb/src/{lib,ffi,engine,error,connection,create,worker}.rs`, `tests/{common/mod,connect,library,read_only}.rs`, `scripts/fetch_duckdb.ps1`

**내보내는 것**
- `pub struct DuckDbDriver`(`id` = `duckdb`, 파일 DB, 확장자 `duckdb`·`db`)
- `Engine::load() -> Result<&'static Engine, LoadProblem>`: 없음, 불러오지 못함, 버전이 다름을 나눈다
- `scripts/fetch_duckdb.ps1`: 버전과 SHA-256을 고정해 공식 릴리스에서 받아 `target/duckdb/v2.0.1/`에 둔다

- [ ] **1. 테스트**: 새 파일을 만들고 연다. 없는 파일을 만들지 않고 알린다. DuckDB가 아닌 파일, 다른 프로그램이 연 파일을 나눠 알린다. 읽기 전용 연결이 쓰기를 거절한다. 같은 파일을 읽기 전용과 읽기·쓰기로 함께 열면 늦게 연 쪽을 거절한다. 라이브러리가 없으면 그렇게 알리고 다른 DB는 그대로다. 연결을 닫으면 파일을 놓는다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 실행, 타입, 취소, 트랜잭션

**파일**: `src/{kind,vector,cancel,transaction}.rs`, `tests/{query,types,streaming,cancel,transaction,commit_mode}.rs`

- [ ] **1. 테스트**: 모든 타입의 값이 엔진이 글로 쓴 값과 같다(중첩 타입 포함). 묶음의 경계에서 행이 빠지거나 겹치지 않는다. 오류의 위치가 편집기의 글자와 맞는다. 도는 쿼리와 멈춰 둔 결과를 취소한다. 늦은 취소가 다음 문장을 멈추지 않는다. 못 쓰게 된 트랜잭션의 커밋을 되돌려졌다고 알린다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 4단계: 카탈로그, 편집, 유지보수

**파일**: `src/{catalog,ddl,outline,maintenance,names}.rs`, `tests/{catalog,ddl,find,schema_map,schema_outline,edit,table_design,maintenance,keywords,plan,import}.rs`

- [ ] **1. 테스트**: 스키마, 테이블, 뷰, 열, 제약, 인덱스, 시퀀스, 함수, 트리거, 타입, DDL, 정보, 이름 찾기, 구조 비교, 다이어그램. 키워드, 함수, 타입 목록이 엔진에 있다. 셀 고치기, 행 더하기와 지우기. 앱이 만드는 SQL을 실제로 실행한다
- [ ] **2. 셀 편집에 쓸 열의 출처를 어디까지 알 수 있는지 정한다.** C API는 결과 열이 어느 테이블의 것인지 알려 주지 않는다
- [ ] **3. 구현**
- [ ] **4. 확인, 단계 보고서, 커밋**

## 5단계: 등록, 가져오기, 배포, 측정, 문서

**파일**: `crates/drivers/registry/{Cargo.toml,src/lib.rs,tests/copy.rs}`, `crates/config/src/dbeaver/*`, `scripts/{package.ps1,tests/test_package.ps1}`, `packaging/windows/dadb.iss`, `packaging/THIRD-PARTY-NOTICES.txt`, `.github/workflows/ci.yml`, `README.md`, `mydocs/manual/windows_package.md`, `mydocs/tech/{architecture,tech_stack,roadmap}.md`

- [ ] **1. 테스트**: DBeaver의 DuckDB 연결을 옮긴다. 다른 DB와 테이블을 주고받는다. 배포본에 라이브러리가 들어 있고 해시가 맞다. DuckDB에 연결하기 전에는 라이브러리를 부르지 않는다
- [ ] **2. 구현, 화면 PNG, 측정(실행 파일과 배포본 크기, 콜드 스타트, 대기 메모리, 받는 속도, 취소 시간)**
- [ ] **3. 확인, 단계 보고서, 커밋**
