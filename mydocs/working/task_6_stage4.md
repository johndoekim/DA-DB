# Task #6 4단계 보고서: 결정 반영과 문서 정리

| 항목 | 값 |
|---|---|
| 이슈 | #6 |
| 브랜치 | `task/6-workspace-sql-editor` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_6.md](../plans/task_6.md) |
| 구현계획서 | [task_6_impl.md](../plans/task_6_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "pr 전까지 쭉 진행"(2026-11-20)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **mimalloc**: 작업지시자 결정(2026-11-21)에 따라 넣지 않았다. 코드는 바꾸지 않았다.
- **[CLAUDE.md](../../CLAUDE.md)**
  - 5절과 10절의 "gpui-component"를 GPUI Kit으로 고쳤다.
  - 9절 명령 블록을 실제 명령으로 바꿨다. `cargo run -p dadb-app`과 측정 스크립트 두 줄을 넣고, "실제 명령으로 바꿀 것" 줄을 지웠다.
  - 10절 표에 성능 측정 문서 행을 더했다.
- **[GPUI 작업 시 주의](../manual/gpui_guide.md)**
  - 이름 변경(gpui-component → GPUI Kit, 저장소 `longbridge/gpui-kit`)을 적었다.
  - 의존성 고정을 git `rev`에서 crates.io 정확한 버전과 `Cargo.lock` 커밋으로 바꿨다. main에만 있는 수정이 필요할 때의 `rev` 전환과 `test-support` 위치도 적었다.
  - 예제 위치를 `story` 크레이트, `examples/`(예: `example-editor`), 받아 둔 크레이트 소스와 UI 테스트로 고쳤다.
- **[Rust 코딩 지침](../manual/rust_style.md)**
  - 8절: "후보" 주석을 확정 내용(끈 pedantic lint 없음, 후보 3개는 #7·#8에서 판단)으로 바꿨다. `clippy.toml`의 `doc-valid-idents`와 그 이유를 더했다.
  - 9절: M-MIMALLOC-APPS를 "보류"로 바꾸고 측정값과 3단계 보고서 링크를 적었다.
- **워크스페이스 `Cargo.toml`**: `[workspace.lints.clippy]`의 "후보" 주석을 rust_style.md 8절과 같게 고쳤다(2절).
- **[기술 스택](../tech/tech_stack.md)**: UI 행을 GPUI Kit으로 고쳤다. 정확한 버전 고정과 `tree-sitter-sql` 기능을 적었다.
- **[아키텍처](../tech/architecture.md)**: 크레이트 구조에 패키지 이름(`dadb-` 접두어)과 그 이유 한 줄을 더했다.
- **[로드맵](../tech/roadmap.md)**
  - P0-1 행을 "GPUI Kit을 crates.io 정확한 버전으로 고정, 창과 SQL 에디터(문법 강조 포함)"로 고쳤다.
  - "통과하지 못했을 때"의 gpui-component 표기도 GPUI Kit으로 고쳤다(2절).
- **[문서 목록](../README.md)**: 고친 문서 5개의 `last_verified`를 front matter와 목록에서 2026-11-21로 맞췄다.
- **[3단계 보고서](task_6_stage3.md)**: 승인 줄에 G3 결정을 적었다.
- **이슈 #6 본문**: 목표의 두 줄을 고쳤다(3절).

## 2. 계획과 달라진 점

- **워크스페이스 `Cargo.toml`의 lint 주석도 고쳤다.** 계획의 4단계 파일 목록에는 없다. 주석이 "확정한다 / 후보"로 남아 있으면 rust_style.md 8절과 어긋나서 같은 문구로 맞췄다. 주석만 바꿨고 설정 값은 그대로다.
- **로드맵의 "통과하지 못했을 때" 항목도 GPUI Kit으로 고쳤다.** 계획은 P0-1 행만 고치는 것이었다. 같은 문서 안에서 이름이 섞이지 않게 했다.
- **`gpui_guide.md`에 `test-support` 위치 한 줄을 더했다.** 의존성 규칙의 일부라서 의존성 고정 항목에 넣었다(구현계획서 공통 제약과 같은 내용).

## 3. 테스트와 확인 결과

### 3.1 cargo 명령

```
$ cargo fmt --all --check
(변경 없음)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.04s

$ cargo test --workspace
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
(dadb_core, dadb_driver_postgres, doctest는 0개 통과)
```

### 3.2 문서 확인

```
== C1
D:\BAK\Source\DA-DB\mydocs\manual\templates\impl.md: task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}_impl.md
== C2
== C3
== C4
== last_verified 일치(front matter vs 목록)
== 남은 gpui-component 표기
gpui_guide.md:12: - **이름**: gpui-component는 GPUI Kit으로 이름이 바뀌었다(...)
gpui_guide.md:19: - 받아 둔 크레이트 소스: `~/.cargo/registry/src/*/gpui-component-<버전>/src`. (...)
tech_stack.md:16: | UI | **GPUI Kit** (`gpui-kit`, 구 gpui-component) | (...)
```

- C1: 템플릿 자리표시자 5건뿐이다([3단계 보고서](task_6_stage3.md) 3.6절과 같은 기준).
- C2, C3, C4: 출력 없음.
- front matter와 문서 목록의 `last_verified`가 모두 일치한다(위 검사 출력 없음).
- 남은 "gpui-component"는 옛 이름을 알려 주는 문장과 크레이트 소스 경로뿐이다.

### 3.3 이슈 #6 본문

고치기 전과 뒤(`diff`):

```
10,11c10,11
< - GPUI와 gpui-component를 git `rev`로 고정
< - 창 하나와 SQL 에디터(gpui-component 코드 에디터)
---
> - GPUI Kit(`gpui-kit`)을 crates.io 정확한 버전으로 고정
> - 창 하나와 SQL 에디터(GPUI Kit 코드 에디터, SQL 문법 강조 포함)
```

`gh issue edit 6 --body-file` 뒤 다시 조회한 결과:

```
$ gh issue view 6 --json body -q .body | grep -n "GPUI Kit"
10:- GPUI Kit(`gpui-kit`)을 crates.io 정확한 버전으로 고정
11:- 창 하나와 SQL 에디터(GPUI Kit 코드 에디터, SQL 문법 강조 포함)
```

## 4. 피드백과 반영

- 3단계 G3에서 작업지시자가 권고대로 진행하라고 했다(2026-11-21). mimalloc은 넣지 않았고, 재부팅 직후 1회는 미측정으로 두었다.

## 5. 다음 단계에 미치는 영향

- 최종 보고서에 넣을 것
  - 빌드 직후 첫 실행이 1.3초 안팎이었던 점(위험 요소)
  - #7로 넘긴 것: mimalloc 재측정, pedantic 후보 3개 판단
- 한글 입력 자동 확인 스크립트를 저장소에 둘지는 G4에서 작업지시자가 정한다.
