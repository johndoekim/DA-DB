---
kind: canonical
status: active
canonical: mydocs/tech/architecture.md
last_verified: 2026-11-21
---

# 아키텍처

core 타입이나 Driver trait을 고칠 때 이 문서를 본다. 아키텍처 원칙(UI 스레드에서 DB I/O 금지, 결과 스트리밍 등)은 매 세션 필요하므로 [CLAUDE.md 5절](../../CLAUDE.md)에만 둔다. 기술 스택은 [기술 스택](tech_stack.md)에 있다.

## 크레이트 구조

```
crates/
  app/          # dadb-app. GPUI 앱. 화면만 담당. 드라이버 크레이트를 직접 의존하지 않고 core를 통해서만 접근
  core/         # dadb-core. 도메인 타입(ConnectionConfig, Value, ResultChunk, Schema 등)과 Driver trait
  drivers/
    postgres/   # dadb-driver-postgres
    mysql/
    sqlite/
    ...         # DB별 구현(dadb-driver-*). Cargo feature로 켜고 끔
```

패키지 이름에는 `dadb-` 접두어를 붙인다. `core`는 Rust 내장 크레이트 이름과 겹쳐 그대로 쓸 수 없어서 세 종류 모두 같은 규칙으로 맞췄다([Task #6 수행계획서 3.4절](../plans/task_6.md#34-패키지-이름)).

## Driver trait 초안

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

## 결과 타입

`dadb-core`의 결과 타입이다(#7에서 정했다). 드라이버는 이 타입으로 결과를 넘기고, 결과 표는 이 타입을 그린다. 정한 이유와 검토한 안은 [Task #7 수행계획서](../plans/task_7.md) 3.2~3.5절에 있다.

**`Value`**: 셀 하나의 값. 셀이 많으므로 한 값을 24바이트 이하로 둔다(테스트로 고정). 만든 뒤 바뀌지 않으므로 문자열과 바이트는 `Box<str>`, `Box<[u8]>`로 든다.

| 변형 | 담는 것 |
|---|---|
| `Null`, `Bool(bool)`, `Int(i64)`, `Float(f64)` | 기본 값. `i64`에 안 들어가는 정수(MySQL 부호 없는 64비트 등)는 `Decimal`로 넣는다 |
| `Decimal(Box<str>)` | 정밀도를 지키려고 DB가 준 문자열 그대로 |
| `Text(Box<str>)`, `Json(Box<str>)`, `Bytes(Box<[u8]>)`, `Uuid([u8; 16])` | 문자열, JSON 문서, 바이트열, UUID |
| `Date`, `Time`, `Timestamp`, `TimestampTz` | 직접 정의한 newtype. 아래 표 |
| `Other(Box<str>)` | 따로 다루지 않는 타입(interval, 배열, timetz 등)을 DB가 준 문자열 그대로. 다루는 DB가 늘 때 변형을 더한다 |

| 날짜·시간 타입 | 표현 | 표시 형식 |
|---|---|---|
| `Date(i32)` | 1970-01-01부터의 일 수. 천문 연도(0년 = 기원전 1년) | `2026-11-21`, 기원전은 `0044-03-15 BC` |
| `Time(i64)` | 자정부터의 마이크로초, `24:00:00`까지 | `13:45:30.12`(끝의 0은 뺀다) |
| `Timestamp(i64)` | 시간대 없는 날짜·시각, epoch부터의 마이크로초 | `2026-11-21 02:02:53.123456` |
| `TimestampTz(i64)` | UTC 기준 epoch부터의 마이크로초 | `2026-11-21 02:02:53.123456+00`. 사용자 시간대 표시는 Phase 1에서 정한다 |

외부 날짜 크레이트(chrono, time)를 쓰지 않는다. 드라이버가 자기 타입에서 바꿔 넣는다. PostgreSQL의 `infinity` 같은 특수 값은 `Other`로 넣는다.

**표시 문자열**: `Value::display_text(max_chars)`가 셀에 보여 줄 문자열을 만든다. 결과 표는 화면에 그리는 셀에만 이 함수를 부른다.
- `NULL`, `true`/`false`, `NaN`, `Infinity`, `-Infinity`처럼 쓴다.
- 길이가 정해지지 않은 값(문자열, 소수, JSON, 바이트)은 `max_chars`글자에서 자르고 `…`를 붙인다.
- 제어 문자는 공백 하나로 바꾼다. 바이트는 `\x0102...` 형식이다.

**`ColumnInfo`**: 열 이름과 DB 타입 이름.

**`ResultChunk`**: 결과 행 몇백~천 개를 행 우선으로 펼친 `Vec<Value>` 하나와 열 수. 묶음마다 할당이 한 번이다. 열 수가 0이거나 값 개수가 열 수의 배수가 아니면 만들 수 없다(`ResultError`).

**`ResultRows`**: 열 정보와 받은 묶음을 모아 두고 행 번호로 셀을 찾는다(`cell(row, col)`). 묶음 크기는 달라도 된다. 결과 표는 이 저장소만 본다. 스트리밍 단위(`ResultStream`)는 P0-3(#8)에서 Driver trait과 함께 정한다.
