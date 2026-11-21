# Task #6 최종 보고서: Cargo 워크스페이스와 GPUI SQL 에디터 (한글 입력 확인)

| 항목 | 값 |
|---|---|
| 이슈 | #6 |
| 브랜치 | `task/6-workspace-sql-editor` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_6.md](../plans/task_6.md) |
| 구현계획서 | [task_6_impl.md](../plans/task_6_impl.md) |
| 단계 보고서 | [1단계](../working/task_6_stage1.md), [2단계](../working/task_6_stage2.md), [3단계](../working/task_6_stage3.md), [4단계](../working/task_6_stage4.md) |
| 작성일 | 2026-11-21 |
| 승인 | 2026-11-21 (G4·G5를 함께 승인: push, PR 생성, 머지. 한글 입력 자동 확인 판정을 받아들임) |

## 1. 결과 요약

Phase 0의 첫 위험인 GPUI 한글 입력을 확인했다. Windows Microsoft IME 새 버전과 이전 버전 모두에서 [IME 체크리스트](../manual/ime_checklist.md) 1~5번을 통과했다. 콜드 스타트와 대기 메모리의 측정 방법을 스크립트로 만들었고, 기준값이 두 목표 안에 든다.

- **워크스페이스**: `crates/app`(`dadb-app`), `crates/core`(`dadb-core`), `crates/drivers/postgres`(`dadb-driver-postgres`). `core`가 Rust 내장 크레이트 이름과 겹쳐 패키지 이름에 `dadb-` 접두어를 붙였다.
- **UI 의존성**: GPUI Kit(구 gpui-component)을 crates.io 정확한 버전(`gpui-kit = "=0.10.0"`)으로 고정하고 `Cargo.lock`을 커밋했다. SQL 문법 강조(`tree-sitter-sql`)를 켰다.
- **SQL 에디터**: 창 하나에 줄 번호와 문법 강조가 있는 에디터를 띄우고, 시작하자마자 포커스를 준다. 한글 안내 문구가 글꼴 지정 없이 제대로 보인다.
- **한글 입력**: 두 IME 버전 모두 체크리스트 1~5번 통과. 계획의 "작업지시자 직접 확인" 대신 실제 IME를 거치는 AI 자동 확인으로 판정했고, 작업지시자가 G4에서 이 판정을 승인했다(3.2절).
- **측정**: 콜드 스타트 중앙값 197 ms(목표 1초 미만), 대기 메모리 Private Bytes 102.0 MB(목표 150 MB 미만), 실행 파일 36.7 MB. 스크립트 두 개(`scripts/measure_startup.ps1`, `scripts/measure_memory.ps1`)와 [성능 측정](../manual/perf_measurement.md) 안내서를 만들었다.
- **lint**: rust_style.md 8절의 lint 정책을 넣었다. 끈 pedantic lint는 없고, DB 제품 이름만 `doc-valid-idents`에 등록했다.
- **mimalloc**: 넣은 경우를 재 본 뒤 넣지 않기로 했다(작업지시자 결정). #7에서 다시 잰다.
- **문서**: CLAUDE.md(명령어, GPUI Kit 표기, 성능 측정 진입점), GPUI 작업 시 주의, Rust 코딩 지침, 기술 스택, 아키텍처, 로드맵을 고쳤다. 이슈 #6 본문의 목표 두 줄을 고쳤다.

## 2. 계획 대비 변경 사항

각 단계 보고서의 "계획과 달라진 점"을 모았다.

**1단계**
- `clippy.toml`에 `doc-valid-idents`를 더했다. pedantic `doc_markdown`이 문서 주석의 "PostgreSQL"에 걸려서, lint를 끄지 않고 DB 제품 이름 7개만 등록했다.

**2단계**
- **한글 입력 확인을 AI가 자동으로 했다.** 계획은 작업지시자가 직접 입력해 확인하는 것이었는데, 작업지시자가 AI가 대신할 수 있는지 물었다.
  - `SendInput`으로 실제 Microsoft IME에 키를 보내고, UI Automation으로 결과 문자열을 읽고, 조합 표시와 후보창 위치는 화면 캡처로 판정했다.
  - 이전 버전 IME는 설정 앱의 스위치를 UI Automation으로 켜서 확인한 뒤 다시 껐다.
  - 사람이 칠 때 느끼는 지연이나 깜빡임은 판정하지 못했다(4절).
- 한글 조합 단위 테스트를 `main_view.rs` 대신 `sql_editor.rs`에 두었다. `EditorState`를 비공개로 두기 위해서다.
- `test-support`를 켜자 생긴 `wgpu` 버전 충돌을 `cargo update -p wgpu --precise 30.0.1`로 풀었다.
- 2단계 코드에서 걸린 pedantic lint가 없어 예외 목록이 비었다.

**3단계**
- 이 기기에서 앱은 내장 GPU로 그려 GPU 전용 메모리가 늘 0이다. 그래서 메모리 스크립트에 GPU 공유 메모리를 참고값으로 더했다.
- 스크립트가 목표 대비 판정 줄을 출력하고, PowerShell 7 전용(`#Requires -Version 7.0`)이다.

**4단계**
- 워크스페이스 `Cargo.toml`의 lint 주석을 rust_style.md 8절과 같은 문구로 고쳤다(주석만).
- 로드맵의 "통과하지 못했을 때" 항목의 gpui-component 표기도 GPUI Kit으로 고쳤다.
- GPUI 작업 시 주의에 `test-support`는 `[dev-dependencies]`에서만 켠다는 줄을 더했다.

**최종 검토**

새 검토자가 브랜치 전체(`42d002f..4d82346`)를 검토했다. 결과는 "고칠 것이 있지만 막는 결함은 없음"이다.
- 검토자가 `--locked`로 fmt, clippy, 테스트를 다시 돌려 통과를 확인했다.
- 측정 수치를 원자료에서 다시 계산해 보고서와 맞는지 확인했다.
- 측정용 임시 변경이 커밋에 남지 않았는지도 확인했다.

| 등급 | 개수 | 처리 |
|---|---|---|
| 치명적 | 0 | - |
| 중요 | 1 | 한글 입력 판정 방식. 코드 결함이 아니라 승인 문제라 G4에서 작업지시자 확인을 받았다(3.2절) |
| 사소 | 9 | 이번에 고치지 않고 4절에 남겼다 |

- 문서 일관성: [배경 조사](../tech/background_research.md)에는 gpui-component 표기와 옛 저장소 주소가 남아 있다. 2026-11 시점의 조사 기록(스냅샷)이라 고치지 않았다. [4단계 보고서](../working/task_6_stage4.md) 3.2절의 "남은 gpui-component 표기" 검사는 이 문서를 빼고 셌다.

## 3. 테스트와 성능 측정값

### 3.1 테스트

```
$ cargo fmt --all --check
(변경 없음)

$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)

$ cargo test --workspace
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
(dadb_core, dadb_driver_postgres, doctest는 0개 통과)
```

| 테스트 | 확인하는 것 |
|---|---|
| `editor_is_focused_on_start` | 창이 뜨면 에디터에 포커스가 있다 |
| `typed_text_goes_into_editor` | 입력한 글자가 에디터에 들어간다 |
| `hangul_composition_commits_every_syllable` | IME 조합·확정 순서대로 넣으면 "한글 "이 되고 조합 범위가 남지 않는다 |
| `probe_path_is_none_without_value` | 측정 환경변수가 없거나 비면 측정 모드가 아니다 |
| `probe_path_keeps_given_path` | 환경변수 값을 경로로 쓴다 |
| `ready_stamp_is_epoch_millis` | 준비 시각을 epoch 밀리초 문자열로 쓴다 |
| `record_ready_writes_stamp` | 결과 파일에 준비 시각을 쓴다 |

### 3.2 한글 입력 (Windows 11 25H2, Microsoft IME 한국어 두벌식)

| 체크리스트 항목 | 새 버전 | 이전 버전 |
|---|---|---|
| 1. 조합 중인 글자가 제대로 보인다 | 통과 | 통과 |
| 2. 스페이스, 엔터, 문장부호로 확정할 때 마지막 글자가 사라지지 않는다 | 통과 | 통과 |
| 3. 스페이스가 두 번 들어가지 않는다 | 통과 | 통과 |
| 4. 한/영 전환이 즉시 반영된다 | 통과 | 통과 |
| 5. 후보창이 커서 위치에 뜬다 | 통과 | 통과 |

케이스별 입력, 기대값, 출력은 [2단계 보고서](../working/task_6_stage2.md) 3.3절에 있다.

**판정 방식과 승인** (작업지시자가 2026-11-21 G4에서 이 판정을 승인했다)
- 수행계획서(2절, 3.5절, 5절)와 [로드맵](../tech/roadmap.md) 합격 기준은 작업지시자가 직접 입력해 확인하는 것으로 정했다. 이번에는 작업지시자의 물음("너가 그것도 해줄 순 없어?")에 따라 AI가 실제 IME를 거치는 자동 확인으로 판정했다.
- 1번(조합 표시)과 5번(후보창 위치)은 AI가 캡처를 보고 판정했다. 사람이 칠 때 느끼는 지연과 깜빡임은 판정하지 못했다.
- 자동 확인 스크립트와 캡처는 저장소 밖에 있어, 지금은 저장소만으로 이 결과를 다시 만들 수 없다.
- 이전 버전 IME를 확인하려고 설정 앱의 "이전 버전의 Microsoft IME" 스위치를 AI가 켰다가 껐다. 동작은 원래대로(새 버전) 돌아왔다. 다만 레지스트리에 원래 없던 값 `NoTsf3Override5=0`이 남았다(`HKCU\Software\Microsoft\Input\TSF\Tsf3Override\{A028AE76-01B1-46C2-99C4-ACD9858AE02F}`). 설정 앱이 스위치를 끌 때 쓰는 값이라 동작은 같다. 지우려면 다음을 실행한다.

  ```powershell
  Remove-ItemProperty 'HKCU:\Software\Microsoft\Input\TSF\Tsf3Override\{A028AE76-01B1-46C2-99C4-ACD9858AE02F}' NoTsf3Override5
  ```

### 3.3 성능 (CLAUDE.md 3절)

이 작업 전에는 앱이 없었으므로 아래 값이 첫 기준값이다. 기기: Intel Core i5-1340P, RAM 32 GB, Intel Iris Xe(앱이 그리는 GPU), Windows 11 25H2, 배율 100%, AC 전원, SSD.

| 지표 | 목표 | 기준값 | 판정 |
|---|---|---|---|
| 콜드 스타트 (10회 중앙값 / 최댓값) | 1초 미만 | 197 ms / 209 ms | 통과 |
| 대기 메모리 (Private Bytes 5회 중앙값) | 150 MB 미만 | 102.0 MB | 통과 |
| 개인 작업 집합 / Working Set | - | 40.2 MB / 79.0 MB | 참고 |
| GPU 공유 메모리 | - | 44.3 MB | 참고 |
| 실행 파일 크기 | - | 38,484,480바이트 (36.7 MB) | 기록 |
| 재부팅 직후 1회 | - | 미측정 | - |
| 10만 행 스크롤, 쿼리 취소 | - | 해당 없음 | #7, #8, #9에서 |

의존성별 영향:

| 구성 | 콜드 스타트 중앙값 | Private Bytes | 실행 파일 |
|---|---|---|---|
| 기준 (문법 강조 포함) | 197 ms | 102.0 MB | 36.7 MB |
| 문법 강조 제외 | 204.5 ms | 102.0 MB | 23.4 MB |
| 기준 + mimalloc 0.1.52 | 189 ms | 113.8 MB | 36.9 MB |

**위험 요소**
- **설치나 업데이트 직후 첫 실행은 1초를 넘을 수 있다.** 빌드 직후 새 실행 파일을 처음 띄울 때 1.3초 안팎이 걸렸다(1,278 / 1,297 / 1,350 ms, 최종 검토자가 다시 재 1,360 ms). 백신 검사와 파일 캐시가 겹친 것으로 보인다. 판정은 캐시가 데워진 상태의 중앙값으로 하기로 했으므로 이번 판정에는 영향이 없다.
- **대기 메모리 여유가 크지 않다.** 빈 창 하나가 이미 목표의 68%(102 MB / 150 MB)를 쓴다. DataTable, tokio 런타임, DB 드라이버가 아직 없고, #9에서는 PostgreSQL에 연결한 상태로 잰다.
- **mimalloc의 콜드 스타트 8 ms 차이는 편차 범위로 본다.** 구성을 차례로 묶어 쟀고, 준비 시각은 프레임 단위로 기록된다. 넣지 않기로 한 근거는 Private Bytes +11.8 MB 쪽이다.

## 4. 남은 일

- **#7**: mimalloc을 결과 표(10만 행 스크롤)와 함께 다시 재서 넣을지 정한다. pedantic 후보 lint 3개(`must_use_candidate`, `missing_errors_doc`, `missing_panics_doc`)를 `core`에 공개 API가 생기면 판단한다.
- **#9**: 대기 메모리를 PostgreSQL에 연결한 상태에서 같은 스크립트로 다시 잰다(로드맵 합격 기준).
- **재부팅 직후 콜드 스타트**: 미측정. 재부팅할 기회가 있을 때 `pwsh scripts/measure_startup.ps1 -Warmup 0 -Runs 1`로 잰다.
- **설치·업데이트 직후 첫 실행**: 1.3초 안팎이었다. 배포 방식을 정할 때 다시 본다.
- **한글 입력 체감 확인**: 자동 확인으로는 지연과 깜빡임을 판정하지 못했다. 작업지시자가 직접 몇 글자 쳐 보는 것을 권한다.
- **macOS, Linux 한글 입력**: 확인할 기기를 마련하면 한다(범위 밖).
- **한글 입력 자동 확인 스크립트**: 이번에는 저장소에 넣지 않았다. `scripts/`에 두면 GPUI Kit을 올릴 때마다 체크리스트를 같은 방식으로 다시 돌릴 수 있고, 이번 판정도 다시 만들 수 있다. 넣을지는 작업지시자가 따로 정한다.
- **#7, #8 이슈 본문**: 최종 검토자가 넘긴 일(mimalloc 재측정, pedantic 후보 lint 3개)을 이슈 본문에 적어 두자고 권했다. 아직 적지 않았다. 지금은 이 보고서와 [Rust 코딩 지침](../manual/rust_style.md) 8·9절에만 있다.
- **최종 검토에서 미룬 사소한 항목** (고칠 때 참고)
  - [Rust 코딩 지침](../manual/rust_style.md) 9절과 3단계 보고서의 "mimalloc이 콜드 스타트를 8 ms 줄였다"는 편차 범위다. #7에서 구성을 섞어 다시 재고 문구를 고친다.
  - [성능 측정](../manual/perf_measurement.md)의 끝점 설명: 준비 시각은 첫 포커스 프레임 다음의 프레임 요청 때 기록되어 최대 한 프레임 길게 잰다.
  - `schedule_ready_record`(포커스 확인, 미루기, 종료)에 자동 테스트가 없다. 환경변수 읽기를 `main.rs`로 옮기고 `MainView::new`에 경로를 넘기면 헤드리스로 시험할 수 있다.
  - release 빌드에서 창을 열지 못하면 아무것도 보이지 않고 종료 코드가 0이다. 로깅 크레이트를 정할 때 함께 고친다.
  - 측정 환경변수가 가리키는 기존 파일을 덮어쓴다. 새 파일만 만들게(`create_new`) 바꾼다.
  - 측정 스크립트 경계: `-Runs 0`이 "통과"로 나온다, 상대 경로 `-Exe`가 저장소 루트 기준이다, 프로세스 성능 카운터 조회 실패 시 판정 값까지 잃는다, 시간 초과 때 임시 파일이 남는다.
  - [GPUI 작업 시 주의](../manual/gpui_guide.md)의 소스 위치에 `gpui-base`(에디터 상태와 입력 코드가 있는 곳)와 `gpui-pre-*`가 빠졌다. [로드맵](../tech/roadmap.md) 합격 기준 표의 "측정 방법은 P0-1 수행계획서에서 정한다"를 성능 측정 문서로 바꾼다.
  - UI 테스트가 `Root` 없이 뷰를 띄운다. 오버레이나 대화상자를 시험하기 전에 `gpui_kit::open_window` 방식으로 바꾼다.
  - `ready_stamp`의 epoch 이전 분기가 시험되지 않았고, `record_ready` 테스트가 계약 문자열 대신 `ready_stamp` 결과와 비교한다.
