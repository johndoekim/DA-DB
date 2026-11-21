# Task #6 1단계 보고서: 워크스페이스와 빈 창

| 항목 | 값 |
|---|---|
| 이슈 | #6 |
| 브랜치 | `task/6-workspace-sql-editor` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_6.md](../plans/task_6.md) |
| 구현계획서 | [task_6_impl.md](../plans/task_6_impl.md) |
| 작성일 | 2026-11-20 |
| 승인 | 작업지시자 지시 "pr 전까지 쭉 진행"(2026-11-20)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **워크스페이스 `Cargo.toml`**: 멤버 3개(`crates/app`, `crates/core`, `crates/drivers/postgres`), `resolver = "3"`, `[workspace.package]`(edition 2024, 0.1.0, `publish = false`), `[workspace.dependencies]`(`gpui-kit = "=0.10.0"`, `anyhow = "1"`), `[workspace.lints.clippy]`(rust_style.md 8절 그대로).
- **`clippy.toml`**: rust_style.md 8절의 세 줄에 `doc-valid-idents`를 더했다(2절).
- **`dadb-core`, `dadb-driver-postgres`**: 크레이트 문서 주석만 있는 라이브러리. `dadb-core`에 `#![warn(missing_docs)]`.
- **`dadb-app`**
  - `main.rs`: release 빌드에서 콘솔 창을 띄우지 않는 `windows_subsystem` 속성, `gpui_kit::application().with_assets(..).run(..)`, `open_main_window(cx) -> anyhow::Result<()>`(창 제목 `DA-DB`). 창을 열지 못하면 `report_startup_failure`로 표준 에러에 원인을 쓰고 `cx.quit()`한다. 이 함수에는 `#[expect(clippy::print_stderr, reason = ...)]`를 달았다.
  - `main_view.rs`: 빈 `div().size_full()`을 그리는 루트 뷰 `MainView`.
- **`Cargo.lock`** 커밋.

## 2. 계획과 달라진 점

- **`clippy.toml`에 `doc-valid-idents`를 추가했다.** pedantic의 `doc_markdown`이 `dadb-driver-postgres`의 문서 주석 "PostgreSQL"을 코드 식별자로 보고 백틱을 요구했다. lint를 끄면 진짜 코드 이름에 백틱을 빠뜨린 경우도 놓치므로, 지원 예정 DB 이름 7개(PostgreSQL, MySQL, MariaDB, SQLite, ClickHouse, DuckDB, MongoDB)만 허용 목록에 넣었다. `".."`로 clippy 기본 목록은 유지한다. 구현계획서의 "rust_style 8절 그대로"에서 한 항목이 늘었으므로 4단계에서 rust_style.md 8절에 반영한다.

## 3. 테스트와 확인 결과

**빌드 시간** (이 기기, 의존성 첫 빌드)

| 빌드 | 시간 |
|---|---|
| `cargo build -p dadb-app` (debug) | 5분 12초 |
| `cargo build --release -p dadb-app` | 8분 20초 |

**걸린 pedantic lint**

| lint | 위치 | 처리 |
|---|---|---|
| `doc_markdown` | `crates/drivers/postgres/src/lib.rs` 1행 "PostgreSQL" | `clippy.toml`의 `doc-valid-idents`에 등록 |

그 밖에는 걸린 lint가 없다. 예외 후보(`must_use_candidate`, `missing_errors_doc`, `missing_panics_doc`)도 아직 걸리지 않았다. 바이너리 크레이트의 비공개 모듈 항목은 이 lint들의 대상이 아니기 때문이다.

**cargo 명령**

```
$ cargo fmt --all
(변경 없음)

$ cargo clippy --workspace --all-targets -- -D warnings
    Checking gpui-component v0.10.0
    Checking gpui-kit v0.10.0
    Checking dadb-app v0.1.0 (D:\BAK\Source\DA-DB\crates\app)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 57.80s

$ cargo test --workspace
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
(크레이트 3개와 doctest, 모두 0개 통과)
```

**실행 확인** (release 빌드)

```powershell
$p = Start-Process target/release/dadb-app.exe -PassThru; Start-Sleep 3; $p.Refresh()
"title=[$($p.MainWindowTitle)] exited=$($p.HasExited)"
Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)"   # 자식 프로세스(conhost 등)
Stop-Process $p
```

```
title=[DA-DB] exited=False
children=[]
```

- 창 제목이 `DA-DB`이고 3초 뒤에도 살아 있다.
- 자식 프로세스가 없다. 콘솔 창이 붙으면 `conhost.exe`가 자식으로 생기므로 콘솔 창이 뜨지 않았다는 뜻이다.
- release 실행 파일 크기: 19,041,280바이트(약 18.2MB). SQL 문법 강조를 넣기 전의 값이고, 3단계에서 기준 구성으로 다시 잰다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 2단계에서 `MainView`에 `SqlEditor`를 붙인다. `MainView::new(window, cx)`의 시그니처는 그대로 둔다.
- 4단계 rust_style.md 8절 갱신 때 `doc-valid-idents`를 함께 적는다.
