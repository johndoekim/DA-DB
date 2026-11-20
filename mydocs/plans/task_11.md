# Task #11 수행계획서: 코딩 지침 정리

| 항목 | 값 |
|---|---|
| 이슈 | #11 |
| 브랜치 | `task/11-coding-guidelines` |
| 마일스톤 | P0 스파이크 |
| 작성일 | 2026-11-20 |
| 경로 | 작은 이슈용 간소 경로 (작업지시자 동의 2026-11-20). 문서만 고치고 단계가 하나다. 구현계획을 이 문서 6절에 합쳐 G1·G2를 한 게이트로 처리하고, 단계 보고서는 쓰지 않는다 |
| 승인 | 2026-11-20 (G1·G2) |

## 1. 목적

코드 작업(#6)을 시작하기 전에 코딩 지침을 정한다. 지침이 없으면 첫 작업에서 만든 습관이 이후 코드의 기준이 된다.

작업지시자가 "best practice와 함수형으로 코딩하라"는 지침을 CLAUDE.md에 넣자고 제안했다. 대화(2026-11-20)에서 다음 방향을 정했다.

- **일반 문구는 넣지 않는다.** "모범 사례를 따르라"는 문장은 AI의 행동을 바꾸지 못하고 매 세션 컨텍스트만 차지한다. 지킬 수 있고 확인할 수 있는 규칙을 쓴다.
- **"함수형"은 범위를 좁힌다.** "로직은 순수 함수로, I/O와 상태는 가장자리로"로 쓴다. GPUI는 `Entity<T>`, `&mut self` 핸들러, `cx.notify()`로 돌아가는 상태 중심 프레임워크다. 불변성을 일괄 적용하면 복사와 할당이 늘어 대기 메모리(150MB 미만)와 10만 행 스크롤 목표에 부딪힌다.
- **Microsoft Pragmatic Rust Guidelines는 골라서 쓴다.** AI 에이전트가 읽도록 쓴 가이드라 참고할 만하지만, 전체(약 34k 토큰)를 넣으면 매 세션 컨텍스트가 크게 줄고, 라이브러리·서버 기준 항목은 이 프로젝트와 맞지 않는다.
- **글보다 lint로 강제한다.** 기계가 확인할 수 있는 규칙은 workspace lint로 둔다.

## 2. 범위

**포함**
- CLAUDE.md 8절에 구체적인 코딩 규칙 6줄과 상세 문서 링크 1줄을 추가한다.
- CLAUDE.md 10절 작업별 진입점 표에 한 행을 추가한다.
- `mydocs/manual/rust_style.md`를 새로 만든다. 구성은 6절에 있다.
- `mydocs/README.md` 문서 목록에 등록한다.
- 머지한 뒤 이슈 #6 본문의 목표에 "workspace lint 적용" 한 줄을 추가한다.

**범위 밖**
- **workspace `Cargo.toml`에 lint를 실제로 넣는 일**: 아직 Cargo 프로젝트가 없다. 워크스페이스를 만드는 #6에서 넣고, 실제로 걸리는 lint를 보고 예외 목록을 확정한다.
- **mimalloc 도입**(M-MIMALLOC-APPS): 대기 메모리에 영향을 주는 의존성이다. #6에서 메모리 측정 방법을 정한 뒤 측정하고 따로 판단한다.
- **로깅 크레이트 선택**: 로깅이 필요해지는 작업에서 정한다. 이번에는 "구조화된 로그, 비밀값 제외"라는 원칙만 적는다.
- **CI**: 로드맵에 P1 후보로 있다.

## 3. 검토한 방식

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | CLAUDE.md 8절에 몇 줄, 상세는 `mydocs/manual/rust_style.md` | CLAUDE.md는 짧게 유지된다. 기존 문서 구조(10절 진입점 → manual)와 같다 | 상세 문서는 10절 진입점을 보고 직접 읽어야 한다 | **채택** |
| B | CLAUDE.md에 모두 쓴다 | 매 세션 확실히 읽힌다 | CLAUDE.md의 원칙("매 세션 필요한 규칙만 둔다")과 어긋난다. lint 설정 같은 내용은 코드를 쓰지 않는 세션에도 컨텍스트를 차지한다 | 제외 |
| C | Microsoft `all.txt`를 `@`로 불러오거나 링크만 둔다 | 손이 가장 적게 든다 | 불러오면 매 세션 약 34k 토큰이다. 링크만 두면 실제로 읽히지 않는다. 어느 쪽이든 이 프로젝트의 예외(`thiserror` 유지, `cargo` lint 그룹 제외 등)를 나타낼 수 없다 | 제외 |
| D | `.claude/rules/rust.md`에 `paths: **/*.rs`를 붙여 Rust 파일을 다룰 때만 자동으로 읽히게 한다 | 진입점을 보지 않아도 필요한 때 읽힌다 | `paths` 조건이 무시되거나 표기에 따라 동작이 달라진다는 버그 보고가 있다(Claude Code 이슈 #13905, #17204, #22170). 문서 위치가 `mydocs/` 규칙에서 벗어난다 | 제외. 10절 진입점만으로는 읽히지 않는 문제가 실제로 보이면 다시 검토한다 |

## 4. 위험 요소

- **lint 정책을 코드 없이 정한다.** 실제 코드에서 얼마나 걸릴지 모른다. 그래서 이번에는 lint 그룹과 restriction lint 목록, 예외 후보까지만 정한다. 예외 목록은 #6에서 실제로 걸리는 lint를 보고 확정하고, 그때 `rust_style.md`도 함께 고친다.
- **규칙이 GPUI 관용 코드와 부딪힐 수 있다.** 예를 들어 `Entity<T>`나 `Arc`의 `clone()`은 참조 카운트만 올리는 싼 복사다. "clone 하지 않는다"를 그대로 쓰면 필요한 코드까지 막는다. 규칙에는 비싼 값(행 데이터, `String`, `Vec`)이라고 대상을 적는다.
- **CLAUDE.md가 길어진다.** 8절에는 7줄까지만 추가한다. 추가 전후 줄 수를 최종 보고서에 적는다.
- **Microsoft 가이드가 바뀔 수 있다.** 확인한 날짜(2026-11-20)를 적고, 가이드 문장을 옮기지 않고 항목 ID(M-XXX)로 연결한다.

## 5. 결정할 내용

이 계획서를 승인하면 아래 결정도 함께 승인하는 것으로 본다.

| 주제 | 결정 | 이유 |
|---|---|---|
| 에러 타입 | `thiserror`로 **상황별 공개 enum**을 만든다(`ConnectError`, `QueryError` 등). 모든 에러를 담는 enum 하나는 만들지 않는다. 원인 체인은 `#[source]`로 남기되, 드라이버 크레이트의 에러 타입을 `core` 공개 타입에 그대로 노출하지 않는다. Microsoft M-ERRORS-CANONICAL-STRUCTS 가운데 "전역 enum 금지"는 따르고, "종류는 비공개로 두고 `is_xxx()`로만 공개", "backtrace 필드"는 따르지 않는다 | Microsoft가 종류를 숨기는 근거는 future-proofing(외부 사용자 코드가 깨지지 않게)뿐인데, `core`와 드라이버는 같은 워크스페이스에서만 쓰여 variant를 추가하면 호출하는 곳도 같은 커밋에서 고친다. app은 취소·인증 실패·연결 끊김·문법 오류에 각각 다르게 반응해야 하므로, 공개 enum을 `match`해야 종류가 늘었을 때 처리 누락을 컴파일러가 잡는다. DB 에러는 대부분 버그가 아니라 예상된 상황이라 backtrace보다 서버 메시지가 쓸모 있고, 버그 추적용 backtrace는 app의 `anyhow`가 잡는다 (작업지시자와 논의, 2026-11-20) |
| clippy `pedantic` | 그룹 전체를 `warn`으로 켜고, 잡음이 큰 lint만 이유를 적어 끈다. 끌 후보: `must_use_candidate`, `missing_errors_doc`, `missing_panics_doc`. 확정은 #6 | `-D warnings`라서 경고는 모두 에러가 된다. 처음부터 켜야 나중에 한꺼번에 고치는 일이 없다 |
| clippy `cargo` 그룹 | 켜지 않는다 | `multiple_crate_versions`는 GPUI의 큰 의존성 트리에서 거의 확실히 걸리고, `cargo_common_metadata`는 배포하지 않는 크레이트에 의미가 없다 |
| restriction lint | `unwrap_used`, `allow_attributes_without_reason`, `undocumented_unsafe_blocks`, `dbg_macro`, `print_stdout`, `print_stderr`만 켠다. `clippy.toml`에 `allow-unwrap-in-tests`, `allow-dbg-in-tests`, `allow-print-in-tests`를 둔다 | `unwrap_used`는 CLAUDE.md 8절의 "테스트 밖 `unwrap()` 금지"를 기계로 확인한다. `print_*`, `dbg_macro`는 M-LOG-NOT-PRINT에 해당한다 |
| 문서 주석 | `core`의 공개 항목에만 요구한다(`core`의 `lib.rs`에 `#![warn(missing_docs)]`). `app`, 드라이버는 요구하지 않는다 | 드라이버를 추가하는 사람(또는 AI)이 읽는 것은 `core`의 trait과 타입이다. 모든 공개 항목에 문서를 요구하는 것은 라이브러리 기준이라 Phase 0에는 과하다 |

## 6. 구현 (1단계)

- [ ] **1. 현재 상태 기록**: CLAUDE.md 줄 수를 잰다. 최종 보고서의 비교 기준이다.
- [ ] **2. CLAUDE.md 8절 추가**: 기존 줄은 바꾸지 않고 아래 줄을 끝에 추가한다. 문구는 쓰면서 다듬을 수 있지만 줄 수와 내용은 이 범위를 넘지 않는다.
  - 로직은 순수 함수로, I/O와 상태는 가장자리로 둔다. `core`의 판단 로직(위험 SQL 판별, 값 변환, 타입 매핑)은 DB 없이 단위 테스트할 수 있어야 한다.
  - 반복은 이터레이터를 먼저 쓴다. 체인이 길어 읽기 어려우면 `for`를 쓴다.
  - borrow checker를 피하려고 비싼 값(행 데이터, `String`, `Vec`)을 `clone()`하지 않는다. 결과 그리드처럼 행마다 도는 경로에서는 특히 지킨다.
  - 구분이 필요한 값은 newtype과 enum으로 나타낸다(`ConnectionId`, 상태를 나타내는 `bool` 대신 enum).
  - lint 예외는 이유를 붙인 `#[expect(lint, reason = "...")]`로 둔다.
  - 테스트는 구현을 따라 쓰지 않고, 밖에서 관찰할 수 있는 동작을 확인한다.
  - 상세와 lint 정책은 `mydocs/manual/rust_style.md`에 있다.
- [ ] **3. CLAUDE.md 10절 추가**: `| Rust 코드를 쓰거나 리뷰하기 전, lint 설정을 고칠 때 | mydocs/manual/rust_style.md |`
- [ ] **4. `mydocs/manual/rust_style.md` 작성**
  - front matter: `kind: guide`, `status: active`, `canonical: mydocs/manual/rust_style.md`, `last_verified: 2026-11-20`
  - 절 구성
    1. 이 문서를 읽는 때: CLAUDE.md 8절과의 관계(8절은 매 세션 규칙, 이 문서는 근거와 상세)
    2. 설계 원칙: 로직은 순수 함수로, I/O와 상태는 가장자리로. 크레이트별 적용 표(`core`: 순수 로직과 타입, `drivers/*`: I/O와 변환, `app`: GPUI 상태와 화면). 순수 함수로 뽑을 대상 예시
    3. 관용 표현: 이터레이터와 `for`의 선택 기준, `clone()` 기준(싼 핸들 복사와 비싼 값 복사 구분), newtype과 enum, 크기를 아는 묶음 버퍼는 `Vec::with_capacity`(M-INITIAL-CAPACITY), C#·Java 패턴(getter/setter 남발, `Manager` 클래스, 깊은 trait 계층)을 옮기지 않는다(M-RUST-SHAPED)
    4. 에러와 패닉: 5절의 에러 타입 결정과 그 이유, 상황별 enum 예시와 app에서 `match`하는 예시, `?`와 `From` 사용(M-FROM-ERROR), 패닉은 프로그램 버그일 때만(M-PANIC-ON-BUG). DB 에러나 사용자 입력 오류는 `Result`로. `expect` 메시지는 왜 실패할 수 없는지를 쓴다(M-PANIC-MESSAGE). 에러 메시지에 비밀번호를 넣지 않는다(CLAUDE.md 7절)
    5. 비동기(드라이버): 긴 루프에는 yield point를 둔다(M-YIELD-POINTS). 취소가 바로 반영되게 하기 위해서다
    6. 테스트: 동어반복 테스트 금지(M-TAUTOLOGICAL-TESTS), `core` 순수 함수는 단위 테스트, 드라이버는 testcontainers
    7. 문서 주석: `core` 공개 항목에만 요구. 코드 주석과 문서 주석에 작업 경과나 설계 일지를 쓰지 않는다(M-NO-META-DESIGN-DOCUMENTATION). 경과는 `mydocs/`에 쓴다
    8. 로그: 구조화된 로그, 비밀값 제외(M-LOG-STRUCTURED). 크레이트 선택은 미정
    9. lint 정책: 5절 결정을 workspace `Cargo.toml`과 `clippy.toml` 초안으로 적는다. 크레이트는 `[lints] workspace = true`로 받는다. #6에서 적용한다
    10. Microsoft Pragmatic Rust Guidelines 대응표: 채택 / 조정해서 채택 / 제외 / 나중에 판단, 항목마다 이유 한 줄. 확인 날짜와 출처 링크
- [ ] **5. 문서 목록 등록**: `mydocs/README.md` 문서 목록에 한 줄 추가
- [ ] **6. 확인**
  - [Task #1 구현계획서](task_1_impl.md)의 C1~C4(깨진 링크, front matter, 문서 목록, BOM)를 실행한다. 모두 출력이 없어야 한다.
  - CLAUDE.md 8절에 추가한 줄이 7줄 이하인지, 10절에 `mydocs/manual/rust_style.md`가 있는지 확인한다.
- [ ] **7. 커밋**: `Task #11: CLAUDE.md 코딩 규칙 보강과 Rust 스타일 가이드`

## 7. 마무리

- [ ] **1. 최종 보고서**: `mydocs/report/task_11_report.md` 작성, 커밋 `Task #11: 최종 보고서`
- [ ] **2. G4 게이트에서 멈춘다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **3. push와 PR 생성** (`closes #11`)
- [ ] **4. G5 게이트에서 멈춘다.**
- [ ] **5. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
- [ ] **6. 이슈 #6 갱신**: 본문 목표에 "workspace lint 적용: `mydocs/manual/rust_style.md`의 lint 정책을 넣고, 실제로 걸리는 lint를 보고 예외 목록을 확정한다"를 추가한다. 문서가 `main`에 들어간 뒤에 해야 링크가 맞으므로 머지 뒤에 한다.

## 8. 성능 영향

해당 없음. 문서만 바뀐다. lint는 컴파일할 때만 확인하므로 실행 성능에 영향이 없다. 성능에 영향을 줄 수 있는 mimalloc은 범위 밖이다.
