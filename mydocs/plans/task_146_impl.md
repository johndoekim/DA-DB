# Task #146 구현계획서: 처음 쓰는 사람이 막히는 화면 고치기

| 항목 | 값 |
|---|---|
| 이슈 | #146 |
| 브랜치 | `task/146-first-use-screens` |
| 수행계획서 | [task_146.md](task_146.md) |
| 작성일 | 2026-12-25 |
| 승인 | 2026-12-25 작업지시자가 머지까지 이어서 진행하라고 지시했다 |

모든 단계는 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과해야 한다.

## 1단계: 글자색과 오류 표시

**바꿀 파일**

- `crates/app/src/theme.rs`: `fix_text_colors(cx)`. `danger`, `success`, `warning`, `muted_foreground`를 화면 바탕들에서, `table_head_foreground`를 머리글 바탕에서 읽히는 색으로 옮긴다(`readable_shade`).
- `crates/app/src/main_view.rs`: `apply_theme`이 함께 부른다. 커밋·롤백 실패, 저장을 막은 까닭은 `set_problem`으로 알린다.
- `crates/app/src/query_state.rs`: `QueryState::is_problem()`.
- `crates/app/src/result_panel.rs`, `result_panel/edit.rs`: 알림이 글과 무게(`Tone`)를 갖는다. `set_problem`을 더한다. 도구 줄은 왼쪽 글 자리와 오른쪽 단추로 나눈다.

**테스트**

- 두 테마 모두에서 고친 색이 그 바탕들에서 4.5 이상이다. 두 번 불러도 같다.
- 실패, 연결 없음, 읽기 전용 막음은 문제이고 나머지 상태는 아니다.
- 아주 긴 오류여도 단추가 창 안에 있고, 오류는 한 줄보다 높다.
- 저장 실패는 문제로, 저장 성공은 보통 알림으로 보인다.

**완료 기준**: 오류 화면을 두 테마에서 찍어 전체 글과 단추가 보인다.

## 2단계: 위 도구 줄

**바꿀 파일**

- `crates/app/src/main_view.rs`: `render_file_bar`, `render_transaction_buttons`, `render_recent_button`을 `파일` 메뉴로 바꾼다. `FileBar`에 연결을 쓰는지(`connected`)를, `TransactionBar`에 트랜잭션이 열려 있는지(`open`)를 더한다.
- `crates/app/src/main_view/tests/`: `file-new`, `editor-file`을 쓰던 테스트를 탭 이름과 새 단추로 옮긴다.

**테스트**

- `실행`을 누르면 Ctrl+Enter와 같은 문장이 실행된다. `전체 실행`은 Alt+X와 같다.
- 연결이 없는 탭에서 누르면 먼저 연결하라고 알린다.
- 자동 커밋이고 트랜잭션이 없으면 `커밋`·`롤백`이 없다. 수동으로 바꾸거나 `BEGIN`을 실행하면 나온다.
- `파일` 메뉴의 항목이 저마다 제 일을 한다. 최근 파일이 없으면 하위 메뉴가 꺼져 있다.
- 너비 900에서 수동 커밋이어도 `설정`이 창 안에 있다.

**완료 기준**: 900×620과 객체 패널을 연 1280×800에서 모든 단추가 보인다.

## 3단계: 첫 화면과 빈 결과, 연결 패널 머리글

**바꿀 파일**

- `crates/app/src/main_view.rs`: 저장된 연결이 없을 때의 안내(`render_welcome`).
- `crates/app/src/result_panel.rs`: `render_empty`. 상태에 맞는 글(`empty_text`).
- `crates/app/src/connection_panel.rs`: 빈 목록의 글, 머리글의 폴더 단추.

**테스트**

- 저장된 연결이 없으면 안내가 보이고 두 단추가 저마다 창을 연다. 연결을 저장하면 결과 패널로 바뀐다.
- 연결 목록을 읽지 못했으면 안내를 띄우지 않는다.
- 빈 결과 자리의 글이 상태를 따른다.

**완료 기준**: 첫 화면을 두 테마에서 찍어 확인한다.

## 4단계: 실제 앱 확인, 측정, 문서

- 두 테마에서 첫 화면, 결과, 오류, 좁은 창, 객체 패널, 수동 커밋을 찍어 디자인 검토 목록과 견준다.
- 한글 입력 확인(`check_ime.ps1`), 콜드 스타트·대기 메모리·스크롤을 `main`과 번갈아 잰다.
- README의 그림을 다시 찍는다. 로드맵의 표, 단계 보고서, 최종 보고서.
