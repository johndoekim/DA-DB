# CLAUDE.md

> Rust + GPUI로 만드는 경량 DB 클라이언트 프로젝트의 개발 지침.
> 2026-11-19 조사 기준. 경쟁 제품 수치(실행 시간, 메모리 등)는 각 프로젝트가 직접 밝힌 값이므로 인용 전에 다시 확인할 것.

---

## 1. 프로젝트 한 줄 요약

**UI까지 네이티브인 Rust DB 클라이언트.** DBeaver처럼 주요 DB를 한 곳에서 다루되, 바로 뜨고 가벼워야 한다.

## 2. 포지셔닝 (모든 결정의 기준)

- **약속하는 것**: 즉시 실행, 낮은 메모리 사용량, 대용량 결과에서도 끊김 없는 스크롤, 주요 DB 지원.
- **약속하지 않는 것**: "쿼리가 빨라진다." 쿼리 실행 시간은 DB 서버와 네트워크가 정한다. README나 마케팅 문구에도 쓰지 말 것.
- **차별점**: 웹뷰가 없다. 경쟁 제품 대부분은 Tauri(Rust 백엔드 + 웹 UI) 기반이다.
- **기능 추가 판단 기준**: 이 기능이 시작 시간, 대기 메모리, 스크롤 성능을 나쁘게 만드는가? 그렇다면 지연 로딩하거나 옵션으로 빼거나 넣지 않는다.

## 3. 성능 목표 (어기면 회귀로 간주)

| 지표 | 목표 | 참고: DBeaver |
|---|---|---|
| 콜드 스타트 | 1초 미만 | 약 5.2초 (DBDelve 측 측정) |
| 대기 메모리 | 150MB 미만 | 약 606MB (M1 Pro, DBDelve 측 측정) |
| 10만 행 결과 스크롤 | 프레임 드랍 없음 | – |
| 쿼리 취소 | 누르는 즉시 UI에 반영 | – |

성능에 영향을 줄 수 있는 변경(의존성 추가, 시작 시 초기화 로직 등)을 했다면 PR 설명에 측정값을 남긴다.

---

## 4. 기술 스택

| 영역 | 선택 | 비고 |
|---|---|---|
| UI | **GPUI + gpui-component** | DataTable(가상 스크롤), 코드 에디터(Tree-sitter, LSP), 독 레이아웃 기본 제공 |
| 비동기 | GPUI executor + 드라이버용 tokio 런타임 | 아래 "GPUI 작업 시 주의" 참고 |
| PostgreSQL, MySQL/MariaDB, SQLite | `sqlx` | MVP 범위 |
| SQL Server | `tiberius` | sqlx는 MSSQL 지원을 중단함 |
| ClickHouse | `clickhouse` | |
| DuckDB | `duckdb` | |
| MongoDB | `mongodb` (공식) | 표 형태가 아닌 전용 결과 화면 필요 |
| Redis | `redis` | 전용 화면 필요 |
| Oracle | `oracle` | **실행 시 Oracle Instant Client 필요** → 별도 설치 안내, 기본 빌드에서는 제외 |
| 자격 증명 | `keyring` | OS 키체인 사용. 비밀번호를 평문 설정 파일에 저장하지 않는다 |
| 설정 | `serde` + TOML | |

## 5. 아키텍처

```
crates/
  app/          # GPUI 앱. 화면만 담당. 드라이버 크레이트를 직접 의존하지 않고 core를 통해서만 접근
  core/         # 도메인 타입(ConnectionConfig, Value, ResultChunk, Schema 등)과 Driver trait
  drivers/
    postgres/
    mysql/
    sqlite/
    ...         # DB별 구현. Cargo feature로 켜고 끔
```

### 원칙

- **UI 스레드에서 DB I/O를 하지 않는다.** 모든 연결, 쿼리, 메타데이터 조회는 백그라운드에서 실행하고 결과는 메시지로 받는다.
- **결과는 스트리밍한다.** 결과 전체를 메모리에 올리지 않는다. 몇백~천 행 단위로 받아 오고, 사용자가 스크롤하면 다음 묶음을 요청한다.
- **문자열 변환은 화면에 보이는 셀만 한다.** 받은 값은 원래 타입(`Value` enum) 그대로 두고, 그리는 시점에 문자열로 바꾼다.
- **모든 쿼리는 취소할 수 있어야 한다.** 드라이버 trait에 `cancel`을 필수로 넣는다.
- 새 DB를 추가할 때 `app` 크레이트는 고치지 않아야 한다. 고쳐야 한다면 core의 추상화가 부족하다는 신호다.

### Driver trait 초안

```rust
// dyn으로 쓰려면 async-trait(또는 trait-variant)가 필요하다
#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    fn id(&self) -> &'static str;
    async fn connect(&self, cfg: &ConnectionConfig) -> Result<Box<dyn Connection>, DriverError>;
}

#[async_trait::async_trait]
pub trait Connection: Send {
    async fn execute(&mut self, sql: &str) -> Result<ResultStream, DriverError>;
    async fn cancel(&self) -> Result<(), DriverError>;
    async fn list_schemas(&mut self) -> Result<Vec<SchemaInfo>, DriverError>;
    async fn list_tables(&mut self, schema: &str) -> Result<Vec<TableInfo>, DriverError>;
}
```

`Value`에는 최소한 Null, Bool, Int, Float, Decimal(정밀도 유지를 위해 문자열로 보관), Text, Bytes, Date/Time, Json, Uuid, Other(String)를 둔다.

---

## 6. 단계별 범위

- **Phase 0, 스파이크 (주말 분량)**: PostgreSQL 연결 → 쿼리 에디터 → 10만 행 DataTable. **한글 입력과 스크롤 성능을 확인**한다. 여기서 막히면 UI 프레임워크 선택부터 다시 검토한다.
- **Phase 1, MVP**: PostgreSQL, MySQL/MariaDB, SQLite 지원. 연결 관리(키체인 저장), 스키마 트리, SQL 에디터(문법 강조, 기본 자동완성), 결과 테이블(정렬, 복사, CSV 내보내기), 쿼리 취소, SSH 터널.
- **Phase 2**: SQL Server, ClickHouse, DuckDB 추가. DBeaver 연결 정보 가져오기, 셀 편집, 실행 기록.
- **Phase 3**: MongoDB, Redis(전용 화면), Oracle(선택 설치).

현재 단계 범위를 벗어나는 기능은 먼저 제안만 하고, 승인받은 뒤 구현한다.

## 7. 안전 장치 (MVP부터 포함)

- 연결별 **읽기 전용 모드**를 둔다. 운영 DB 연결에는 태그와 색상을 붙여 항상 눈에 띄게 표시한다.
- WHERE 없는 `UPDATE`/`DELETE`, 그리고 `DROP`/`TRUNCATE`는 실행 전에 확인을 받는다.
- 비밀번호와 토큰은 로그, 에러 메시지, 크래시 리포트에 남기지 않는다.

## 8. 한글(IME) 체크리스트

GPUI 업데이트, 에디터 수정, 입력 컴포넌트 변경이 있을 때마다 확인한다.

- [ ] SQL 에디터, 셀 편집, 검색창, 연결 이름 입력란에서 조합 중인 글자가 제대로 보인다
- [ ] 스페이스, 엔터, 문장부호로 확정할 때 마지막 글자가 사라지지 않는다
- [ ] 스페이스가 두 번 들어가지 않는다 (macOS에서 알려진 유형의 버그)
- [ ] 한/영 전환이 즉시 반영된다
- [ ] 후보창이 커서 위치에 뜬다
- [ ] macOS, Windows(Microsoft IME), Linux(IBus, fcitx5)에서 각각 확인한다

## 9. GPUI 작업 시 주의

- **의존성 고정**: GPUI와 gpui-component는 아직 개발 중이라 git 의존성으로 쓴다. `Cargo.toml`에서 `rev`로 고정하고, 버전 올리기는 별도 커밋으로 분리해 깨진 곳만 고친다.
- **문서가 부족하다**: API를 추측해서 쓰지 말 것. gpui-component의 `crates/story`(예제 모음)와 Zed 소스를 먼저 확인한다.
- **대용량 표는 `DataTable`을 쓴다**: 2026년 2월에 `Table`이 `DataTable`로 이름이 바뀌고, `Table`은 단순 표 요소가 됐다.
- **tokio 연동**: GPUI는 자체 executor를 쓴다. sqlx처럼 tokio 기반인 크레이트는 별도 tokio 런타임에서 돌리고, 결과를 채널로 GPUI 쪽에 넘긴다. Zed 저장소의 `gpui_tokio` 크레이트를 참고한다.
- 같은 스택을 쓰는 DBDelve의 구현을 참고하는 건 괜찮다. 다만 라이선스를 확인하기 전에는 코드를 복사하지 않는다.

## 10. 코딩 규칙

- Rust stable, edition 2024.
- `cargo fmt`를 적용하고, `cargo clippy --workspace --all-targets -- -D warnings`를 통과해야 한다.
- 에러 처리: 라이브러리 크레이트는 `thiserror`, `app`은 `anyhow`.
- 테스트 코드가 아니면 `unwrap()`을 쓰지 않는다. 불변식이라 꼭 필요하면 `expect("이유")`를 쓴다.
- 드라이버 통합 테스트는 Docker로 실제 DB를 띄워서 한다(testcontainers).
- 새 의존성을 추가할 때는 바이너리 크기와 시작 시간에 주는 영향을 확인한다.

## 11. 명령어

> 프로젝트를 셋업한 뒤 실제 명령으로 바꿀 것.

```bash
cargo run -p app
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

---

## 부록 A. 배경 조사 요약 (2026-11 기준)

### DBeaver가 무거운 이유

- Java로 만들었고, 그 위에 **Eclipse RCP**(OSGi 플러그인 구조)를 쓴다. 무거운 원인은 두 가지가 겹친 것이다.
  - JVM: 시작할 때 클래스를 불러오고 JIT가 예열되는 시간, 힙을 미리 크게 잡는 메모리 구조, GC.
  - Eclipse 플랫폼: 시작할 때 플러그인을 대량으로 불러온다. 체감상 Java 자체보다 이쪽 비중이 크다.
- 장점: **JDBC 생태계**. 거의 모든 DB 업체가 JDBC 드라이버를 공식으로 내놓기 때문에 많은 DB를 쉽게 지원할 수 있다. Rust에서는 마이너 DB로 갈수록 드라이버가 없거나 미성숙하다.

### Rust로 바꾸면

- **좋아지는 것**: 시작 속도, 대기 메모리, 설치 크기, 큰 결과를 처리할 때 GC로 인한 끊김.
- **거의 그대로인 것**: 쿼리 실행 시간(DB 서버가 결정), 데이터를 받아오는 속도(대부분 네트워크가 병목), 스크롤 성능(언어보다 UI 가상 스크롤 구현이 좌우).
- **백엔드만 Rust로 바꾸면 효과가 작다.** 무거움의 큰 부분이 JVM과 Eclipse UI에 있으므로, UI까지 네이티브로 가야 체감이 달라진다.

### 경쟁 현황

| 분류 | 프로젝트 | 메모 |
|---|---|---|
| Tauri (Rust + 웹 UI) | DBX (t8y2/dbx) | 가장 활발. 약 20MB, 지원 DB 수 많음. 지향점이 이 프로젝트와 가장 비슷한 경쟁자 |
| | Tabularis | PostgreSQL, MySQL/MariaDB, SQLite. SQL 노트북, 시각적 EXPLAIN, 플러그인 |
| | SqlKit | Tauri v2 + Vue. AI 에이전트 기능 중심 |
| | QoreDB, DataZen, TableR 등 | 비슷한 구성의 소규모 프로젝트 |
| 네이티브 UI | **DBDelve** | **GPUI 기반. 같은 기술 스택의 직접 경쟁자.** 초기 알파 단계, Windows 지원은 실험적. DBeaver 연결 정보 가져오기 지원 |
| | DBFlux | GPUI 기반, 키보드 중심. 매우 초기 |
| TUI | rainfrog | PostgreSQL, MySQL, SQLite. vim 키 바인딩 |
| | sabiql | PostgreSQL 전용. psql을 감싸는 방식 |
| | gobang | 2021년 이후 개발 중단 |

정리하면, Tauri 기반 "가볍고 여러 DB 지원" 자리는 붐빈다. UI까지 네이티브인 쪽은 DBDelve 말고는 비어 있다. 대부분 생긴 지 1년이 안 된 프로젝트라, 꾸준히 관리하는 것 자체가 경쟁력이 된다.

### UI 프레임워크 비교 (GPUI를 고른 이유)

| | GPUI + gpui-component | egui | iced | Slint |
|---|---|---|---|---|
| 대용량 테이블 | 기본 제공 (행·열 가상 스크롤) | 행 가상 스크롤만 | 기본 테이블은 기능 약함 (0.14 기준 열 너비 조절 기능 부족) | 직접 구현할 가능성 높음 |
| SQL 에디터 | 기본 제공 (Tree-sitter, LSP) | 직접 구현 | text_editor 위에 직접 구현 | 직접 구현 |
| 한글 입력 | 양호 | 약함 | 양호 (winit 기반) | 확인 필요 |
| 안정성 | 상용 앱(Longbridge Pro)에서 사용 중. API 변동 잦음 | 가장 안정적 | 1.0 이전 | 1.x. 데스크톱 기능은 2025년 가을부터 보강 중 |
| 탈락 사유 | – | 한글 입력, 완성도 | 테이블과 에디터를 직접 만들어야 함 | 테이블과 에디터 부족 |

- 비교표의 일부(한글 지원, 테이블 기능)는 gpui-component 측이 작성한 비교를 참고한 것이라 그쪽에 유리하게 쓰였을 수 있다. Phase 0에서 직접 확인할 것.
- Tauri는 개발이 가장 쉽지만, 경쟁 제품과 차별점이 없어서 제외했다.
- Slint 라이선스: 오픈소스 앱이면 GPLv3로 무료(내 코드는 MIT/Apache 가능), 비공개 데스크톱 앱이면 Royalty-free 라이선스.

### 참고 링크

- gpui-component: https://github.com/longbridge/gpui-component / 문서: https://longbridge.github.io/gpui-component/docs/
- Zed (GPUI 소스): https://github.com/zed-industries/zed
- DBDelve: https://github.com/ShayanAbbas1/dbdelve
- DBFlux: https://github.com/0xErwin1/dbflux
- DBX: https://github.com/t8y2/dbx
- Tabularis: https://tabularis.dev
- SqlKit: https://github.com/geek-fun/sqlkit
- rainfrog: https://github.com/achristmascarl/rainfrog
- sabiql: https://github.com/riii111/sabiql