# Task #21 구현계획서: PostgreSQL 값과 메시지 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #21 |
| 브랜치 | `task/21-pg-values-messages` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_21.md](task_21.md) |
| 작성일 | 2026-11-25 |
| 승인 | 2026-11-25 (G2, "ㄱㄱㄱ". 실행 방식: 이 세션에서 직접 실행, 스크롤은 전체 범위) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).
>
> 이 작업에는 그 예외가 적용된다. 작업지시자가 G1 때 "승인받지 말고 pr 전까지 쭉 진행"을 지시했다(2026-11-25). G2 승인 뒤로는 G3와 G4(최종 보고서, push, PR 생성)에서 멈추지 않고 G5(머지 승인)에서 멈춘다. 다만 범위나 규칙을 바꿔야 하거나 판정을 통과하지 못하면 그때도 멈춘다. 판정의 예: 측정 목표, 테스트 실패, 6단계의 측정 기준.

**목표:** 이슈의 PostgreSQL 값 타입을 실제 값으로 보이고, `timestamptz`를 PC 시간대로 보이며, 원인과 다르게 보이던 메시지와 판정을 바로잡는다.

**구성**
- 1~2단계: 드라이버와 app의 에러·메시지, 작은 디코더 수정. 값 타입은 그대로다.
- 3단계: `Value::display_text`가 시간대를 받는다. app이 PC 시간대를 넣는다.
- 4~5단계: core 값 타입과 드라이버 디코더를 더한다. 서버 `::text`와 비교하는 통합 테스트로 확인한다.
- 6단계: 실제 앱 확인, 측정, 문서

**도구:** Rust 1.96(stable, MSVC), tokio-postgres 0.7.18, gpui-kit 0.10.0, Docker(`postgres:18-alpine`), PowerShell 7, git, gh

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **새 의존성**: app의 chrono 하나뿐이다(수행계획서 3.9절). 워크스페이스 `Cargo.toml`에 `chrono = { version = "0.4.45", default-features = false, features = ["clock"] }`를 두고 app에서 `chrono.workspace = true`로 쓴다. `Cargo.lock`의 chrono 버전이 바뀌면 안 된다.
- **core는 `std`만 쓴다.** 날짜 크레이트를 넣지 않는다.
- **`Value`는 24바이트 이하다**(`value_fits_in_24_bytes`).
- **고정 이름** (모두 `dadb_core`에서 내보낸다)

  | 항목 | 이름 |
  |---|---|
  | 매개변수 SQL 에러 | `QueryError::ParametersUnsupported { count: usize }` |
  | 값 해석 실패 에러 | `QueryError::Decode { column: Box<str>, source: BoxError }`(`#[source]`) |
  | 인증 실패 에러 | `ConnectError::Auth(AuthFailure)` |
  | 인증 실패 갈래 | `AuthFailure::{UnsupportedMethod { supported: &'static [&'static str] }, Other(BoxError)}` |
  | 시간대 약속 | `pub trait UtcOffsetSource { fn offset_seconds(&self, utc_micros: i64) -> i32; }`(동쪽이 +) |
  | 고정 오프셋 | `FixedOffset`: `FixedOffset::UTC`, `const fn from_seconds(i32) -> Self` |
  | 값 표시 | `Value::display_text(&self, max_chars: usize, zone: &dyn UtcOffsetSource) -> String` |
  | 새 값 타입 | `Interval`, `TimeTz`, `Inet`, `InetKind::{Inet, Cidr}`, `Array`, `ArrayDim { lower: i32, len: usize }`, `Range::{Empty, Bounded { lower: RangeBound, upper: RangeBound }}`, `RangeBound::{Unbounded, Inclusive(Value), Exclusive(Value)}` |
  | 새 `Value` 변형 | `Interval(Interval)`, `TimeTz(TimeTz)`, `Inet(Inet)`, `Array(Box<Array>)`, `Range(Box<Range>)`, `Multirange(Box<[Range]>)`, `Composite(Box<[Value]>)` |
  | 새 `ColumnKind` | `Interval`, `TimeTz`, `Inet`, `Array`, `Range`, `Multirange`, `Composite`(money는 `Decimal`) |
  | PostgreSQL 인증 방식 목록 | `["password", "md5", "scram-sha-256"]` |
  | money 소수 자리 질의 | `SELECT scale(1::money::numeric)` |

- **화면 문구** (그대로 쓴다. 해라체는 app의 안내 문구 형식이다)

  | 쓰는 곳 | 문구 |
  |---|---|
  | `ParametersUnsupported` | `매개변수($1 등)가 든 SQL은 실행할 수 없다. 값을 SQL에 직접 쓴다` |
  | `Decode` | `열 "{column}"의 값을 해석하지 못했다: {source}` |
  | `Unexpected` | `드라이버가 처리하지 못한 SQL입니다(예: COPY)` |
  | `Auth(UnsupportedMethod)` | `서버가 요구한 인증 방식을 지원하지 않는다. 지원하는 방식: {supported를 ", "로 이음}. 서버의 인증 설정을 바꾼다` |
  | `Auth(Other)` | `인증 중에 실패했다: {source}` |

  core의 `#[error]` 문구는 지금처럼 합니다체로 쓴다: `매개변수가 든 SQL은 실행할 수 없습니다`, `열 "{column}"의 값을 해석하지 못했습니다`, `인증하지 못했습니다`.
- **표시 규칙**: 서버 `::text` 출력과 같게 한다(수행계획서 3.1절). 예외는 `timestamptz`(PC 시간대)와 money(기호·쉼표 없음)다. 세션의 `IntervalStyle`·`DateStyle`은 기본값(`postgres`, `ISO`)으로 본다.
- **통합 테스트의 시간대**: 서버는 `SET TimeZone = 'Asia/Kolkata'`, 우리 표시는 `FixedOffset::from_seconds(19_800)`(+05:30). Asia/Kolkata는 1945-10-15부터 +05:30 하나이므로, 테스트의 `timestamptz` 값은 그 뒤 날짜만 쓴다.
- **확인 명령**
  - 단계마다 커밋 전에 통과한다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker 필요)
  - app을 고친 단계는 `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`도 통과한다.
  - 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- **커밋**: `Task #21: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **서머타임 전환이 든 시간.** 오프셋 캐시가 한 시간 단위로 값을 기억하면, 전환이 그 시간 안에 있을 때 앞뒤가 틀린다. Windows 시간대에는 23:59:59.999처럼 정시가 아닌 전환도 있다. → 3단계 `hour_with_transition_is_not_cached`
2. **원소가 아주 많거나 긴 배열 셀.** 그릴 때 원소를 전부 문자열로 바꾸면 보이는 셀 하나가 프레임을 잡아먹는다. `max_chars`에 닿으면 멈춰야 한다. → 5단계 `huge_array_display_stops_early`
3. **원소 안의 특수 문자.** 따옴표, 백슬래시, 빈 문자열, `NULL`이라는 글자, 공백, 줄바꿈이 든 원소. 서버처럼 따옴표로 감싸고, 줄바꿈은 그 뒤에 공백으로 바뀌어야 한다. → 5단계 `nested_values_quote_like_postgres`, 통합 테스트 목록
4. **잘못되거나 잘린 바이너리.** 차원 길이가 남은 바이트보다 훨씬 큰 배열이 오면 큰 메모리를 잡지 않고 에러가 나야 한다. → 5단계 `malformed_array_is_an_error_without_huge_allocation`
5. **익명 `record` 안의 사용자 정의 타입이나 money.** 셀 전체가 `(record)`로 보여야 하고, 결과 전체가 실패하면 안 된다. → 5단계 `record_with_unknown_field_shows_type_name`

---

## 1단계: 에러와 메시지

**파일**
- 수정: core `src/error.rs`, `src/lib.rs`
- 수정: 드라이버 `src/error.rs`, `src/connection.rs`
- 수정: app `src/query_state.rs`, `src/connection_panel.rs`, `src/fake_driver.rs`, `src/main_view.rs`(테스트)
- 테스트: 드라이버 `tests/query.rs`, `tests/connect.rs`
- 생성: `mydocs/working/task_21_stage1.md`

**다른 단계와 주고받는 것** (만드는 것)
- 공통 제약 "고정 이름"의 에러 세 갈래와 `AuthFailure`
- 드라이버 `error.rs`(`pub(crate)`)
  - `fn is_connection_failure(severity: Option<Severity>, code: &SqlState) -> bool`(`tokio_postgres::error::Severity`)
  - `enum AuthKind { Unsupported, Other }`, `fn auth_failure_kind(kind_text: &str, cause_text: Option<&str>) -> Option<AuthKind>`
- 드라이버 `connection.rs`: `collect`의 값 해석 에러를 `QueryError::Decode`로 바꾼다. 열 이름은 `self.columns[ix].name`이다(에러 경로에서만 복제한다).

**판정 방법**
- **severity**: `Some(Fatal | Panic)` → `true`, 다른 `Some` → `false`, `None`(9.6 미만 서버) → 지금의 SQLSTATE 목록(08xxx, 57P01~57P03)
- **인증**: tokio-postgres는 `Kind::Authentication`을 표시 문구 `authentication error`로만 드러내고, 원인 문구는 `source()`에 있다.
  - `kind_text == "authentication error"`가 아니면 `None`
  - 원인이 `unsupported authentication method` 또는 `unsupported SASL mechanism`이면 `Unsupported`
  - 그 밖은 `Other`
- `connect_failure`의 순서: rustls 검사 → **인증 검사** → `ServerRefused` 검사 → 핸드셰이크 검사 → `connect_error`
  - `Unsupported`면 `AuthFailure::UnsupportedMethod { supported: &["password", "md5", "scram-sha-256"] }`
  - `Other`면 `AuthFailure::Other(Box::new(err))`
- **매개변수**: `execute`에서 prepare 직후 `statement.params()`가 비어 있지 않으면 `ParametersUnsupported { count }`를 돌려준다. `query_raw`를 부르지 않는다.
- **입력 끝 커서**: `line_col`은 `position == 글자 수 + 1`이면 마지막 글자 뒤 `(마지막 줄, 그 줄의 글자 수)`를 돌려준다. 그보다 크면 `None`이다.

- [ ] **1. 실패하는 테스트 작성**
  - 드라이버 단위(`src/error.rs`)
    - `connection_failure_follows_severity`
      - `true`: `(Some(Fatal), "57P05")`, `(Some(Panic), "XX000")`, `(None, "08006")`, `(None, "57P01")`
      - `false`: `(Some(Error), "08001")`, `(Some(Error), "57014")`, `(None, "42601")`
    - `auth_failure_is_recognized`
      - `("authentication error", Some("unsupported authentication method"))`, `(…, Some("unsupported SASL mechanism"))` → `Unsupported`
      - `(…, Some("invalid nonce"))`, `(…, None)` → `Other`
      - `("error connecting to server", …)`, `("db error", …)` → `None`
  - 드라이버 통합
    - `tests/query.rs` `parameters_are_refused_before_running`: `CREATE TABLE p(a int4)` 뒤 `INSERT INTO p VALUES ($1::int4)`가 `ParametersUnsupported { count: 1 }`, `SELECT $1, $2`가 `count: 2`. 그 뒤 `SELECT count(*) FROM p`가 `Int(0)`이고 같은 연결로 `SELECT 1`이 된다.
    - `tests/query.rs` `invalid_utf8_names_the_column`: `CREATE DATABASE latin TEMPLATE template0 ENCODING 'SQL_ASCII' LC_COLLATE 'C' LC_CTYPE 'C'`. 그 DB에 연결해 `SELECT 'ok'::text AS fine, E'\xff'::text AS bad`의 첫 묶음이 `Decode { column: "bad", .. }`이고, 원인 문구가 `UTF-8이 아닌 문자열입니다`다. 서버가 이 값을 만들어 주지 않으면 UTF-8이 아닌 바이트를 내는 다른 방법을 찾는다. 찾지 못하면 이 경로를 단위 테스트로 대신하고 보고서에 적는다.
    - `tests/query.rs` `error_level_connection_sqlstate_keeps_connection`: `CREATE EXTENSION dblink` 뒤 `SELECT dblink_connect('host=127.0.0.1 port=1 dbname=x connect_timeout=2')`가 `Server`(SQLSTATE `08001`)이고, 같은 연결로 `SELECT 1`이 된다. 이미지에 dblink가 없으면 이 테스트를 빼고 보고서에 적는다.
    - `tests/connect.rs` `unsupported_auth_method_is_reported`: 가짜 서버(127.0.0.1:0, `TlsMode::Disable`). 시작 메시지(길이 4바이트 + 본문)를 읽고 아래 응답을 보낸다. 두 경우 모두 `ConnectError::Auth(AuthFailure::UnsupportedMethod { supported })`이고 `supported`에 `"scram-sha-256"`이 있다.
      - GSSAPI 요청: `R`, 길이 8, 코드 7
      - 모르는 SASL 방식: `R`, 길이, 코드 10, `FOO\0\0`
  - app
    - `query_state.rs` `query_error_text`
      - `ParametersUnsupported { count: 1 }` → `매개변수($1 등)가 든 SQL은 실행할 수 없다. 값을 SQL에 직접 쓴다`
      - `Decode { column: "c".into(), source: "UTF-8이 아닌 문자열입니다".into() }` → `열 "c"의 값을 해석하지 못했다: UTF-8이 아닌 문자열입니다`
      - `Unexpected` → `드라이버가 처리하지 못한 SQL입니다(예: COPY)`
    - `query_state.rs` `line_col_accepts_end_of_input`: `line_col("SELECT * FROM", 14)` → `Some((0, 13))`, `line_col("a\nbc", 5)` → `Some((1, 2))`, `line_col("ab", 4)` → `None`, `line_col("", 1)` → `Some((0, 0))`
    - `connection_panel.rs` `connect_error_text`: 공통 제약 문구 두 줄
    - `main_view.rs` `error_at_end_moves_cursor_to_end`: 가짜 드라이버의 `fake error end`(위치 = SQL 글자 수 + 1인 42601) 뒤 커서가 `(0, 14)`다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres --lib`, `cargo test -p dadb-app`. 컴파일 에러(없는 갈래·함수)로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"과 "판정 방법"대로 한다. `error_position`은 새 갈래에 `None`이다. 가짜 드라이버에 `fake error end`를 더한다. core 에러 문서 주석에 각 갈래가 생기는 때를 적는다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 변이 확인**: severity 판정을 지금의 목록으로 되돌리면 `connection_failure_follows_severity`가 실패하고, 매개변수 검사를 빼면 `parameters_are_refused_before_running`이 실패하는 것을 본다. 결과를 보고서에 적는다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령
- [ ] **7. 단계 보고서**: `mydocs/working/task_21_stage1.md`
- [ ] **8. 커밋**: `Task #21: 1단계 - 에러와 메시지`

---

## 2단계: 작은 디코더 수정

**파일**
- 수정: 드라이버 `src/decode.rs`
- 테스트: 드라이버 `tests/types.rs`
- 생성: `mydocs/working/task_21_stage2.md`

**만드는 것**
- `Decoder::Char`. `decoder_for`에서 `Type::CHAR`를 `Text`에서 뺀다. `ColumnKind::Text`, 값은 `Value::Text`
  - 길이가 1바이트가 아니면 `BadLength`
  - `0x00` → `""`, `0x01..=0x7F` → 그 글자, `0x80..=0xFF` → `\` + 8진수 세 자리(`0x80` → `\200`)
- `numeric_text`: `Vec<u16>`를 만들지 않는다. 먼저 자리 값을 한 번 훑어 검증(0~9999)하고, `digit_at`이 `body`에서 바로 읽는다. 결과 `String` 할당 하나만 남는다.

- [ ] **1. 기준 측정(변경 전)**: `cargo test -p dadb-driver-postgres --release --test streaming measure_receive_time -- --ignored --nocapture`. 중앙값을 적어 둔다.
- [ ] **2. 실패하는 테스트 작성**
  - 단위 `char_high_bit_is_octal`: `[0x61]` → `Text("a")`, `[0x00]` → `Text("")`, `[0x80]` → `Text("\\200")`, `[0xFF]` → `Text("\\377")`, `[]`·`[1, 2]` → `BadLength { type_name: "char", .. }`
  - 통합 `tests/types.rs` `char_values_display_like_postgres`: `SELECT '\200'::"char", 'a'::"char", ''::"char"`가 `Text("\\200")`, `Text("a")`, `Text("")`다. 각 값이 같은 식의 서버 `::text`와도 같다.
  - numeric은 지금 테스트(`numeric_binary_becomes_decimal_text`, `numeric_special_values`, 통합 `::text` 비교)가 그대로 통과해야 한다.
- [ ] **3. 테스트 실패 확인**: `cargo test -p dadb-driver-postgres char`
- [ ] **4. 구현**: 위 "만드는 것"
- [ ] **5. 테스트 통과 확인**: `cargo test -p dadb-driver-postgres`
- [ ] **6. 변경 후 측정**: 1과 같은 명령. 전후 중앙값을 보고서에 적는다. 늦어지면 멈추고 원인을 본다.
- [ ] **7. 전체 확인**: 공통 제약의 확인 명령
- [ ] **8. 단계 보고서**: `mydocs/working/task_21_stage2.md`
- [ ] **9. 커밋**: `Task #21: 2단계 - "char" 상위 비트, numeric 할당`

---

## 3단계: PC 시간대

**파일**
- 생성: core `src/value/zone.rs`(`UtcOffsetSource`, `FixedOffset`, 오프셋 쓰기)
- 수정: core `src/value.rs`(`display_text` 시그니처, `TimestampTz` 표시), `src/lib.rs`
- 생성: app `src/local_zone.rs`(오프셋 캐시와 chrono 조회)
- 수정: app `src/main.rs`(모듈), `src/result_panel.rs`, `src/fake_result.rs`, `Cargo.toml`, 워크스페이스 `Cargo.toml`
- 수정: 드라이버 테스트 `tests/types.rs`, `tests/streaming.rs` 등 `display_text`를 부르는 곳
- 생성: `mydocs/working/task_21_stage3.md`

**다른 단계와 주고받는 것** (만드는 것)
- core: 공통 제약의 `UtcOffsetSource`, `FixedOffset`, `display_text` 시그니처
- core 내부: `fn write_offset(f: &mut impl fmt::Write, seconds: i32) -> fmt::Result`. 4단계 `TimeTz`와 5단계 중첩 표시가 쓴다.
  - 형식: `+HH`, 분이 있으면 `+HH:MM`, 초까지 있으면 `+HH:MM:SS`. 0은 `+00`, 서쪽은 `-`
- core 내부: `TimestampTz`를 오프셋과 함께 쓰는 함수. 로컬 시각 = UTC 마이크로초 + 오프셋. 기원전이면 ` BC`는 오프셋 뒤 맨 끝이다(`0044-03-15 17:30:00+05:30 BC`).
  - `impl Display for TimestampTz`는 지금처럼 UTC(`+00`)로 둔다.
- app `local_zone.rs`
  - `pub struct OffsetCache<F: Fn(i64) -> i32> { lookup: F, hours: RefCell<HashMap<i64, i32>> }`와 `impl UtcOffsetSource`
  - `pub type PcTimeZone = OffsetCache<fn(i64) -> i32>`, `pub fn pc_time_zone() -> PcTimeZone`
  - `fn chrono_local_offset(utc_micros: i64) -> i32`: `DateTime::from_timestamp_micros` → `Local.offset_from_utc_datetime(..).local_minus_utc()`. chrono 범위 밖이면 0(UTC)이다.
- app `ResultTableDelegate`
  - `zone: PcTimeZone` 칸. `set_rows`에서 새로 만든다(새 결과마다 캐시를 비운다).
  - `cell_text`는 `display_text(max_chars, &self.zone)`

**캐시 규칙** (테스트로 다 정해지지 않는 부분)
- `hour = utc_micros.div_euclid(3_600_000_000)`. 캐시에 있으면 그 값을 쓴다.
- 없으면 그 시간의 처음(`hour × 3_600_000_000`)과 끝(`+ 3_599_999_999`)을 조회한다.
  - 둘이 같으면 넣고 돌려준다.
  - 다르면(전환이 그 시간 안에 있다) 넣지 않고 `lookup(utc_micros)`를 돌려준다.
- 항목이 4,096개면 넣기 전에 비운다.
- PC 시간대를 바꾸면 다음 실행 결과부터 반영된다. 수행계획서 3.2절의 "다시 시작해야 반영"보다 낫다. 달라진 점으로 보고서에 적는다.

- [ ] **1. 실패하는 테스트 작성**
  - core `zone.rs`·`value.rs`
    - `offsets_display_like_postgres`: `0` → `+00`, `32_400` → `+09`, `19_800` → `+05:30`, `-12_600` → `-03:30`, `1_172` → `+00:19:32`
    - `timestamptz_displays_in_given_zone`: `2026-11-21 02:02:53.123456` UTC를 `FixedOffset::from_seconds(32_400)`로 → `2026-11-21 11:02:53.123456+09`. `-18_000`으로 → `2026-11-20 21:02:53.123456-05`. 기원전 `0044-03-15 12:00:00` UTC를 `19_800`으로 → `0044-03-15 17:30:00+05:30 BC`
    - `timestamptz_zone_follows_each_instant`: 2026-03-08 06:59:59 UTC는 −5시간, 07:00:00 UTC는 −4시간인 테스트용 규칙으로 각각 `-05`와 `-04`가 붙는다.
    - 지금 테스트의 `display_text(n)` 호출은 `display_text(n, &FixedOffset::UTC)`로 바꾼다.
  - app `local_zone.rs`
    - `cached_offset_matches_lookup`: 부른 횟수를 세는 가짜 조회(고정 +9시간)로 같은 시간 안의 시각 100개를 물으면 결과가 모두 `32_400`이고 조회는 2번이다.
    - `hour_with_transition_is_not_cached`: 2026-03-08 06:59:59.999 UTC(정시가 아님)부터 −4시간, 그 전은 −5시간인 가짜 조회
      - 05:30 → `-18_000`, 06:30 → `-18_000`, 06:59:59.9995 → `-14_400`, 07:30 → `-14_400`
      - 06시대의 시각을 두 번 물으면 두 번 모두 그 시각으로 조회한다(06시대는 캐시하지 않는다). 05시대와 07시대는 두 번째에 조회하지 않는다.
    - `pc_zone_matches_chrono_local`: 2000, 2026, 1960년의 1월·7월 시각에서 `pc_time_zone()`과 chrono `Local`이 같다.
  - 드라이버 통합 `tests/types.rs`: `SET TimeZone = 'Asia/Kolkata'`로 바꾸고 `display_text(200, &FixedOffset::from_seconds(19_800))`로 비교한다. `SAME_AS_TEXT`에 `'1990-07-01 00:00:00+00'::timestamptz`와 `'2026-11-21 23:59:59.5-05'::timestamptz`를 더한다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core`, `cargo test -p dadb-app local_zone`. 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"과 "캐시 규칙"대로 한다. 의존성을 더한 뒤 `cargo tree -p dadb-app -e features -i chrono`로 켜진 기능이 바뀌지 않았는지, `Cargo.lock`의 chrono가 0.4.45 하나인지 본다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`
- [ ] **5. 셀 하나 비용**: release 단위 측정 테스트 `pc_zone_lookup_cost`(`#[ignore]`)를 둔다. 같은 시간 안 시각 100만 개의 캐시 조회 시간과, 캐시 없는 chrono 조회 1만 번의 시간을 보고서에 적는다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령(app 포함)
- [ ] **7. 단계 보고서**: `mydocs/working/task_21_stage3.md`
- [ ] **8. 커밋**: `Task #21: 3단계 - timestamptz를 PC 시간대로`

---

## 4단계: 스칼라 타입

**파일**
- 생성: core `src/value/interval.rs`(`Interval`), `src/value/network.rs`(`Inet`, `InetKind`)
- 수정: core `src/value.rs`(`TimeTz`, `Value` 변형, `display_text`), `src/result.rs`(`ColumnKind`), `src/lib.rs`
- 수정: 드라이버 `src/decode.rs`, `src/connection.rs`
- 수정: app `src/result_panel.rs`(`column_width`, `is_numeric`)
- 테스트: 드라이버 `tests/types.rs`, `tests/streaming.rs`(interval 열 기대값)
- 생성: `mydocs/working/task_21_stage4.md`

**다른 단계와 주고받는 것** (만드는 것)
- core
  - `Interval`: `pub const fn new(months: i32, days: i32, micros: i64) -> Self`, `months()`, `days()`, `micros()`
  - `TimeTz`: `pub fn new(time: Time, offset_seconds: i32) -> Option<Self>`(|오프셋| < 16시간), `time()`, `offset_seconds()`
  - `Inet`: `pub fn new(addr: IpAddr, prefix: u8, kind: InetKind) -> Option<Self>`(접두사는 IPv4 32, IPv6 128 이하), `addr()`, `prefix()`, `kind()`
  - `Value::{Interval, TimeTz, Inet}`, `ColumnKind::{Interval, TimeTz, Inet}`
- 드라이버
  - `Decoder::{Interval, TimeTz, Inet, Money(u8)}`
  - 시그니처를 바꾼다: `fn decoder_for(ty: &Type, money_scale: Option<u8>) -> Decoder`. money인데 `None`이면 `Unsupported("(money)")`다.
  - `fn needs_money_scale(ty: &Type) -> bool`: `Type::MONEY`, 그리고 `Kind::{Array, Range, Multirange, Domain}`의 안 타입과 `Kind::Composite`의 필드를 따라간다.
  - `fn money_text(minor: i64, scale: u8) -> Box<str>`: `100000, 2` → `1000.00`, `-5, 2` → `-0.05`, `1000, 0` → `1000`, `i64::MIN, 2` → `-92233720368547758.08`
  - `execute`의 순서: prepare → 매개변수 검사 → `needs_money_scale`인 열이 있으면 `client.query_one("SELECT scale(1::money::numeric)", &[])`(에러는 `query_error`) → 디코더 → `query_raw`
- app: `column_width`는 `Interval`·`Inet` 200, `TimeTz` 130. `is_numeric`은 셋 다 `false`

**바이너리와 표시** (테스트로 다 정해지지 않는 부분)
- **interval** 바이너리: 마이크로초(i64), 일(i32), 월(i32)
  - 표시(`postgres` 형식)
    - 연 = 월 / 12, 월 = 월 % 12(0 쪽으로 버림). 연·월·일 가운데 0이 아닌 것만 `{값} year(s)`, `mon(s)`, `day(s)`로 쓴다. 1이 아니면 `s`를 붙인다.
    - 앞 부분이 음수였고 이번 값이 양수면 `+`를 붙인다.
    - 시각 부분은 앞 부분이 모두 0이거나 시각이 0이 아닐 때 쓴다. 시·분·초 중 음수가 있으면 `-`, 아니고 앞 부분이 음수였으면 `+`. 시는 두 자리 이상, 분·초는 두 자리이고 소수 끝의 0은 뺀다.
    - 셋 다 최대값이면 `infinity`, 셋 다 최소값이면 `-infinity`(PostgreSQL 17+)
- **timetz** 바이너리: 마이크로초(i64), 시간대(i32, UTC **서쪽** 초). 오프셋 = −시간대
- **inet/cidr** 바이너리: 주소족(1바이트: 2 = IPv4, 3 = IPv6), 접두사 길이, cidr 여부, 주소 길이(4·16), 주소
  - 표시: inet은 접두사가 최대(32·128)가 아닐 때만 `/n`, cidr은 늘 `/n`
  - IPv6는 PostgreSQL `inet_net_ntop_ipv6`(BIND 유래) 규칙으로 쓴다. 0 단어가 2개 이상 이어진 가장 긴 구간을 `::`로 줄인다. 그 구간이 맨 앞이고 6단어이거나, 5단어이고 6번째가 `ffff`면 끝 32비트를 IPv4 점 표기로 쓴다. Rust `Ipv6Addr` 표시와 다르므로 직접 쓴다.
- **money**: i64 하나. `Value::Decimal(money_text(minor, scale))`

- [ ] **1. 실패하는 테스트 작성**
  - core 단위
    - `interval_displays_like_postgres`
      - `(14, 3, 14_706_500_000)` → `1 year 2 mons 3 days 04:05:06.5`
      - `(0, -1, 7_200_000_000)` → `-1 days +02:00:00`
      - `(0, 0, 0)` → `00:00:00`
      - `(-14, 0, 0)` → `-1 years -2 mons`
      - `(1, -1, 0)` → `1 mon -1 days`
      - `(0, 0, 360_000_000_000)` → `100:00:00`
      - `(0, 0, -1_500_000)` → `-00:00:01.5`
      - `(i32::MAX, i32::MAX, i64::MAX)` → `infinity`
    - `timetz_displays_its_own_offset`: `12:00, 32_400` → `12:00:00+09`, `23:59:59.5, -12_600` → `23:59:59.5-03:30`. 범위 밖 오프셋(57_600)은 `None`
    - `inet_displays_like_postgres`
      - `127.0.0.1/32` inet → `127.0.0.1`, `192.168.1.5/24` inet → `192.168.1.5/24`
      - `10.0.0.0/8` cidr → `10.0.0.0/8`, `::1/128` inet → `::1`, `::/128` → `::`
      - `::ffff:1.2.3.4` → `::ffff:1.2.3.4`, `::1.2.3.4` → `::1.2.3.4`
      - `2001:db8:0:1:1:1:1:1` → 그대로(0 하나는 줄이지 않는다), `1:0:0:1:0:0:0:1` → `1:0:0:1::1`
      - IPv4에 접두사 33은 `None`
  - 드라이버 단위: interval·timetz·inet 바이트 디코딩 각 한 건씩과 길이가 틀린 경우의 `BadLength`. `money_text` 네 건. `needs_money_scale`(money, `_money`, money 필드 복합, money 도메인 → `true`, `int4` → `false`)
  - 드라이버 통합 `tests/types.rs`
    - `SAME_AS_TEXT`에 더한다
      - interval: `'1 year 2 mons 3 days 04:05:06.5'::interval`, `'-1 days 2 hours'::interval`, `'0'::interval`, `'1 mon -1 day'::interval`, `'100 hours'::interval`, `'-1.5 seconds'::interval`, `'infinity'::interval`
      - timetz: `'12:00+09'::timetz`, `'23:59:59.5-03:30'::timetz`
      - inet: `'127.0.0.1'::inet`, `'192.168.1.5/24'::inet`, `'10.0.0.0/8'::cidr`, `'::1'::inet`, `'2001:db8::/32'::cidr`, `'::ffff:1.2.3.4'::inet`, `'::1.2.3.4'::inet`, `'2001:db8:0:1:1:1:1:1'::inet`, `'1:0:0:1:0:0:0:1'::inet`
    - `money_uses_server_scale`: `SELECT '1234.5'::money AS a, '-0.01'::money AS b`의 값이 각각 `({식})::numeric::text`와 같은 `Decimal`이다. 열 종류는 `Decimal`이다.
    - `values_without_text_equality_decode_as_expected`의 기대값: interval·timetz·inet 열이 `Other` 대신 새 값이다.
  - 드라이버 통합 `tests/streaming.rs`: `expected_row`의 interval 열이 `Value::Interval(Interval::new(0, 0, g * 1_000_000))`다.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core`, `cargo test -p dadb-driver-postgres --lib`. 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것"과 "바이너리와 표시"대로 한다. 3단계의 `write_offset`을 `TimeTz`에 쓴다. `DecodeError`에 `Malformed { type_name: &'static str }`(`{type_name} 값의 형식이 잘못되었습니다`)를 더한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`. 서버와 다른 표시가 남으면 고친다. 고칠 수 없는 차이는 멈추고 보고한다.
- [ ] **5. 전체 확인**: 공통 제약의 확인 명령(app 포함)
- [ ] **6. 단계 보고서**: `mydocs/working/task_21_stage4.md`
- [ ] **7. 커밋**: `Task #21: 4단계 - interval, timetz, inet, money`

---

## 5단계: 중첩 타입

**파일**
- 생성: core `src/value/nested.rs`(`Array`, `ArrayDim`, `Range`, `RangeBound`, 따옴표 규칙, 글자 수 제한 쓰기)
- 수정: core `src/value.rs`, `src/result.rs`, `src/lib.rs`
- 생성: 드라이버 `src/decode/nested.rs`(배열·범위·다중 범위·복합·`record` 해석). `decode.rs`에 `mod nested;`
- 수정: 드라이버 `src/decode.rs`(`Decoder` 변형, `decoder_for`)
- 수정: app `src/result_panel.rs`
- 테스트: 드라이버 `tests/types.rs`, `tests/streaming.rs`(배열 열 기대값, 측정 테스트)
- 생성: `mydocs/working/task_21_stage5.md`

**다른 단계와 주고받는 것** (만드는 것)
- core
  - `Array`: `pub fn new(dims: Vec<ArrayDim>, elements: Vec<Value>) -> Option<Self>`. 길이의 곱이 원소 수와 같아야 한다. 차원이 없으면 원소도 없다. `dims()`, `elements()`
  - `pub struct ArrayDim { pub lower: i32, pub len: usize }`
  - `Range`, `RangeBound`, `Value::{Array, Range, Multirange, Composite}`, `ColumnKind::{Array, Range, Multirange, Composite}`
- 드라이버: `Decoder::{Array(Box<Decoder>), Range(Box<Decoder>), Multirange(Box<Decoder>), Composite(Box<[Decoder]>), Record}`
  - `decoder_for`: 안의 디코더가 `Unsupported`면 바깥도 `Unsupported("({타입 이름})")`
  - `Record`는 값마다 필드 OID를 `Type::from_oid`로 찾아 `decoder_for(&ty, None)`로 해석한다. 못 찾았거나 `Unsupported`면 셀을 `Other("(record)")`로 둔다.
- app: 새 종류의 `column_width`는 200, `is_numeric`은 `false`

**바이너리** (PostgreSQL `array_send`·`range_send`·`multirange_send`·`record_send`)
- **배열**: 차원 수(i32, 0~6), NULL 있음(i32), 원소 OID(u32), 차원마다 길이(i32)와 하한(i32), 원소마다 길이(i32, −1은 NULL)와 바이트
  - 원소 수 = 길이의 곱(`checked_mul`). 원소마다 길이 칸 4바이트가 있으므로 `원소 수 × 4`가 남은 바이트보다 크면 할당하기 전에 `Malformed`다.
- **범위**: 플래그 1바이트(`0x01` empty, `0x02` 하한 포함, `0x04` 상한 포함, `0x08` 하한 없음, `0x10` 상한 없음). 있는 경계마다 길이(i32)와 바이트
- **다중 범위**: 범위 수(i32), 범위마다 길이(i32)와 범위 바이트
- **복합·`record`**: 필드 수(i32), 필드마다 OID(u32), 길이(i32, −1은 NULL), 바이트. 복합은 필드 수가 디코더 수와 다르면 `Malformed`

**표시** (테스트로 다 정해지지 않는 부분)
- 원소·필드·경계의 글자는 그 타입의 출력 함수 결과다. 위 단계의 스칼라 표시와 같고, 불린만 `t`/`f`다.
- **따옴표**
  - 배열: 빈 문자열, `NULL`(대소문자 무시), `"` `\` `{` `}` `,` 공백 문자(스페이스, `\t` `\n` `\r` `\v` `\f`)가 있으면 `"`로 감싼다. 안의 `"`와 `\` 앞에 `\`를 붙인다. NULL 원소는 `NULL`이다.
  - 복합: 빈 문자열, `"` `\` `(` `)` `,` 공백 문자가 있으면 감싼다. 안의 `"`는 `""`, `\`는 `\\`로 쓴다. NULL 필드는 빈칸이다.
  - 범위 경계: 복합 규칙에 `[` `]`를 더한다. 없는 경계는 빈칸이다.
- **배열 모양**: `{…}` 중첩. 하한이 하나라도 1이 아니면 앞에 `[하한:상한]`을 차원마다 쓰고 `=`를 붙인다. 원소가 없으면 `{}`
- **범위**: `empty`, 또는 `[`/`(` + 하한 + `,` + 상한 + `]`/`)`. **다중 범위**: `{` + 범위들을 `,`로 이음 + `}`
- **글자 수 제한**: 중첩 값은 `fmt::Write`를 구현한 제한 쓰기로 그린다.
  - 글자를 셀 때 제어 문자를 공백으로 바꾼다.
  - `max_chars`를 넘으면 `fmt::Error`로 멈추고 끝에 `…`를 붙인다.
  - 원소를 따옴표로 감쌀지 보려고 원소 하나를 임시 문자열로 만들 때도 남은 글자 수만큼만 만든다.

- [ ] **1. 실패하는 테스트 작성**
  - core 단위
    - `nested_values_quote_like_postgres`
      - 배열 `[Int 1, Int 2, Null]` → `{1,2,NULL}`
      - 2×2 → `{{1,2},{3,4}}`
      - 텍스트 `["a b", "", "NULL", "x\"y", "b\\c"]` → `{"a b","","NULL","x\"y","b\\c"}`
      - 하한 0 → `[0:1]={1,2}`, 빈 배열 → `{}`, 불린 → `{t,f}`
      - 텍스트 `"a\nb"` → `{"a b"}`
      - 복합 `[Int 1, Text "a b", Null]` → `(1,"a b",)`, `[Text "x\"y"]` → `("x""y")`
      - 범위 `[1,5)`, `Empty` → `empty`, 하한 없음·상한 포함 5 → `(,5]`
      - 다중 범위 → `{[1,3),[5,7)}`
      - `timestamptz` 원소에 `FixedOffset::from_seconds(19_800)` → `{"2026-11-21 07:32:53+05:30"}`
    - `huge_array_display_stops_early`: `Int` 원소 100만 개 배열의 `display_text(200, …)`가 201글자이고 `…`로 끝난다. 10 ms 안에 끝난다(디버그 빌드에서도).
    - `array_new_checks_shape`: 길이 곱과 원소 수가 다르면 `None`
  - 드라이버 단위(`decode/nested.rs`)
    - 배열·범위·복합 바이트 디코딩 각 한 건
    - `malformed_array_is_an_error_without_huge_allocation`: 차원 길이 `i32::MAX`인데 남은 바이트가 8인 입력이 `Malformed`다.
    - `unsupported_element_makes_container_unsupported`: macaddr 배열 → `Unsupported("(_macaddr)")`
  - 드라이버 통합 `tests/types.rs`
    - 테스트 시작에 준비한다: `CREATE TYPE pair AS (a int4, b text)`, `CREATE TABLE r(a int4, b text)`, `INSERT INTO r VALUES (1, 'x')`
    - `SAME_AS_TEXT`(또는 준비가 필요한 식의 목록)에 더한다
      - 배열: `ARRAY[1, 2, NULL]::int4[]`, `ARRAY[[1,2],[3,4]]`, `ARRAY['a b', '', 'NULL', 'x"y', E'b\\c']`, `'[0:1]={1,2}'::int4[]`, `'{}'::int4[]`, `ARRAY[true, false]`, `ARRAY['2026-11-21 02:02:53+00'::timestamptz]`, `ARRAY[1.5::float8, 'NaN']`, `ARRAY['\x01'::bytea]`, `ARRAY['{"a": 1}'::jsonb]`, `ARRAY['1 day'::interval]`, `ARRAY[int4range(1, 2)]`, `ARRAY[ROW(1, 'a')::pair]`
      - 범위: `int4range(1, 5)`, `'empty'::int4range`, `numrange(NULL, 5, '(]')`, `daterange('2026-01-01', '2026-02-01')`, `tstzrange('2026-01-01 00:00+00', NULL)`
      - 다중 범위: `'{[1,3),[5,7)}'::int4multirange`, `'{}'::int4multirange`
      - 복합: `ROW(1, 'x')::pair`, `(SELECT r FROM r)`, `ROW(1, 'a b', NULL::int4)`
    - `record_with_unknown_field_shows_type_name`: `CREATE TYPE mood AS ENUM ('happy')` 뒤 `SELECT ROW(1, 'happy'::mood), ROW(1::money), ARRAY['08:00:2b:01:02:03'::macaddr]`가 `Other("(record)")`, `Other("(record)")`, `Other("(_macaddr)")`다. 결과는 실패하지 않는다.
    - money 배열: `SELECT ARRAY['1'::money]`가 원소 `Decimal("1.00")` 하나인 배열이다(서버 scale이 2인 이미지).
  - 드라이버 통합 `tests/streaming.rs`
    - `expected_row`의 배열 열이 `Array([ArrayDim { lower: 1, len: 2 }], [Int(g), Int(g + 1)])`다.
    - 측정 테스트 `measure_large_array`(`#[ignore]`): `SELECT array_agg(g) FROM generate_series(1, 1000000) AS g`의 받는 시간 5회
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-core nested`, `cargo test -p dadb-driver-postgres --lib`. 컴파일 에러로 실패한다.
- [ ] **3. 구현**: 위 "만드는 것", "바이너리", "표시"대로 한다.
- [ ] **4. 테스트 통과 확인**: `cargo test --workspace`. 서버와 다른 표시가 남으면 고친다. 고칠 수 없는 차이는 멈추고 보고한다.
- [ ] **5. 측정**(release)
  - `measure_receive_time`: 2단계 값과 비교한다. 측정 쿼리에 배열 열이 있다.
  - `measure_large_array` 중앙값을 적는다. 메모리는 계산값(`원소 수 × 24바이트` + 묶음)과 받은 바이트(약 8 MB)를 함께 적는다.
  - 10만 행 받는 시간이 2단계 값보다 20% 넘게 늘면 멈추고 보고한다.
- [ ] **6. 전체 확인**: 공통 제약의 확인 명령(app 포함)
- [ ] **7. 단계 보고서**: `mydocs/working/task_21_stage5.md`
- [ ] **8. 커밋**: `Task #21: 5단계 - 배열, 범위, 복합 타입`

---

## 6단계: 확인·측정·문서

**파일**
- 수정: `mydocs/tech/architecture.md`, `crates/app/src/scroll_probe.rs`(측정 쿼리 설명 문구만)
- 생성: `mydocs/working/task_21_stage6.md`

- [ ] **1. 실제 앱 확인**(release, 로컬 PostgreSQL 컨테이너). 아래를 화면에서 보고 결과를 보고서에 적는다.
  - `SELECT now(), '1 day 2 hours'::interval, ARRAY[1, 2], int4range(1, 5), ROW(1, 'a')`의 값. `now()`가 PC 시간대 오프셋(한국이면 `+09`)으로 보인다.
  - `SELECT $1`의 문구
  - `SELECT * FROM`의 커서가 입력 끝으로 간다.
- [ ] **2. 측정**(release, [성능 측정](../manual/perf_measurement.md) 2절 조건)

  | 지표 | 명령 | 기준 |
  |---|---|---|
  | 콜드 스타트 | `measure_startup.ps1` 10회 | 216.5 ms(#20) |
  | 대기 메모리 | `measure_memory.ps1 -Connect … -Container dadb-measure` 5회 | 105.8 MB(#20) |
  | 쿼리 취소 | `check_cancel.ps1` 5회 | 다음 프레임 17 ms, 서버 1초 안, 연결 유지(#20) |
  | 10만 행 스크롤 | 측정용 빌드, `measure_scroll.ps1`. 1280×800과 2560×1440 각각 유효 5회 | 1280×800 S1 0.003%·S2 0, 2560×1440 S1 0.175%·S2 0(#17) |
  | 실행 파일 크기 | – | 43,546,624 B(#20) |

  - 스크롤은 작업지시자가 범위를 줄이라고 하지 않았으면 위 범위대로 잰다. 측정 중에는 PC를 쓰지 않는다(약 30분).
  - `analyze_scroll.ps1`로 S1 작업 중앙값도 적는다. 측정 쿼리에서 `timestamptz`·interval·배열 열이 이제 실제 값으로 그려진다는 점을 함께 적는다.
  - 목표(CLAUDE.md 3절)를 넘거나, 콜드 스타트·메모리가 기준보다 10% 넘게 늘면 멈추고 보고한다.
- [ ] **3. 문서**
  - 아키텍처
    - 에러 표: `ParametersUnsupported`, `Decode`, `Auth(AuthFailure)`, `Unexpected`의 예
    - 값 표: 새 변형과 표시 예, `display_text`의 시간대, `TimestampTz`의 "Phase 1에서 정한다"
    - PostgreSQL 타입 대응 표: 새 타입, money 소수 자리 질의, `"char"`, 해석하지 않는 타입의 남은 목록
    - 연결 끊김 판정(severity)
    - 한계: Windows의 과거 시간대 규칙, 세션 `IntervalStyle`, 익명 `record`
  - `scroll_probe.rs`의 측정 쿼리 설명 "해석하지 않는 타입(interval, 배열)"을 고친다.
  - 아키텍처의 `last_verified`를 고친다. C1~C4.
- [ ] **4. 전체 확인**: 공통 제약의 확인 명령
- [ ] **5. 단계 보고서**: `mydocs/working/task_21_stage6.md`(측정값 표, 기기 사양)
- [ ] **6. 커밋**: `Task #21: 6단계 - 확인·측정·문서`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 브랜치 전체를 새 리뷰어(서브에이전트)가 읽는다. 나온 지적은 반영하거나 반영하지 않은 이유를 적는다. 반영하면 `Task #21: 최종 검토 반영`으로 커밋한다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_21_report.md`. 남은 일에 후속 제안을 적는다.
  - 이슈 목록에 없던 타입
  - UTF-8이 아닌 문자열 보여 주기
  - 연결이 끊긴 이유 보이기
  - tokio-postgres에 에러 종류 공개 요청
- [ ] **3. 커밋**: `Task #21: 최종 보고서`
- [ ] **4. G4**: "쭉 진행" 지시로 멈추지 않는다(판정을 통과하지 못했으면 멈춘다).
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #21`로 끝낸다. 측정값 표와, 한글 입력을 재지 않은 이유를 넣는다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
