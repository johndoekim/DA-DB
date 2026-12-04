# Task #50 3단계 보고서: 파일 열기·저장과 묻기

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

- **묻는 때**(`sql_workspace.rs`, 순수 함수)
  - `discard_needs_confirm(tab, text_is_empty)`: 파일에 연결된 글은 바뀌었을 때, 연결되지 않은 글은 비어 있지 않을 때 묻는다.
  - `close_needs_confirm(tab)`: 파일에 연결된 글이 바뀌었을 때만 묻는다.
  - `file_label(tab)`, `window_title(tab, app)`: 에디터 위 줄의 이름(`a.sql ●`, `저장하지 않은 SQL`)과 창 제목(`a.sql ● - DA-DB`, `DA-DB`)
- **파일 동작**(`SqlWorkspace`)
  - `prompt_open` → `open(path)`: 열기 창에서 고른 파일을 `dadb-io`에서 읽어(`read_sql_file`, 5 MB 한도) 에디터에 넣는다(`SqlEditor::restore`, 커서는 맨 앞). 탭을 그 파일(바뀌지 않음)로 두고 작업 공간에 바로 쓴다.
  - `save()`: 연결된 파일에 쓴다(`write_sql_file`, 임시 파일 뒤 이름 바꾸기, 줄바꿈·BOM은 연 파일의 것). 파일이 없으면 `save_as()`.
  - `save_as()`: 저장 창을 띄워 고른 경로에 쓰고 탭을 그 파일로 바꾼다. 창은 지금 파일의 폴더 → 이번 실행에서 마지막으로 쓴 폴더 → 홈 폴더에서 열리고, 이름은 지금 파일 이름 또는 `query.sql`이다.
  - `new_untitled()`: 빈 글, 파일 없음, 새 파일 형식(Windows CRLF)
  - `forget_file_changes()`: 닫을 때 [저장 안 함]을 고르면 탭을 "바뀌지 않음"으로 둔다. 다음 실행은 파일을 다시 읽는다.
  - 실패 문구(`열지 못했다(bad.sql): UTF-8 파일만 열 수 있다`, `저장하지 못했다(...)`)는 에디터 위 줄에 보이고, 다음에 열기·저장·새로가 성공하면 지운다.
  - 파일을 쓰는 사이에 사용자가 글을 고치면 쓴 뒤에도 ●를 남긴다. 그사이 다른 파일을 열거나 새로 만들었으면 쓴 결과를 탭에 얹지 않는다.
- **화면**(`main_view.rs`)
  - 동작 `NewSql`, `OpenSql`, `SaveSql`, `SaveSqlAs`와 단축키(Ctrl+N/O/S/Shift+S, macOS Cmd). 그리기의 맨 바깥 `div`에 `key_context("MainView")`를 두어 에디터, 결과 표, 연결 패널 어디에 포커스가 있어도 듣는다. 대화상자는 창 위 층이라 듣지 않는다.
  - 에디터 위 줄: 파일 이름(`editor-file`), 실패 문구(`editor-file-error`), 버튼 `file-new` "새로", `file-open` "열기", `file-save` "저장", `file-save-as` "다른 이름으로"
  - 창 제목: 작업 공간을 지켜보다가(`observe_in`) 제목이 달라질 때만 `window.set_window_title`을 부른다.
  - 새로·열기: 사라질 글이 있으면 묻는다. [저장]은 저장이 끝나면(파일 없는 글이면 저장 창에서 고른 뒤) 이어서 하고, [저장 안 함]은 바로 하고, [취소]는 아무것도 하지 않는다.
  - 되살리기가 끝나기 전과 창을 닫는 중에는 파일 동작을 받지 않는다.
- **닫기 흐름**: `should_close`는 물을 것도 기다릴 것도 없으면 바로 닫는다. 아니면 `close_from(CloseStep)`이 확인을 차례로 거친다.
  1. `UnsavedFile`: 파일에 연결된 글이 바뀌었으면 묻는다. [저장] → 저장이 끝나면 다음, [저장 안 함] → 다음(닫을 때 `forget_file_changes`), [취소] → 멈춤
  2. `RunningWrite`: 실행 중인 쓰기가 있으면 묻는다(#20, 그대로).
  3. `begin_close(FileOnClose)`: 실행 취소와 작업 공간 저장을 기다린 뒤 닫는다. #35는 `CloseStep`에 갈래를 더해 이어 붙인다.
- **묻는 창**(`confirm_dialog.rs`): `open_unsaved_confirm`. 제목 "저장하지 않은 변경", 본문 `"a.sql"의 변경을 저장하지 않았다`, 버튼 `unsaved-cancel` "취소", `unsaved-discard` "저장 안 함", `unsaved-save` "저장". Enter로 확인되지 않는다(#20 창과 같다).
- `sql_file.rs`의 `expect(dead_code)`를 지웠다(모두 쓰인다).

## 2. 계획과 달라진 점

- **파일 창을 `SqlWorkspace`가 띄운다.** 계획은 `save_as(path)`가 경로를 받는 모양이었다. 저장 창의 시작 폴더(지금 파일의 폴더, 마지막으로 쓴 폴더)와 이름을 작업 공간이 들고 있어 `prompt_open`, `save_as`가 창까지 띄운다. 묻는 창과 이어 붙이는 일은 화면(`MainView`)이 한다.
- **실패 문구는 에디터 위 줄의 별도 라벨(`editor-file-error`)에 둔다.** 보존 알림 줄(`editor-notice`)과 섞지 않으려는 것이다. 계획은 "에디터 위 줄에 보인다"만 정했다.
- **공백만 있는 글은 빈 글로 본다.** 빈 줄만 있는 에디터에서 새로·열기를 할 때 묻지 않는다.
- **테스트 `save_as_keeps_line_endings_and_old_file`을 더했다.** 계획의 테스트에는 Ctrl+Shift+S가 없었다. 다른 이름으로 저장해도 줄바꿈을 지키고 원래 파일이 그대로인지 본다.
- **`ctrl_n_in_connection_dialog_does_nothing`에 대조를 더했다.** 대화상자를 닫은 뒤에는 같은 키가 묻는 창을 띄우는지 본다. 이것이 없으면 단축키가 아예 없어도 통과한다.
- **3-2의 실패 확인은 컴파일 오류가 아니라 테스트 실패였다.** 테스트가 동작 타입이 아니라 키와 요소 id로 화면을 다루기 때문이다. 12개 모두 기능이 없어서 실패했다(아래).
- **창을 닫는 길에서 내보내기 `.part` 지우기를 `begin_close`로 옮겼다.** 실행 중인 쿼리가 없을 때 지운다. 묻는 창을 거쳐 닫아도 지워진다.
- **편집 표시의 다시 그리기를 줄였다.** 2단계는 키마다 작업 공간이 `notify`했다. 이제 ●가 붙을 때만 알린다(창 제목도 그때만 바뀐다).

## 3. 테스트와 확인 결과

**3-1 고치기 전**: `cargo test -p dadb-app sql_workspace --no-run`

```
error[E0432]: unresolved imports `super::close_needs_confirm`, `super::discard_needs_confirm`
```

**3-1 구현 뒤**: `cargo test -p dadb-app sql_workspace` → 7 통과(새 5개 포함)

**3-2 고치기 전**: `cargo test -p dadb-app main_view::tests::file`

```
test result: FAILED. 2 passed; 12 failed
open_reads_file_into_editor 외 8개: assertion failed: cx.did_prompt_for_paths()   (Ctrl+O가 열기 창을 띄우지 않는다)
save_untitled_asks_for_path: assertion `left == right` failed                     (에디터 위 줄이 없다)
ctrl_s_from_results_saves: assertion failed: cx.did_prompt_for_new_path()
ctrl_n_in_connection_dialog_does_nothing: assertion failed: exists(cx, handle, "unsaved-save")  (대조 부분)
```

(통과한 2개는 이름에 `file`이 든 기존 테스트 `file_driver_shows_path_field`, `file_connection_does_not_ask_password`다.)

**3-2 구현 뒤**: 같은 명령 → 14 통과

```
test main_view::tests::file::open_reads_file_into_editor ... ok
test main_view::tests::file::save_writes_crlf_back ... ok
test main_view::tests::file::save_untitled_asks_for_path ... ok
test main_view::tests::file::save_as_keeps_line_endings_and_old_file ... ok
test main_view::tests::file::open_over_modified_file_asks ... ok
test main_view::tests::file::discard_then_open_replaces_text ... ok
test main_view::tests::file::new_after_untitled_text_asks ... ok
test main_view::tests::file::non_utf8_file_is_refused ... ok
test main_view::tests::file::closing_modified_file_asks_and_cancel_keeps_window ... ok
test main_view::tests::file::close_discard_reopens_saved_file_next_time ... ok
test main_view::tests::file::ctrl_s_from_results_saves ... ok
test main_view::tests::file::ctrl_n_in_connection_dialog_does_nothing ... ok
```

- `close_discard_reopens_saved_file_next_time`는 처음에 다시 띄운 창이 "다른 DA-DB 창이 SQL 보존을 쓰고 있다"로 실패했다. 작업 공간 파일은 맞게 써져 있었다(`modified = false`). 앞 창의 화면을 놓아도 GPUI는 효과를 처리할 때(`update`가 끝날 때) 엔티티를 정리하는데, `run_until_parked`만으로는 그 처리가 일어나지 않아 잠금이 남아 있었다. 실제 앱은 프로세스가 끝나므로 테스트에서 화면을 놓은 뒤 `cx.update(|_| {})`를 부르게 했다. 앱 코드는 고치지 않았다.

**전체 확인**
- `cargo fmt --all`: 고친 곳 정리
- `cargo clippy --workspace --all-targets -- -D warnings`: 처음에 `unused_self` 2개(`render_file_bar`, `prompt_open`)를 잡아 연관 함수로 바꿨다. 이제 경고 없음
- `cargo test --workspace --no-fail-fast`: 테스트 바이너리 45개 모두 통과(1,076 통과, 실패 0)
  - app 473 통과·5 무시(2단계 456 + 새 순수 함수 5 + 파일 화면 12), core 177, config 88
  - 드라이버 통합 테스트도 모두 통과했다(2단계의 컨테이너 시작 시간 초과는 다시 나지 않았다)
- C1~C4: C2·C3·C4는 출력 없음. C1은 7건으로, 모두 `main`에 원래 있던 것이다(템플릿 자리표시자 5건, `task_43_stage5.md`와 `task_49_stage2.md`의 인용 2건). 이번 단계 문서에서 나온 것은 없다.

**화면 확인**(자식 세션, release 빌드)
- 계획대로 `capture_app.ps1 -Name editor-bar`, `-Invoke '새로' -Name new`
  - 빈 설정 폴더라 에디터 위 줄에 "저장하지 않은 SQL"과 버튼 넷이 보이고, 창 제목은 "DA-DB"다.
  - "새로"를 UI Automation 이름으로 눌렀다(Invoke). `elements.txt`에 버튼 `새로`, `열기`, `저장`, `다른 이름으로`가 이름 그대로 있다.
- 계획의 캡처는 빈 에디터라 파일 흐름을 보지 못해, 2단계처럼 스크래치 스크립트로 실제 흐름을 더 확인했다(커밋하지 않음).
  1. 파일(`a.sql`, CRLF)에 연결된 작업 공간을 써 두고 띄운다.
  2. `SendKeys`로 끝에 `SELECT 2;`를 치고, Ctrl+S를 누른다.
  3. 한 줄 더 치고 창을 닫는다(`CloseMainWindow`). 묻는 창에서 "저장 안 함"을 UI Automation으로 누른다.
  4. 다시 띄운다.

  ```
  제목(되살린 뒤): a.sql - DA-DB
  제목(친 뒤): a.sql ● - DA-DB
  제목(저장 뒤): a.sql - DA-DB
  제목(다시 띄운 뒤): a.sql - DA-DB
  --- 판정
  되살린 파일 제목: 통과
  친 뒤 ● 제목: 통과
  Ctrl+S가 CRLF로 저장: 통과
  저장 뒤 ● 없음: 통과
  닫기 전에 묻는 창: 통과
  저장 안 함으로 닫힘: 통과
  파일은 그대로: 통과
  다시 띄우면 저장된 파일: 통과
  ```

  - 찍은 화면(`target/screen/file-20261204-135328/`, 저장소에 넣지 않음)에서 에디터 위 줄 `a.sql ●`, 창 제목 `a.sql ● - DA-DB`, 묻는 창(제목 "저장하지 않은 변경", 본문 `"a.sql"의 변경을 저장하지 않았다`, 버튼 취소·저장 안 함·저장)을 확인했다.

## 4. 피드백과 반영

- 2단계 승인(작업지시자 "진행해"). 2단계 보고서의 승인 칸을 고쳤다.

## 5. 다음 단계에 미치는 영향

- 4단계 한글 입력 확인: 에디터에 글을 넣는 길(되살리기, 열기, 새로)이 모두 `set_value`다. IME 체크리스트를 자식 세션에서 돈다.
- 콜드 스타트·대기 메모리: 에디터 위 줄(라벨 1, 버튼 4)이 첫 화면에 더해졌다. 4단계에서 원래 세션으로 잰다.
- #35는 `CloseStep`에 트랜잭션 확인 갈래를 더한다.
