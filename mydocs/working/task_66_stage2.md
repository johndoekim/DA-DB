# Task #66 2단계 보고서: 값 패널

| 항목 | 값 |
|---|---|
| 이슈 | #66 |
| 브랜치 | `task/66-value-panel` |
| 마일스톤 | P2 |
| 수행계획서 | [task_66.md](../plans/task_66.md) |
| 구현계획서 | [task_66_impl.md](../plans/task_66_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/app/src/value_panel.rs`(새 파일)
  - `ValuePanelState`(`Global`): 열린 탭(`PanelTab::Value`). 창 전체에 하나이고 저장하지 않는다. `toggle`은 같은 탭이면 닫고 아니면 연다.
  - `ValuePanel`: 머리글(`열 이름 · DB 타입 · 크기`), 형식 단추(`JSON 정리`·`XML 정리` / `원문`, 정리할 수 있는 값만), 몸통
    - 고른 셀이 없으면 안내 `셀을 고르면 값이 보인다`, NULL이면 `NULL`, 빈 값이면 `빈 문자열(길이 0)`·`빈 바이트열(길이 0)`
    - 값 글자는 읽기 전용 에디터(`EditorState`, 줄 번호 없음, 찾기 켬)에 넣는다. 고르기·복사·찾기만 된다.
    - 줄 바꿈은 64 KiB 이하의 글자에만 켠다. 16진 덤프와 큰 글자는 줄을 바꾸지 않고 옆으로 스크롤한다(3절 시간).
    - 한도를 넘은 값은 위에 `값이 커서 앞 1 MiB만 보인다(전체 N자)`(바이트는 `앞 64 KiB만 16진으로`)를 알린다.
  - `show(CellSource)`: 백그라운드(`background_spawn`)에서 `ValueView::of`를 만들고, 끝나면 에디터 글을 바꾼다. 작업은 하나만 들고, 새 셀을 고르면 앞 작업을 버린다(앞 셀의 늦은 결과가 남지 않는다).
  - `clear`: 안내로 돌아가고 에디터 글을 비운다(값 글자의 메모리를 놓는다).
  - 고른 형식(`원문`·정리)은 다음 셀에도 이어진다.
- `crates/app/src/result_panel.rs`
  - `ResultTableDelegate::cell_key(row, col)`: 보이는 행·열 → 받은 행·결과 열. 정렬과 열 옮기기를 따른다. 결과를 바꿀 때마다 느는 `rows_generation`을 둔다.
  - 그릴 때마다 `sync_value_panel`: 패널이 열려 있으면(처음이면 만든다) 보이는 탭의 고른 셀 자리(표, 결과 번호, 받은 행, 결과 열)를 앞서 보인 자리와 견주어, 다르면 `show`나 `clear`를 부른다. 셀 고르기(마우스, 방향키), 정렬, 열 옮기기, 결과 탭 바꾸기, 새 결과가 모두 다시 그리기를 거치므로 한 곳에서 맞춘다. 같으면 자리만 견주고 끝난다(스크롤마다 불려도 값을 다시 만들지 않는다).
  - 패널이 열려 있으면 `h_resizable("result-split")`로 표와 패널(처음 360px, 240~900px)을 나눈다. 패널은 `cached`로 그려 표를 스크롤해도 패널을 다시 그리지 않는다. 닫혀 있으면 표만 그린다(#66 전과 같은 요소).
  - 새로 실행하거나 연결을 바꾸면 표의 선택을 지운다. 값 패널도 안내로 돌아간다.
- `crates/app/src/main_view.rs`: `ToggleValuePanel`(F7, `MainView` 문맥) 동작
- `crates/app/src/fake_driver.rs`: `fake big`(한도를 넘는 한 줄 글자, 한도 안의 한 줄 JSON, 한도를 넘는 바이트열, 짧은 글자 1행). 묶음 하나로 끝나는 결과를 `OneChunkStream`으로 묶었다(`fake tricky`도 이것을 쓴다).
- 화면 테스트 `crates/app/src/main_view/tests/value_panel.rs`(새 파일)

## 2. 계획과 달라진 점

- **작업 번호 대신 작업을 버린다.** 계획은 작업 번호를 올리고 번호가 같을 때만 넣는 것이었다. 작업(`Task`)을 하나만 들고 새 셀을 고를 때 바꾸면 앞 작업이 버려져 멈추므로 번호가 필요 없다. `stale_value_is_dropped`가 앞 작업을 뒤 작업보다 늦게 끝내 확인한다.
- **선택 구독 대신 그릴 때 맞춘다.** 계획은 표 이벤트(`SelectCell`·`SelectRow`)를 구독하는 것이었다. 정렬이 끝나거나 열을 옮기면 같은 자리의 값이 바뀌는데 이벤트가 없어, 그릴 때 셀 자리를 견주는 쪽이 빠짐이 없다.
- **행·열을 고르면(머리를 눌러) 값 탭은 안내를 보인다.** 값 탭은 셀 하나를 보인다. 행을 보이는 일은 3단계 `행` 탭이 한다.
- **에디터 글은 창에서 바꾼다.** 에디터는 창이 있어야 글을 바꾸는데, 실행을 시작할 때처럼 창이 없는 곳에서 비우는 일이 있다. 패널이 창 핸들을 들고, 지금 일이 끝난 뒤 그 창에서 글을 바꾼다.
- **새로 실행하면 표의 선택도 지운다.** 계획은 패널만 비우는 것이었다. 선택이 남으면 새 결과의 같은 자리가 선택된 채로 보여 패널(안내)과 어긋난다.
- **큰 글자는 줄을 바꾸지 않는다.** 계획은 늘 줄 바꿈이었다. 줄을 바꾸면 에디터가 글을 넣을 때 글 전체의 줄 나눔을 셈해, 1 MiB 값을 여는 데 200 ms 넘게 멈췄다(3절). 한도(1 MiB, 64 KiB)는 그대로 두고 64 KiB를 넘는 글자와 16진 덤프만 줄 바꿈을 끈다. 줄을 끄는 순서도 정했다(끌 때는 글을 넣기 전, 켤 때는 넣은 뒤. 큰 글을 줄 바꿈한 채로 넣지 않는다).
- **테스트를 늘렸다.** 이미 고른 셀이 패널을 열 때 보이는지(`opening_panel_shows_already_selected_cell`), 머리글·알림 문구·줄 바꿈 기준 단위 테스트 3개
- **TDD 순서**: 테스트와 구현을 함께 썼다. 대신 구현을 일부러 망가뜨려 테스트가 잡는지 확인했다(3절).

## 3. 테스트와 확인 결과

`cargo test -p dadb-app value_panel`:

```
test value_panel::tests::header_has_name_type_and_size ... ok
test value_panel::tests::only_small_text_wraps ... ok
test value_panel::tests::truncated_notice_tells_limit_and_size ... ok
test main_view::tests::value_panel::f7_opens_and_closes_value_panel ... ok
test main_view::tests::value_panel::selected_cell_shows_full_value ... ok
test main_view::tests::value_panel::opening_panel_shows_already_selected_cell ... ok
test main_view::tests::value_panel::json_cell_is_pretty_and_raw_on_request ... ok
test main_view::tests::value_panel::null_and_empty_are_told_apart ... ok
test main_view::tests::value_panel::bytes_cell_shows_hex ... ok
test main_view::tests::value_panel::large_value_is_cut_and_told ... ok
test main_view::tests::value_panel::sorted_table_shows_visible_cell ... ok
test main_view::tests::value_panel::new_run_clears_value_panel ... ok
test main_view::tests::value_panel::stale_value_is_dropped ... ok
test main_view::tests::value_panel::typing_in_value_panel_changes_nothing ... ok
test main_view::tests::value_panel::big_value_open_time ... ignored, 측정용: 큰 값 열기 시간(release로 돌린다)
test result: ok. 14 passed; 0 failed; 1 ignored; 0 measured; 732 filtered out
```

처음 돌렸을 때 실패 2개는 테스트 쪽 문제였다: 패널 요소를 테스트가 찾도록 등록하지 않았고(`.test_support()`를 붙임), 메모 길이 확인이 가짜 값보다 컸다(표 셀 한도 200자를 넘는지로 고침).

일부러 망가뜨려 본 것(확인한 뒤 되돌렸다):

| 망가뜨린 것 | 실패한 테스트 |
|---|---|
| 값 작업을 들지 않고 떼어 둠(`detach`, 앞 작업이 계속 돎) | `stale_value_is_dropped` |
| 에디터를 읽기 전용으로 그리지 않음 | `typing_in_value_panel_changes_nothing` |
| 보이는 행 번호를 받은 행 번호로 그대로 씀 | `sorted_table_shows_visible_cell` |

큰 값 열기 시간: `cargo test -p dadb-app --release -- --ignored big_value_open_time --nocapture`. 다른 셀을 골라 둔 뒤 셀을 골라 패널이 값을 보이고 다음 프레임을 그릴 때까지를 5번 쟀다(가운데값 / 가장 긴 값). 헤드리스라 글자 모양 만들기(DirectWrite)와 그리기(GPU)는 빠진다. 짧은 글자도 창 전체를 세 번 그려 16 ms쯤 든다.

| 값 | 줄 바꿈 늘 켬 | 64 KiB 넘으면·16진이면 끔(고친 뒤) |
|---|---|---|
| 한 줄 글자 1 MiB | 214 / 220 ms | 38 / 40 ms |
| 한 줄 JSON 1 MiB(정리하면 약 2 MB, 여러 줄) | 229 / 262 ms | 67 / 70 ms |
| 바이트 64 KiB(16진 약 320 KB) | 75 / 76 ms | 17 / 20 ms |
| 짧은 글자 | 20 / 28 ms | 16 / 18 ms |

나눠 재 보니(줄 바꿈 켬) 에디터에 글을 넣는 `set_value`가 1 MiB 한 줄 37 ms, 정리한 JSON 190~300 ms, 16진 61~71 ms였고, 줄 바꿈을 끄면 각각 2 ms, 41 ms, 2 ms였다. 고친 뒤에도 정리한 1 MiB JSON은 짧은 값보다 약 50 ms 더 든다. 값을 열 때 한 번 드는 시간이고 스크롤에는 들지 않아 한도를 그대로 둔다. 실제 앱(글자 모양 만들기 포함)에서 큰 값을 여는 모습은 4단계에서 자식 세션으로 확인한다.

전체 확인:

```
cargo fmt --all                                         → 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings   → 처음 2건(ResultPanel::render 106줄, format! 덧붙이기)
                                                          → 표 자리 그리기를 render_results로 떼고 write!로 고친 뒤 경고 없음
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 경고 없음
cargo test --workspace                                  → 바이너리 50개, 1490 통과, 0 실패, 20 무시(측정용) — 린트 고치기 전
cargo test -p dadb-app                                  → 740 통과, 0 실패, 7 무시 — 린트 고친 뒤
cargo test -p dadb-app --features frame-probe           → 765 통과, 0 실패, 7 무시
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 `행` 탭은 `PanelTab::Record`를 더하고, `sync_value_panel`이 고른 셀(또는 행)의 받은 행 번호로 레코드를 보인다.
- 4단계 스크롤 측정은 패널을 연 채로도 잰다(패널을 `cached`로 그려 표 스크롤 비용이 늘지 않아야 한다).
- 4단계에서 실제 앱으로 큰 값(1 MiB 한 줄 글자, 1 MiB JSON)을 열어 멈춤이 헤드리스 측정과 크게 다르지 않은지 본다. 줄을 바꾸지 않은 1 MiB 한 줄을 DirectWrite가 한 번에 모양 짓는다면 한도를 낮춘다.
