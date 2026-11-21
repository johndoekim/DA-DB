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

`Value`에는 최소한 Null, Bool, Int, Float, Decimal(정밀도 유지를 위해 문자열로 보관), Text, Bytes, Date/Time, Json, Uuid, Other(String)를 둔다.
