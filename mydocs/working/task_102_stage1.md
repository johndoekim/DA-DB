# Task #102 1단계 보고서: 붙잡는 결과로 바꾸기

| 항목 | 값 |
|---|---|
| 이슈 | #102 |
| 브랜치 | `task/102-flaky-export-tests` |
| 마일스톤 | P2 |
| 수행계획서 | [task_102.md](../plans/task_102.md) |
| 구현계획서 | [task_102_impl.md](../plans/task_102_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 원인 확인

- CI 기록: 실패한 실행에서 두 테스트 모두 "has been running for over 60 seconds"였다. 실패한 줄은 다음과 같다.
  - `reconnect_during_export_removes_file`: run 49037696708(#84 머지)에서 `main_view.rs:6741`의 `assert!(!path.exists())`, PR #101 첫 시도에서도 같은 줄.
  - `rerun_during_export_aborts_export`: PR #101 첫 시도에서 `main_view.rs:6716`의 `assert!(has_part(&path))`.
- 재현: 다시 연결하는 테스트에서 `export_to` 뒤에 GPUI를 계속 돌리게(`settle_within(120초, path.exists())`) 바꿨다. 다음과 같이 같은 줄에서 실패했다.

```text
EXPORT FINISHED after 46.9132894s
thread 'main_view::tests::reconnect_during_export_removes_file' (14108) panicked at crates\app\src\main_view.rs:6746:9:
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 945 filtered out; finished in 48.18s
```

  - 앞선 30초 실험에서는 재현되지 않았다. Windows에서는 50 ms 대기가 타이머 단위(약 15.6 ms)로 늘어 500묶음이 30초를 넘는다.
- GPUI 소스(`gpui-pre 0.3.13`의 `platform/test/dispatcher.rs`) 확인:
  - `run_until_parked`는 `while self.tick(false) {}`이다. 할 일이 남은 동안 계속 돈다.
  - 백그라운드 작업(`dispatch`)은 테스트 스케줄러에 쌓여 같은 스레드의 `tick`에서 돈다. 그래서 내보내기의 쓰는 작업(`export::start`)이 `.part`를 만드는 것도 `run_until_parked` 안에서 정해진 차례로 일어난다.

### 테스트 바꾸기 `crates/app/src/main_view.rs`, `crates/app/src/main_view/tests/export.rs`

- 아래 6개 테스트의 `fake slow rows 500000`을 `fake held rows 500000`으로 바꿨다.
  - `cancel_during_export_removes_file`
  - `read_only_block_during_export_removes_file`
  - `rerun_during_export_aborts_export`
  - `reconnect_during_export_removes_file`
  - `closing_during_export_removes_part_file`
  - `rerun_export_cancel_leaves_no_part`
- 취소가 끝나기를 기다리는 3개는 `state.stop_streams_on_cancel`을 켠다: `cancel_during_export_removes_file`, `rerun_during_export_aborts_export`, `rerun_export_cancel_leaves_no_part`.
- `.part`를 기다리던 `settle(cx, |_| has_part(&path))`는 `assert!(has_part(&path))`로 바꿨다. 다시 연결하는 테스트에는 이 단언을 새로 넣었다. 그래야 끝의 `!has_part`가 뜻을 가진다.
- 다른 단언(파일이 남지 않음, 상태, 알림 글)은 그대로다.

### 가짜 드라이버 `crates/app/src/fake_driver.rs`

- `FakeStream`에 결과를 연 연결의 `conn: Arc<ConnState>`를 둔다.
- 새 `wait_release`: `stop_streams_on_cancel`이 꺼져 있으면 전처럼 `release`만 기다린다. 켜져 있으면 `release`와 `conn.wake`(취소가 서버에 닿으면 알림)를 함께 기다린다. 깨었을 때 취소 수가 결과를 열 때보다 늘었으면 `Cancelled`로 끝낸다. 결과를 열기 전의 취소가 남긴 깨우기에는 다시 기다린다.
- 모듈 문서와 `stop_streams_on_cancel` 문서에 적었다. `fake slow rows`는 시간에 기대므로, 끝까지 받지 않은 동안을 확인하는 테스트에는 `fake held rows`를 쓴다.
- 단위 테스트 `held_chunk_ends_on_cancel_when_streams_stop`: 결과를 열기 전에 취소한 깨우기로는 묶음이 끝나지 않는다(100 ms 안에 끝나지 않음). 연 뒤의 취소에는 `Err(Cancelled)`로 끝난다.

### 문서 `mydocs/manual/gpui_guide.md`

- 헤드리스 테스트 항목에 적었다. "아직 끝나지 않음"을 시간으로 만들지 않는다. `run_until_parked`가 바쁜 CI에서 멈추지 않고 끝까지 받을 수 있다. 백그라운드 실행기는 같은 스레드에서 돈다.

## 2. 계획과 달라진 점

- `mydocs/manual/gpui_guide.md`에도 남겼다. 수행계획서에는 가짜 드라이버 문서만 적었다. 다음에 테스트를 쓰는 사람이 먼저 읽는 문서가 이 가이드라서다(CLAUDE.md 10절).

## 3. 테스트와 확인 결과

테스트만 바꾸고 가짜 드라이버를 고치기 전에는 취소를 기다리는 3개가 멈췄다(5초 대기 실패).

```text
test main_view::tests::closing_during_export_removes_part_file ... ok
test main_view::tests::reconnect_during_export_removes_file ... ok
test main_view::tests::read_only_block_during_export_removes_file ... ok
test main_view::tests::export::rerun_export_cancel_leaves_no_part ... FAILED
test main_view::tests::cancel_during_export_removes_file ... FAILED
test main_view::tests::rerun_during_export_aborts_export ... FAILED
thread 'main_view::tests::export::rerun_export_cancel_leaves_no_part' (8952) panicked at crates\app\src\main_view.rs:3479:13:
thread 'main_view::tests::cancel_during_export_removes_file' (20088) panicked at crates\app\src\main_view.rs:3479:13:
thread 'main_view::tests::rerun_during_export_aborts_export' (35388) panicked at crates\app\src\main_view.rs:3479:13:
test result: FAILED. 3 passed; 3 failed; 0 ignored; 0 measured; 940 filtered out; finished in 8.34s
```

가짜 드라이버를 고친 뒤:

```text
test main_view::tests::closing_during_export_removes_part_file ... ok
test main_view::tests::cancel_during_export_removes_file ... ok
test main_view::tests::export::rerun_export_cancel_leaves_no_part ... ok
test main_view::tests::reconnect_during_export_removes_file ... ok
test main_view::tests::rerun_during_export_aborts_export ... ok
test main_view::tests::read_only_block_during_export_removes_file ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 940 filtered out; finished in 4.31s
```

```text
test fake_driver::tests::held_catalog_call_answers_after_release ... ok
test fake_driver::tests::held_cancel_counts_then_waits_for_release ... ok
test fake_driver::tests::held_chunk_ends_on_cancel_when_streams_stop ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 944 filtered out; finished in 0.14s
```

변이 확인(확인 뒤 원래 파일로 되돌리고 `cmp`로 같음을 봤다):

- 결과를 비울 때 내보내기를 그만두지 않게(`forget_previous`의 `self.abort_export();` 삭제) 바꿨다.
  - 다시 연결하는 테스트가 실패한다.
  - 다시 실행과 읽기 전용 막기 테스트는 통과한다. 결과가 끝날 때 내보내기를 그만두는 경로(`stop_export_if_ended`)가 따로 있다.

```text
test main_view::tests::reconnect_during_export_removes_file ... FAILED
test main_view::tests::rerun_during_export_aborts_export ... ok
test main_view::tests::read_only_block_during_export_removes_file ... ok
thread 'main_view::tests::reconnect_during_export_removes_file' (16712) panicked at crates\app\src\main_view.rs:6751:9:
test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 943 filtered out; finished in 4.26s
```

- `wait_release`의 비교를 `>`에서 `>=`로 바꿨다. 단위 테스트가 실패한다.

```text
test fake_driver::tests::held_chunk_ends_on_cancel_when_streams_stop ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 946 filtered out; finished in 0.02s
```

되풀이(바꾼 6개와 단위 테스트를 10번):

```text
runs=10 pass=10 fail=0
```

부하를 준 실행(앱 테스트 전체, `--test-threads=16`):

```text
test result: ok. 940 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 89.97s
```

전체 확인:

```text
$ cargo fmt --all -- --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 27.33s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 24.61s
$ cargo test --workspace -- --test-threads=4   (Docker 켬, test result 줄 합)
58 suites, 1871 passed, 0 failed, 21 ignored
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 내보내기나 결과가 "아직 끝나지 않은" 동안을 확인하는 새 테스트는 `fake held rows`를 쓴다. 취소로 끝내야 하면 `stop_streams_on_cancel`을 켠다.
- #71(셀 편집 2)의 저장 테스트도 시간에 기대지 않게 쓴다.
