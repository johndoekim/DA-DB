# Task #7 3단계 보고서: 스크롤 프레임 측정 방법과 시험 측정

| 항목 | 값 |
|---|---|
| 이슈 | #7 |
| 브랜치 | `task/7-datatable-scroll` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_7.md](../plans/task_7.md) |
| 구현계획서 | [task_7_impl.md](../plans/task_7_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21)으로 G3에서 멈추지 않음. 측정 조건 변경은 작업지시자가 정함(4절) |

## 1. 한 일

- **`crates/app/Cargo.toml`**: 기능 `frame-probe = ["gpui-kit/profiler"]`. 이 기능을 켠 빌드에만 GPUI 프로파일러와 측정 코드가 들어간다.
- **`crates/app/src/scroll_probe.rs`** (새 파일, `frame-probe`에서만 컴파일)
  - 순수 로직
    - `Scenario`(S1 끝까지, S2 휠 속도, S3 점프)
    - `ScrollPlan::next_row`
    - `records_from_events`: 같은 창의 `Draw`를 다음 `Present`와 짝지어 `FrameTiming::work`, `missed_refreshes`, 단계별 시간을 얻는다.
    - `format_record`, `window_size`
  - 측정 흐름(`start`, `Runner`): 창 활성화 → 가짜 적재 → `loaded` 줄 기록 → 2초 대기 → 프로파일러 켜기 → 시나리오마다 맨 위로 옮기고 30프레임을 흘려보낸 뒤 기록 → 결과 파일 기록 → 종료
- **`crates/app/src/main.rs`**
  - `Probes`를 만든다(콜드 스타트 경로, 측정 빌드에서는 스크롤 경로와 창 크기).
  - 스크롤 측정이면 창을 정해진 크기로 화면 가운데에 연다.
- **`crates/app/src/main_view.rs`**: `MainView::new(window, cx, probes: Probes)`. 스크롤 측정이면 측정을 시작한다.
- **`crates/app/src/result_panel.rs`**: `table()`, `status()`를 측정 빌드에서도 쓸 수 있게 했다.
- **`scripts/measure_scroll.ps1`** (새 파일)
  - 측정용 빌드를 띄우고, `loaded` 줄이 나오면 적재 후 메모리를 읽는다.
  - 결과 파일로 시나리오별 통계와 판정을 낸다.
  - 무효로 치는 회
    - 잠금 화면이 떠 있던 회(시작과 끝에 확인)
    - 창이 비활성이었던 회
    - S1·S2에 못 잰 프레임이 있는 회
  - `-Window`로 창 크기를 바꿀 수 있다.
- **[성능 측정](../manual/perf_measurement.md)**
  - "스크롤 프레임 시간" 절을 더했다: 측정용 빌드, 지표, 흐름, 시나리오, 판정, 조건, 결과 파일 형식.
  - 결과 기록 형식에 스크롤과 적재 항목을 더했다.
  - #6 검토 M-2를 반영했다: 콜드 스타트는 최대 한 프레임 길게 잰다.
- **[수행계획서](../plans/task_7.md)**: "8. 승인 뒤 변경" 절을 더했다(4절의 결정).

## 2. 계획과 달라진 점

- **결과 파일의 첫 줄이 `loaded`이고 머리 줄은 끝에 쓴다.** 계획은 머리 줄이 맨 앞이었다. 화면 갱신 주기는 프레임 기록을 모은 뒤에야 알 수 있고, 스크립트는 적재 직후 `loaded` 줄을 보고 메모리를 읽어야 하기 때문이다. 실제 형식은 성능 측정 안내서에 적었다.
- **측정 창 크기를 `DADB_SCROLL_PROBE_WINDOW`(스크립트 `-Window`)로 바꿀 수 있게 했다.** 기본값은 계획대로 1280×800이다. 2단계 테스트에서 1280×800 창에 보이는 셀이 13행 × 10열뿐이라 큰 창도 재 보려고 넣었다. `window_size_parses_or_defaults` 테스트는 구현과 함께 써서 실패를 먼저 보지 않았다.
- **`MainView::new`의 세 번째 인자를 `Probes` 구조체로 바꿨다.** 측정 경로가 둘(콜드 스타트, 스크롤)이 되어 묶었다.
- **스크립트가 잠금 화면 여부를 직접 확인한다.** 시험 측정에서 PC가 잠겨 있어도 앱이 창이 활성이라고(`active=true`) 보고했다. 그래서 창 활성 여부만으로는 잠긴 상태를 걸러내지 못한다.
- **공식 측정(구현계획서 7번)과 mimalloc 재측정(9번)을 4단계로 옮겼다.** 작업지시자가 큰 창도 판정하고 개선을 먼저 하기로 정했다(4절). 이 단계에서는 시험 측정, 배포 빌드 재측정, 2단계에서 미룬 화면 확인을 했다.

## 3. 테스트와 확인 결과

### 3.1 TDD와 cargo 명령

측정 테스트 7개를 먼저 쓰고, `--features frame-probe`로 컴파일이 실패하는 것을 확인했다(`unresolved imports super::{FrameRecord, Scenario, ScrollPlan, format_record, records_from_events}`). 구현 뒤 통과했다.

| 테스트 | 확인하는 것 |
|---|---|
| `end_to_end_moves_one_page_per_frame_and_stops_at_last_page` | 100행·한 화면 30행: 30, 60, 70 뒤 끝 |
| `wheel_moves_three_rows_until_ten_seconds` | 9.9초면 +3행, 10초면 끝 |
| `jump_alternates_last_and_first_row_twenty_times` | 99와 0을 번갈아 40번 |
| `records_pair_draw_with_next_present` | 작업 시간 12,000µs, 그리기 7,000µs, 놓친 갱신 0, 단계별 시간 |
| `draw_without_signal_is_unmeasured` | 신호 없는 프레임은 작업 시간이 비어 있다 |
| `events_of_other_windows_are_ignored` | 다른 창의 이벤트는 기록하지 않는다 |
| `format_record_writes_tab_separated_fields` | 탭으로 나눈 한 줄, 빈 값은 `-` |
| `window_size_parses_or_defaults` | `2560x1440`, 없음·잘못된 값·0은 1280×800 |

```
$ cargo fmt --all --check                                               (변경 없음)
$ cargo clippy --workspace --all-targets -- -D warnings                 (경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings   (경고 없음)
$ cargo test --workspace                       dadb_app 17 passed, dadb_core 18 passed
$ cargo test -p dadb-app --features frame-probe                         25 passed
```

clippy가 지적한 것: `window_size`가 `Option<OsString>`을 값으로 받고 쓰지 않음(`needless_pass_by_value`) → `Option<&OsStr>`로 바꿨다.

### 3.2 프로파일러가 측정용 빌드에만 들어가는지

```
$ cargo tree -p dadb-app -i hdrhistogram -e normal
error: package ID specification `hdrhistogram` did not match any packages
$ cargo tree -p dadb-app -F frame-probe -i hdrhistogram -e normal
hdrhistogram v7.6.0
└── gpui-pre v0.3.12
```

`Cargo.lock`에는 `hdrhistogram` 항목이 12줄 더해졌다. 잠금 파일은 기능과 상관없이 모든 의존성을 적는다.

### 3.3 시험 측정 (각 1회, 공식 판정 아님)

측정용 빌드, 화면 갱신 59Hz, 디스플레이 2560×1600(배율 100%), AC 전원.

| 창 | 셀 표시 글자 수 | 조건 | S1 프레임 / 초과 | S1 중앙값 / 99% / 최대 | S2 초과 / 최대 | 적재 / 적재 후 Private Bytes |
|---|---|---|---|---|---|---|
| 1280×800 | 200자 | PC 잠김 | 7,697 / 0 | 4.23 / 8.50 / 16.48 ms | 0 / 12.94 ms | 146 ms / 221.3 MB |
| 2560×1440 | 200자 | PC 잠김 | 4,004 / **345** | 10.27 / 25.37 / 45.78 ms | 0 / 13.73 ms | 186 ms / 279.2 MB |
| 2560×1440 | 40자(임시 변경) | 잠금 풀림, 사용 중일 수 있음 | 4,004 / **61** | 9.80 / 19.06 / 31.86 ms | 2 / 24.11 ms | 273 ms / 280.6 MB |

- 1280×800은 통과했지만 S1 최댓값이 기준(16.7ms)에 아주 가깝다.
- 2560×1440에서는 S1(한 프레임에 한 화면)이 넘는다. 단계별 최댓값을 보면 prepaint(셀 레이아웃과 글자 모양 만들기)가 37ms로 가장 크다. S2(평소 휠 속도)는 큰 창에서도 넘지 않는다.
- 가설 확인(부분): 셀마다 최대 200자를 만들어 글자 모양을 잡는데, 200px 열에는 30자 정도만 보인다. 40자로 줄이자 S1 초과가 345에서 61로 줄었다. 남은 초과는 다른 원인이 있다. 확인 뒤 상수를 200으로 되돌렸다.
- 마지막 회는 잠금이 풀린 상태에서 돌았다. 그 사이 작업지시자가 PC를 썼을 수 있어 S2의 2프레임 초과는 섞인 값일 수 있다.
- PC가 잠겨 있어도 앱은 `active=true`를 보고했다. 이를 보고 스크립트에 잠금 화면 확인을 더했다. 더한 뒤 돌린 2560×1440 200자 회는 "무효(PC 잠김)"로 표시됐다.

### 3.4 배포 빌드 재측정 (잠금 풀림)

`cargo build --release -p dadb-app` 뒤 #6 스크립트로 쟀다.

| 지표 | #6 | #7 3단계 | 목표 |
|---|---|---|---|
| 콜드 스타트 중앙값 / 최댓값 | 197 / 209 ms | 207 / 222 ms | 1초 미만 (통과) |
| 대기 메모리 Private Bytes 중앙값 | 102.0 MB | 103.4 MB | 150 MB 미만 (통과) |
| 개인 작업 집합 / Working Set | 40.2 / 79.0 MB | 41.6 / 81.7 MB | - |
| GPU 공유 메모리 | 44.3 MB | 45.5 MB | - |
| 실행 파일 | 38,484,480바이트 (36.7 MB) | 39,184,896바이트 (37.4 MB) | - |

빈 결과 표가 더해져 콜드 스타트가 10 ms, 대기 메모리가 1.4 MB 늘었다. 콜드 스타트 측정이 끝까지 돌았으므로, 2단계에서 환경변수 읽기를 `main.rs`로 옮긴 뒤에도(#6 검토 M-3) 준비 시각 기록이 동작한다.

### 3.5 2단계에서 미룬 화면 확인 (배포 빌드, 잠금 풀림)

캡처 세 장(시작, Ctrl+Enter 뒤 3초, 표 클릭 뒤 End)을 보고 확인했다. 캡처는 다른 창이 함께 찍힐 수 있어 저장소에 넣지 않았다.
- 시작 화면: 위 에디터(한글 안내 문구), 상태 줄 "결과 없음. Ctrl+Enter로 실행한다", 빈 표(빈 상태 아이콘)
- 적재 뒤
  - 상태 줄 "가짜 데이터 100,000행 × 20열"
  - 한글 이름이 네모나 빈칸 없이 보인다.
  - NULL은 흐린 회색, `NaN`도 보인다.
  - 숫자 열은 오른쪽 정렬이고 날짜, 시각, 타임스탬프가 형식대로 나온다.
  - 열보다 긴 값은 `…`로 잘린다.
- End: 마지막 행 `100000`까지 내려가고 선택 표시와 스크롤 막대가 맨 아래에 있다.
- 참고: 가짜 실수 열은 `4297.120000000001`처럼 부동소수 계산 오차가 그대로 보인다. 값이 실제로 그렇기 때문이며(가짜 데이터를 `/ 100.0 - 5000.0`으로 만듦), 표시 함수는 바르게 동작한다.

### 3.6 문서 확인

C1은 템플릿 자리표시자 5건뿐이다(#5, #6과 같은 기준으로 판정에서 뺀다). C2~C4는 출력이 없다.

## 4. 피드백과 반영

시험 측정 결과를 보고하고 두 가지를 물었다(2026-11-21). 작업지시자가 정했다.
- **큰 창도 판정한다.** 1280×800과 2560×1440 둘 다에서 판정 기준을 통과해야 한다.
- **개선을 먼저 하고 공식 측정은 한 번에 한다.** 개선 전 값은 3.3절의 시험 측정으로 남긴다.

수행계획서 "8. 승인 뒤 변경" 절에 기록했다.

## 5. 다음 단계에 미치는 영향

- 4단계 순서
  1. 개선
  2. 공식 측정(두 창 크기 × 5회)
  3. mimalloc 비교(구성을 번갈아 잼)
  4. mimalloc 결정 요청
  5. 문서 정리
- 첫 개선 대상은 셀 표시 문자열이다. 열 너비에 보이는 만큼만 만들면 S1 초과가 크게 준다(3.3절). 남은 초과는 단계별 시간(prepaint, layout, paint)을 보고 찾는다.
- 공식 측정에는 PC를 쓰지 않는 시간이 30~40분 필요하다. 시작 전에 작업지시자에게 알린다.
