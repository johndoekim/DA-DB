# Task #26 3단계 보고서: 앱의 시작 실패와 측정 파일 (M-4, M-5, M-9)

| 항목 | 값 |
|---|---|
| 이슈 | #26 |
| 브랜치 | `task/26-ci` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_26.md](../plans/task_26.md) |
| 구현계획서 | [task_26_impl.md](../plans/task_26_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | G3 생략: 작업지시자 지시 "승인 후 쭉 진행"(2026-12-01, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

[#6 최종 보고서](../report/task_6_report.md) 4절의 M-4, M-5, M-9를 고쳤다.

- **M-4 창을 열지 못할 때**(`main.rs`)
  - 종료 코드 1(`STARTUP_FAILURE_EXIT_CODE`)로 끝낸다.
    - 전에는 `cx.quit()`으로 끝나 종료 코드가 0이었다.
    - 창이 열리기 전이라 정리할 것이 없으므로 `std::process::exit`로 바로 끝낸다. `run`이 돌아오지 않는 OS(macOS)에서도 종료 코드가 정해진다.
  - Windows에서는 메시지 상자(`MessageBoxW`, 제목 "DA-DB", 오류 아이콘, 확인 버튼)로 이유를 보인다. release 빌드에는 콘솔이 없어 표준 에러가 보이지 않기 때문이다. 표준 에러에는 지금처럼 쓴다.
  - 문구는 순수 함수 `startup_failure_text`가 만든다(`창을 열지 못했습니다: {원인 사슬}`, 전과 같은 문구). 창 열기와 드라이버 목록의 오류만 오므로 비밀값이 없다.
  - `crates/app/Cargo.toml`
    - `windows`를 Windows에서 늘 직접 의존한다. 기능은 `Win32_Foundation`, `Win32_UI_WindowsAndMessaging`이다.
    - 측정용 빌드가 쓰던 기능 넷은 `frame-probe`가 `windows/…`로 켠다.
    - GPUI가 이미 같은 버전(0.62)과 같은 기능으로 넣고 있어 새 패키지가 없다. `Cargo.lock`도 바뀌지 않았다.
- **M-5 측정 결과 파일**(새 파일 `probe_file.rs`)
  - `write_new(path, contents)`는 새 파일로만 만든다(`create_new`). 이미 있으면 `AlreadyExists`로 실패하고 내용은 그대로 둔다.
  - 콜드 스타트(`startup_probe::record_ready`), 쿼리 취소(`cancel_probe`의 `finish`), 스크롤(`scroll_probe`의 `loading`, 첫 쓰기)이 이것을 쓴다. 스크롤의 나중 덧붙이기(`append`)는 그대로다.
- **M-9 `startup_probe` 테스트**
  - `ready_stamp_before_epoch_is_zero`: epoch 이전 시각이 `"0"`이다.
  - `record_ready_writes_stamp`: 스크립트와의 약속(`"1700000000123"`)을 문자열로 직접 비교한다. 전에는 `ready_stamp` 결과와 비교했다. 임시 폴더는 `tempfile`로 바꿨다.
  - `record_ready_keeps_existing_file`: 이미 있는 파일은 덮어쓰지 않는다(M-5).
- 새 테스트: `probe_file::tests::write_new_creates_file_with_contents`, `write_new_keeps_existing_file`, `tests::startup_failure_text_shows_causes`

## 2. 계획과 달라진 점

- **메시지 상자 확인 방법을 바꿨다.**
  - 구현계획서는 확인(Enter)을 누르는 것이었다. 대신 메시지 상자 창을 찾아 `PrintWindow`로 캡처하고 `WM_CLOSE`로 닫았다. 다른 창에 키 입력이 가는 것을 막으려고 바꿨다.
  - 확인 버튼 하나뿐인 상자는 닫기도 확인으로 끝난다.
  - 처음 캡처는 화면 복사(`CopyFromScreen`)라 바탕화면만 찍혔고, 화면 배율 때문에 잘렸다. 그래서 창 자체 그리기와 DPI 인식으로 다시 찍었다.
  - 확인 스크립트는 저장소 밖(작업 임시 폴더)에 두었다.

## 3. 테스트와 확인 결과

**실패하는 테스트 먼저**

```
$ cargo test -p dadb-app -- probe_file startup_probe startup_failure
error[E0432]: unresolved import `super::write_new`
error[E0432]: unresolved import `super::startup_failure_text`
```

**구현 뒤**

```
$ cargo test -p dadb-app --locked -- probe_file startup_probe startup_failure
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 390 filtered out
$ cargo test -p dadb-app --features frame-probe
test result: ok. 420 passed; 0 failed; 4 ignored
$ cargo metadata --format-version 1 --filter-platform x86_64-unknown-linux-gnu --features dadb-app/frame-probe
metadata-linux=0      (Linux에서도 frame-probe의 windows/… 기능 이름을 받는다)
```

**시작 실패 실제 확인**(임시 변경: `open_main_window` 첫 줄 `anyhow::bail!("확인용 실패");`, `--target-dir target/m4-check`로 빌드, 커밋하지 않음)

```
보임: True
캡처: D:\BAK\Source\DA-DB\target\measure\task26-m4-messagebox.png (437x260)
종료 코드: 1
```

- 캡처에는 제목 "DA-DB", 오류 아이콘, "창을 열지 못했습니다: 확인용 실패", "확인" 버튼이 보인다.
- 측정 스크립트도 이 빌드로 돌렸다. 메시지 상자가 앱을 붙잡아도 시간 초과로 끝나고 앱을 남기지 않는다(검토 시 주의할 점 4번).

  ```
  $ pwsh scripts/measure_startup.ps1 -Exe target/m4-check/release/dadb-app.exe -Warmup 0 -Runs 1 -TimeoutSeconds 5
  exit=1
  | 1회: 5초 안에 끝나지 않았다
  dadb-app 프로세스: 전 0, 후 0
  임시 dadb_ready_*: 0
  ```

- 임시 줄은 지웠다(`확인용 실패` 검색 결과 없음). `target/m4-check`도 지웠다.

**성능**(2단계 기준값과 같은 조건이다. 빌드 직후 첫 실행 1,210 ms는 버렸다)

| 지표 | 2단계 기준값 | 3단계 뒤 | 판정 |
|---|---|---|---|
| 콜드 스타트(10회 중앙값 / 최댓값) | 180 / 193 ms | 193 / 212 ms | 통과(목표 1초 미만) |
| 대기 메모리, 연결함(Private Bytes 5회 중앙값) | 145.8 MB | 146.1 MB | 통과(목표 150 MB 미만). 5회 모두 앱 연결 2개 |
| 대기 메모리, 연결 안 함 | 144.6 MB | 144.6 MB | 참고 |
| 실행 파일 | 45,425,664 바이트 | 45,422,592 바이트(−3,072) | 기록 |

- **콜드 스타트 중앙값이 13 ms 늘었다.** 회별 범위(172~193, 173~212)가 겹치고, 성공하는 시작 경로의 코드는 바뀌지 않았다. 실패할 때만 부르는 함수가 늘었고 실행 파일은 줄었다. 그래서 회차 사이 편차로 본다(#6에서도 8 ms 차이를 편차로 봤다).
- 10만 행 스크롤과 쿼리 취소는 재지 않았다. 결과 표 경로와 취소 경로가 바뀌지 않았다. 취소 측정 결과 파일의 쓰기 방식만 바뀌었다([측정 규칙](../manual/perf_measurement.md) 1절).

```
$ pwsh scripts/measure_startup.ps1
버림 1회: 205 ms
 1회: 194 ms  2회: 196 ms  3회: 181 ms  4회: 179 ms  5회: 199 ms
 6회: 212 ms  7회: 195 ms  8회: 192 ms  9회: 181 ms 10회: 173 ms
중앙값: 193 ms
최댓값: 212 ms
$ pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
Private Bytes 146.0, 145.9, 146.1, 146.1, 146.4 MB, 모두 연결 확인 → 중앙값 146.1 MB
$ pwsh scripts/measure_memory.ps1
Private Bytes 144.6, 144.7, 144.7, 144.6, 144.6 MB → 중앙값 144.6 MB
```

**로컬 확인(Windows)**

```
cargo fmt --all                                                         → fmt=0
cargo clippy --workspace --all-targets -- -D warnings                   → clippy=0 (1.96)
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 0 (1.96)
cargo +1.100.1 clippy --workspace --all-targets -- -D warnings          → 0
cargo +1.100.1 clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 0
cargo test --workspace                                                  → test=0
dadb-app 395 passed; 4 ignored (390 + 새 테스트 5) / 나머지 크레이트와 드라이버 통합 테스트 실패 0
```

**2단계 커밋의 CI**: [46687170655](https://github.com/johndoekim/DA-DB/actions/runs/46687170655)(`52fbe5e`) **통과**, 5분 41초

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 4단계 성능 측정 문서에 적을 것
  - 앱이 창을 열지 못하면 종료 코드 1로 끝나고, Windows에서는 메시지 상자를 띄운다. 측정 스크립트는 시간 초과로 끝낸다.
  - 측정 결과 파일은 앱이 새로 만들 때만 쓴다.
- 최종 보고서의 성능 측정값에 위 표를 쓴다.
- 이 커밋의 CI 결과는 4단계 보고서에 적는다.
