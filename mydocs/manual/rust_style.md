---
kind: guide
status: active
canonical: mydocs/manual/rust_style.md
last_verified: 2026-12-23
---

# Rust 코딩 지침

Rust 코드를 쓰거나 리뷰하기 전, lint 설정을 고칠 때 읽는다.

[CLAUDE.md 8절](../../CLAUDE.md)에는 매 세션 지켜야 하는 규칙만 한 줄씩 있다. 이 문서는 그 규칙의 근거와 상세, 에러 타입과 lint 정책을 담는다. 두 문서가 다르면 CLAUDE.md를 따르고 이 문서를 고친다.

Microsoft [Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/)에서 이 프로젝트에 맞는 항목을 골라 반영했다. 괄호 안의 `M-XXX`는 그 가이드의 항목 ID다. 어느 항목을 왜 따르거나 따르지 않는지는 [9절](#9-microsoft-pragmatic-rust-guidelines-대응표)에 있고, 이렇게 정한 과정은 [Task #11 수행계획서](../plans/task_11.md)에 있다.

## 1. 설계 원칙: 로직은 순수 함수로, I/O와 상태는 가장자리로

"함수형으로 쓴다"를 이 프로젝트에 맞게 좁힌 원칙이다. 판단과 변환은 입력만 보고 결과를 돌려주는 함수로 만들고, DB I/O와 화면 상태 변경은 그 바깥에서 한다.

불변성을 모든 곳에 적용하지는 않는다. GPUI는 `Entity<T>`, `&mut self` 핸들러, `cx.notify()`로 상태를 바꾸는 프레임워크다. 상태를 바꾸는 대신 매번 새 값을 만드는 방식을 일괄 적용하면 복사와 할당이 늘어 대기 메모리와 스크롤 목표(CLAUDE.md 3절)에 부딪힌다.

| 크레이트 | 맡는 것 | 원칙 |
|---|---|---|
| `core` | 도메인 타입, Driver trait, 판단 로직 | I/O를 하지 않는다. DB 없이 단위 테스트할 수 있어야 한다 |
| `drivers/*` | DB 연결, 쿼리 실행, DB 값을 `core` 타입으로 변환 | I/O는 여기서 한다. 변환 로직은 I/O와 떼어 순수 함수로 테스트한다 |
| `app` | GPUI 화면과 상태 | 상태는 GPUI 방식대로 바꾼다. 무엇을 할지 판단하는 로직은 `core` 함수를 부른다 |

순수 함수로 떼어 낼 대상의 예
- 위험 SQL 판별: SQL 문자열을 받아 WHERE 없는 `UPDATE`/`DELETE`, `DROP`/`TRUNCATE`인지 판단한다(CLAUDE.md 7절). `dadb_core::sql_check`(#20)
- 셀 표시: `Value`와 표시 옵션을 받아 화면에 그릴 문자열을 만든다. 보이는 셀에만 부른다(CLAUDE.md 5절).
- 타입 매핑: DB 고유 타입과 값을 `Value`로 바꾼다.
- 스크롤 위치에서 다음에 요청할 행 범위를 계산한다.

인스턴스 상태와 관계없는 로직은 연관 함수(`Type::f`)보다 일반 함수로 둔다(M-REGULAR-FN).

## 2. 관용 표현

**이터레이터와 `for`**
- 변환, 걸러 내기, 모으기는 이터레이터로 쓴다. 크기를 아는 이터레이터의 `collect()`는 미리 할당하므로 `push` 루프보다 낫다(M-INITIAL-CAPACITY).
- 체인이 길어지거나, 중간에 여러 상태를 함께 바꾸거나, 분기가 많아 읽기 어려우면 `for`를 쓴다.

**`clone()`**
- 비싼 값(행 데이터, `String`, `Vec`, 결과 묶음)을 borrow checker를 피하려고 복사하지 않는다. 빌림 구조를 다시 짜거나, 소유권을 넘기거나, 참조를 쓴다.
- `Entity<T>`, `Arc`, `SharedString`의 `clone()`은 참조 카운트만 올리는 싼 복사라 써도 된다. GPUI 클로저에 핸들을 넘길 때 흔히 쓴다.
- 결과 그리드 그리기와 결과 묶음 변환은 핫패스다(M-HOTPATH). 여기서는 할당을 줄이고, 고칠 때는 전후를 측정한다.

**newtype과 enum**
- 같은 원시 타입이라도 뜻이 다르면 newtype으로 나눈다. 예: `ConnectionId(u64)`, `QueryId(u64)`. 서로 바꿔 넘기는 실수를 컴파일러가 잡는다(M-STRONG-TYPES).
- 상태는 `bool` 여러 개 대신 enum으로 나타낸다. 예: `is_running`, `is_cancelled` 대신 `QueryState::{Idle, Running, Cancelling, Done}`. 있을 수 없는 조합(`is_running`과 `is_cancelled`가 둘 다 참)이 생기지 않는다.
- 의미가 있는 숫자(묶음 크기 등)는 이름 있는 상수로 두고, 왜 그 값인지 주석을 단다(M-DOCUMENTED-MAGIC).

**다른 언어의 패턴을 그대로 옮기지 않는다** (M-RUST-SHAPED, M-WEASEL-WORDS)
- 필드마다 getter/setter를 만들지 않는다. 불변식을 지켜야 하는 필드만 메서드 뒤에 숨긴다.
- `Manager`, `Service`, `Helper`처럼 뜻이 흐린 이름을 쓰지 않는다. 무엇을 하는지 이름에 쓴다.
- 구현이 하나뿐인 trait을 미리 만들지 않는다. 다형성이 필요한 곳(`Driver`, `Connection`)에만 trait을 둔다.
- 상속을 흉내 낸 깊은 trait 계층을 만들지 않는다.

## 3. 에러와 패닉

### 에러 타입

- 라이브러리 크레이트(`core`, `drivers/*`)는 `thiserror`, `app`은 `anyhow`를 쓴다(CLAUDE.md 8절, M-APP-ERROR).
- 에러는 **상황별 공개 enum**으로 만든다. 연결 실패와 쿼리 실패처럼 겹치지 않는 상황은 `ConnectError`, `QueryError`로 나눈다. 모든 에러를 담는 enum 하나는 만들지 않는다. 함수가 실제로 낼 수 없는 종류까지 호출하는 쪽이 처리하게 되기 때문이다.
- 원인 에러는 `#[source]`로 남긴다. `core`는 드라이버 크레이트를 모르므로 드라이버의 에러(`sqlx::Error` 등)는 `BoxError`로 담는다. 드라이버 크레이트의 타입을 `core` 공개 타입에 드러내지 않는다(M-DONT-LEAK-TYPES).
- 같은 크레이트 안의 에러 변환은 `From`을 구현해 `?`로 한다. 호출하는 곳마다 `.map_err()`를 반복하지 않는다(M-FROM-ERROR).
- 드라이버 크레이트에서는 `impl From<sqlx::Error> for core::QueryError`를 쓸 수 없다. 두 타입 모두 그 크레이트 밖에 있어서 고아 규칙(orphan rule)에 걸린다. 드라이버 안에 변환 함수를 하나 두고 `.map_err(변환_함수)`로 쓴다.
- 에러 메시지(`Display`)에 연결 문자열, 비밀번호, 토큰을 넣지 않는다. 원인 에러를 담을 때도 그 메시지에 연결 문자열이 들어가는지 확인한다(CLAUDE.md 7절).

```rust
// core
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("쿼리가 취소되었습니다")]
    Cancelled,
    #[error(transparent)]
    Server(ServerError), // SQLSTATE, 메시지, 위치. 문법 오류도 여기에 온다
    #[error("연결이 끊겼습니다")]
    ConnectionLost(#[source] BoxError),
    #[error("드라이버가 예상하지 못한 응답입니다")]
    Unexpected(#[source] BoxError),
}
```

갈래는 `app`이 다르게 반응해야 하는 상황 단위로 둔다. 문법 오류는 SQLSTATE 한 종류(42601)일 뿐이고 반응(메시지와 위치 표시)도 다른 서버 에러와 같아서 따로 두지 않았다.

`app`에서 `core` 에러를 `match`할 때는 `_` 갈래를 쓰지 않는다. `core`에 종류가 늘면 여기서 컴파일 에러가 나서 처리를 빠뜨리지 않는다.

```rust
// app
match err {
    QueryError::Cancelled => self.mark_cancelled(cx),
    QueryError::Server(e) => self.show_server_error(&e, cx),
    QueryError::ConnectionLost(_) => self.show_reconnect(cx),
    QueryError::Unexpected(e) => self.show_error(&e, cx),
}
```

**Microsoft 방식(M-ERRORS-CANONICAL-STRUCTS)을 일부만 따르는 이유.** 그 항목은 에러를 구조체로 만들어 종류는 비공개로 두고 `is_xxx()` 메서드로만 공개하며, 만들 때 backtrace를 담으라고 한다. 이 프로젝트는 그 가운데 "전역 enum 금지"만 따른다.
- 종류를 숨기는 근거는 외부 사용자의 코드가 깨지지 않게 하는 것(future-proofing)이다. `core`와 드라이버는 이 워크스페이스 안에서만 쓰이므로, 종류를 추가하면 호출하는 곳도 같은 커밋에서 고친다.
- `app`은 취소, 인증 실패, 연결 끊김, 문법 오류에 각각 다르게 반응해야 한다. 공개 enum을 `match`하면 종류가 늘었을 때 처리 누락을 컴파일러가 잡는다. `is_xxx()` 방식은 빠뜨려도 컴파일된다.
- DB 에러는 대부분 버그가 아니라 예상된 상황이다. 필요한 정보는 우리 코드의 호출 위치보다 DB 서버의 메시지다. 버그를 추적할 backtrace는 `app`의 `anyhow`가 잡는다(`RUST_BACKTRACE`를 켰을 때).

core의 에러를 이 절에 맞게 나눈 결과(`ConnectError`, `QueryError`, `CancelError`)는 [아키텍처](../tech/architecture.md)의 Driver trait 절에 있다.

### 패닉

- 패닉은 프로그램 버그일 때만 낸다(M-PANIC-ON-BUG). DB 에러, 잘못된 SQL, 사용자 입력 오류는 `Result`로 돌려준다.
- 패닉은 프로그램을 멈춘다는 뜻이다. `catch_unwind`로 잡아 계속 실행하지 않는다(M-PANIC-IS-STOP).
- 테스트 밖에서 `unwrap()`을 쓰지 않는다(lint `unwrap_used`로 확인한다). 불변식이라 실패할 수 없으면 `expect`를 쓰고, 메시지에는 무엇이 성립해야 하는지 쓴다(M-PANIC-MESSAGE). 예: `.expect("BATCH_SIZE는 0보다 커야 한다")`.

## 4. 비동기 (드라이버)

- 드라이버는 별도 tokio 런타임에서 돌고, 결과는 채널로 GPUI 쪽에 넘긴다([GPUI 작업 시 주의](gpui_guide.md)).
- 행을 받아 변환하는 긴 루프에는 `.await` 지점을 둔다. 묶음 하나를 처리할 때마다 취소 신호를 확인할 수 있어야 취소가 바로 반영된다(M-YIELD-POINTS, CLAUDE.md 3절 쿼리 취소).
- 동기 API만 있는 드라이버는 `spawn_blocking`으로 돌린다. tokio 작업 스레드를 막지 않기 위해서다.
- 묶음 버퍼처럼 크기를 아는 `Vec`은 `Vec::with_capacity`로 만든다(M-INITIAL-CAPACITY).

## 5. 테스트

- 밖에서 관찰할 수 있는 동작을 확인한다. 구현의 분기를 그대로 따라 쓰거나, 목(mock)이 돌려준 값을 다시 확인하기만 하는 테스트는 쓰지 않는다(M-TAUTOLOGICAL-TESTS).
- `core`의 순수 함수는 단위 테스트로 확인한다. 위험 SQL 판별처럼 경계가 많은 로직은 경계 사례(주석 안의 `DELETE`, 문자열 안의 `WHERE`, 여러 문장 등)를 넣는다.
- 드라이버는 testcontainers로 실제 DB를 띄워 확인한다(CLAUDE.md 8절).
- 테스트 코드에서는 `unwrap()`, `dbg!`, `println!`을 써도 된다(`clippy.toml`에서 허용). 이 허용은 `#[test]` 함수와 `#[cfg(test)]` 모듈 안에만 적용된다. `tests/` 폴더의 도우미 함수(예: `tests/common/mod.rs`, 기대값을 만드는 함수)에서는 `unwrap()` 대신 실패 이유를 적은 `expect("...")`를 쓴다(#8에서 정했다). 실패했을 때 무엇이 틀렸는지도 메시지로 바로 보인다.
- 드라이버 통합 테스트는 `cargo test --workspace`에서 기본으로 돈다. 그래서 Docker가 켜져 있어야 한다. `#[ignore]`로 빼면 돌리지 않게 되어 쿼리 취소 같은 확인이 묻히므로 빼지 않는다. 측정만 하는 테스트만 `#[ignore = "측정용 ..."]`으로 두고 release 빌드에서 `--ignored`로 돌린다.
- 여러 테스트 파일이 함께 쓰는 도우미는 `tests/common/mod.rs`에 두고 `#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")] mod common;`으로 가져온다. 파일마다 쓰는 도우미가 달라 `expect`로는 둘 수 없다.

## 6. 주석과 문서 주석

- `core`의 공개 항목에는 문서 주석을 단다(`core`의 `lib.rs`에 `#![warn(missing_docs)]`). 드라이버를 추가하는 사람이나 AI가 읽는 것이 `core`의 trait과 타입이기 때문이다. `app`과 드라이버 크레이트에는 요구하지 않는다.
- 주석에는 코드가 무엇을 하는지보다 왜 그렇게 하는지를 쓴다.
- 주석과 문서 주석에 작업 경과나 설계 일지("처음에는 …로 했다가", "Task #12에서 바꿈")를 쓰지 않는다. 경과는 `mydocs/`의 계획서와 보고서에 쓴다(M-NO-META-DESIGN-DOCUMENTATION).
- `unsafe`는 꼭 필요할 때만 쓰고, 블록마다 왜 안전한지 `// SAFETY:` 주석을 단다(M-UNSAFE, lint `undocumented_unsafe_blocks`).

## 7. 로그

- `println!`, `eprintln!`, `dbg!`로 로그를 남기지 않는다(M-LOG-NOT-PRINT, lint `print_stdout`, `print_stderr`, `dbg_macro`).
- 로그는 이름 있는 필드를 가진 구조화된 이벤트로 남긴다(M-LOG-STRUCTURED). `app`의 `diagnostics::record(Event::…)`만 쓴다(#115). `log::warn!` 같은 자유로운 글은 우리 코드에서 쓰지 않는다.
- 로그에 비밀번호, 토큰, 연결 문자열을 남기지 않는다(CLAUDE.md 7절). 쿼리 본문, 결과 값, 서버가 준 글, 파일 경로도 남기지 않는다. `Event`의 칸에 `String`을 두지 않으면 지켜진다. 자세한 것은 [아키텍처](../tech/architecture.md#로그와-크래시-기록)에 있다.

## 8. lint 정책

기계로 확인할 수 있는 규칙은 lint로 강제한다(M-STATIC-VERIFICATION). 아래 설정은 Cargo 워크스페이스를 만든 #6에서 넣었다. CLAUDE.md 8절의 `-D warnings` 때문에 `warn`으로 둔 lint도 모두 에러가 된다.

**워크스페이스 루트 `Cargo.toml`**

```toml
[workspace.lints.clippy]
# 기본 그룹(correctness, suspicious, style, complexity, perf)은 따로 켜지 않아도 켜져 있다.
pedantic = { level = "warn", priority = -1 }

# pedantic 가운데 끈 lint는 없다. 끌 때는 이유를 주석으로 단다.
# 정한 과정과 이유는 mydocs/manual/rust_style.md 8절에 있다.

# restriction 그룹에서 고른 lint
unwrap_used = "warn"                     # CLAUDE.md 8절: 테스트 밖 unwrap() 금지
allow_attributes_without_reason = "warn" # lint 예외에는 이유를 단다
undocumented_unsafe_blocks = "warn"      # unsafe 블록에는 SAFETY 주석
dbg_macro = "warn"                       # 로그는 로깅 크레이트로 남긴다
print_stdout = "warn"
print_stderr = "warn"
```

**각 크레이트의 `Cargo.toml`**

```toml
[lints]
workspace = true
```

**워크스페이스 루트 `clippy.toml`**

```toml
allow-unwrap-in-tests = true
allow-dbg-in-tests = true
allow-print-in-tests = true

# pedantic의 doc_markdown이 DB 제품 이름을 코드 식별자로 보고 백틱을 요구하지 않게 한다.
# ".."은 clippy 기본 목록을 유지한다는 뜻이다.
doc-valid-idents = ["..","PostgreSQL","MySQL","MariaDB","SQLite","ClickHouse","DuckDB","MongoDB","DBeaver"]
```

**pedantic 예외 (#6, #7에서 확정)**
- 끈 pedantic lint는 없다. #6 코드에서 걸린 것은 `doc_markdown` 하나였다. 문서 주석의 "PostgreSQL"을 코드 식별자로 본 것이라, lint를 끄지 않고 DB 제품 이름만 `doc-valid-idents`에 등록했다. lint를 끄면 진짜 코드 이름에 백틱을 빠뜨린 경우도 놓친다. 지원할 DB가 늘면 이 목록에 이름을 더한다.
- 후보였던 `must_use_candidate`, `missing_errors_doc`, `missing_panics_doc`도 끄지 않는다. `core`에 공개 API가 처음 생긴 #7에서 걸린 수를 세고 정했다([Task #7 1단계 보고서](../working/task_7_stage1.md) 3.2절).
  - `must_use_candidate`(17곳): `#[must_use]`를 단다. 공개 생성자와 접근자는 결과를 버리면 의미가 없고, 표시가 문서 역할을 한다.
  - `missing_errors_doc`(2곳): `Result`를 돌려주는 공개 함수에 `# Errors` 절을 쓴다. 드라이버를 쓰는 사람이 실패하는 경우를 알아야 한다.
  - `missing_panics_doc`(0곳): 공개 함수에 패닉 경로가 생기면 `# Panics` 절로 알린다.
  - 드라이버 크레이트(#8)에서는 `must_use_candidate`가 한 곳도 걸리지 않았다. 공개 항목이 `PostgresDriver`와 상수뿐이고 나머지는 trait 구현이다. 그대로 켜 둔다.
- 문서 주석에 조사를 붙여 쓴 제품 이름("PostgreSQL은", "PostgreSQL의")은 `doc-valid-idents`에 걸리지 않아 `doc_markdown`이 백틱을 요구한다(#8). lint를 끄지 않고 "PostgreSQL 서버는"처럼 띄어 쓴다.

**`core`의 `lib.rs`**

```rust
#![warn(missing_docs)]
```

**켜지 않는 것**
- `cargo` 그룹: `multiple_crate_versions`는 GPUI의 큰 의존성 트리에서 거의 확실히 걸린다. `cargo_common_metadata`는 crates.io에 올리지 않는 크레이트에 의미가 없다.
- `nursery` 그룹: 아직 다듬어지는 중인 lint라 잘못 걸리는 경우가 있다.
- Microsoft가 제안한 나머지 restriction lint: 필요해지면 하나씩 추가하고 이 절에 이유를 적는다.

**lint 예외 쓰는 법** (M-LINT-OVERRIDE-EXPECT)
- `#[expect(clippy::too_many_lines, reason = "...")]`처럼 `expect`에 이유를 붙인다. `expect`는 그 lint가 더 이상 걸리지 않으면 경고를 내므로 필요 없어진 예외가 남지 않는다.
- 플랫폼이나 feature에 따라 lint가 걸리기도 하고 안 걸리기도 해서 `expect`를 쓸 수 없을 때만 `#[allow(lint, reason = "...")]`를 쓴다.

## 9. Microsoft Pragmatic Rust Guidelines 대응표

확인한 날짜: 2026-11-20. 원문은 [Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/)에 있다. AI 에이전트용 한 파일본 [all.txt](https://microsoft.github.io/rust-guidelines/agents/all.txt)도 있지만 약 34k 토큰이라 세션에 통째로 넣지 않는다.

표에 없는 항목(FFI, 매크로, 라이브러리 배포 관련 등)은 지금 이 프로젝트에 해당하지 않는다. 해당하는 코드를 쓰게 되면 원문을 확인하고 이 표에 추가한다.

| 항목 | 결정 | 내용과 이유 |
|---|---|---|
| M-DESIGN-FOR-AI | 조정해서 채택 | 강한 타입, 테스트하기 쉬운 구조는 따른다. 공개 항목 문서는 `core`에만 요구한다(6절) |
| M-RUST-SHAPED, M-WEASEL-WORDS | 채택 | 2절 |
| M-REGULAR-FN | 채택 | 1절 |
| M-STRONG-TYPES | 채택 | 2절 newtype |
| M-DOCUMENTED-MAGIC | 채택 | 2절 |
| M-INITIAL-CAPACITY | 채택 | 2절, 4절 |
| M-HOTPATH | 채택 | 2절. 결과 그리드 그리기와 결과 묶음 변환을 핫패스로 본다 |
| M-ERRORS-CANONICAL-STRUCTS | 조정해서 채택 | "전역 enum 금지"만 따른다. 비공개 종류와 `is_xxx()`, backtrace 필드는 따르지 않는다(3절) |
| M-APP-ERROR | 채택 | `app`은 `anyhow` |
| M-FROM-ERROR | 채택 | 3절. 드라이버 크레이트에서는 고아 규칙 때문에 변환 함수를 쓴다 |
| M-DONT-LEAK-TYPES | 채택 | 3절. 드라이버 크레이트의 타입을 `core` 공개 타입에 드러내지 않는다 |
| M-PANIC-ON-BUG, M-PANIC-IS-STOP, M-PANIC-MESSAGE | 채택 | 3절 |
| M-YIELD-POINTS | 채택 | 4절. 쿼리 취소가 바로 반영되게 하는 데 필요하다 |
| M-TAUTOLOGICAL-TESTS | 채택 | 5절 |
| M-NO-META-DESIGN-DOCUMENTATION | 채택 | 6절 |
| M-UNSAFE, M-UNSOUND | 채택 | 6절 |
| M-LOG-NOT-PRINT | 채택 | 7절 |
| M-LOG-STRUCTURED | 채택 | 7절. `diagnostics::Event`(#115) |
| M-STATIC-VERIFICATION | 조정해서 채택 | 8절. `cargo`, `nursery` 그룹은 켜지 않고, restriction lint는 6개만 켠다 |
| M-LINT-OVERRIDE-EXPECT | 채택 | 8절 |
| M-FEATURES-ADDITIVE | 채택 | 드라이버를 Cargo feature로 켜고 끈다. feature를 켰을 때 다른 기능이 꺼지거나 깨지면 안 된다 |
| M-LATEST-EDITION | 이미 따름 | edition 2024 (CLAUDE.md 8절) |
| M-MIMALLOC-APPS | 넣지 않음 | 작업지시자 결정(2026-11-21). 넣은 빌드와 번갈아 쟀다.<br>#6([3단계 보고서](../working/task_6_stage3.md)): 대기 메모리(Private Bytes) +11.8MB. 콜드 스타트 차이(-8ms)는 편차 범위다.<br>#7([4단계 보고서](../working/task_7_stage4.md)): 10만 행 결과 표 스크롤 프레임에 효과가 없다(큰 창 초과 프레임 35 → 40). 10만 행 적재 후 메모리 +33MB, 대기 메모리 +7MB.<br>#9([5단계 보고서](../working/task_9_stage5.md) 3.8절, 드라이버 스트리밍을 붙인 뒤): 큰 창 스크롤 초과 프레임 16 → 17로 효과가 없다. 대기 메모리(연결함) +13.8MB, 10만 행 적재 후 +36MB.<br>할당 패턴이 크게 바뀌면(예: 드라이버 스트리밍) 같은 스크립트로 다시 잰다 |
| M-THROUGHPUT | 드라이버에만 참고 | 처리량 위주 지침이라 UI 지연 목표와 맞지 않는다. 드라이버의 묶음 처리에만 참고한다 |
| M-TARGET-CPU | 제외 | 서버용 지침이다. 배포한 바이너리가 어떤 CPU에서 돌지 알 수 없다 |
| M-MSRV | 제외 | 배포하는 라이브러리가 없다. 최신 stable을 쓴다 |
| M-CANONICAL-DOCS, M-MODULE-DOCS | 제외 | 배포용 라이브러리의 문서 형식이다. `core` 문서 주석만 요구한다 |
