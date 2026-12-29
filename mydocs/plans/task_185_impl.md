# Task #185 구현계획서: ClickHouse 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #185 |
| 브랜치 | `task/185-clickhouse` |
| 마일스톤 | P4 |
| 수행계획서 | [task_185.md](task_185.md) |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

**목표:** ClickHouse에 연결해 SQL을 실행하고, 묶음으로 받고, 취소하고, 스키마를 둘러본다.

**구조:** 새 크레이트 `dadb-driver-clickhouse`가 HTTP/1.1로 요청하고 `RowBinaryWithNamesAndTypes` 응답을 행으로 읽는다. 연결 맺기와 TLS는 `dadb-driver-net`을 쓴다. 방언의 규칙과 되지 않는 기능은 core가 안다. 화면은 DB의 이름을 보지 않는다.

## 전체에 적용할 것

- 비밀번호를 로그, 오류, `Debug`에 남기지 않는다. 요청 머리의 글도 찍지 않는다.
- 새 외부 의존성을 넣지 않는다.
- 서버가 보낸 길이만큼 미리 잡지 않는다. 받은 만큼만 는다.
- 화면 문구는 두 언어로 쓰고 [문구 지침](../manual/ui_copy.md)을 따른다.

## 빠뜨리기 쉬운 입력

- 결과를 보내는 중에 난 오류. 상태는 200이고 본문 끝에 오류가 온다(2, 3단계)
- 설정을 하나도 바꿀 수 없는 사용자(프로필의 `readonly = 1`)(2단계)
- 행 하나가 묶음의 바이트 한도보다 큰 때, 열이 0개인 결과, 이름이 겹치거나 빈 열(3단계)
- `WITH 1 AS x SELECT …`와 `FROM t SELECT …`. 읽기인데 다른 DB의 문법과 다르다(1단계)
- `ALTER TABLE … DELETE WHERE 1`. WHERE가 있지만 모든 행을 지운다(1단계)

---

## 1단계: 방언과 되지 않는 기능 (core, app)

**파일**
- 새로: `crates/core/src/sql_check/lexer/clickhouse.rs`, `crates/core/src/sql_check/clickhouse_tests.rs`
- 수정: `crates/core/src`의 방언 갈래(`sql_check/*`, `ident*`, `complete*`, `export/sql.rs`, `edit*`, `find_value.rs`, `format*`, `outline.rs`, `plan.rs`, `import/*`, `table_design*`, `transaction.rs`, `compare/text.rs`)
- 수정: `crates/app/src`의 `connection_dialog.rs`, `connection_panel.rs`, `main_view.rs`, `completion_items.rs`, `session/import.rs`, `result_panel/copy_as.rs`

**내보내는 것**
- `SqlDialect::ClickHouse`
- `SqlDialect::has_transactions(self) -> bool`: 거짓이면 수동 커밋의 칸과 단추, 셀 편집이 없고, 가져오기는 감싸지 않는다
- `DesignFeature::Tables`: 화면에서 테이블을 만들고 고칠 수 있는지
- `NotEditable::Unsupported`
- `builtin_name_case(dialect) -> NameCase::{Keyword, Fixed}`: 함수와 타입 이름의 대소문자를 키워드처럼 바꿔도 되는지. ClickHouse의 이름은 대소문자를 가린다

- [ ] **1. 테스트**: 중첩 주석, `#`·`#!`·`//` 주석, 백슬래시, 달러 따옴표를 서버처럼 나눈다. 위험한 문장과 읽기 문장을 가린다. 이름과 값을 서버가 그대로 읽게 쓴다. 자동완성이 함수의 대소문자를 지킨다. 수동 커밋이 없는 DB의 연결 창에 그 칸이 없다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 2단계: 연결 (새 크레이트)

**파일**: `crates/drivers/clickhouse/src/{lib,http,request,login,error,connection}.rs`, `tests/{common/mod,connect,tls}.rs`

**내보내는 것**
- `pub struct ClickHouseDriver`(`id` = `clickhouse`, 기본 포트 8123, 사용자 `default`)
- `http::Response`: 머리와 본문(길이 지정, 청크, 끊길 때까지)을 받은 만큼 돌려준다
- `error::ServerFault { code, name, message }`와 `QueryError`·`ConnectError`로 옮기기

- [ ] **1. 테스트**: 응답을 한 바이트씩 잘라 먹여도 같게 읽는다. 머리가 너무 길거나 길이가 틀린 응답을 거절한다. 틀린 비밀번호, 없는 DB, HTTPS 포트에 평문으로(그 반대도), 다른 서버의 포트, 닿지 않는 서버를 나눠 알린다. 읽기 전용 연결은 쓰기를 거절하고, 걸 수 없으면 연결하지 않는다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 3단계: 실행과 타입

**파일**: `src/{types,decode,stream}.rs`, `tests/{query,types,idle}.rs`

- [ ] **1. 테스트**: 타입 이름을 읽는다(중첩, 따옴표, 매개변수). 서버의 모든 타입의 값이 서버가 글로 쓴 값과 같다. 행과 묶음의 경계에서 잘려도 같게 읽는다. 읽을 수 없는 타입은 열과 까닭을 알린다. 중간의 오류까지의 행이 남는다. 멈춰 둔 결과를 다시 받는다
- [ ] **2. 멈춘 결과를 얼마씩 받을지와 상한을 잰다. 터널과 프록시로도 잰다**
- [ ] **3. 구현**
- [ ] **4. 확인, 단계 보고서, 커밋**

## 4단계: 취소, 세션, 실행 중인 쿼리

**파일**: `src/{cancel,session,activity}.rs`, `tests/{cancel,session,activity,tunnel}.rs`

- [ ] **1. 테스트**: 계산 중인 쿼리와 보내는 중인 쿼리를 멈추고 서버의 목록에서 사라진다. 늦은 취소가 다음 문장을 멈추지 않는다. 임시 테이블, `SET`, `USE`가 남는다. 세션이 없어지면 끊긴 것으로 알린다. 다른 쿼리를 멈춘다. 터널과 프록시로도 취소된다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 5단계: 카탈로그

**파일**: `src/{catalog,ddl,outline}.rs`, `tests/{catalog,ddl,find,keywords}.rs`

- [ ] **1. 테스트**: 데이터베이스, 테이블, 뷰, 열(기본값, 별칭 열, 정렬 키), 데이터 건너뛰기 인덱스, 제약, 함수, DDL, 정보, 이름 찾기, 구조 비교. 키워드, 함수, 타입 목록이 두 서버에 있다. 볼 권한이 없는 데이터베이스가 있어도 나머지를 보인다
- [ ] **2. 구현**
- [ ] **3. 확인, 단계 보고서, 커밋**

## 6단계: 등록, 가져오기, 측정, 문서

**파일**: `crates/drivers/registry/{Cargo.toml,src/lib.rs}`, `crates/app/Cargo.toml`, `crates/config/src/dbeaver/*`, `.github/workflows/ci.yml`, `README.md`, `mydocs/tech/{architecture,tech_stack,roadmap}.md`

- [ ] **1. 테스트**: DBeaver의 ClickHouse 연결(HTTP, TLS, 터널)을 옮긴다. 다른 DB와 테이블을 주고받는다
- [ ] **2. 구현, 화면 PNG, 측정(실행 파일 크기, 받는 속도, 취소 시간)**
- [ ] **3. 확인, 단계 보고서, 커밋**
