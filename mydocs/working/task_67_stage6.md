# Task #67 6단계 보고서: 문서와 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #67 |
| 브랜치 | `task/67-result-filter` |
| 마일스톤 | P2 |
| 수행계획서 | [task_67.md](../plans/task_67.md) |
| 구현계획서 | [task_67_impl.md](../plans/task_67_impl.md) |
| 작성일 | 2026-12-12 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 문서

- `architecture.md` "결과 표":
  - 머리말을 정렬·거르기·열 옮기기로 넓혔다.
  - 탭 안내 문구를 적었다.
  - **거르기** 항목을 새로 썼다. 조건, 판정 글자, 백그라운드 작업, `RowView`, 여는 곳, 줄, 열 목록 다시 채우기, 보이는 행을 따르는 동작을 다룬다.
  - 복사(거르기, 백그라운드 열 복사)와 CSV를 고쳤다. CSV는 `.part` 이름, 닫힌 결과의 보이는 순서, 열린 결과의 거르기, 창·탭을 닫을 때 지우는 것, 끝내는 중인 내보내기의 알림을 다룬다.
- `roadmap.md`:
  - #67 항목을 더했다. 작업지시자가 #67부터 하라고 지시해 #30보다 먼저 한 일과, #30·#71·#82·#83에 미치는 영향을 적었다.
  - "#30·#45" 항목의 순서 문장을 그에 맞게 고쳤다.
- `gpui_guide.md`:
  - 테스트 찾기는 접근성 노드만 본다.
  - 쓸 수 없는 입력란은 테스트에 보이지 않는다.
  - 메뉴 항목 이름 읽기.
  - 찾기가 되는 `Select`는 고른 값으로 읽는다.
  - 입력란의 Ctrl+F는 찾기다.
- `ime_checklist.md`: 거르기 값 칸을 체크리스트와 자동 확인 대상에 더했다.
- `child_session.md`: 시드 목록에 `filter_seed`를 더했다.

### 최종 검토

- 바뀐 코드 전체(`main`..브랜치)를 서브에이전트(일반)에게 처음부터 읽게 했다. 결함 6개가 나왔다.
- 하나씩 코드로 확인했다. 넷은 이 작업이 만들었거나 넓힌 것이고, 하나(4번)는 앞서 있던 경로가 이 작업의 36-1 처리와 어긋난 것이다. 모두 고치고, 고친 동작을 화면·단위 테스트로 막았다.

| 번호 | 결함 | 고침 | 테스트 |
|---|---|---|---|
| 1 | 빈 글자 셀의 `이 값으로 거르기`·`이 값 빼고`가 `거를 값을 넣는다`로 실패했다(3단계에서 정한 동작이었지만, 빈 글자 셀을 거를 길이 없다) | core `RowFilter::new`가 `=`·`≠`에는 빈 글자를 받는다(`포함`·크기 비교는 그대로 `Empty`). 거르기 줄에서는 빈 값을 실수로 보고 그대로 받지 않는다. 칩은 빈 글자를 `""`로 보인다(수 열이어도) | core `equal_compares_with_empty_text`, `new_rejects_missing_or_wrong_operand`, 앱 `empty_text_cell_filters_by_empty_text`, `chip_text_quotes_text_and_cuts_long_values` |
| 2 | 거르기 줄이 열 목록을 (열 번호, 종류)로만 견주어, 다시 실행한 결과의 열 이름이 달라도 앞 이름이 남았다 | 줄이 `ColumnItem`(이름 포함) 목록을 들고 통째로 견준다. 열·조건 고르기에 접근성 이름(`거르기 열`, `거르기 조건`)을 붙였다 | `filter_bar_follows_renamed_columns` |
| 3 | 열 복사가 도는 중에 셀을 복사하면, 늦게 끝난 열 복사가 클립보드와 알림을 덮었다 | 복사할 때마다 앞서 시작한 열 복사를 버린다 | `cell_copy_drops_pending_column_copy`(고치기 전 코드로 돌려 실패하는 것도 봤다) |
| 4 | 파일만 끝내던 내보내기(`ExportFinishing`) 중에 읽기 전용이 실행을 막으면 내보내기를 그만둬 다 받은 파일을 지우고 `CSV 내보내기를 취소했다`를 보였다. 실행할 문장이 없거나 연결이 없을 때는 파일은 남지만 끝났다는 알림이 사라졌다 | 결과 상태를 바꾸기 전에 끝내는 중인 내보내기를 떼어 끝까지 쓰고 알리게 하는 `detach_finishing_export`를 두고, 다시 실행·연결 바꾸기(`forget_previous`)와 세 경우(`show_read_only_blocked`, `show_nothing_to_run`, `show_not_connected`)가 부른다 | `read_only_block_while_export_finishes_keeps_file`, `nothing_to_run_while_export_finishes_tells_when_done` |
| 5 | 탭을 닫을 때 끝내는 중인 내보내기의 `.part`를 지워 다 받은 파일을 잃었다. 닫은 탭에서 아직 쓰던 `.part`(닫힌 결과, 끝내는 중)는 그 뒤 창을 닫아도 지우는 쪽이 없었다(23-1) | `discard_export`가 끝내는 중인 내보내기를 떼고 이어 받던 것만 지운다. 남은 `.part` 경로를 돌려주면 화면(`MainView::left_parts`)이 들고 있다가 창을 닫을 때 지운다(조용히 닫는 길과 `begin_close` 모두) | `closing_tab_while_export_finishes_keeps_file`, `closing_window_after_closing_tab_removes_part_file` |
| 6 | 문구: 정렬과 거르기를 함께 한 열린 결과의 탭 안내가 `거르기를 풀면 이어 받는다`였다(정렬도 풀어야 한다). 거른 닫힌 결과를 다 받지 않고 내보내면 `받은 N행만 CSV로 내보냈다 · 거르기에 맞는 행만 썼다`라 N을 받은 행 수로 읽었다 | `filtered_text`가 막는 것(`FetchHeld::Filter`, `SortAndFilter`)을 받아 `정렬과 거르기를 풀면 이어 받는다`를 보인다. 거른 닫힌 결과는 `받은 행 중 거르기에 맞는 N행만 CSV로 내보냈다`다 | `filtering_open_result_stops_fetching_until_cleared`, `closed_export_notices` |

검토에서 나왔지만 고치지 않은 것(설계대로):

- `≠`와 `포함 안 함`은 NULL 행을 빼는 SQL 의미다. 칩과 문서에 적혀 있다.
- 지수 표기(`1e5`)는 수 열 크기 비교의 값으로 받지 않는다(`Decimal`과 근삿값 없이 견주려는 것, 1단계).

## 2. 계획과 달라진 점

- 구현계획서의 6단계는 문서와 검토만이었지만, 검토에서 나온 결함을 이 단계에서 코드로 고쳤다(위 표). 범위는 이 작업이 만든 거르기·내보내기 경로 안이다.
- 문서에 고친 동작을 함께 적었다(`architecture.md`: 빈 글자 조건, 열 목록의 이름 비교, 앞 열 복사 버림, 닫은 탭의 `.part`, 끝내는 중인 내보내기를 떼는 경우).

## 3. 테스트와 확인 결과

- `cargo fmt --all`: 바뀐 것 없음.
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과.
- `cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings`: 통과.
- `cargo test -p dadb-core`: 270 통과, 3 무시(측정용).
- `cargo test -p dadb-app -- --test-threads=4`: 846 통과, 7 무시(측정용·수동). 5단계보다 7개 늘었다(위 표의 새 테스트).
- 드라이버 통합 테스트는 이 단계에서 드라이버를 고치지 않아 다시 돌리지 않았다. 최종 보고서 전에 `cargo test --workspace`(Docker)로 돈다.
- 실제 앱 확인: 고친 것은 내보내기·복사의 경계(타이밍)와 문구라 화면 테스트로 확인했다. 거르기 줄의 모양은 바뀌지 않았다(접근성 이름만 더했다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서를 쓰고 PR을 만든다. CI 통과 뒤 머지한다.
- 측정용 컨테이너(`dadb-measure`)와 `main` 작업 트리(`target/wt-main`)를 지운다.
