# Task #74 2단계 보고서: 가져오기 대화상자

| 항목 | 값 |
|---|---|
| 이슈 | #74 |
| 브랜치 | `task/74-dbeaver-import` |
| 마일스톤 | P2 |
| 수행계획서 | [task_74.md](../plans/task_74.md) |
| 구현계획서 | [task_74_impl.md](../plans/task_74_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 들어가는 곳(`connection_panel.rs`)

- 패널 머리글의 `+ 새 연결` 오른쪽에 `⋯` 버튼(`conn-more`)을 두었다. 메뉴 항목은 `DBeaver에서 가져오기…`(`MENU_IMPORT`) 하나다. 목록을 고칠 수 없으면(읽는 중, 읽지 못함) 버튼이 꺼진다.
- 연결과 폴더가 하나도 없으면 `저장된 연결이 없다` 아래에 `DBeaver에서 가져오기` 버튼(`conn-import`)이 있다.
- 둘 다 `PanelEvent::Import`를 낸다. 목록 위 글(읽지 못한 까닭, 빈 목록과 버튼)은 `list_message`로 뺐다(`render`가 길어 clippy `too_many_lines`).

### 대화상자(`import_dialog.rs`, 새 파일)

- 단계: `불러오는 중…`(`import-loading`) → 읽음 또는 실패(`import-error`). 실패에도 `다른 폴더…`(`import-pick`)가 있다.
  - 기본 위치를 모르면(OS 폴더를 찾지 못함) 바로 실패 글이다.
  - 기본 위치에 연결 파일이 없으면 `{경로}에서 DBeaver 연결 파일(data-sources.json)을 찾지 못했다`다.
- 읽음
  - 위: `읽은 곳: {.dbeaver 경로}`(`import-source`)와 `다른 폴더…`. 작업 공간 알림(`("import-notice", i)`, 경고 색).
  - `모두 고르기`(`import-all`): 고를 수 있는 행을 모두 켜거나 끈다. 고를 수 있는 행이 모두 켜져 있으면 켜져 보인다.
  - 행(`import-list` 안, 높이 320px에서 스크롤): 고르기 칸(`("import-check", i)`), 이름(`("import-name", i)`), `운영`·`읽기 전용` 표시, `DB · 폴더 / 경로`(`("import-detail", i)`), 알림이나 까닭(`("import-note", i)`).
  - 막힌 행은 칸이 꺼져 있고 까닭이 위험 색이다. 알림이 여러 개면 줄을 바꿔 잇는다.
  - DBeaver에 연결이 없으면 `DBeaver에 저장된 연결이 없다`(`import-empty`).
- 아래: `취소`(`import-cancel`), `가져오기 (N)`(`import-ok`, 고른 것이 없으면 꺼짐). Enter도 가져오기다. 꺼져 있어도 Enter와 버튼을 감싼 칸은 `on_ok`로 오므로 고른 것이 없으면 닫지 않는다.
- 바깥을 눌러도 닫지 않는다.
- `다른 폴더…`는 OS 폴더 고르기(`prompt_for_paths`, 폴더만)로 고른 폴더를 다시 읽는다. 읽는 중에 다시 고르면 앞의 읽기를 버린다.
- 읽은 목록(비밀번호 포함)은 폼(`ImportForm`)만 든다. 대화상자를 닫으면 함께 버려진다.

### 저장(`connection_store.rs`)

- `read_dbeaver(chosen) -> impl Future<Output = Result<DbeaverWorkspace, String>>`: `dadb-io` 스레드에서 `find_dbeaver_dir`와 `read_dbeaver`를 한다. 실패는 화면 글이다.
- `import(plan, chosen, cx) -> Result<Imported, String>`: `apply_import` 뒤 파일에 한 번 쓰고 연결마다 키체인 일을 한다. 목록을 고칠 수 없으면 거절한다. `Imported { count, folders }`를 돌려준다.
- `persist`가 키체인 일 여러 개(`Vec<SecretJob>`)를 받는다. 파일 저장이 실패하면 모두 남겨 두었다가 다음 저장이 성공하면 한다(지금까지와 같다).

### 화면(`main_view.rs`)과 시작(`main.rs`)

- `MainView::open_import`: 목록을 고칠 수 있을 때만 연다. 드라이버 목록은 이 빌드의 드라이버 `(id, 연결 설정 모양)`이다.
- 가져오면 가져온 연결이 든 폴더를 펼치고(`reveal_folder`) 알림 `DBeaver에서 연결 N개를 가져왔다`(`import-done`)를 띄운다.
- 패널 이벤트 처리를 `on_panel_event`로 뺐다(`MainView::new`가 길어 clippy `too_many_lines`).
- `Storage.dbeaver`: 처음 읽을 DBeaver 데이터 폴더. `main.rs`가 설정 폴더를 찾는 스레드에서 함께 찾는다(`dadb_config::default_dbeaver_dir`). 환경 변수 `DADB_DBEAVER_DIR`가 있으면 그 폴더다(3단계 화면 캡처가 테스트용 폴더를 넘긴다).
- 테스트의 `Storage.dbeaver`는 늘 임시 폴더(`Fixture::dbeaver`)다. 화면 테스트가 사용자의 DBeaver 파일을 읽지 않는다.

## 2. 계획과 달라진 점

- **작업 공간 알림의 id**: 계획서의 `import-notice` 하나 대신 알림마다 `("import-notice", i)`다. 알림이 여러 개일 수 있어서다.
- **알림 글 확인**: GPUI Kit 알림은 글을 밖에서 읽을 수 없다. 알림 내용을 id가 있는 `Label`(`import-done`)로 넣어 화면 테스트가 읽게 했다.
- **기본 위치 찾기**: 계획서는 "작업 스레드에서 구한다"였다. 설정 폴더를 찾는 시작 스레드(#72)에서 함께 찾는다. 같은 OS 셸 API라 따로 스레드를 띄우지 않았다.
- **`import`의 돌려주는 값**: 계획서의 `usize` 대신 `Result<Imported, String>`이다. 펼칠 폴더가 필요하고, 목록을 고칠 수 없을 때 거절을 보이기 위해서다.
- **`read_dbeaver`의 인자**: 계획서의 `dir` 그대로이고, 이름만 `chosen`(사용자가 고른 폴더, 그 아래에서 `.dbeaver`를 찾는다)으로 했다.

## 3. 테스트와 확인 결과

```text
$ cargo test -p dadb-app main_view::tests::import
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 1083 filtered out
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
$ cargo fmt --all --check
(출력 없음)
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
58 suites, 2110 passed, 0 failed, 22 ignored   (1단계 끝의 2100 + 새 테스트 10)
```

새 테스트 10개(`main_view/tests/import.rs`). DBeaver 파일은 테스트의 임시 폴더(`Fixture::dbeaver` 아래 `workspace6/General/.dbeaver`)에 `write_dbeaver_fixture`로 만든다.
- `import_menu_opens_dialog_with_connections`: `⋯` 메뉴로 열고, 행 순서(폴더 경로, 이름), 읽은 곳, `DB · 폴더 / 경로`, 운영·읽기 전용 표시, 처음 고른 칸, `가져오기 (2)`
- `empty_list_offers_import`: 빈 목록의 버튼이 대화상자를 연다. 연결이 있으면 버튼이 없다
- `blocked_rows_cannot_be_checked`: 까닭 글, 꺼진 칸, 눌러도·`모두 고르기`로도 골라지지 않음, 고른 것이 없으면 `가져오기 (0)`이고 꺼짐
- `duplicates_start_unchecked`: 같은 이름 행은 처음에 꺼져 있고 까닭을 보인다. 골라 가져오면 `분석 (2)`
- `import_saves_connections_folders_and_passwords`: 파일의 연결·폴더 경로, 호스트·포트·사용자, 운영과 수동 커밋, 읽기 전용, 키체인의 비밀번호(저장한 것만), 알림 글, 펼친 폴더
- `reimport_reuses_folders`: 두 번째 가져오기는 처음에 아무것도 고르지 않고, 모두 골라 가져와도 폴더가 늘지 않으며, 접어 둔 폴더를 펼친다
- `missing_workspace_shows_reason`: 기본 위치에 파일이 없으면 까닭과 꺼진 `가져오기`. `다른 폴더…`로 고른 폴더를 읽고, 비밀번호 파일이 없다는 알림을 보인다
- `cancel_imports_nothing`: 취소하면 연결도 파일도 없다
- `import_refused_when_list_unreadable`: 목록을 읽지 못하면 `⋯`가 꺼져 있고 빈 목록 버튼이 없다. `import`를 불러도 거절하고 파일을 덮어쓰지 않는다
- `dbeaver_ids_match_build_drivers`: DBeaver 대응 표의 드라이버 id가 이 빌드(`dadb_drivers::drivers()`)에 있다

**변이 확인**(하나씩 망가뜨리고 `cargo test -p dadb-app main_view::tests::import`를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| S2-M1 | 막힌 행의 칸을 켜 둠 | `blocked_rows_cannot_be_checked` |
| S2-M2 | `모두 고르기`가 막힌 행도 고름 | `blocked_rows_cannot_be_checked` |
| S2-M3 | 처음에 모든 행을 고름(겹치는 이름, 막힌 행 포함) | `duplicates_start_unchecked` 외 3개 |
| S2-M4 | 가져올 때 키체인 일을 모두 "그대로 두기"로 | `import_saves_connections_folders_and_passwords` |
| S2-M5 | 가져온 뒤 폴더를 펼치지 않음 | `reimport_reuses_folders` |
| S2-M6 | 알림을 띄우지 않음 | `import_saves_connections_folders_and_passwords` |
| S2-M7 | 목록을 읽지 못해도 `⋯`를 켜 둠 | `import_refused_when_list_unreadable` |
| S2-M8 | `import`가 목록 상태를 보지 않음 | `import_refused_when_list_unreadable` |

막힌 행 고르기는 두 겹(칸을 끔, `set_chosen`이 막힌 행을 받지 않음)이라 `set_chosen`의 검사만 망가뜨리면 보이지 않는다. 칸을 끄는 쪽(S2-M1)을 변이로 봤다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 화면 캡처는 `DADB_DBEAVER_DIR`로 테스트용 DBeaver 폴더를 넘기고 `-Invoke`로 `⋯` 메뉴를 누른다.
- 측정: 시작 스레드가 DBeaver 폴더를 하나 더 찾는다(Windows는 설정 폴더와 같은 `%APPDATA%`). 콜드 스타트와 대기 메모리를 `main`과 번갈아 잰다.
