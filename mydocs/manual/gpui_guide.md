---
kind: guide
status: active
canonical: mydocs/manual/gpui_guide.md
last_verified: 2026-12-12
---

# GPUI 작업 시 주의

GPUI나 GPUI Kit 코드를 작성하거나 고치기 전에 읽는다.

- **이름**: gpui-component는 GPUI Kit으로 이름이 바뀌었다(저장소 `longbridge/gpui-kit`). 앱은 `gpui-kit` 크레이트 하나만 의존한다. 이 크레이트가 GPUI(`gpui-pre`), GPUI Component, 기본 에셋을 함께 가져오므로 코드에서는 `gpui_kit::...`로 쓴다.
- **의존성 고정**: crates.io의 정확한 버전으로 고정하고(`gpui-kit = { version = "=0.10.0", ... }`) `Cargo.lock`을 커밋한다. `gpui-kit`이 짝이 맞는 GPUI 스냅샷(`gpui-pre`)을 정확한 버전으로 함께 가져온다.
  - 버전 올리기는 별도 커밋으로 분리해 깨진 곳만 고친다.
  - 막히는 버그가 릴리스되지 않은 main에만 고쳐져 있으면 그때 git `rev` 고정으로 바꾼다.
  - 헤드리스 UI 테스트용 `test-support` 기능은 `[dev-dependencies]`에서만 켠다.
  - 이렇게 정한 이유는 [Task #6 수행계획서 3.1절](../plans/task_6.md#31-의존성-고정-cratesio-정확한-버전)에 있다.
- **문서가 부족하다**: API를 추측해서 쓰지 말 것. 다음을 먼저 확인한다.
  - 받아 둔 크레이트 소스: `~/.cargo/registry/src/*/gpui-component-<버전>/src`. `gpui-kit-<버전>/tests/integration`의 UI 테스트는 실제 사용 예로 읽을 수 있다.
  - GPUI Kit 저장소의 `story` 크레이트(전체 컴포넌트 갤러리)와 `examples/`(기능별 예제 크레이트, 예: 코드 에디터는 `example-editor`)
  - Zed 소스
- **대용량 표는 `DataTable`을 쓴다**: 2026년 2월에 `Table`이 `DataTable`로 이름이 바뀌고, `Table`은 단순 표 요소가 됐다.
  - 빠르게 스크롤하면 매 프레임 보이는 셀을 모두 새로 그린다. 셀 비용을 줄이는 방법은 [Task #7 4단계 보고서](../working/task_7_stage4.md)에서 쟀다.
    - 셀 문자열은 열에 보일 만큼만 만든다.
    - `render_td`에서 셀마다 요소를 감싸지 않는다. 말줄임 같은 글자 스타일은 `render_tr`의 행에 한 번 주면 셀이 물려받는다.
    - Windows에서는 표에 한글과 영문이 모두 있는 글꼴(맑은 고딕)을 지정했다. 한글과 영문을 한 글꼴로 맞춰 보이게 하려는 것이다. 성능 효과는 1회 시험에서만 보였고 5회 측정으로는 확인되지 않았다([문제 기록](../troubleshootings/datatable_large_window_scroll.md)).
  - 프레임 작업 시간을 볼 때는 단계별 시간(layout, prepaint, paint)의 분포도 본다. 큰 창에서 넘은 프레임은 셀 비용이 아니라 간헐적인 7~10ms 정지였다(같은 문제 기록).
- **tokio 연동**: GPUI는 자체 executor를 쓴다. `tokio-postgres`처럼 tokio 기반인 드라이버는 별도 tokio 런타임에서 돌리고 결과를 채널로 GPUI 쪽에 넘긴다(#9, `crates/app/src/runtime.rs`, `session.rs`).
  - 런타임은 첫 연결 때 만든다. `runtime::spawn`이 돌려주는 `DbTask`는 GPUI 작업에서 기다릴 수 있고, 버리면 tokio 작업도 중단한다. `tokio::sync` 채널은 런타임에 묶이지 않아 GPUI 쪽에서 기다릴 수 있다.
  - 화면을 바꾸는 이벤트 처리는 `cx.spawn_in(window, ...)`과 `update_in`으로 받아 창이 필요한 일(에디터 커서 옮기기)도 한다.
  - **헤드리스 테스트**: `run_until_parked`는 tokio 스레드에서 끝나는 일을 기다리지 않는다. GPUI Kit의 `wait_for`는 테스트 시계로 기다려 마찬가지다. `cx.executor().allow_parking()`을 켜고, 조건이 맞을 때까지 `run_until_parked`와 짧은 실제 대기를 되풀이한다(`main_view.rs` 테스트의 `settle`).
  - **헤드리스 테스트에서 "아직 끝나지 않음"은 시간으로 만들지 않는다**(#102): 반대로 `run_until_parked`는 할 일이 남은 동안 계속 돈다. 바쁜 CI에서는 처리하는 사이에 tokio 쪽 답이 와 있어 멈추지 않고, 묶음마다 늦게 오는 결과(`fake slow rows`, 약 25초)도 한 번의 호출 안에서 끝까지 받는다. 내보내기나 결과가 끝나지 않은 동안을 확인하려면 테스트가 풀어 줄 때까지 붙잡는 결과(`fake held rows`)를 쓴다. 붙잡은 묶음을 취소로 끝내려면 `FakeState.stop_streams_on_cancel`을 켠다. GPUI 백그라운드 실행기(`cx.background_spawn`, 내보내기의 쓰는 작업)는 테스트에서 같은 스레드의 `run_until_parked` 안에서 돌므로 기다릴 필요가 없다.
- **입력란을 쓸 수 없게 할 때는 요소에 넘긴다**: `Input` 요소는 그릴 때마다 요소의 `disabled` 값(기본 `false`)을 상태에 덮어쓴다(`gpui-component` `input/input.rs`의 `state.set_disabled(self.disabled, cx)`). 상태의 `set_disabled`만 부르면 다음 그리기에서 풀린다. `Input::new(&state).disabled(...)`로 넘긴다(#19에서 찾았다. #18의 비밀번호 입력란이 이 때문에 막히지 않았다).
- **헤드리스 테스트에서 요소 찾기**: `find(id)`는 `Input`, `Button`, `Label` 같은 컴포넌트만 찾는다. 일반 `div`의 id는 경로에만 남는다. 화면 문구를 확인하려면 `Label`로 그리고 `find(id).value()`로 읽는다. 입력란은 `aria_label`로 이름을 붙이면 UI Automation(`scripts/check_ime.ps1`)에서도 찾을 수 있다.
  - 일반 `div`도 `.test_support()`를 달면 그 id로 찾힌다. 칸이 그려졌는지(있고 없음)를 시험하려면 달아야 한다. 달지 않으면 "없다"는 확인이 늘 참이라 아무것도 확인하지 못한다(#27, 연결 대화상자의 입력란 줄).
  - 테스트 찾기(`try_find`, `exists`)도 같다. 접근성 노드가 있는 요소(단추, `Label`, 입력란)만 찾는다. 줄이 열렸는지는 그 안의 단추로 본다(#67 거르기 줄).
  - 입력란의 `disabled`는 테스트 요소(`ElementSnapshot::disabled()`)에 나오지 않는다(`None`). 쓸 수 없는 입력란은 글자를 받지 않고 Enter 이벤트(`InputEvent::PressEnter`)도 내지 않으므로, 글자가 들어가지 않는지로 확인한다(#67).
  - 메뉴 항목 이름은 `window.within("popup-menu").find_all_by_role(gpui_kit::Role::MenuItem)`의 `label()`로 읽는다. `within("popup-menu").click(번호)`의 번호는 구분선도 센다(#67).
  - `Select`의 펼친 목록 항목은 헤드리스 테스트의 id로도, UI Automation의 이름으로도 찾을 수 없다. 테스트는 선택 상자에 `set_selected_index`를 부르고 `SelectEvent::Confirm(Some(값))`을 `emit`해, 화면이 받는 구독을 그대로 지나게 한다(`ConnectionForm::set_driver`). 실제 앱에서는 선택 상자를 눌러 연 뒤 키보드(아래, Enter)로 고른다.
- **찾기가 되는 `Select`는 고른 값으로 읽는다**(#67): `SelectState`의 `selected_index`는 목록 상태의 번호라 찾기로 줄어든 목록을 따라갈 수 있다. 항목은 값 타입을 가진 `SelectItem`(`type Value`, `title()`, `value()`)으로 만들고 `selected_value()`·`set_selected_value(&값, window, cx)`를 쓴다(`result_filter.rs`의 `ColumnItem`, 이름이 같은 열을 결과 열 번호로 가린다).
- **입력란의 Ctrl+F는 찾기다**(#67): GPUI Kit 입력란은 `Input` 문맥에 `ctrl-f`(찾기)를 묶는다. 바깥 뷰에 같은 키를 묶어도 입력란에 포커스가 있으면 입력란이 받는다. 결과 패널의 Ctrl+F(거르기)는 포커스가 패널 안에 있을 때만 듣는다. 화면 테스트는 표에 먼저 포커스를 준다.
- **표 열을 바꾸면 `TableState::refresh`**: delegate의 열 정보를 바꾼 뒤 `refresh`를 부르지 않으면 표가 열 정의(머리글, 너비)를 다시 만들지 않아 셀이 그려지지 않는다.
- **`DataTable`의 정렬·열 옮기기·셀 선택**(#23, `result_panel.rs`)
  - 정렬 아이콘은 내림차순 → 오름차순 → 원래 순서로 돈다. delegate의 `perform_sort`가 불린다. 오래 걸리는 정렬은 백그라운드 실행기에서 하고 번호로 늦은 결과를 버린다.
  - 열을 끌어 옮기면 GPUI Kit이 머리글을 옮기고 `move_column`을 부른다. 셀은 delegate가 들고 있는 열 순서로 그려야 한다.
  - `col_width(ix)`는 경계선을 끄는 동안의 너비를 준다. `ColumnWidthsChanged` 이벤트는 마우스를 놓을 때만 온다. 끄는 동안 셀 글자 수를 맞추려면 표를 `observe`하고 `col_width`를 읽는다.
  - `cell_selectable(true)`를 켜면 셀 우클릭에 delegate의 `context_menu`가 불리지 않고 `TableEvent::RightClickedCell`만 온다. 그 셀을 고르고 `PopupMenu`를 직접 띄운다(`deferred(anchored())`, 위치는 그때의 `window.mouse_position()`).
  - 셀 라벨(`cell_label`)은 보조 기술이 붙어 있을 때만 불린다. 표 이름은 `DataTable::accessibility_label`.
  - 헤드리스 테스트의 셀 id는 `table-cell-{행}:{열}`(고정 열은 `table-cell:{행}:{열}`)이고, 정렬 아이콘은 `("icon-sort", 열)`, 머리글은 `("col-header", 열)`이다.
  - 표는 셀 하나만 고른다(`TableSelection::Cell`). 범위 선택은 delegate가 붙잡은 셀을 들고 `TableEvent::SelectCell`을 받을 때 `window.modifiers().shift`를 본다(#82). 셀 선택 모드의 End·Home은 그 행의 끝·처음 열로 간다(`SelectLast`·`SelectFirst`).
  - **헤드리스 테스트의 Shift+클릭**(#82): GPUI Kit의 `click_with_modifiers`는 같은 호출 안에서 수정 키를 되돌린다. 표의 `SelectCell`은 효과를 처리할 때(가장 바깥 `update_window`가 끝날 때) 오므로, 그때는 Shift가 풀려 있다. 실제 앱처럼 `ModifiersChangedEvent { modifiers, capslock: window.capslock() }.to_platform_input()`을 따로 보내 Shift를 누르고, 클릭하고, `run_until_parked` 뒤 따로 뗀다(`main_view/tests/range.rs`의 `hold_shift`).
- **단축키 글자에 `secondary-`를 쓰지 않는다**(#23): `KeyBinding::new`는 `secondary-enter`를 거절한다. `secondary`는 키맵 파일을 읽을 때만 OS에 맞게 풀린다. 코드에서 묶을 때는 macOS `cmd-`, 그 밖 `ctrl-`로 나눈다.
- **헤드리스 테스트에서 `TabBar`는 찾을 수 없다**(#23): 탭 줄 자체는 등록되지 않는다. 그 안의 탭(번호 id)의 경로에 탭 줄 id가 있는지로 본다. 탭은 `window.within("탭 줄 id").click(번호)`로 누른다. 메뉴 항목도 `within("popup-menu").click(번호)`다.
- **저장 창은 `cx.prompt_for_new_path(폴더, Some(기본 이름))`**(#23): 헤드리스 테스트는 `simulate_new_path_selection`으로 경로를 고른다(받은 인자는 폴더).
- **가변 높이 가상 목록은 GPUI `list`와 `ListState`**(#24, `connection_panel.rs`)
  - 보이는 행만 그린다. 행 높이가 달라도 된다(연결 행 두 줄, 트리 행 한 줄). 모든 행 높이가 같으면 `uniform_list`가 더 단순하다.
  - `ListState::reset`은 스크롤을 맨 위로 돌린다. 행이 바뀌면 바뀐 구간만 `splice(옛 범위, 새 개수)`로 알린다(`panel_rows::changed_span`).
  - **재지 않은 행은 높이 0으로 친다.** 휠과 스크롤 막대가 잰 곳까지만 움직여, 1만 행에서 스크롤 막대 손잡이가 크고 끝까지 끌 수 없었다. `splice` 뒤에 `list.clone().with_uniform_item_height(높이)`로 재지 않은 행에 힌트를 넣는다(같은 상태를 바꾼다). 스크롤 자리는 그대로다.
  - 행 그리기 콜백은 `cx: &mut App`를 받는다. 뷰는 `entity.read(cx).render_row(ix, &entity, window, cx)`처럼 읽어 그리고, 누르기는 `window.listener_for(&entity, …)`로 받는다.
  - `ListState`는 스크롤 막대 손잡이를 구현한다. `.vertical_scrollbar(&list_state)`(`ScrollableElement`)
- **GPUI Kit `Tree`의 제약**(#24에서 쓰지 않은 까닭): 자식이 있어야 펼칠 수 있는 노드가 되고(지연 로딩에는 가짜 자식이 필요), `set_items`는 선택을 풀며, 펼치고 접을 때마다 펼친 트리 전체를 다시 만들고 복제한다. `uniform_list`라 모든 행 높이가 같아야 한다.
- **패널 너비 조절은 `h_resizable(id)`와 `resizable_panel().size(처음).size_range(최소..최대)`**(#24). 너비는 저장하지 않으면 다시 켤 때 처음 값이다.
- **오른쪽 클릭 메뉴는 `ContextMenuExt::context_menu`**(#24). 요소를 감싸므로 `test_support`를 단 행을 바깥 `div`로 감싸 그 `div`에 단다. 항목은 `PopupMenuItem::new(글자).on_click(…)`(동작 없이 닫힌다). 화면 테스트는 안쪽 행을 `right_click`하고 `within("popup-menu").click(번호)`로 누른다.
- **화면 테스트의 누르기는 요소 가운데 위치로 보낸다.** 긴 글자가 줄을 바꾸지 않고 패널 밖으로 넘치면 그 가운데가 패널 밖이라 누르기가 빗나간다(#24에서 실패 행이 이랬다). 화면에서도 글자가 잘리므로, 긴 문구 `Label`에는 `flex_1().min_w_0()`를 주어 줄을 바꾸게 한다.
- **에디터에 코드로 글을 넣을 때는 `EditorState::insert`(커서 자리)·`replace`(선택 영역)**(#24, `SqlEditor::insert_text`). 한 번의 되돌리기로 되돌아간다. 한글 조합 중이면 먼저 `unmark_text`로 확정한다. 확정하지 않으면 조합 중인 글자가 넣는 글로 바뀌어 사라진다. 커서를 옮겨 넣을 때는 `set_selected_range(at..at)` 뒤 `insert`.
- **에디터 자동완성은 GPUI Kit `CompletionProvider`**(#25, `completion.rs`, `sql_editor.rs`)
  - 다는 법: `state.lsp_mut().completion_provider = Some(Rc::new(…))`. 일치 칠하기는 `lsp_mut().set_completion_highlighter`, 메뉴 너비는 `lsp_mut().completion_menu.max_width`다.
  - **메뉴는 받은 후보를 거르지 않는다.** 공급자가 친 글자로 걸러 돌려준다. 글자를 칠 때마다 다시 부른다.
  - **넣을 범위는 `text_edit`로 준다.** `insert_text`만 주면 친 단어를 바꾸지 않고 뒤에 덧붙인다. GPUI Kit이 넘기는 범위는 메뉴를 처음 띄운 자리에 묶여 있다. `Position.character`는 글자 수다(`RopeExt::offset_to_position`).
  - 열린 메뉴를 다시 채울 때는 `EditorState::present_completion_items`를 쓴다. 선택이 첫 행으로 돌아간다. 메뉴 상태는 `completion_menu_state()`로 읽는다(문서에서 숨겼지만 공개).
  - **메뉴는 Enter·Esc·↑↓만 받는다.** Tab으로 넣으려면 `tab`을 같은 키 문맥(`Input && mode == editor`)에 더 늦게 묶고, 동작에서 `route_overlay_action(Enter)`를 부른다. 메뉴가 닫혀 있으면 `cx.propagate()`로 넘기면 GPUI가 다음 바인딩(GPUI Kit의 들여쓰기)을 부른다. 메뉴가 받으면 메뉴가 이미 `cx.propagate()`를 불러 두었으므로 `cx.stop_propagation()`으로 멈춘다. 멈추지 않으면 넣은 뒤 들여쓰기까지 된다.
  - Ctrl+Enter(`Enter { secondary: true }`)는 메뉴가 받지 않고 넘긴다. 실행할 때 메뉴는 직접 닫는다(`dismiss_completion_overlay`).
  - **한글 조합 중에도 메뉴가 닫히지 않는다.** 에디터 상태를 `observe_in`해서 조합(`marked_text_range`)이 시작되면 닫는다. 새로 여는 요청은 GPUI Kit이 조합 중에 막는다.
  - `lsp-types`는 `Position` 말고는 다시 내보내지 않아 앱이 같은 버전(`=0.97.0`)을 직접 의존한다.
  - **헤드리스 테스트에서 Enter·Tab은 `window.press`로 누른다.** `simulate_keystrokes`는 동작을 처리한 뒤에도 흉내 낸 IME 글자(`\n`, `\t`)를 다시 넣는다. 메뉴가 Enter를 받아 넣은 뒤 줄바꿈이 하나 더 생긴다. 실제 Windows에서는 생기지 않는다(`check_ime.ps1` C10, #25).
- **에디터 글을 통째로 바꿀 때는 `EditorState::set_value`**(#50, `SqlEditor::restore`). 되돌리기 기록을 비우고 `InputEvent::Change`를 보내지 않는다. 그래서 되살리거나 연 글이 Ctrl+Z로 사라지지 않고, 사용자가 고친 것(`Change`)과 코드로 넣은 것이 갈린다. 커서는 그 뒤 `set_selected_range(at..at)`로 둔다(바이트, 글자 경계여야 한다).
- **에디터를 잠글 때도 요소에 넘긴다**(#50): 입력란과 같이 `Editor::new(&state).disabled(...)`로 넘긴다. 앱은 되살리기가 끝날 때까지 에디터를 잠근다.
- **열기 창은 `cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None })`**(#50). 시작 폴더를 줄 수 없다. 헤드리스 테스트는 `did_prompt_for_paths`로 떴는지 보고 `simulate_path_prompt_response(|_| Some(vec![경로]))`로 고른다.
- **창 제목은 `window.set_window_title`**(#50). 매 프레임 부르지 않고 바뀔 때만 부른다(앱은 작업 공간을 `observe_in`하고 이전 제목과 비교한다). 헤드리스 테스트는 `VisualTestContext::window_title()`로 읽는다.
- **창 전체 단축키는 맨 바깥 `div`의 `key_context`**(#50, `MainView`). 포커스가 에디터·결과 표·연결 패널 어디에 있어도 그 경로에 있어 듣는다. GPUI Kit 대화상자는 `Root`가 창 위 층에 그려 이 문맥 밖이므로, 대화상자 안에서는 듣지 않는다. **포커스가 아무 데도 없으면 키는 루트로만 가서 듣지 않는다.** 포커스가 있던 요소가 그려지지 않게 되면(예: 포커스가 있던 결과 탭이 다시 실행으로 바뀜) 그렇게 된다. `cx.on_focus_lost(window, …)`로 에디터에 포커스를 돌려준다(#50 최종 검토).
- **앱 종료 훅에서는 `cx.spawn` 작업을 기다리지 않는다**(#50 최종 검토). `cx.on_app_quit`가 돌려준 future는 GPUI가 메인 스레드를 세워 둔 채 최대 200 ms poll한다. 그동안 메인 스레드 작업(`cx.spawn`, `spawn_in`)은 돌지 않아, 그것을 기다리면 끝나지 않고 앱이 끝날 때마다 200 ms를 다 쓴다. 다른 스레드가 끝내는 future(tokio oneshot, `IoWorker::run`, `SessionHandle::cancel_and_wait`)만 기다린다. 헤드리스 테스트는 기다리는 동안에도 메인 스레드 작업을 돌려 이 문제를 잡지 못한다. 테스트는 future를 실행기 없이 직접 poll해서 끝나는지 본다(`flush_finishes_without_running_gpui_tasks`).
- **헤드리스 테스트에서 엔티티는 효과를 처리할 때 정리된다**(#50). 창을 닫고 `Entity`를 놓아도 `run_until_parked`만으로는 정리되지 않아, 그 엔티티가 든 것(파일 잠금 등)이 남는다. `cx.update(|_| {})`로 효과를 처리한다.
- **테마는 OS의 밝게·어둡게를 따른다**(#60, `theme.rs`, `MainView::start_theme`)
  - GPUI Kit `init`은 늘 밝게로 시작한다. 앱은 `MainView::new` 처음(첫 프레임 전)에 `Theme::change(창의 모양)`을 부르고, `cx.observe_window_appearance(window, …)`로 OS 바뀜을 따른다. `window.appearance()`는 GPUI가 창을 만들 때 OS에서 읽어 둔 값이라 다시 읽는 비용이 없다. `cx.window_appearance()`는 Windows에서 WinRT를 한 번 더 부른다.
  - `Theme::change`가 모든 창을 다시 그린다. 창 바탕색·기본 글자색(`gpui-component` 루트), 에디터 문법 강조(그릴 때 `highlight_theme`를 읽는다)가 함께 바뀐다. **앱 코드는 색을 들고 있지 않고 그릴 때마다 `cx.theme()`에서 읽는다.** 직접 쓴 색(`rgb(…)`)도 두지 않는다. 그래야 테마를 바꿔도 남는 색이 없다.
  - **`danger` 바탕 위 글자에 `danger_foreground`를 그대로 쓰지 않는다.** 기본 어두운 테마는 red-400 바탕에 red-600 글자라 대비가 약 1.75:1이다. 칠한 바탕 위 글자는 `theme::danger_text`(대비 4.5:1 미만이면 바탕색·글자색 가운데 대비가 큰 쪽)를 쓴다.
  - 헤드리스 테스트는 OS 모양 바뀜을 흉내 낼 수 없다(`TestWindow::simulate_appearance_change`에 닿는 공개 API가 없다). 구독이 부르는 메서드(`follow_appearance`)를 직접 부른다. 테스트 창의 모양은 밝게다.
  - **GPUI `open_window`는 루트 뷰를 만든 뒤 모양 관찰자를 한 번 부른다**(`window.defer`로 `appearance_changed`). 첫 그리기 뒤라서, 창을 연 뒤의 테마만 보는 테스트는 `new`에서 테마를 정했는지(첫 프레임이 맞는 테마인지) 가리지 못한다. 그래서 테스트는 `MainView::new`가 끝난 바로 그때의 테마를 본다(`theme_when_built`). 모드가 같으면 `Theme::change`를 부르지 않는다(모드가 같아도 테마를 다시 적용하고 모든 창을 다시 그린다).
  - 화면 확인은 `DADB_PROBE_THEME`(`light`, `dark`)으로 테마를 고정해 띄운다(`capture_app.ps1 -Theme`). 자식 세션은 같은 사용자의 OS 설정을 함께 써서, OS 설정을 바꾸면 원래 세션 화면도 바뀐다.
- **에디터 탭 줄은 `TabBar`와 `Tab`**(#61, `MainView::render_tab_bar`)
  - `TabBar::on_click`을 주면 탭(`Tab`)의 `on_click`은 무시된다. 탭 고르기는 `TabBar::on_click(|index, …|)`로 받는다. 탭의 id는 `TabBar`가 붙이는 번호다.
  - `TabBar`에는 끌어 옮기기가 없다. `Tab`은 `StatefulInteractiveElement`라 `on_drag(값, |값, _, _, cx| cx.new(|_| 미리보기))`와 `on_drop(cx.listener(|view, 값: &T, …|))`를 붙인다. 미리보기 뷰는 `Render`를 구현한다(`DraggedTab`). 헤드리스 테스트는 `window.within("editor-tabs").drag_to(0usize, 2usize, cx)`로 끈다.
  - 탭 안 닫기 단추(`Tab::suffix(Button…)`)의 `on_click`에서는 `cx.stop_propagation()`을 부른다. 부르지 않으면 탭 누르기(고르기)까지 간다.
- **묻는 창이 떠 있는지는 `window.has_active_dialog(cx)`**(#61, `WindowExt`). 창 닫기를 두 번 누르면 확인 창이 쌓이던 것을 이것으로 막는다. GPUI Kit 확인 창의 단추는 창을 닫은 뒤 콜백을 부르므로, 차례로 묻는 창(앞 창의 [저장] 뒤 다음 창)은 막히지 않는다.
- **읽기 전용 에디터와 캐시한 뷰**(#66, `value_panel.rs`)
  - 값을 보이기만 할 때는 `Editor::new(&state).readonly(true)`. 고르기·복사·찾기(`searchable(true)`)는 되고 글을 바꾸는 키는 먹지 않는다.
  - `EditorState::set_value`와 `set_soft_wrap`은 창(`&mut Window`)이 필요하다. 백그라운드 작업 결과로 채울 때는 뷰를 만들 때 `window.window_handle()`을 들어 두고 `cx.spawn` 안에서 `cx.update_window(창, |_, window, cx| …)`로 부른다.
  - **줄 바꿈(soft wrap)을 켠 에디터에 긴 줄을 넣으면 느리다.** 1 MiB 한 줄 글자를 여는 데 켜면 214 ms, 끄면 38 ms였다(release, 화면 없는 테스트). 긴 글자에서는 끈다. 켜고 끌 때는 큰 글자에 줄 바꿈을 걸지 않게, 끌 때는 `set_value` 앞에서, 켤 때는 뒤에서 부른다.
  - `Entity::cached(스타일)`로 그린 뷰는 그 뷰가 `notify`하거나 그 뷰가 읽은 엔티티가 `notify`할 때만 다시 그린다. 둘레의 뷰(결과 표)를 스크롤해도 다시 그리지 않는다. `Global`은 따라가지 않으므로 캐시한 뷰는 `cx.observe_global::<T>(|_, cx| cx.notify())`로 스스로 관찰한다.
  - **다른 뷰를 그리는 동안 캐시한 뷰에 `notify`하면 그 알림은 프레임을 부르지 않는다.** 그리는 중의 `notify`는 다시 그릴 뷰 목록에만 들고 창을 더럽히지 않아, 다른 일로 프레임이 생길 때까지 앞 화면이 남는다(#66, 키보드로 표 선택을 옮기면 레코드 보기가 앞 행에 머물렀다). `render`에서 캐시한 뷰의 상태를 바꿔야 하면 `cx.defer(move |cx| 뷰.update(cx, …))`로 프레임을 마친 뒤에 바꾼다.
  - **`EditorState`는 마지막으로 그린 줄의 글자 모양을 다음에 그릴 때까지 들고 있다.** `set_value("")`로 비워도 에디터를 다시 그리지 않으면(패널을 닫았을 때) 메모리가 남는다. 1 MiB 한 줄이 약 48 MB(글자당 약 46바이트)였다. 보일 글이 없으면 에디터 엔티티를 버리고, 한 줄 길이도 제한한다(`VIEW_LIMITS.line_bytes`).
  - `Window::refresh()`는 다음 프레임에서 모든 캐시한 뷰를 다시 그리게 한다(`refreshing`). 다시 그릴 뷰만 알리려면 그 엔티티에 `cx.notify()`한다. 캐시한 뷰가 캐시를 쓰지 못하면 `render`를 `prepaint` 안에서 부르므로, 뷰별 시간을 잴 때 `request_layout`이 0이어도 다시 그리지 않았다는 뜻이 아니다(#66).
  - 테스트 도구의 `render_frame`은 캐시를 모두 무시하고 다시 그려, 캐시한 뷰가 바뀐 것을 그리지 못하는 문제를 보지 못한다. 실제처럼 창이 바랄 때만 그리려면 아무것에도 묶이지 않은 키의 `PlatformInput::KeyUp`을 `dispatch_event`로 보내고(GPUI는 키 이벤트 앞에 그릴 일이 있으면 그린다), 새로 그리지 않고 `try_find`로 읽는다(`main_view/tests/value_panel.rs`의 `requested_frames`).
  - 표 선택은 `TableState::selection()`(`TableSelection::{None, Row, Column, Cell}`)으로 읽는다. `set_selected_cell`은 셀을 가운데로 스크롤하고, `refresh`는 선택을 풀지 않는다. 결과를 바꿀 때는 `clear_selection`을 부른다. 열 옮기기(`move_column`)는 공개되지 않아, 테스트는 delegate를 바꾼 뒤 `refresh`한다.
- 같은 스택을 쓰는 DBDelve의 구현을 참고하는 건 괜찮다. 다만 라이선스를 확인하기 전에는 코드를 복사하지 않는다.

입력 컴포넌트나 에디터를 바꿨다면 [한글(IME) 체크리스트](ime_checklist.md)로 확인한다.
