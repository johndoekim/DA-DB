# Task #85 1단계 보고서: 패널 접기와 상태 저장

| 항목 | 값 |
|---|---|
| 이슈 | #85 |
| 브랜치 | `task/85-panel-conveniences` |
| 마일스톤 | P2 |
| 수행계획서 | [task_85.md](../plans/task_85.md) |
| 구현계획서 | [task_85_impl.md](../plans/task_85_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `config/src/layout.rs`(새 파일): 화면 배치 파일 `layout.toml`(형식 1).
  - `UiLayout { connection_panel: PanelLayout { width: Option<u32>, fold: PanelFold } }`.
  - `read_layout`, `write_layout`. 호환 규칙은 설정 파일과 같아서, 같은 `SettingsProblem`을 쓴다.
  - 너비가 없으면 쓰지 않는다. 앱의 처음 값을 따른다.
- `app/src/main.rs`
  - 설정 폴더를 찾는 시작 스레드(`dadb-config-dir`)가 찾은 뒤 `layout.toml`도 읽는다(`StartupConfig`).
  - `DADB_CONFIG_DIR`로 폴더를 받아도 같은 스레드에서 읽는다. 스레드가 멈추면 그 자리에서 다시 찾고 읽는다.
- `app/src/panel_layout.rs`(새 파일)
  - `panel_width`: 남긴 너비를 200~640 px로 자른다. 없으면 300 px다.
  - `saved_width`: 반올림한다.
  - `save_layout`: `dadb-io`에서 쓰기 바로 전에 파일을 다시 읽고, 쓰면 안 되는 파일이면 두고 쓰지 않는다.
- `app/src/main_view.rs`
  - `Storage.layout`을 받는다.
  - 뷰가 `panel_split: Entity<ResizableState>`(GPUI Kit `with_state`)를 들고 그 `Resized` 이벤트를 구독한다. 이 이벤트는 끌기를 끝낼 때 한 번 온다. 너비가 바뀌었으면 남긴다.
  - `TogglePanel`(`Ctrl+B`, macOS `Cmd+B`)과 `set_panel_fold`: 접힘을 바꾸고 파일에 남긴다.
  - `with_connection_panel`: 접혀 있으면 연결 패널을 `visible(false)`로 숨긴다. 오른쪽 패널 안 왼쪽에 폭 32 px의 띠를 두고, 띠에 펴기 단추(`conn-panel-expand`, 아이콘 `panel-left-open`)를 단다.
- `app/src/connection_panel.rs`
  - 머리글 맨 앞에 접기 단추(`conn-panel-collapse`, 아이콘 `panel-left-close`, 툴팁 `연결 패널 접기 (Ctrl+B)`)를 둔다.
  - `PanelEvent::Collapse`, `PANEL_KEY`를 더했다.
- 테스트의 `Storage`는 앱처럼 설정 폴더의 `layout.toml`을 읽어 넘긴다.

## 2. 계획과 달라진 점

- **띠를 둔 곳**: 계획은 나누기 밖 왼쪽이었다. 처음에 그렇게 했더니, 저장한 너비로 접힌 채 시작한 뒤 펴면 450 px가 339 px가 됐다(`fold_and_width_are_saved` 실패).
  - 원인: 띠가 생기고 없어지면 나누기의 폭이 32 px 바뀐다. 그러면 GPUI Kit `ResizableState::adjust_to_container_size`가 두 패널의 너비를 비율로 다시 나눈다(450 × 1280 / (450 + 1248) = 339.2).
  - 고침: 띠를 오른쪽 패널 안에 두어 나누기의 폭이 바뀌지 않게 했다.
- **너비를 남기는 신호**: 계획의 `on_resize` 콜백(마우스를 놓을 때) 대신 `ResizableState`의 `Resized` 이벤트를 구독한다. 둘 다 끌기를 끝낼 때 한 번 오지만, 이벤트는 코드로 바꾼 너비(`resize_panel`)에도 와서 화면 테스트가 같은 길을 지난다.
- **접은 동안의 끌기**: 숨은 패널의 경계 손잡이는 오른쪽 패널 왼쪽 끝에 남는다(GPUI Kit은 손잡이를 다음 패널에 그린다). 접은 동안 끌어도 너비를 남기지 않게 했다.
- **접을 때 포커스**: 계획은 포커스가 패널 안이면 에디터로 옮기는 것이었다. 그렇게 짰는데, 변이 확인(옮기기를 뺌)을 테스트가 잡지 못했다. 그리지 않게 된 요소가 포커스를 잃으면 창의 `on_focus_lost`(#50)가 이미 에디터로 돌려주기 때문이다. 같은 일을 두 번 하지 않게 옮기기를 빼고 이 동작에 맡겼다. 테스트는 그대로 두고, `on_focus_lost`를 망가뜨리는 변이로 잡히는지 확인했다(S1-M4).
- **`SettingsProblem` 재사용**: 화면 배치 파일의 문제 종류는 설정 파일과 같아 새 형을 만들지 않았다.

## 3. 테스트와 확인 결과

```text
$ cargo test -p dadb-config layout
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 195 filtered out
$ cargo test -p dadb-app layout
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 1093 filtered out
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
58 suites, 2133 passed, 1 failed, 22 ignored
  실패: dadb-driver-postgres copy_out::copy_can_be_cancelled
        "관찰용 연결이 되어야 한다: Error { kind: Io, ... "bytes remaining on stream" }"
$ cargo test -p dadb-driver-postgres --test copy_out   (두 번)
test result: ok. 10 passed; 0 failed
test result: ok. 10 passed; 0 failed
$ cargo test -p dadb-app -p dadb-config -- --test-threads=4   (포커스 옮기기를 뺀 뒤)
test result: ok. 1098 passed; 0 failed; 7 ignored
test result: ok. 201 passed; 0 failed; 1 ignored
```

전체 테스트의 실패 하나는 PostgreSQL 컨테이너에 테스트가 직접 여는 관찰용 연결이 처음에 실패한 것이다. 이 단계는 드라이버를 고치지 않았고, 다시 두 번 돌려 모두 통과했다. 전체 테스트 뒤에 고친 곳(포커스 옮기기 빼기, `main.rs` 테스트)은 `dadb-app`뿐이라 그 크레이트와 `dadb-config`를 다시 돌렸다.

새 테스트:
- `config/src/layout.rs`: `missing_file_is_default`, `round_trip_keeps_width_and_fold`, `width_absent_is_none`, `version_only_file_is_default`, `newer_version_is_kept`, `unknown_field_is_invalid`, `bad_syntax_is_invalid`(문법, 버전 없음, 버전 0, 음수 너비)
- `app/src/panel_layout.rs`: `panel_width_clamps`, `saved_width_rounds`
- `app/src/main.rs`: `startup_config_reads_layout`
- `main_view/tests/layout.rs`
  - `default_width_without_file`, `saved_width_is_used_at_start`, `saved_width_is_clamped`
  - `ctrl_b_collapses_and_expands`(접으면 패널이 없고 띠가 있다. 펴면 이전 너비)
  - `header_and_rail_buttons`
  - `collapse_moves_focus_to_editor`(연결 행을 고른 뒤 접으면 에디터에 포커스. 다시 `Ctrl+B`가 먹는다)
  - `fold_and_width_are_saved`(끌기 끝 → 파일의 너비, 접기 → `collapsed = true`, 다시 열면 접힌 채 시작하고 펴면 남긴 너비)
  - `newer_layout_file_is_not_overwritten`(형식 2 파일은 접고 끌어도 글이 그대로)

**변이 확인**(하나씩 망가뜨리고 해당 테스트를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| S1-M1 | 남긴 너비를 범위로 자르지 않음 | `panel_width_clamps` |
| S1-M2 | 쓰면 안 되는 파일에도 씀 | `newer_layout_file_is_not_overwritten` |
| S1-M3 | 접고 펼 때 저장하지 않음 | `fold_and_width_are_saved` |
| S1-M4 | 포커스를 잃어도 에디터로 돌려주지 않음(`on_focus_lost`) | `collapse_moves_focus_to_editor` |
| S1-M5 | 시작 스레드가 화면 배치 파일을 읽지 않음 | `startup_config_reads_layout` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 패널 머리글 맨 앞에 접기 단추가 생겼다. 4단계의 찾기 칸은 머리글 아래에 둔다.
- `Ctrl+B`는 창 전체 문맥이다. 4단계의 찾기 칸(입력란)에 포커스가 있어도 GPUI Kit 입력란이 `ctrl-b`를 쓰지 않아 접기가 된다.
