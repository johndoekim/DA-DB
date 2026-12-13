# Task #102 구현계획서: 내보내기 테스트가 시간에 기대 가끔 실패하는 문제

| 항목 | 값 |
|---|---|
| 이슈 | #102 |
| 브랜치 | `task/102-flaky-export-tests` |
| 마일스톤 | P2 |
| 수행계획서 | [task_102.md](task_102.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외).

**목표:** 내보내기가 끝나지 않은 동안을 확인하는 테스트가 시간과 상관없이 같은 결과를 내게 한다.

## 공통 제약

- 앱 코드(테스트 밖)는 고치지 않는다. 가짜 드라이버(`crates/app/src/fake_driver.rs`)는 테스트에서만 쓴다.
- 가짜 드라이버의 기본 동작(`stop_streams_on_cancel`을 끈 상태)은 바꾸지 않는다.
- 테스트가 확인하는 단언(파일이 남지 않음, 상태, 알림 글)은 그대로 둔다. 입력(결과의 모양)만 바꾼다.

## 검토 시 주의할 점

- 결과를 열기 전의 취소가 남긴 깨우기(`notify_one`은 기다리는 쪽이 없으면 남는다)로 붙잡은 묶음이 끝나면 안 된다. 결과를 열 때 센 취소 수보다 늘었을 때만 끝낸다(1단계 단위 테스트).
- 바꾼 테스트의 단언이 여전히 뭔가를 확인하는지 본다. 다시 연결할 때 내보내기를 그만두지 않게 바꾸면 실패해야 한다(1단계 변이 확인).

---

## 1단계: 붙잡는 결과로 바꾸기

**파일**
- 수정: `crates/app/src/fake_driver.rs`, `crates/app/src/main_view.rs`, `crates/app/src/main_view/tests/export.rs`
- 테스트: `fake_driver::tests::held_chunk_ends_on_cancel_when_streams_stop`과 수행계획서 2절의 테스트 6개

- [ ] **1. 원인 재현**: 다시 연결하는 테스트에서 내보내기를 시작한 뒤 GPUI를 계속 돌리면 내보내기가 끝나고, 같은 줄(`!path.exists()`)에서 실패하는지 본다.
- [ ] **2. 테스트 바꾸기**: 6개 테스트의 `fake slow rows 500000`을 `fake held rows 500000`으로 바꾼다. `.part`를 기다리던 곳은 `assert!(has_part(&path))`로 바꾼다. 실행하면 취소가 끝나기를 기다리는 3개(`cancel_during_export_removes_file`, `rerun_during_export_aborts_export`, `rerun_export_cancel_leaves_no_part`)가 멈춘다.
- [ ] **3. 가짜 드라이버**: `FakeStream`에 결과를 연 연결의 `Arc<ConnState>`를 둔다. `wait_release`는 `stop_streams_on_cancel`이 꺼져 있으면 지금처럼 `release`만 기다린다. 켜져 있으면 `release`와 `conn.wake`를 함께 기다리고, 깨었을 때 취소 수가 결과를 열 때보다 늘었으면 `Cancelled`로 끝낸다. 위 3개 테스트는 `stop_streams_on_cancel`을 켠다. 단위 테스트 `held_chunk_ends_on_cancel_when_streams_stop`은 결과를 열기 전 취소에는 끝나지 않고 연 뒤 취소에는 `Cancelled`로 끝나는지 본다.
- [ ] **4. 테스트 통과 확인**: 6개와 단위 테스트가 통과한다. 6개를 앱 테스트 전체와 함께 여러 번 돌려 모두 통과한다.
- [ ] **5. 변이 확인**: 결과를 비울 때 내보내기를 그만두지 않게(`forget_previous`의 `abort_export`) 바꾸면 다시 연결하는 테스트가 실패한다. 단위 테스트의 비교를 `>=`로 바꾸면 단위 테스트가 실패한다.
- [ ] **6. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, 측정용 빌드 clippy, `cargo test --workspace`
- [ ] **7. 단계 보고서**: `mydocs/working/task_102_stage1.md`
- [ ] **8. 커밋**: `Task #102: 1단계 - 내보내기 테스트를 붙잡는 결과로`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_102_report.md`
- [ ] **2. 커밋**: `Task #102: 최종 보고서`
- [ ] **3. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #102`로 끝낸다.
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
