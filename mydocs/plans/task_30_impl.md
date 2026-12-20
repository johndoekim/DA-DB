# Task #30 구현계획서: 결과 표 그리기 비용 줄이기(스크롤 여유)

| 항목 | 값 |
|---|---|
| 이슈 | #30 |
| 브랜치 | `task/30-table-draw-cost` |
| 마일스톤 | P2 (#59에서 P1 MVP에서 옮겼다) |
| 수행계획서 | [task_30.md](task_30.md) |
| 작성일 | 2026-12-04 |
| 승인 | 2026-12-04 (G2, 실행 방식: 이 세션에서 직접 실행, 끝에 새 검토자) |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 1단계 G3에서는 예외 지시가 있어도 멈춘다. 2·3단계에서 무엇을 할지를 거기서 정하기 때문이다(수행계획서 3.2절, 5절).

**목표:** 자식 세션에서 결과 표 그리기 비용을 몫별로 나눠 재고, 효과가 큰 것부터 줄여 2560×1440 S1 프레임 작업 중앙값을 5 ms 쪽으로 내린다. 판정(놓친 갱신)은 나빠지지 않게 한다.

**구성**
- 1단계: 자식 세션 측정 준비, 비용 나누기. 측정은 약 1시간 반이고 자식 세션에서 돈다.
- 2단계: 줄이기 1(GPUI Kit 셀 비용, 앱 쪽). 1단계 G3에서 고른 후보만 한다.
- 3단계: 줄이기 2(스크롤 막대를 끄는 동안 자리만 그리기). 1단계 G3에서 하기로 정한 경우만 한다.
- 4단계: 줄이기 3(바뀌지 않은 패널을 다시 그리지 않기). 3단계 G3에서 더했다.
- 5단계: UI 스레드 우선순위·MMCSS 측정
- 6단계: 판정 측정과 문서

**도구:** Rust stable(MSVC), gpui-kit 0.10.0(gpui-component 0.10.0, gpui-pre 0.3.12), Docker, PowerShell 7, git, gh. 자식 세션 도구(`child_session.ps1`, `run_in_child.ps1`)는 설치되어 있다(#43).

## 1단계 G3에서 정한 것 (2026-12-20)

작업지시자가 1단계 보고서 6절의 권고를 그대로 승인했다("응 그대로 하고 계속 진행해"). 아래가 이 문서의 나머지보다 앞선다.

1. **2단계**: GPUI Kit은 포크하지 않는다. 열 감싸기를 없애는 패치와 PR 초안만 만들고 앱 코드는 바꾸지 않는다. PR을 실제로 보내기 전에 따로 확인받는다.
2. **3단계**: 한다. 자리는 흐린 막대로 그린다.
3. **목표**: 자식 세션에서 `main`과 번갈아 잰 2560×1440 S1 작업 중앙값을 46% 넘게 줄인다(원래 목표 9.33 → 5 ms와 같은 비율). S0·S2는 나빠지지 않아야 한다.
4. **6단계 판정**: 놓친 갱신의 절대 기준으로 판정하지 않고 `main`과 나란히 견준다(#45의 `compare_perf.ps1`). 절대 기준은 Phase 2 끝에 원래 세션에서 판정한다.

3단계를 하면서 아래 셋이 이 문서와 달라졌다. 이유는 [3단계 보고서](../working/task_30_stage3.md) 2절에 있다.

- 자리 그리기를 시작한 뒤에는 반 화면보다 적게 움직여야 끝난다(한 화면 안팎으로 끌 때 번쩍이지 않게).
- 측정의 S2가 실제 휠과 다른 일을 재던 것을 고쳤다. 그래서 `main`도 그 부분만 고친 사본으로 잰다.
- 비교 기준은 `target/exp/dadb-app-main.exe`가 아니라 #45까지 머지한 `main`(34988b9)이다.

## 3단계 G3에서 정한 것 (2026-12-21)

3단계가 목표에 못 미쳐(−39%) 멈췄고, 작업지시자가 보고서 6절의 권고를 승인했다("응 그대로 쭉 진행"). 남은 단계도 멈추지 않고 진행한다. 계획의 확인 항목은 권고대로 정한다. 머지(G5)는 이 작업의 지시("머지까지 계속")를 따르되, CI가 막혀 있으면 로컬 결과로 머지해도 되는지 묻는다.

- **4단계를 더한다**: 에디터와 연결 패널을 스크롤하는 동안 다시 그리지 않는다. 한글 입력, 커서 깜박임, 테마 바꾸기, 화면 읽기를 자식 세션에서 확인한다. 고치지 못하는 문제가 있는 패널은 빼고 보고한다.
- 전의 4단계(MMCSS)는 5단계, 5단계(판정과 문서)는 6단계가 된다. 1~3단계 보고서의 "4단계", "5단계"는 옛 번호다.
- 목표(S1 46%)는 그대로다.

## 공통 제약

- Rust stable, edition 2024. `gpui-kit = "=0.10.0"`을 올리지 않는다.
- **측정은 자식 세션에서 한다**(수행계획서 2.1절).
  - `pwsh scripts/run_in_child.ps1 -JobTimeoutSeconds <초> scripts/measure_scroll.ps1 …`처럼 보낸다. 한 작업은 7,200초를 넘지 않게 나눈다.
  - 2560×1440을 잴 때는 자식 세션을 2560×1600으로 연다: 연결기를 끝낸 뒤(`child_session.ps1 -Action Disconnect`) `pwsh scripts/child_session.ps1 -Width 2560 -Height 1600`.
  - 비교는 같은 자식 세션에서 번갈아 잰 값끼리만 한다. 원래 세션에서 잰 지난 값(#17, #23, #27)은 나란히 적기만 한다.
  - 측정 전에 작업지시자에게 알린다. PC는 써도 되지만 무거운 일(빌드, 영상)은 흔들림을 키운다고 함께 알린다.
- **실험 빌드는 커밋하지 않는다.**
  - GPUI Kit 사본은 `target/exp/gpui-component/`에 두고, 루트 `Cargo.toml`에 `[patch.crates-io] gpui-component = { path = "target/exp/gpui-component" }`를 잠깐 넣는다.
  - 빌드: `cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe-exp`. 실행 파일은 `target/exp/`에 복사한다.
  - 빌드가 끝나면 `git checkout -- Cargo.toml Cargo.lock`(앱 코드를 잠깐 고쳤으면 그 파일도)으로 되돌리고 `git status`로 확인한다.
  - 실험 스위치는 환경변수 `DADB_EXP30_*`로 켠다. 처음 한 번만 읽는다(`std::sync::OnceLock`).
- **비교 측정 조건**: `-Runs 1 -Window 2560x1440 -Scenarios S1,S0,S2`, 조건마다 3회, 조건을 돌아가며 잰다(조건 A, B, C, A, B, C, …). S0을 넣으므로 조사용 실행이라 판정하지 않는다.
- **효과 판단**(결과를 보기 전에 정해 둔다)
  - 조건의 값은 3회의 S1 작업 중앙값의 중앙값이다.
  - 두 조건의 회별 값 범위가 겹치지 않으면 "효과 있음", 겹치면 "가르지 못함"이다.
- 테스트 컨테이너만 쓴다: `dadb-measure`(`postgres:18-alpine`, 포트 55432). 문서와 보고서에는 비밀번호를 `<테스트 비밀번호>`로 쓴다.
- 결과 파일과 캡처는 `target/measure/`, 실험 파일은 `target/exp/`에만 둔다.
- 코드 규칙은 CLAUDE.md 8절과 [Rust 스타일](../manual/rust_style.md)을 따른다.
  - 테스트 밖에서 `unwrap()`을 쓰지 않는다. lint 예외는 `#[expect(lint, reason = "...")]`로 둔다.
  - 상태는 `bool` 대신 enum으로 둔다.
  - 행마다 도는 경로에서 값을 `clone()`하지 않는다.
- **단계마다 커밋 전**
  - `cargo fmt --all`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`
  - `cargo test --workspace`(Docker 필요)
  - `cargo test -p dadb-app --features frame-probe`
- 문서를 고친 단계는 C1~C4([Task #1 구현계획서](task_1_impl.md#공통-확인-명령))를 실행한다.
- 커밋 메시지: `Task #30: {N}단계 - {요약}`, 본문 한국어, 마지막 줄 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. 단계 보고서는 같은 커밋에 넣는다.

## 검토 시 주의할 점

1. **자식 세션 측정이 엉뚱하게 무효가 되는 경우.** 원래 세션을 잠그거나 그 세션에서 PC를 쓰면 "PC 잠김"이나 "다른 프로세스 CPU 150% 초과"로 무효가 될 수 있다. → 1-1에서 잠김 확인을 자기 세션으로 고친다. 1-2에서 다른 프로세스 CPU 값을 본다. 판정 측정(6단계)에서 다시 재는 횟수가 늘면 보고한다.
2. **실험 사본 자체가 값을 바꾸는 경우.** 스위치를 모두 끈 사본(X0)이 `main`(M)과 다르면 몫 계산이 틀린다. → 1-5 판단 규칙
3. **자리 그림이 번쩍이거나 남는 경우.** Ctrl+End처럼 한 번만 크게 뛸 때 자리 그림이 한 프레임 보이면 안 된다. 스크롤 막대를 잡은 채 멈추면 다음 프레임이 오지 않아도 글자가 돌아와야 한다. → 3단계 `one_big_jump_keeps_reading`, `settle_after_skimming_asks_for_redraw`, `text_returns_after_settle`
4. **셀 리스너를 옮긴 뒤 다른 셀이 골라지는 경우.** 열을 옮기거나, 너비를 바꾸거나, 가로로 스크롤한 뒤에 누른 셀이 맞아야 한다. → 2단계 후보 표의 테스트
5. **열 감싸기를 뺀 뒤 열 선택 표시가 사라지는 경우.** 앱은 열 선택을 쓴다(`copy_text`의 `TableSelection::Column`). → 2단계에서 열 머리글을 누른 화면을 자식 세션에서 찍어(`capture_app.ps1`) 확인한다.

---

## 1단계: 자식 세션 측정 준비, 비용 나누기

**파일**
- 수정: `scripts/measure_scroll.ps1`, `mydocs/manual/perf_measurement.md`(2절, 6절), `mydocs/manual/child_session.md`(6절)
- 생성: `mydocs/working/task_30_stage1.md`
- 커밋하지 않음: `target/exp/` 아래 모든 것(GPUI Kit 사본, 실행 파일, 돌리기 스크립트, 색인 파일)

### 1-1. 잠김 확인을 자기 세션으로

- [ ] `measure_scroll.ps1`의 `Test-SessionLocked`를 `function Test-SessionLocked([int]$SessionId = (Get-Process -Id $PID).SessionId)`로 바꾼다. `LogonUI` 가운데 `SessionId`가 같은 것만 본다.
- [ ] **확인**(스크래치, 커밋하지 않음): 스크립트에서 함수를 꺼내 `Test-SessionLocked -SessionId 9999`가 `$false`인지 본다. 원래 세션을 잠근 동안 자식 세션에서 돈 회가 "PC 잠김"으로 무효가 되지 않는지는 1-2나 1-5에서 작업지시자가 자리를 비울 때 본다. 기회가 없었으면 그렇게 적는다.

### 1-2. 자식 세션에서 잴 수 있는지 확인

- [ ] 자식 세션을 2560×1600으로 연다(공통 제약).
- [ ] 기준 실행 파일을 만든다: `cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe` 뒤 `target/exp/dadb-app-main.exe`로 복사한다. 1-1은 스크립트만 바꾸므로 이 실행 파일은 `main`과 같다. 이후 단계의 비교 기준도 이 파일이다.
- [ ] 확인 1회: `run_in_child.ps1 -JobTimeoutSeconds 900 scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1,S0,S2 -Exe target/exp/dadb-app-main.exe`
- [ ] **볼 것**(보고서에 적는다)
  - `done`이 있고 `active=true`다.
  - `actual=`이 원래 세션 값(2560×1392)과 같다. 다르면 값을 적고, 보이는 열 수가 같은지 본다.
  - `refresh_hz=`, 그리고 S2 프레임의 `at_us` 간격 중앙값. 약 16.9 ms면 59 Hz, 약 33 ms면 30 Hz로 묶인 것이다.
  - `other_cpu_pct`
- [ ] **멈출 때**: 창이 뜨지 않거나 `active=false`가 이어지면 멈추고 보고한다. 30 Hz로 묶였으면 멈추지 않고 작업 중앙값 비교를 이어 간다. 판정을 어떻게 할지는 G3에서 묻는다.

### 1-3. 적재 뒤 Alt 키 비교

- [ ] `scripts/measure_scroll.ps1`을 같은 폴더의 `measure_scroll_noalt.ps1`로 복사하고(`$PSScriptRoot`로 예시 연결 파일을 찾으므로 같은 폴더에 둔다), `loaded` 뒤의 `[void](Invoke-ActivateWindow $proc)` 한 줄만 지운다. 사본은 커밋하지 않고 비교가 끝나면 지운다.
- [ ] 원본과 사본을 번갈아 3회씩: `-Runs 1 -Window 2560x1440 -Scenarios S1 -Exe target/exp/dadb-app-main.exe`
- [ ] **판단**: S1 처음 0.5초(`at_us`) 안의 못 잰 프레임 합계를 비교한다. 사본이 더 적고 6회 모두 `active=true`면 원본에서도 그 줄을 지운다. 아니면 그대로 둔다. 어느 쪽이든 결과를 성능 측정 문서 6절의 #18 메모 자리에 적는다.

### 1-4. 실험 빌드

- [ ] `~/.cargo/registry/src/*/gpui-component-0.10.0`을 `target/exp/gpui-component`로 복사하고 `table/state.rs`의 `render_table_row` 가로 목록 경로에 스위치를 넣는다.

  | 스위치 | 켜면 |
  |---|---|
  | `DADB_EXP30_ID=1` | 셀 id를 `format!("table-cell-{}:{}", …)` 대신 `("table-cell", row_ix * columns_count + col_ix)`로 준다(할당 없음) |
  | `DADB_EXP30_WRAP=1` | `render_col_wrap`으로 감싸지 않고 셀을 바로 넣는다 |
  | `DADB_EXP30_LISTEN=1` | 셀의 `on_click`, 오른쪽 `on_mouse_down`을 달지 않는다 |
  | `DADB_EXP30_EMPTY=1` | 앱의 `render_td`가 빈 문자열을 돌려준다(값 변환도 하지 않는다). 열 너비는 그대로다. 앱 `result_panel.rs`를 잠깐 고친다 |

- [ ] 공통 제약대로 빌드하고 `target/exp/dadb-app-exp30.exe`로 복사한 뒤 되돌린다.

### 1-5. 비용 나누기 측정

- [ ] 돌리기 스크립트 `target/exp/run_exp30.ps1 -Password <…> -Round <1|2|3>`를 쓴다. `scripts/measure_scroll.ps1`을 `-Connect postgres@localhost:55432/postgres`와 공통 제약의 비교 측정 조건으로 부른다. 한 번에 아래 조건을 차례로 한 회씩 돌리고(라운드마다 시작 조건을 하나씩 밀어 순서 효과를 나눈다), 결과 파일 이름과 조건을 `target/measure/exp30/index.tsv`에 덧붙인다. 환경변수는 스크립트 안에서 `$env:`로 넣고 회가 끝나면 지운다(`measure_scroll.ps1`이 띄우는 앱이 물려받는다).

  | 조건 | 실행 파일 | 스위치 | `-Sql` |
  |---|---|---|---|
  | M | main | – | – |
  | C | main | – | 같은 문자열: `SCROLL_SQL`의 `FROM generate_series(1, 100000) AS g`를 `FROM generate_series(1, 100000) AS s CROSS JOIN (SELECT 50000 AS g) AS k`로 바꾼 쿼리. 열 종류와 너비, 글자 수는 같고 모든 행이 같다 |
  | X0 | exp30 | 없음 | – |
  | XI | exp30 | ID | – |
  | XW | exp30 | WRAP | – |
  | XL | exp30 | LISTEN | – |
  | XA | exp30 | ID, WRAP, LISTEN | – |
  | XE | exp30 | EMPTY | – |

- [ ] 라운드마다 자식 세션 작업 하나로 보낸다(8회, 약 25분): `run_in_child.ps1 -JobTimeoutSeconds 3600 target/exp/run_exp30.ps1 -Password <…> -Round N`. 라운드 1~3.
- [ ] 조건별로 `analyze_scroll.ps1 -Path <그 조건의 파일들>`을 돌려 S1·S0·S2 작업 중앙값과 단계별(layout, prepaint, paint) 중앙값을 모은다.
- [ ] **판단 규칙**
  - **자식 세션 측정을 쓸 수 있다**: M과 X0의 차이가 3% 이하이고, M 3회의 S1 중앙값 범위(최대 − 최소)가 0.5 ms 이하다. 아니면 몫 계산을 멈추고 보고한다(수행계획서 4절).
  - **몫**
    - 새 문자열의 글자 모양 만들기 = M − C. 이슈 후보 1(같은 문자열을 다시 쓰는지)의 답이다. GPUI 캐시가 지난 프레임 것을 이미 다시 쓰므로 C에서 남는 것은 캐시로 줄일 수 없는 몫이다.
    - 셀 글자 전체 = X0 − XE
    - 셀 id 문자열 = X0 − XI, 열 감싸기 = X0 − XW, 셀 리스너 = X0 − XL, 셋 함께 = X0 − XA
  - **닿을 값 어림**
    - 글자를 그리며: M − (X0 − XA)
    - 끄는 동안 자리만 그리며: XE − (X0 − XA)
  - S0, S2에도 같은 계산을 해서 휠과 다시 그리기의 몫을 함께 적는다.

### 1-6. 문서, 보고, G3

- [ ] `perf_measurement.md` 2절 "자식 세션에서 재지 않는다"와 `child_session.md` 6절 "성능 측정은 자식 세션에서 하지 않는다"에 한 줄씩 더한다: #30에서는 작업지시자 지시로 스크롤 비교 측정을 자식 세션(2560×1600)에서 번갈아 쟀다. 원래 세션 값과는 비교하지 않는다. 정식 이전은 #45다.
- [ ] `perf_measurement.md` 6절: 잠김 확인이 자기 세션만 본다는 것. 1-3의 결과.
- [ ] C1~C4, 공통 제약의 5개 명령
- [ ] **단계 보고서** `mydocs/working/task_30_stage1.md`
  - 자식 세션 확인(1-2), Alt 키 비교, 조건별 회별 값 표, 몫 표, 닿을 값 어림
  - 2단계 후보 표에서 권하는 후보, 3단계를 할지 권고
  - 확인을 요청할 것
    - GPUI Kit 방식(수행계획서 3.2절)
    - 자리만 그리기를 할지
    - 목표 5 ms를 그대로 둘지
    - 30 Hz로 묶였으면 판정을 어떻게 할지
- [ ] **커밋**: `Task #30: 1단계 - 자식 세션 측정 준비와 비용 나누기`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.** 2·3단계에서 할 일도 함께 승인받는다.

---

## 2단계: 줄이기 1 (GPUI Kit 셀 비용, 앱 쪽)

1단계 G3에서 고른 후보만 한다. 몫이 0.3 ms 아래인 후보는 하지 않는다.

**GPUI Kit을 바꾸는 방식**(권고안 "포크 + git rev 고정 + 업스트림 PR"을 고른 경우)
- 작업지시자 계정으로 `longbridge/gpui-kit`을 포크하고 gpui-component 0.10.0을 낸 커밋에서 가지를 만든다. 포크 만들기와 PR 올리기는 밖으로 나가는 일이라 할 때마다 작업지시자에게 확인한다.
- 루트 `Cargo.toml`: `[patch.crates-io] gpui-component = { git = "<포크 주소>", rev = "<커밋>" }`. 이유와 떼는 조건(업스트림 릴리스에 들어가면)을 주석으로 단다.
- 다른 방식을 고르면 이 절을 그 방식으로 바꿔 1단계 보고서에 적고 승인받는다.

| 후보 | 바꿀 곳 | 테스트 |
|---|---|---|
| 셀 id 할당 없애기 | 포크 `table/state.rs` `render_table_row`: `("table-cell", row_ix * columns_count + col_ix)`. 고정 열 경로(`table-cell:{행}:{열}`)도 같게 한다 | 앱과 GPUI Kit의 화면 테스트가 셀을 `table-cell-{행}:{열}`로 찾는다. 앱 테스트의 셀 찾기를 도우미 함수 `cell_id(row, col)` 하나로 모으고 새 id로 바꾼다. `cargo test --workspace`의 #23 셀 선택·복사 테스트가 그대로 통과해야 한다 |
| 열 감싸기 빼기 | 포크 `render_col_wrap`을 부르는 곳: 그 열이 선택된 경우에만 감싼다 | 기존 열 선택 복사 테스트가 통과한다. 열 머리글을 누른 화면을 `capture_app.ps1`로 찍어 열 배경이 칠해졌는지 본다(검토 시 주의할 점 5) |
| 셀 리스너를 행에서 받기 | 포크 `render_table_row`: 셀마다 `on_click`·오른쪽 `on_mouse_down`을 달지 않고, 가로 목록을 감싼 `h_flex`에서 받는다. 누른 x 좌표에 가로 스크롤 값을 더하고 `col_sizes` 누적 너비로 열을 찾는다. 행 머리 열과 고정 열은 지금 경로를 둔다 | 새 테스트(앱 `main_view` 화면 테스트): `click_selects_cell_after_column_move`(열 0을 2로 옮긴 뒤 셀을 누르면 그 자리의 값이 골라진다), `click_selects_cell_after_horizontal_scroll`(오른쪽 끝까지 가로 스크롤한 뒤 마지막 열 셀), `right_click_after_resize_opens_menu_for_that_cell`(열 너비를 바꾼 뒤 오른쪽 클릭). 기존 #23 셀 선택·오른쪽 클릭 테스트도 통과한다 |
| 앱 쪽 | 1단계에서 몫이 0.3 ms 넘게 나온 곳만(`result_panel.rs` `render_td`, `render_tr`) | 바꾼 곳에 맞춰 1단계 보고서에 테스트 이름과 값을 적고 승인받는다 |

- [ ] 후보마다: 실패하는 테스트 → 실패 확인(`cargo test -p dadb-app <테스트 이름>`) → 구현 → 통과 확인
- [ ] **측정**: 이 단계의 측정용 빌드와 `target/exp/dadb-app-main.exe`를 공통 제약의 비교 측정 조건으로 번갈아 잰다(6회). 1단계 어림(X0 − 고른 후보 몫)과 맞는지 본다. 효과가 "가르지 못함"이면 보고하고 G3에서 남길지 묻는다.
- [ ] `gpui_guide.md` "대용량 표": 포크를 쓰는 이유, 고친 것, GPUI Kit을 올릴 때 할 일(패치 다시 얹기, 업스트림에 들어갔으면 떼기)
- [ ] 공통 제약의 5개 명령, C1~C4
- [ ] **단계 보고서** `mydocs/working/task_30_stage2.md`(후보별 효과, 테스트 수, 업스트림 PR 링크나 초안)
- [ ] **커밋**: `Task #30: 2단계 - {요약}`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: 줄이기 2 (스크롤 막대를 끄는 동안 자리만 그리기)

1단계 G3에서 하기로 정한 경우만 한다.

**파일**
- 생성: `crates/app/src/skim.rs`(판단만 하는 순수 로직)
- 수정
  - `crates/app/src/result_panel.rs`: `visible_rows_changed`, `render_td`, 되돌림 타이머
  - `crates/app/src/main.rs`(모듈), `crates/app/src/scroll_probe.rs`(측정용 스위치와 헤더)
  - `scripts/measure_scroll.ps1`, `scripts/analyze_scroll.ps1`(`skim=` 조건 묶기)
- 테스트: `skim.rs`의 `#[cfg(test)]`, `result_panel.rs`의 테스트

**고정값**

| 항목 | 값 |
|---|---|
| 뛰었다 | 보이는 첫 행이 지난번보다 보이는 행 수 이상 움직였다. 보이는 행이 1개 이하인 범위는 무시한다 |
| 자리 그리기 시작 | 연달아 두 번 뛰었을 때. 한 번만 뛰면(Ctrl+End, 머리글 정렬 뒤 맨 위로) 글자를 그린다 |
| 자리 그리기 끝 | 뛰지 않은 범위가 오면 바로. 또는 마지막으로 뛴 뒤 `SKIM_SETTLE = 100 ms`가 지나면 타이머가 끝내고 `cx.notify()`한다 |
| 측정용 스위치 | `DADB_SCROLL_PROBE_SKIM=off`면 자리 그리기를 끈다(`frame-probe`에서만 읽는다). 결과 파일 헤더 v5에 `skim=on|off`를 더한다. 스크립트 인자 `-NoSkim`(조사용, 판정하지 않음) |

- [ ] **보이는 모습 확인**(만들기 전): 빈 칸과 흐린 막대(셀 높이의 절반, 열 너비의 60%, `muted` 색) 두 가지를 잠깐 그려 `capture_app.ps1`로 찍어 보이고 작업지시자가 고른다. 찍은 코드는 되돌린다.
- [ ] **실패하는 테스트 작성**(`skim.rs`)
  - `one_big_jump_keeps_reading`: `0..25` → `99_975..100_000` → `SkimState::Reading`
  - `second_consecutive_jump_starts_skimming`: `0..25` → `125..150` → `250..275` → `Skimming`
  - `small_move_returns_to_reading`: 자리 그리기 중에 `253..278` → `Reading`
  - `single_row_range_is_ignored`: `0..1`은 상태를 바꾸지 않는다
  - `settle_after_skimming_asks_for_redraw`: `Skimming`에서 `settle()`이 `true`를 돌려주고 `Reading`이 된다. `Reading`에서는 `false`
- [ ] **실패하는 테스트 작성**(`result_panel.rs`)
  - `skimming_draws_no_cell_text`: 행 10만 개를 넣은 delegate에서 연달아 두 번 뛴 뒤 그 범위의 셀을 그리면 `converted_cells()`가 늘지 않는다
  - `text_returns_after_settle`: 이어서 `settle` 뒤 같은 셀을 그리면 `converted_cells()`가 늘어난다
- [ ] **실패 확인**: `cargo test -p dadb-app skim` → `SkimDetector`가 없다는 컴파일 오류
- [ ] **구현**
  - `pub enum SkimState { Reading, Skimming }`
  - `pub struct SkimDetector`, `pub fn observe(&mut self, visible: Range<usize>) -> SkimState`, `pub fn settle(&mut self) -> bool`, `pub fn state(&self) -> SkimState`
  - `ResultTableDelegate`에 `skim: SkimDetector`, `skim_settle: Option<Task<()>>`. `visible_rows_changed`에서 `observe`를 부르고, 뛸 때마다 타이머를 새로 건다. `render_td`는 `Skimming`이면 고른 자리 그림을 돌려주고 값을 바꾸지 않는다.
  - `cell_label`(접근성)은 그대로 글자를 준다.
  - 결과가 바뀌면(`set_rows`) 감지기를 새로 만든다.
- [ ] **통과 확인**: `cargo test -p dadb-app skim`, `cargo test -p dadb-app result_panel`
- [ ] **측정**: `main`, 이 단계 빌드, 이 단계 빌드 `-NoSkim`을 번갈아 3회씩. S1은 자리 그리기 비용, `-NoSkim`의 S1은 글자 비용이다. S2는 자리 그리기가 켜지지 않아야 한다(S2 중앙값이 `-NoSkim`과 같아야 한다).
- [ ] `perf_measurement.md` 6절: v5 헤더, `-NoSkim`, S1이 이제 자리 그리기를 잰다는 것
- [ ] 공통 제약의 5개 명령, C1~C4
- [ ] **단계 보고서** `mydocs/working/task_30_stage3.md`
- [ ] **커밋**: `Task #30: 3단계 - 스크롤 막대를 끄는 동안 자리만 그리기`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 4단계: 줄이기 3 (바뀌지 않은 패널을 다시 그리지 않기)

**파일**
- 생성: `crates/app/src/view_reuse.rs`, `crates/app/src/main_view/header.rs`(탭 줄과 도구 줄), `crates/app/src/main_view/tests/reuse.rs`
- 수정
  - `crates/app/src/main_view.rs`: 에디터, 연결 패널, 객체 패널, 탭 줄과 도구 줄을 두는 곳
  - `crates/app/src/result_panel.rs`: 값 패널을 두는 곳, 자리 막대를 `div`에서 `canvas`로
  - `crates/app/src/scroll_probe.rs`: S1·S2를 도는 동안 창 전체 새로 고침을 부르지 않는다(실제 스크롤처럼 표의 알림만으로 그린다)

**고정값**

| 항목 | 값 |
|---|---|
| 다시 쓰기 | `Entity::cached`. 뷰가 알리지(`notify`) 않았고 크기가 그대로면 지난 프레임을 다시 쓴다 |
| 다시 쓰지 않을 때 | 화면 읽기가 켜진 동안(`Window::is_a11y_active`). 다시 쓴 뷰는 접근성 트리에서 빠지기 때문이다. 이미 캐시로 그리던 값 패널과 객체 패널도 같은 함수로 바꾼다 |
| 탭 줄과 도구 줄 | 알림에 기대지 않는다. 프레임마다 보일 내용을 만들어 지난 것과 견주고, 다르면 그 프레임에 새로 그린다. 높이는 72 px로 정한다(다시 쓰는 뷰는 내용으로 높이를 정할 수 없다) |

탭 줄·도구 줄과 `canvas` 막대는 이 단계의 첫 측정이 −44.1%로 목표(46%)에 조금 모자라 더했다. 앞의 것은 이 단계의 방법을 남은 큰 부분에 쓴 것이고, 뒤의 것은 3단계 실험에서 효과(약 0.3 ms)를 본 것이다.

- [ ] **실패하는 테스트 작성**(`main_view/tests/reuse.rs`)
  - `scrolling_results_redraws_nothing_around_the_table`: 표를 스크롤해도 에디터, 연결 패널, 탭 줄·도구 줄의 `render` 횟수가 늘지 않는다
  - `editor_takes_text_while_results_scroll`: 다시 쓴 프레임 뒤에도 에디터가 글자를 받고 한글 조합이 이어진다
  - `moving_selection_redraws_connection_panel`, `header_shows_changes_in_the_same_frame`, `theme_change_redraws_everything_around_the_table`: 바뀌면 새로 그린다
- [ ] **구현**: 다시 쓰는 곳은 모두 `reuse_unchanged(view, window)`를 거친다
- [ ] **빠진 알림 찾기**(커밋하지 않음): GPUI 사본을 고쳐, 화면 테스트 전체에서 창을 그릴 때마다 다시 쓴 화면과 새로 그린 화면의 그리기 명령(글자, 사각형, 누를 자리)을 견준다. 다른 곳은 알림을 고치고 테스트로 남긴다.
- [ ] **자식 세션 확인**: `check_ime.ps1`(한글 입력), 커서 깜박임, 테마, 화면 읽기(표를 다시 그린 뒤에도 에디터·연결 패널·객체 패널·값 패널이 UI Automation에 남는지)
- [ ] **측정**: `main`과 이 단계 빌드를 번갈아 3회, S1·S0·S2. 목표는 S1 46% 줄이기, S0·S2가 나빠지지 않기
- [ ] 공통 제약의 5개 명령, C1~C4
- [ ] **단계 보고서** `mydocs/working/task_30_stage4.md`
- [ ] **커밋**: `Task #30: 4단계 - 바뀌지 않은 패널을 다시 그리지 않기`

---

## 5단계: UI 스레드 우선순위·MMCSS

**파일**
- 수정: `crates/app/src/thread_usage.rs`, `crates/app/src/scroll_probe.rs`, `crates/app/Cargo.toml`(`windows` 기능만, 새 패키지 없음), `scripts/measure_scroll.ps1`, `scripts/analyze_scroll.ps1`
- 테스트: `thread_usage.rs`의 `#[cfg(all(test, windows))]`

- [ ] **실패하는 테스트 작성**: `mmcss_task_can_be_joined_and_left`: `MmcssGuard::join("Games")`가 `Some`을 돌려주고, 버리면 `AvRevertMmThreadCharacteristics`가 성공한다(되돌린 결과를 `MmcssGuard::leave(self) -> bool`로 본다)
- [ ] **실패 확인**: `cargo test -p dadb-app --features frame-probe thread_usage` → `MmcssGuard`가 없다는 컴파일 오류
- [ ] **구현**
  - `pub struct MmcssGuard`(`frame-probe`에서만). `join(task: &str) -> Option<Self>`는 `AvSetMmThreadCharacteristicsW`, `leave`와 `Drop`은 되돌린다. API가 든 `windows` 기능은 빌드할 때 확인해 `Cargo.toml`에 적는다.
  - `DADB_SCROLL_PROBE_MMCSS=on`이면 측정을 시작할 때 UI 스레드에서 `join`하고 끝날 때까지 든다. 헤더 v5에 `mmcss=on|off|-`(`-`는 실패)를 더한다. 3단계를 하지 않았으면 이 단계가 v5를 만든다(`skim=` 없이).
  - 스크립트 인자 `-Mmcss`(조사용, 판정하지 않음). 분석 스크립트는 `mmcss=`로 조건을 묶는다.
- [ ] **통과 확인**: 같은 명령
- [ ] **측정**: 기본, `-Priority High`, `-Mmcss`를 번갈아 4회씩(12회, 2560×1440, `-Scenarios S1,S2`). 작업지시자가 PC를 평소처럼 쓰는 동안 잰다. 이 작업에서 "평소 조건"은 이것이다.
- [ ] **판단**(#17 2단계 규칙과 같다): 기본 S1의 "실행 못 함" 튄 프레임이 15개 이상일 때, 조건의 1,000프레임당 "실행 못 함"이 기본의 1/3 이하면 효과 있음, 2/3 이상이면 효과 없음, 그 사이는 판단 못 함. 15개가 안 되면 회수를 4회씩 늘린다(한 번만).
- [ ] 공통 제약의 5개 명령
- [ ] **단계 보고서** `mydocs/working/task_30_stage5.md`. 효과가 있으면 배포 빌드에 넣을지 묻는다. 넣기로 하면 6단계에 더하고 콜드 스타트·대기 메모리를 잰다.
- [ ] **커밋**: `Task #30: 5단계 - UI 스레드 우선순위와 MMCSS 측정`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 6단계: 판정 측정과 문서

- [ ] **판정 측정**(자식 세션, 기본 시나리오, 유효 5회): 2560×1440과 1280×800 각각 이 브랜치와 `main`을 번갈아 잰다(`-Runs 1`을 번갈아 부르고, 무효 회는 `measure_scroll.ps1`의 다시 재기 규칙을 따른다). 판정은 이 브랜치 값으로 하고 `main` 값을 나란히 적는다. 1단계에서 30 Hz로 묶였으면 G3에서 정한 방식대로 한다.
  - 다른 프로세스 CPU 때문에 판정 불가로 끝나면, 측정하는 동안 PC를 가볍게 써 달라고 요청하고 다시 잰다. 그래도 안 되면 보고한다.
- [ ] **콜드 스타트, 대기 메모리, 실행 파일 크기**: GPUI Kit을 패치했거나 5단계에서 배포 빌드에 넣기로 했으면 잰다. 자식 세션에서 `main`과 번갈아 잰다(`run_in_child.ps1 scripts/measure_startup.ps1 -Exe …`, `measure_memory.ps1 -Connect … -Container dadb-measure -Exe …`). 앱 코드만 바꿨으면 대기 메모리만 잰다(3단계를 한 경우).
- [ ] **문서**
  - `mydocs/troubleshootings/datatable_large_window_scroll.md`: "Task #30" 절(몫 표, 한 것과 효과, 판정), "남은 후보"와 "업스트림 보고"를 고친다
  - `mydocs/manual/gpui_guide.md` "대용량 표": 셀 비용 숫자, 자리만 그리기(했으면)
  - `mydocs/manual/perf_measurement.md`: 자식 세션 예외 정리, 새 인자와 형식
  - `mydocs/manual/child_session.md` 6절: 2560×1600 연결
  - `CLAUDE.md` 9절: 바뀐 명령이 있으면
  - `mydocs/tech/roadmap.md`: #30 결과 한 줄
  - `mydocs/README.md`: 고친 문서의 날짜
- [ ] C1~C4, 공통 제약의 5개 명령
- [ ] **단계 보고서** `mydocs/working/task_30_stage6.md`
- [ ] **커밋**: `Task #30: 6단계 - 판정 측정과 문서`
- [ ] **G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**: 브랜치 전체를 새 검토자(가장 좋은 모델)에게 맡긴다. Critical과 Important는 테스트로 고치고, Minor는 보고서에 남긴다.
- [ ] **2. 최종 보고서**: `mydocs/report/task_30_report.md`
- [ ] **3. 커밋**: `Task #30: 최종 보고서`
- [ ] **4. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **5. push와 PR 생성**: PR 템플릿을 따르고 `closes #30`으로 끝낸다. 측정값은 자식 세션 값이라고 밝힌다.
- [ ] **6. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **7. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
