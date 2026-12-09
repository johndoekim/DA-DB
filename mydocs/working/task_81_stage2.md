# Task #81 2단계 보고서: 최근 파일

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

- **config `recent.rs`**(새, 내보냄): `editor/recent.toml` 형식 1(`version`, `files`)
  - `RecentFiles`
    - `touch(path)`: 맨 앞에 둔다. 같은 파일이면 앞으로 옮긴다. 10개를 넘으면 가장 오래된 것을 버린다.
    - `remove(path)`
    - 같은 파일 판정: Windows는 ASCII 대소문자를 가리지 않는다.
  - `read_recent_files(dir) -> LoadedRecent { files, writable }`
    - 파일이 없으면 빈 목록이고 고쳐 써도 된다.
    - 더 높은 버전, 모르는 칸, 깨진 파일, 읽지 못한 파일은 빈 목록이고 고쳐 쓰지 않는다(작업 공간 호환 규칙과 같다).
  - `write_recent_files(dir, &files)`: 임시 파일에 쓰고 이름을 바꾼다(작업 공간의 `replace_file`을 `pub(crate)`로 함께 쓴다). 유니코드가 아닌 경로는 넣지 않는다.
- **app 작업 공간**(`sql_workspace.rs`)
  - 되살리기 일(`dadb-io`)에서 작업 공간과 함께 최근 목록을 읽는다(`RestoreResult`). 작업 공간을 잡지 못한 앱(다른 창이 쓰는 중, 읽지 못함)은 목록을 보이기만 하고 쓰지 않는다(`RecentWrites`).
  - 파일을 열거나(이미 열린 파일을 다시 열기 포함) 저장하면 맨 앞에 두고 `dadb-io`로 쓴다.
  - 열려던 파일이 없으면(`NotFound`) 목록에서 뺀다.
- **화면**(`main_view.rs`)
  - 에디터 위 줄 `열기` 옆에 `최근` 드롭다운 단추(`file-recent`)를 두었다.
    - 항목은 "파일 이름 — 폴더"이고, 고르면 연다(`MainView::open_path`).
    - 목록이 비면 단추를 꺼 두고 "최근 연 파일이 없다"를 띄운다.
  - `open_path`는 3단계 끌어다 놓기에서도 쓴다.

## 2. 계획과 달라진 점

- 이미 열린 파일을 다시 열어도(최근 메뉴, 열기 창) 목록 맨 앞으로 옮긴다. 계획의 "열거나 저장한 파일"에 넣었다.

## 3. 테스트와 확인 결과

- config `recent::tests`
  - `touch_moves_to_front_and_caps`
  - `windows_paths_ignore_case`(Windows): 같은 파일을 다시 열면 그 표기로 맨 앞에 온다
  - `read_write_round_trip`
  - `unknown_files_are_not_writable`: 더 높은 버전, 모르는 칸, 깨진 파일
- app 작업 공간 `restore_reads_recent_files`
- app 화면(`main_view/tests/file.rs`)
  - `opened_files_become_recent`: 둘을 열면 최근 것부터 화면과 파일에 남는다. 다시 열면 앞으로 온다.
  - `missing_recent_file_is_removed`: 없는 파일을 고르면 알리고 목록과 파일에서 뺀다.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test -j 4 --workspace --no-fail-fast`(Docker 켬): 통과 1,438, 실패 1, 제외 19
  - 실패한 하나는 자동완성 화면 테스트 `typing_on_while_loading_keeps_the_load`다. 5초 안에 메뉴에 `email`이 나오지 않았다.
  - 이름을 두 단계(관계, 열)로 400 ms씩 늦추는 테스트다. 전체 실행의 부하에서 한도를 넘었다. 이 단계는 자동완성 코드를 바꾸지 않았다.
  - 따로 다섯 번 돌려 모두 통과했다(1.4~1.7초). 1단계와 #65의 전체 실행에서도 통과했다. 흔들리는 테스트로 최종 보고서의 남은 일에 적는다.
  - 1단계에서 바꾼 `unknown_encoding_file_is_refused`는 이 실행에서 통과했다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 끌어다 놓기는 `MainView::open_path`를 쓴다.
- 5단계 콜드 스타트 측정은 되살리기 일에 더한 최근 목록 읽기를 포함한다.
