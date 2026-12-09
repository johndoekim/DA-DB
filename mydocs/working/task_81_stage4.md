# Task #81 4단계 보고서: 다른 프로그램의 변경 알리기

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

- **파일의 수정 시각과 크기**(`sql_file.rs`)
  - `FileStamp { modified, len }`와 `file_stamp(path)`. 수정 시각을 주지 않는 파일 시스템이 있어 크기도 함께 본다.
  - `read_sql_file`은 읽은 파일의 값을 `SqlText.stamp`에 담는다. `write_sql_file`은 쓴 뒤의 값을 돌려준다. 우리가 쓴 것을 다른 프로그램의 변경으로 보지 않으려는 것이다.
  - 탭은 마지막으로 읽거나 쓴 값을 `TabFile.stamp`에 둔다. 열기, 저장, 되살린 탭 다시 읽기에서 채운다.
- **언제 보는가**: 창이 다시 활성화될 때(`observe_window_activation`, 모든 파일 탭)와 탭을 고를 때(`show`, 그 탭). 감시 스레드는 두지 않는다.
  - 파일 스레드(`dadb-files`)에서 지금 값을 읽어 비교한다. 다시 읽을 탭이면 같은 일에서 파일도 읽는다.
  - 에디터가 아직 없는 되살린 탭(처음 고를 때 본다)과 다시 읽는 중인 탭은 보지 않는다.
- **판정**(`sql_workspace/external.rs`의 순수 함수 `verdict`)
  - 값이 같으면 그대로다.
  - 고친 내용이 없는 탭은 다시 읽어 글을 바꾸고 "다른 프로그램이 바꾼 파일을 다시 읽었다"를 알린다. 글이 같으면(시각만 바뀜) 기억한 값만 고친다.
  - 고친 내용이 있는 탭은 글을 그대로 두고 "다른 프로그램이 파일을 바꿨다… [다시 읽기]"를 알린다. 에디터 위 줄에 `다시 읽기` 단추가 보인다. 누르면 고친 내용을 버리고 파일을 읽는다. 저장하면 우리 글로 덮어쓰고 단추가 사라진다.
  - 파일이 없어졌으면 알리고 바뀐 것으로 둔다(●, 닫을 때 묻는다, 저장하면 다시 만든다).
  - 없는 파일이 아닌 다른 이유로 보지 못했으면(권한, 잠깐 끊긴 네트워크 드라이브) 그대로로 본다. 볼 때마다 알림이 되풀이되지 않게 하려는 것이다.
- **낡은 결과 버리기**: 결과가 돌아왔을 때 탭이 다른 파일이 됐거나 기억한 값이 바뀌었으면(그사이 저장) 그 탭의 결과는 버린다. 다시 읽어 글을 바꾸면 `replaced`를 올려 그 전에 시작한 저장이 늦게 끝나도 탭의 파일 정보를 덮지 않는다.

## 2. 계획과 달라진 점

- 판정과 다시 읽기를 `sql_workspace.rs`가 아닌 하위 모듈 `sql_workspace/external.rs`에 두었다. `sql_workspace.rs`가 이미 2,600줄이라 나눴다.

## 3. 테스트와 확인 결과

- 단위(`sql_workspace/external.rs`)
  - `same_stamp_is_left_alone`
  - `changed_stamp_reloads_clean_tab_and_notifies_modified_tab`: 시각이나 크기 어느 하나만 바뀌어도 바뀐 것이다.
  - `missing_file_is_reported_and_other_errors_are_ignored`
- 화면(`main_view/tests/file.rs`). 창 활성화는 `deactivate_window`와 `activate_window`로 흉내 낸다.
  - `clean_tab_reloads_when_window_comes_back`
  - `selecting_tab_reloads_changed_file`
  - `modified_tab_waits_for_reload_button`: 알림과 글 유지, `다시 읽기`를 누르면 파일 글로 바뀌고 ●와 단추가 사라진다.
  - `own_save_is_not_reported`: 저장한 뒤 더 고치고 돌아와도 알리지 않는다.
  - `missing_file_is_reported`
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과. clippy가 `render_file_bar`의 길이(102줄)를 잡아 `다시 읽기` 단추를 `render_reload_button`으로 뺐다.
- `cargo test --workspace --no-fail-fast`(Docker 켬): 1451개 통과, 실패 0, 무시 19(측정용)
- 테스트가 잡는지 확인: `written`이 저장 뒤의 값 대신 열 때의 값을 남기게 바꾸면 `own_save_is_not_reported`가 실패한다(저장 뒤 더 고친 탭에 "바꿨다"가 뜸). 확인 뒤 되돌렸다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 자식 세션 화면: 고친 탭에서 다른 프로그램이 파일을 바꾼 뒤의 알림과 `다시 읽기` 단추를 찍는다.
- 5단계 문서: 아키텍처 문서의 에디터 작업 공간 절에 변경 감지(언제 보는지, 감시 스레드가 없는 이유)를 적는다.
