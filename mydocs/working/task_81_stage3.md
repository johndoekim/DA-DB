# Task #81 3단계 보고서: 끌어다 놓아 열기와 전체 실행

| 항목 | 값 |
|---|---|
| 이슈 | #81 |
| 브랜치 | `task/81-editor-file-conveniences` |
| 마일스톤 | P2 |
| 수행계획서 | [task_81.md](../plans/task_81.md) |
| 구현계획서 | [task_81_impl.md](../plans/task_81_impl.md) |
| 작성일 | 2026-12-09 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **끌어다 놓아 열기**(50-4)
  - 창 전체 틀(`MainView` 바깥 `div`)에 `on_drop::<ExternalPaths>`를 걸었다(`drop_files`). 놓은 파일을 차례로 `open_path`(2단계)로 연다.
  - 첫 파일은 빈 `새 SQL` 탭에, 그다음은 새 탭에 열린다(지금 열기와 같다).
  - 복원 전이나 창을 닫는 중에는 열지 않는다(`files_ready`). 확인 창이 떠 있으면 창이 대화상자 층이라 놓기가 바깥 틀에 닿지 않는다.
  - 폴더: 파일 스레드의 `read_sql_file`이 `OpenError::Directory` "폴더는 열 수 없다"를 낸다. UI 스레드에서 파일 시스템을 보지 않으려고 거기서 가린다.
- **전체 실행 단축키**(22-13): 액션 `RunScript`와 키 Alt+X(`MainView` 문맥)
  - 고른 탭 에디터의 글 전체를 실행한다(`request_run(tab, 글, 0..글 길이)`). 선택과 커서는 보지 않는다.
  - 실행 전 확인(읽기 전용, 위험 SQL, 실행 중인 쓰기, 트랜잭션)과 실행 기록은 Ctrl+Enter와 같다.

## 2. 계획과 달라진 점

없음

## 3. 테스트와 확인 결과

- `sql_file.rs` `directory_is_refused`
- 화면(`main_view/tests/file.rs`)
  - `dropped_files_open_in_tabs`: 파일 둘을 놓으면 탭 둘(`a.sql`, `b.sql`)로 열린다. 폴더를 놓으면 알리고 탭은 그대로다. 놓기는 `FileDropEvent::Entered`·`Submit`로 흉내 낸다.
  - `alt_x_runs_whole_script`: 커서를 맨 앞에 두고 Alt+X를 누르면 두 문장을 모두 보낸다.
  - `alt_x_still_asks_before_risky_sql`: WHERE 없는 DELETE가 든 글은 확인 창이 뜨고 아무것도 보내지 않는다.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace --no-fail-fast`(Docker 켬): 1443개 통과, 실패 0, 무시 19(측정용)

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 문서: 단축키 목록에 Alt+X를 더한다.
