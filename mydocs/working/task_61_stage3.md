# Task #61 3단계 보고서: P1 남은 일

| 항목 | 값 |
|---|---|
| 이슈 | #61 |
| 브랜치 | `task/61-editor-tabs` |
| 마일스톤 | P2 |
| 수행계획서 | [task_61.md](../plans/task_61.md) |
| 구현계획서 | [task_61_impl.md](../plans/task_61_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

구현계획서의 4단계다. 2단계에서 계획의 2·3단계를 합쳐 번호를 하나 당겼다(2단계 보고서 2절).

## 1. 한 일

수행계획서 1절 표의 P1 남은 일을 처리한 결과다.

| ID | 처리 |
|---|---|
| 50-9(M-2) 섞인 줄바꿈 | `decode`가 줄바꿈이 섞였거나(CRLF, LF, CR 가운데 둘 이상) CR만 쓰는지 판별한다(`SqlText::mixed`). 그런 파일을 열거나 되살리면 그 탭 위 줄에 `줄바꿈이 섞여 있다(파일). 저장하면 모두 CRLF로 맞춘다`(또는 LF)를 보인다. 한 가지로 맞추는 동작은 그대로다 |
| 50-10(M-3) 파일 권한 | Windows에서 있던 파일은 `ReplaceFileW`(`REPLACEFILE_WRITE_THROUGH`)로 바꾼다. 원래 파일의 접근 권한(DACL), 대체 스트림, 특성, 만든 시각이 남는다. 실패하면(다른 볼륨 등) 이름 바꾸기로 쓴다. 심볼릭 링크 경로는 링크를 두고 가리키는 파일을 바꾼다(`resolve_link`). 하드 링크는 여전히 끊긴다(새 파일이 된다). `windows` 크레이트의 `Win32_Storage_FileSystem` 기능은 GPUI가 이미 켜고 있어 새 의존성·크기 영향이 없다 |
| 50-11(M-5) 짝 어긋남 | 2단계의 늘기만 하는 내용 번호로 처리했다 |
| 50-12(M-6) 알림 문구 | 작업 공간 목록을 읽지 못하면 `이전 SQL 목록을 읽지 못했다(이유): 목록 파일 경로. 이 창의 SQL은 보존하지 않는다. 그 파일을 고치거나 다른 곳으로 옮기면 다음 실행부터 보존한다`. config의 `WorkspaceError`는 TOML 라이브러리의 영어 설명을 넣지 않는다: 문법 오류는 `TOML 문법 오류(N번째 줄)`, 구조체로 읽지 못하면 `모르는 칸이나 맞지 않는 값이 있다`. 열기 크기 한도는 `파일이 너무 크다(12.3 MB). 5 MB까지 연다` |
| 50-13·22-5(M-7) 묻는 창 쌓임 | 2단계에서 처리했다 |
| 50-14(M-8) 테스트 빈칸 | 아래 테스트를 더했다: 창 닫기의 [저장] 갈래와 탭 둘 차례(`window_close_asks_each_modified_file_in_turn`), 탭 닫기의 [저장](2단계 `closing_modified_file_tab_saves_first`), 바뀐 파일 탭 되살리기(`modified_file_tab_keeps_saved_text_with_file_format`), 쓰기와 입력의 경합(`typing_while_saving_keeps_the_mark`), 저장 실패 문구(`save_failure_shows_file_and_reason`). 확인 차례(파일 → 트랜잭션)는 기존 `close_asks_file_then_transaction`이 본다 |
| 50-15(M-9) 임시 파일 | 1단계에서 처리했다 |
| 50-16(M-10) 두 번 복사 | 2단계에서 처리했다 |
| 18-12 | 닫을 때(`flush`) 보존하지 않는 실행이어도 `dadb-io`의 앞선 일(연결 목록, 키체인 저장)이 끝나기를 기다린다 |
| 50-23 로그오프 | 4단계에서 실제로 확인한다 |
| 50-8(M-1) | 2단계의 "열기는 새 탭"으로 없어졌다 |

**테스트**
- `sql_file.rs`: `mixed_line_endings_are_detected`, `too_large_text_uses_megabytes`, `write_keeps_streams_and_acl_of_existing_file`(Windows), `write_through_symlink_keeps_the_link`, `write_creates_new_file`
- config `workspace.rs`: `error_texts_are_korean_only`
- `sql_workspace.rs`: `modified_file_tab_keeps_saved_text_with_file_format`, `mixed_line_endings_file_opens_with_notice`, `unreadable_workspace_notice_names_file_and_what_to_do`, `flush_waits_for_io_even_when_not_preserved`, `typing_while_saving_keeps_the_mark`, `save_failure_shows_file_and_reason`
- `main_view/tests/tabs.rs`: `window_close_asks_each_modified_file_in_turn`

## 2. 계획과 달라진 점

- **심볼릭 링크 테스트는 이 PC에서 건너뛴다.** 개발자 모드가 꺼져 있어 링크를 만들 권한이 없다(Windows 오류 1314). 테스트는 링크를 만들지 못하면 건너뛰고, CI(Linux)에서는 돈다.
- 테스트 문자열의 `\r`을 Bash heredoc으로 넘긴 파이썬 스크립트로 넣었다가 실제 CR 문자가 들어갔다(메모리에 적어 둔 함정). 파이썬 스크립트를 Write 도구로 파일에 쓰고 raw 문자열로 고쳤다. 커밋 전에 파일에 CR이 없는지 확인했다.

## 3. 테스트와 확인 결과

RED

- `cargo test -p dadb-app sql_file`: `error[E0609]: no field `mixed` on type `SqlText``
- config `error_texts_are_korean_only`는 처음에 "영어 글자가 없다"를 대문자까지 봐서 `TOML`에 걸렸다. 영어 설명은 소문자 문장이라 소문자만 보도록 고쳤다.

변이로 확인한 것

- `write_keeps_streams_and_acl_of_existing_file`: `ReplaceFileW`를 건너뛰고 이름 바꾸기만 하게 바꾸면 대체 스트림이 사라져 실패한다(`NotFound`).
- `flush_waits_for_io_even_when_not_preserved`: `flush`를 보존할 때만 `dadb-io`를 기다리던 옛 코드로 되돌리면 실패한다.

GREEN

- `cargo test -p dadb-app sql_file` → `ok. 12 passed`
- `cargo test -p dadb-app sql_workspace` → `ok. 24 passed`
- `cargo test -p dadb-config` → `ok. 95 passed`
- `cargo test -p dadb-app window_close_asks_each` → `ok. 1 passed`

전체 확인

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace --no-fail-fast`(Docker 켬): 테스트 묶음 48개. 통과 1228, 실패 6, 제외 18
  - app 1개: `unreadable_workspace_is_not_overwritten`이 바뀐 알림 문구(50-12)의 옛 문장을 보고 있었다. 기대 문구를 `이전 SQL 목록을 읽지 못했다`로 고친 뒤 `cargo test -p dadb-app` → `ok. 573 passed; 0 failed; 5 ignored`
  - `dadb-driver-mysql` `tests/cancel.rs` 5개: 2단계와 같은 컨테이너 시작 시간 초과(`WaitContainer(StartupTimeout)`)다. 그 묶음만 다시 돌려 `ok. 10 passed; 0 failed; 1 ignored`

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계: 두 테마 화면(탭 여러 개, ●, 확인 창, 다른 탭 실행 중 알림), 로그오프(50-23), `check_ime.ps1`·`check_cancel.ps1`, 콜드 스타트·대기 메모리, 문서.
