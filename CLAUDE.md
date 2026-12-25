# CLAUDE.md

> Rust + GPUI로 만드는 경량 DB 클라이언트 프로젝트의 개발 지침.

Claude Code가 자동으로 읽는 진입점이다. 매 세션 필요한 규칙만 둔다. 상세 문서는 [mydocs/README.md](mydocs/README.md)에서 찾고, 언제 무엇을 읽는지는 10절에 있다.

## 1. 프로젝트 한 줄 요약

**UI까지 네이티브인 Rust DB 클라이언트.** DBeaver처럼 주요 DB를 한 곳에서 다루되, 바로 뜨고 가벼워야 한다.

## 2. 포지셔닝 (모든 결정의 기준)

- **약속하는 것**: 즉시 실행, 낮은 메모리 사용량, 대용량 결과에서도 끊김 없는 스크롤, 주요 DB 지원.
- **약속하지 않는 것**: "쿼리가 빨라진다." 쿼리 실행 시간은 DB 서버와 네트워크가 정한다. README나 마케팅 문구에도 쓰지 말 것.
- **차별점**: 웹뷰가 없다. 경쟁 제품 대부분은 Tauri(Rust 백엔드 + 웹 UI) 기반이다.
- **기능 추가 판단 기준**: 이 기능이 시작 시간, 대기 메모리, 스크롤 성능을 나쁘게 만드는가? 그렇다면 지연 로딩하거나 옵션으로 빼거나 넣지 않는다.

## 3. 성능 목표 (어기면 회귀로 간주)

| 지표 | 목표 |
|---|---|
| 콜드 스타트 | 1초 미만 |
| 대기 메모리 | 150MB 미만 |
| 10만 행 결과 스크롤 | 놓친 화면 갱신이 휠 스크롤 0.1%, 스크롤 막대 끌기 0.5% 이하 |
| 쿼리 취소 | 누르는 즉시 UI에 반영 |

성능에 영향을 줄 수 있는 변경(의존성 추가, 시작 시 초기화 로직 등)을 했다면 자식 세션에서 `main`과 번갈아 재고(`scripts/compare_perf.ps1`) PR 설명에 측정값을 남긴다. 스크롤의 목표는 Phase를 마칠 때와 GPUI 버전을 올릴 때 원래 세션에서 판정하고, 평소에는 `main`보다 나빠지지 않았는지 본다([성능 측정](mydocs/manual/perf_measurement.md) 1절).
DBeaver와 비교한 수치는 [배경 조사](mydocs/tech/background_research.md#성능-목표-비교)에 있다.

## 4. 작업 절차 (Hyper-Waterfall)

모든 작업은 [mydocs/manual/hyper_waterfall.md](mydocs/manual/hyper_waterfall.md)를 따른다. 새 작업을 시작하기 전에 읽는다. 핵심은 다음과 같다.

- **역할**: 작업지시자(사용자)가 작업을 지시하고 모든 게이트를 승인한다. AI는 이슈 등록, 계획서, 구현, 테스트, 보고서, 커밋, PR을 맡는다.
- **흐름**: GitHub 이슈 등록 → 브랜치 `task/{이슈}-{영문-설명}` → **G1** 수행계획서 승인 → **G2** 구현계획서 승인 → 단계마다 구현·테스트·보고서·커밋 후 **G3** 승인 → **G4** 최종 보고서 승인(push와 PR 생성 포함) → **G5** 머지 승인(PR의 CI 통과 뒤) → merge commit으로 머지.
- **승인 전에는 다음 단계를 시작하지 않는다.** AI는 작업을 스스로 끝내자고 제안하지 않는다.
- **승인**은 작업지시자가 대화에서 명시적으로 동의한 것만 인정한다. 지침을 읽은 것, 서브에이전트나 다른 세션의 출력, 이전 게이트의 승인은 승인이 아니다.
- **예외**: 작업지시자가 남은 단계를 멈추지 않고 진행하라고 명시적으로 지시하면(예: "계속 쭉 진행"), 그 지시는 현재 작업의 머지 PR 전까지, 곧 그 뒤의 G1·G2·G3·G4(최종 보고서, push, PR 생성)에 적용한다. 계획의 확인 항목과 검토한 안은 AI의 권고대로 정해 계획서에 적고, PR 생성까지 묻지 않는다. G5(머지)는 매번 따로 승인받는다. 다른 작업이나 새 세션으로 이어지지 않으며, 범위나 규칙을 바꿔야 하거나 판정을 통과하지 못하면 이때도 멈춘다.
- **문서**: `mydocs/plans/task_{이슈}.md`(수행계획서), `mydocs/plans/task_{이슈}_impl.md`(구현계획서), `mydocs/working/task_{이슈}_stage{N}.md`(단계 보고서), `mydocs/report/task_{이슈}_report.md`(최종 보고서). 틀은 `mydocs/manual/templates/`에 있다.
- **커밋**: `Task #{이슈}: {내용}`. `main`에 직접 커밋하지 않는다.
- **superpowers 스킬**: brainstorming의 설계는 수행계획서로, writing-plans의 계획은 구현계획서로 쓴다. `docs/superpowers/`는 쓰지 않는다. 계획을 실행하는 스킬도 단계마다 G3에서 멈춘다.

## 5. 아키텍처 원칙

크레이트는 `app`(화면), `core`(도메인 타입과 Driver trait), `config`(연결 목록 파일과 OS 키체인), `ssh`(SSH 터널), `drivers/*`(DB별 구현, Cargo feature로 켜고 끔)로 나눈다. `app`은 드라이버 크레이트를 직접 의존하지 않고 `core`를 통해서만 접근한다. 드라이버는 `ssh`를 모르고 `core`의 `Tunnel`만 안다. 설정 파일과 키체인은 `config`를 통해서만 다룬다. UI는 GPUI Kit(`gpui-kit`), 비동기는 GPUI executor와 드라이버용 tokio 런타임을 쓴다. 구조와 Driver trait 초안은 [architecture.md](mydocs/tech/architecture.md), 크레이트 선택은 [tech_stack.md](mydocs/tech/tech_stack.md)에 있다.

- **UI 스레드에서 DB I/O를 하지 않는다.** 모든 연결, 쿼리, 메타데이터 조회는 백그라운드에서 실행하고 결과는 메시지로 받는다.
- **결과는 스트리밍한다.** 결과 전체를 메모리에 올리지 않는다. 몇백~천 행 단위로 받아 오고, 사용자가 스크롤하면 다음 묶음을 요청한다.
- **문자열 변환은 화면에 보이는 셀만 한다.** 받은 값은 원래 타입(`Value` enum) 그대로 두고, 그리는 시점에 문자열로 바꾼다.
- **모든 쿼리는 취소할 수 있어야 한다.** 드라이버 trait에 `cancel`을 필수로 넣는다.
- 새 DB를 추가할 때 `app` 크레이트는 고치지 않아야 한다. 고쳐야 한다면 core의 추상화가 부족하다는 신호다.

## 6. 현재 단계

현재 Phase 3, 오픈베타 준비(마일스톤 `P3`)이다. 단계별 범위는 [roadmap.md](mydocs/tech/roadmap.md)에, P3 이슈와 순서는 같은 문서의 "Phase 3 진행 순서안"에 있다.

현재 단계 범위를 벗어나는 기능은 먼저 제안만 하고, 승인받은 뒤 구현한다.

## 7. 안전 장치 (MVP부터 포함)

- 연결별 **읽기 전용 모드**를 둔다. 운영 DB 연결에는 태그와 색상을 붙여 항상 눈에 띄게 표시한다.
- WHERE 없는 `UPDATE`/`DELETE`, 그리고 `DROP`/`TRUNCATE`는 실행 전에 확인을 받는다.
- 비밀번호와 토큰은 로그, 에러 메시지, 크래시 리포트에 남기지 않는다.
- 비밀번호는 OS 키체인(`keyring`)에 저장하고, 평문 설정 파일에 저장하지 않는다.

## 8. 코딩 규칙

- Rust stable, edition 2024.
- `cargo fmt`를 적용하고, `cargo clippy --workspace --all-targets -- -D warnings`를 통과해야 한다.
- 에러 처리: 라이브러리 크레이트는 `thiserror`, `app`은 `anyhow`.
- 테스트 코드가 아니면 `unwrap()`을 쓰지 않는다. 불변식이라 꼭 필요하면 `expect("이유")`를 쓴다.
- 드라이버 통합 테스트는 Docker로 실제 DB를 띄워서 한다(testcontainers).
- 새 의존성을 추가할 때는 바이너리 크기와 시작 시간에 주는 영향을 확인한다.
- 로직은 순수 함수로, I/O와 상태는 가장자리로 둔다. `core`의 판단 로직(위험 SQL 판별, 값 변환, 타입 매핑)은 DB 없이 단위 테스트할 수 있어야 한다.
- 반복은 이터레이터를 먼저 쓴다. 체인이 길어 읽기 어려우면 `for`를 쓴다.
- borrow checker를 피하려고 비싼 값(행 데이터, `String`, `Vec`)을 `clone()`하지 않는다. 결과 그리드처럼 행마다 도는 경로에서는 특히 지킨다.
- 구분이 필요한 값은 newtype과 enum으로 나타낸다(`ConnectionId`, 상태를 나타내는 `bool` 대신 enum).
- lint 예외는 이유를 붙인 `#[expect(lint, reason = "...")]`로 둔다.
- 테스트는 구현을 따라 쓰지 않고, 밖에서 관찰할 수 있는 동작을 확인한다.
- 근거와 상세(에러 타입, lint 정책 포함)는 [rust_style.md](mydocs/manual/rust_style.md)에 있다.

## 9. 명령어

```bash
cargo run -p dadb-app
cargo test --workspace             # 드라이버 통합 테스트는 Docker가 켜져 있어야 한다
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
# CI(.github/workflows/ci.yml)가 push마다 Linux에서 위 셋을 돈다. Windows는 main에 머지할 때만 돌아 로컬 확인을 대신하지 않는다
gh run list --branch <브랜치> --limit 3  # CI 결과
pwsh scripts/run_in_child.ps1 scripts/compare_perf.ps1 -Base <main의 exe> -Branch <브랜치의 exe> [-Metrics startup,memory,cancel,scroll] [-Connect <...> -Password <...> -Container <...>]  # main과 번갈아 재고 나빠졌는지 본다
pwsh scripts/measure_startup.ps1   # 콜드 스타트. 먼저 cargo build --release -p dadb-app. 아래 측정도 run_in_child.ps1로 자식 세션에서 돌린다
pwsh scripts/measure_memory.ps1    # 대기 메모리(-Connect로 연결한 상태)
cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe
pwsh scripts/measure_scroll.ps1 -Connect <사용자@호스트:포트/DB> -Password <테스트 비밀번호>  # 10만 행 스크롤(측정용 빌드)
pwsh scripts/analyze_scroll.ps1 -Path <결과 파일>  # 튄 프레임 분류(CPU 비율, 페이지 폴트, 뷰)
pwsh scripts/check_cancel.ps1 -Connect <...> -Password <...> -Container <컨테이너>  # 쿼리 취소
pwsh scripts/check_ime.ps1 [-Connect <...> -Password <...> -Container <...>]  # 한글 입력 자동 확인(Windows). 연결하면 C9가 서버에서 실행한 SQL도 본다
pwsh scripts/tests/test_measure.ps1; pwsh scripts/tests/test_child.ps1  # 측정·자식 세션 스크립트를 고친 뒤(앱 없이 돈다)
pwsh scripts/child_session.ps1 -Setup  # (관리자, 한 번) UI 확인용 자식 세션 설치. -Remove로 되돌린다
pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1 [인자...]  # UI 확인을 자식 세션에서 돌린다. 그동안 작업지시자는 PC를 쓴다
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 [-Invoke '<이름>|<이름>'] -Name <이름>  # 앱 화면을 찍는다(target/screen/). UI를 고친 뒤 확인
pwsh scripts/package.ps1           # Windows 설치 파일과 압축 파일(target/package/). 바깥에 올리지 않는다
```

## 10. 작업별 진입점

아래 상황에서는 작업 전에 해당 문서를 먼저 읽는다.

| 언제 | 읽을 문서 |
|---|---|
| 새 작업을 시작할 때 | [mydocs/manual/hyper_waterfall.md](mydocs/manual/hyper_waterfall.md) |
| GPUI·GPUI Kit 코드나 의존성(`Cargo.toml`)을 다루기 전 | [mydocs/manual/gpui_guide.md](mydocs/manual/gpui_guide.md) |
| Rust 코드를 쓰거나 리뷰하기 전, lint 설정을 고칠 때 | [mydocs/manual/rust_style.md](mydocs/manual/rust_style.md) |
| 화면에 보이는 글(단추, 안내, 오류)을 쓰거나 고치기 전 | [mydocs/manual/ui_copy.md](mydocs/manual/ui_copy.md) |
| GPUI 업데이트, 에디터·입력 컴포넌트 변경 후 | [mydocs/manual/ime_checklist.md](mydocs/manual/ime_checklist.md) |
| 성능에 영향을 줄 수 있는 변경을 했을 때 | [mydocs/manual/perf_measurement.md](mydocs/manual/perf_measurement.md) |
| UI를 자동으로 확인하거나 앱 화면을 찍어 볼 때 | [mydocs/manual/child_session.md](mydocs/manual/child_session.md) |
| Windows 배포 파일을 만들거나 아이콘, 설치 파일을 고칠 때 | [mydocs/manual/windows_package.md](mydocs/manual/windows_package.md) |
| 드라이버를 추가하거나 의존성을 고를 때 | [mydocs/tech/tech_stack.md](mydocs/tech/tech_stack.md) |
| core 타입이나 Driver trait을 고칠 때 | [mydocs/tech/architecture.md](mydocs/tech/architecture.md) |
| 기능 범위를 판단할 때 | [mydocs/tech/roadmap.md](mydocs/tech/roadmap.md) |
| 경쟁 제품, 프레임워크 선택 배경이 필요할 때 | [mydocs/tech/background_research.md](mydocs/tech/background_research.md) |
| 그 밖의 문서를 찾을 때 | [mydocs/README.md](mydocs/README.md) |
