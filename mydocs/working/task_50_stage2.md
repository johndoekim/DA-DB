# Task #50 2단계 보고서: 보존과 되살리기

| 항목 | 값 |
|---|---|
| 이슈 | #50 |
| 브랜치 | `task/50-sql-persist-file` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_50.md](../plans/task_50.md) |
| 구현계획서 | [task_50_impl.md](../plans/task_50_impl.md) |
| 작성일 | 2026-12-04 |
| 승인 | 2026-12-04 (G3) |

## 1. 한 일

- **`dadb-io` 스레드 나눠 쓰기**: `MainView::new`가 `IoWorker`를 한 번 띄워 연결 목록(`ConnectionStore::new(dir, keychain, io, cx)`)과 작업 공간에 나눠 준다. 띄우지 못하면 둘 다 "작업 스레드를 띄우지 못했다" 상태다.
- **작업 공간 모델**(`crates/app/src/sql_workspace.rs`, 새 파일)
  - 상태: `Persistence::{Restoring, Active, Off(OffReason)}`. `OffReason`은 `NoConfigDir`, `NoWorker`, `Held`, `Unreadable(이유)`, `TimedOut`
  - 되살리기: `dadb-io`의 일 하나가 잠금 → `load_workspace` → (깨끗한 파일에 연결된 탭이면) `read_sql_file`을 한다. 한도(`RESTORE_TIMEOUT` 2초)와 먼저 끝나는 쪽이 정한다. 늦게 온 결과는 버린다(잡은 잠금도 함께 놓는다).
  - 되살리면 `SqlEditor::restore`(`set_value`라 되돌리기 기록이 비고 `Edited`가 오지 않는다)로 글과 커서를 넣고 에디터를 풀어 포커스를 준다.
  - 저장: `Edited`가 오면 `SAVE_DELAY`(1초) 뒤로 저장을 다시 건다. `Active`가 아니면 걸지 않는다. 저장은 `save_workspace`를 `dadb-io`에서 한다. 실패하면 문구를 남기고 다음 변경이나 닫기 때 다시 쓴다.
  - `flush`: 걸린 저장을 바로 보내고, `dadb-io`에 빈 일을 넣어 그 일이 끝날 때(= 앞의 저장이 모두 끝났을 때) 끝나는 작업을 돌려준다.
  - 알림(`notice`): 보존하지 않는 이유나 마지막 저장 실패
- **에디터**(`sql_editor.rs`): `Edited` 이벤트(`InputEvent::Change`), `restore`, `snapshot`(글과 커서), `lock`/`unlock`/`is_locked`(그리기에서 `Editor::disabled`로 넘긴다), 테스트용 `type_text`
- **화면**(`main_view.rs`)
  - 시작할 때 에디터를 바로 포커스하지 않는다. 작업 공간이 되살리기를 마치면 풀고 포커스를 준다.
  - 창 닫기: 실행 중이 아니어도 보존할 변경이 있으면 `false`를 돌려주고, 저장이 끝난 뒤 코드로 닫는다(`begin_close`가 `flush`를 기다린다). 실행 중인 쿼리가 있으면 그 취소와 저장을 모두 기다린다.
  - `on_app_quit`(로그오프 등, 200 ms): `flush`를 기다린다.
  - 에디터 위에 알림 줄(`editor-notice`)을 둔다. 알림이 있을 때만 보인다.
  - 콜드 스타트 끝점(`schedule_ready_record`)은 되살리기가 끝나고 에디터에 포커스가 있을 때다.
  - 닫기·끝내기 훅을 `install_close_hooks`로 뺐다(`new`가 100줄을 넘어 clippy가 잡았다).
- **테스트 도우미**: `open_with`, `open_with_drivers`가 되살리기가 끝날 때까지 기다린다(그 전에는 에디터가 잠겨 기존 화면 테스트의 입력이 들어가지 않는다). 기다리지 않는 `open_unsettled`를 더했다.

## 2. 계획과 달라진 점

- **커서를 글자 경계로 맞추는 `clamp_cursor`와 그 테스트를 더했다.** 손으로 고친 작업 공간 파일의 커서가 글 밖이나 한글 가운데를 가리키면 에디터에 넣을 수 없다. 계획에 없던 입력이다.
- **`SqlEditor::set_locked(bool)` 대신 `lock`/`unlock`으로 했다.** 상태를 `bool` 인자로 넘기지 않으려는 것이다(CLAUDE.md 8절). 안의 상태는 `Lock::{Open, Locked}`다.
- **`OffReason`에 `NoWorker`를 더했다.** 설정 폴더는 있는데 작업 스레드를 띄우지 못한 경우를 "설정 폴더를 찾지 못했다"로 보이지 않으려는 것이다.
- **`SqlWorkspace::tab()`은 3단계로 미뤘다.** 이 단계에서는 쓰는 곳이 없어 dead code가 된다. `persistence()`는 테스트에서만 쓰므로 `#[cfg(test)]`로 두었다.
- **`startup_has_no_notice` 테스트를 더했다.** 평소에는 알림 줄이 없어야 한다.
- 되살리기 한도는 두 작업(되살리기, 한도 타이머) 가운데 먼저 끝난 쪽이 상태가 `Restoring`일 때만 정하는 방식으로 했다. app에 `futures`가 없어 두 future를 경주시키지 않았다.

## 3. 테스트와 확인 결과

**고치기 전**: `cargo test -p dadb-app workspace --no-run`

```
error[E0432]: unresolved import `crate::sql_workspace::SAVE_DELAY`
error[E0432]: unresolved imports `super::OffReason`, `super::Persistence`, `super::RESTORE_TIMEOUT`, `super::SAVE_DELAY`, `super::SqlWorkspace`, `super::clamp_cursor`
error[E0599]: no method named `is_locked` found for reference `&SqlEditor` in the current scope
error[E0599]: no method named `type_text` found for mutable reference `&mut SqlEditor` in the current scope
error[E0609]: no field `workspace` on type `&MainView`
```

(이때 `main_view/tests/workspace.rs`에 `AppContext` 가져오기가 빠져 `update_window` 오류가 하나 더 있었고 바로 고쳤다.)

**구현 뒤**: `cargo test -p dadb-app workspace`

```
test sql_workspace::tests::cursor_is_clamped_to_char_boundary ... ok
test main_view::tests::workspace::startup_has_no_notice ... ok
test sql_workspace::tests::slow_restore_gives_up_and_keeps_files ... ok
test main_view::tests::workspace::undo_after_restore_keeps_text ... ok
test main_view::tests::workspace::restores_saved_text_and_cursor ... ok
test main_view::tests::workspace::restore_reads_clean_file_from_disk ... ok
test main_view::tests::workspace::editor_is_locked_until_restored ... ok
test main_view::tests::workspace::unreadable_workspace_is_not_overwritten ... ok
test main_view::tests::workspace::second_instance_does_not_persist ... ok
test main_view::tests::workspace::closing_saves_pending_text ... ok
test main_view::tests::workspace::saves_after_typing_stops ... ok
test main_view::tests::workspace::does_not_save_while_typing ... ok
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 449 filtered out; finished in 1.54s
```

**전체 확인**
- `cargo fmt --all`: 바뀐 곳 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음(처음 돌렸을 때 잡은 10개를 고쳤다: 쓰지 않는 메서드, `new`의 줄 수, 불필요한 클로저 2, 세미콜론 3, 밑줄 이름 필드 사용, 쓰이지 않는 값 인자)
- `cargo test --workspace`
  - app 456 통과·5 무시(기존 화면 테스트 모두 포함), core 177, config 88
  - MySQL 드라이버 통합 테스트 6개가 `WaitContainer(StartupTimeout)`로 실패했고, cargo가 거기서 남은 테스트 바이너리를 돌리지 않았다. PC가 업데이트로 다시 시작한 직후라 Docker가 막 떴고, MySQL·MariaDB 컨테이너가 한꺼번에 뜨는 중이었다.
  - 드라이버와 나머지 크레이트를 `cargo test --workspace --exclude dadb-app --exclude dadb-core --exclude dadb-config --no-fail-fast -- --test-threads=2`로 다시 돌려 테스트 바이너리 40개가 모두 통과했다(실패 0).

**실제 앱 확인**(자식 세션, release 빌드)
- 방법: 스크래치 스크립트를 `run_in_child.ps1`로 보냈다(커밋하지 않음).
  1. 임시 설정 폴더에 작업 공간(`-- 되살리기 확인(#50)` / `SELECT '한글 보존';`)을 써 두고 앱을 띄워 찍는다.
  2. `SendKeys`로 끝에 `SELECT 42;`를 치고 2.5초 뒤 `tab-1.sql`을 읽는다.
  3. `-- 닫기 직전`을 더 치고 0.2초 뒤 창을 닫는다(`CloseMainWindow`). 창이 끝나면 `tab-1.sql`을 읽는다.
  4. 다시 띄워 찍는다.
- 결과

  ```
  --- 저장된 내용
  -- 되살리기 확인(#50)
  SELECT '한글 보존';
  SELECT 42;
  -- 닫기 직전
  --- workspace.toml
  version = 1

  [[tabs]]
  id = 1
  modified = false
  cursor = 79

  --- 판정
  입력이 멈춘 뒤 저장: 통과
  창이 닫힘: 통과
  닫기 전 저장: 통과
  ```

  - 처음 화면에 써 둔 두 줄이 그대로 보였고, 다시 띄운 화면에는 네 줄이 보이고 커서가 마지막 줄에 있었다(`target/screen/restore-20261204-121058/`, 저장소에 넣지 않음).
- PC가 업데이트로 다시 시작해 자식 세션에서 로그아웃되어 있었다. 연결할 때마다 "기타 사용자" 자동 시도가 한 번 실패하고, 로그인 화면에서 약 30초 입력이 없으면 연결이 끊겼다(이벤트 40, 이유 코드 12). 작업지시자가 알려 준 비밀번호로 로그인했다(비밀번호는 어디에도 저장하지 않았다). 연결 창 안의 원격 화면은 `PrintWindow`로 찍히지 않아(흰 화면) 화면 영역을 찍어 확인했다.

## 4. 피드백과 반영

- 작업 중 PC가 업데이트로 꺼졌다(작업지시자). 작업 트리는 그대로 남아 이어서 했다.
- 자식 세션 로그인을 맡겼다(작업지시자). 키가 다른 창으로 가지 않게 연결 창이 맨 앞인지 매번 확인하고 넣었다. 처음 두 번은 칸을 잘못 잡아 실패했고(사용자 이름이 이미 채워져 포커스가 비밀번호 칸에 있었다), 계정 잠금 기준(10분에 10번)을 확인한 뒤 비밀번호 칸을 눌러 넣어 로그인했다.

## 5. 다음 단계에 미치는 영향

- 3단계는 `SqlWorkspace`에 `tab()`, `open`, `save`, `save_as`, `new_untitled`를 더한다. 파일을 열거나 새로 만들 때도 `SqlEditor::restore`로 글을 넣으므로 `Edited`가 오지 않는다. 그 뒤 작업 공간 저장은 직접 건다.
- 닫기 흐름은 `should_close` → (보존할 변경) `begin_close`가 `flush`를 기다린다. 3단계의 "바뀐 파일이면 먼저 묻기"는 그 앞에 붙는다.
- `sql_file`의 `write_sql_file`, `encode`는 아직 쓰는 곳이 없어 모듈의 `expect(dead_code)`가 남아 있다. 3단계에서 지워진다.
