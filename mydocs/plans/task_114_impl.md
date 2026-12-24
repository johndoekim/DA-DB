# Task #114 구현계획서: Windows CI와 릴리스 자동화

| 항목 | 값 |
|---|---|
| 이슈 | #114 |
| 브랜치 | `task/114-windows-ci` |
| 수행계획서 | [task_114.md](task_114.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 공통 제약

- 제품 코드의 동작은 바꾸지 않는다. 1단계는 시험만 고친다. (1단계에서 바뀌었다: 재현한 경합이 제품의 결함이라 `completion.rs`를 한 줄 고쳤다.)
- 워크플로는 `permissions: contents: read`로 둔다. 비밀값을 쓰지 않는다.
- 액션은 커밋 SHA로 적고 뒤에 판 번호를 주석으로 단다.
- 이 PC의 확인(fmt, clippy, 전체 시험)은 지금처럼 단계마다 돈다.

## 놓치기 쉬운 것

1. 붙잡은 조회를 풀지 않고 시험이 끝난다. 뒤의 정리가 멈추지 않아야 한다 → 1단계
2. "아무 일도 일어나지 않는다"를 보는 시험은 답이 늦게 오면 그냥 통과한다. 답이 실제로 온 뒤에 본다 → 1단계
3. 이름이 같은 크레이트의 여러 판(`jiff` 0.2와 1.0) 가운데 하나만 권고에 걸린다 → 2단계의 검사는 판마다 본다
4. Windows 러너의 줄 끝(CRLF): `.gitattributes`가 LF로 고정한다. `cargo fmt --check`를 Windows에서도 돌려 본다 → 3단계
5. Docker가 있는 PC에서는 Docker를 쓰는 시험이 섞여도 모른다 → 3단계에서 Docker를 끊고 돌린다

## 1단계: 시간에 기대는 시험

**파일**: `crates/app/src/main_view.rs`(시험 모듈), 필요하면 `crates/app/src/fake_driver.rs`

- [x] **1. 재현**: 키를 넣은 뒤 GPUI 작업을 돌리기 전에 조회의 지연보다 오래 멈춰, `typing_on_while_loading_keeps_the_load`가 같은 모습(5초 안에 `email`이 나오지 않음)으로 실패하는지 본다. 재현 코드는 커밋하지 않는다
- [x] **2. 자동완성 시험**: `typing_on_while_loading_keeps_the_load`, `late_names_refill_open_menu`, `member_menu_opens_when_names_arrive_in_time`이 `catalog_delay` 대신 `hold_catalog_calls`로 순서를 정한다. 1의 멈춤을 넣어도 통과한다
- [x] **3. 닫기 시험**: `closing_during_read_cancels_and_closes`는 `hold_cancels`로 취소를 붙잡고 "취소를 보내는 중…"을 읽은 뒤 푼다. `close_wait_is_capped`의 위쪽 한도(2초)를 뺀다(`settle`이 5초로 막는다)
- [x] **4. 늦게 온 이름**: `closed_menu_does_not_open_late`는 요청한 지 1초가 지난 뒤에 풀어, 답이 온 다음 메뉴가 닫혀 있는지 본다
- [x] **5. 확인과 커밋**: 고친 시험을 CPU를 바쁘게 한 채 되풀이한다 → `Task #114: 1단계 - 시간에 기대는 시험`

## 2단계: 의존성

**파일**: `Cargo.lock`, 생성 `deny.toml`, 생성 `.github/workflows/deps.yml`

- [x] **1. 올리기**: `cargo update -p serde_json -p url -p p521 -p ecdsa`. 다른 크레이트가 함께 바뀌면 까닭을 본다
- [x] **2. `deny.toml`**: 라이선스 허용 목록(지금 쓰는 것만), 출처는 crates.io만, `chrono` 권고는 까닭을 적어 넘긴다. 내부 크레이트는 `publish = false`라 라이선스를 보지 않는다
- [x] **3. 워크플로**: `Cargo.lock`·`Cargo.toml`·`deny.toml`이 바뀐 push, 매주, 손으로 부를 때 `cargo deny check`
- [x] **4. 확인과 커밋**: `cargo deny check` 통과. 허용 목록에서 하나를 빼면 실패하는지 본다. 전체 시험, 앱의 지표 → `Task #114: 2단계 - 의존성 검사`

## 3단계: CI와 문서

**파일**: `.github/workflows/ci.yml`, `mydocs/manual/hyper_waterfall.md`, `mydocs/tech/tech_stack.md`, `CLAUDE.md`(9절의 CI 설명 한 줄)

- [x] **1. SHA 고정**: `actions/checkout`, `Swatinem/rust-cache`, 2단계의 액션
- [x] **2. Windows 작업**: `main` push와 손으로 부를 때. clippy, Docker 없이 도는 시험(fmt는 Linux 작업과 결과가 같아 뺐다)
- [x] **3. 확인**: `actionlint`. 워크플로에 적은 명령을 Docker를 끊은 채 이 PC에서 그대로 돌린다
- [x] **4. 문서**: 무엇이 언제 도는지, 액션과 권고를 다루는 방법. 단계 보고서, 커밋 `Task #114: 3단계 - Windows CI`

## 4단계: 릴리스 자동화

패키지(#113)를 머지한 뒤 따로 한다.

**파일**: 생성 `.github/workflows/release.yml`, `.github/workflows/ci.yml`, `mydocs/manual/windows_package.md`

- [x] **1. 워크플로**: `v*` 태그를 올리면 Windows 러너가 `package.ps1`로 패키지를 만들고, 다른 작업이 SHA-256을 확인한 뒤 릴리스 **초안**에 붙인다. 릴리스를 쓸 수 있는 토큰은 초안을 만드는 작업에만 준다. 손으로 부르면 패키지만 만든다
- [x] **2. 막는 것**: 태그가 `Cargo.toml`의 버전과 다르거나, `main`에 없는 커밋이거나, 같은 태그의 릴리스가 이미 있으면 멈춘다
- [x] **3. CI**: `test_package.ps1`을 Linux 작업에 더한다
- [x] **4. 확인**: `actionlint`, 태그 확인을 이 PC에서 세 경우(맞음, 버전이 다름, `main`에 없음), Linux PowerShell에서 스크립트 시험. 단계 보고서, 커밋 `Task #114: 4단계 - 릴리스 자동화`

## 마무리: 최종 보고서와 PR

- [x] 최종 검토 → 보고서(이번 PR까지의 결과) → Linux → push와 PR(`refs #114`) → CI → 머지. 이슈는 릴리스 자동화 PR이 닫는다
- [x] 4단계 뒤 최종 보고서를 고치고 PR(`closes #114`) → 머지
