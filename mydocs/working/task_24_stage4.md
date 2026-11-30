# Task #24 4단계 보고서: 트리 화면과 패널

| 항목 | 값 |
|---|---|
| 이슈 | #24 |
| 브랜치 | `task/24-schema-tree` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_24.md](../plans/task_24.md) |
| 구현계획서 | [task_24_impl.md](../plans/task_24_impl.md) |
| 작성일 | 2026-11-30 |
| 승인 | G3 생략: 작업지시자 지시 "응 쭉 진행해줘"(2026-11-30, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

왼쪽 패널에 트리가 보인다. 연결하면 연결된 행 아래에 스키마가 펼쳐지고, 스키마와 관계를 펼칠 때마다 트리 연결로 불러온다. 이름 넣기와 오른쪽 클릭 메뉴는 5단계다.

- **패널 행**(새 파일 `panel_rows.rs`, 순수)
  - `TreeKey`, `LiveRow`, `PanelRow`(연결, 측정 연결, 노드, 불러오는 중, 실패, 비어 있음, 트리 상태), `panel_rows`
  - `NavKey`, `Nav`, `navigate`(위·아래·Home·End, →는 펼치기 또는 첫 자식, ←는 접기 또는 부모)
  - `relation_kind_text`, `column_detail_text`
  - `changed_span`: 옛 행 목록과 새 행 목록에서 바뀐 구간
  - 행은 번호(`NodeId`, 연결 목록 번호)만 든다. 이름은 그릴 때 저장소에서 읽는다.
- **패널**(`connection_panel.rs`)
  - 목록을 GPUI 가변 높이 가상 목록(`list`, `ListState`)으로 그린다. 연결 행은 지금처럼 두 줄, 트리 행은 한 줄이다. 보이는 행만 그린다.
  - 행 목록이 바뀌면 `changed_span`의 구간만 `ListState::splice`로 알린다. `reset`은 스크롤을 맨 위로 돌려 쓰지 않는다.
  - 재지 않은 행에 높이 힌트(24px)를 넣는다(`hint_row_heights`, 아래 2절).
  - `set_catalog`, `set_probe`. 스키마 목록을 처음 불러왔을 때 스키마가 하나뿐이면 그것을, 측정 모드면 `DADB_PROBE_EXPAND`의 스키마를 펼친다.
  - **펼치기·접기**: 펼치면 그 노드와 그 아래에서 펼쳐 두었던 노드를 `request`, 접으면 같은 노드들을 `withdraw`한다. 아래의 펼침은 남겨 다시 펼치면 되살린다. 스키마 목록은 모델이 원하므로 패널이 요청·거두기를 하지 않는다.
  - **선택**: `RowKey`(연결, 측정 연결, 노드, 자리표시, 상태)로 든다. 행 목록이 바뀌면 다시 찾고, 사라졌으면 가장 가까운 남은 조상(없으면 연결된 행)으로 옮긴다. 연결·편집·삭제 버튼은 연결 행을 골랐을 때만 켜진다.
  - **마우스**: 화살표는 펼치기·접기이고 행 누르기로 넘기지 않는다. 행 한 번은 고르기와 목록 포커스, 스키마 행 두 번은 펼치기·접기, 연결 행 두 번은 지금처럼 연결이다. 실패 행을 누르면 다시 불러온다.
  - **키**: `actions!(connection_panel, [...])`와 `bind_keys`(키 문맥 `ConnectionPanel`). Enter는 연결 행이면 연결(이미 연결된 항목은 하지 않음), 스키마는 펼치기·접기, 실패 행은 다시 불러오기다.
  - **접근성**: 목록은 `Role::Tree`, 이름 `연결과 스키마`. 트리 행은 `Role::TreeItem`, 라벨은 그린 이름, 펼칠 수 있으면 `aria_expanded`.
  - 이름은 `display_label(이름, 128)`로 그린다(제어 문자·방향 제어 문자 규칙).
  - 문구: `불러오는 중…`, `(비어 있음)`, `불러오지 못했다: {원인} · 누르면 다시 불러온다`, `트리 연결을 열지 못했다: {원인} · 다시 연결하면 다시 시도한다`, `트리 연결이 끊겼다: {원인} · 다시 연결하면 다시 연다`, 관계 종류와 열 표시
- **트리 저장소·모델**: `CatalogTree::parent`, `CatalogTree::retry`/`CatalogModel::retry`(아래 2절)
- **MainView**
  - 패널과 오른쪽을 `h_resizable("main-split")`으로 나눈다. 패널은 `PANEL_DEFAULT_WIDTH` 300px, 끌어서 200~640px. 너비는 저장하지 않는다.
  - 연결되면 `set_catalog(Some(모델))`, 끊기면 `set_catalog(None)`. 측정 모드는 `set_probe(대상, DADB_PROBE_EXPAND)`.
- **측정 연결 펼치기**: `PROBE_EXPAND_ENV`(`DADB_PROBE_EXPAND`), `parse_probe_expand`, `Probes.expand`
- **스크립트**
  - 새 파일 `scripts/prepare_big_schema.ps1 -Container <이름> [-Database] [-User] [-Schemas 500] [-Tables 10000] [-Columns 20]`
  - `measure_memory.ps1`, `measure_scroll.ps1`에 `-Expand <스키마>`
- `catalog_tree` 모듈의 임시 `#[allow(dead_code)]`을 지웠다. `catalog_model`의 것은 `refresh`를 쓰는 5단계에서 지운다.

## 2. 계획과 달라진 점

- **1만 행 확인을 눈으로 보지 못하고, 헤드리스 release 측정으로 대신했다.** 이 세션에는 화면을 보는 도구가 없다. 계획 4단계 1번("release 앱에서 휠과 스크롤 막대로 끝까지 내리며 멈춤이 보이는지 본다")과 6번(실제 앱 확인: 너비 끌기, 1만 관계, 키보드, 실행 중 펼치기)은 **작업지시자가 실제 앱에서 확인할 일**로 남긴다. 대신 잰 것은 3절에 있다.
- **재지 않은 행에 높이 힌트를 넣는다**(`hint_row_heights`). 계획에 없던 것이다.
  - 측정에서 찾았다. GPUI `list`는 재지 않은 행의 높이를 0으로 친다. 그래서 휠 한 번(600px)에 약 200px만 내려갔고, 600px씩 500번 내려도 1만 행 가운데 3,999번째까지만 갔다. 스크롤 막대 손잡이도 실제보다 크고 끝까지 끌 수 없다.
  - `ListState::with_uniform_item_height`(공개 API)를 행 목록이 바뀔 때마다 불러, 재지 않은 행에 24px 힌트를 넣는다. 스크롤 자리는 그대로이고, 그린 행은 실제 높이로 다시 잰다. 넣은 뒤에는 끝까지 내려갔다(맨 위 행 9,980/10,003).
- **`set_catalog`가 `live`를 받지 않는다.** 계획은 `set_catalog(catalog, live, cx)`였다. 연결된 행은 패널이 이미 아는 `active`(저장된 연결)나 측정 연결로 정한다. 연결 목록이 바뀌어도 번호가 어긋나지 않게 하려는 것이다.
- **실패 행의 다시 시도는 `request`가 아니라 새 `retry`다.** `request`는 관심 수를 늘려, 펼칠 때 한 번 센 관심이 두 번이 된다. 그러면 접어도 거두지 못한다. `retry`는 실패한 자리만 다시 불러오고 관심 수는 그대로다.
- **트리 연결이 끊긴 원인은 드라이버가 준 글자다**(3단계 저장소를 바꿨다). `query_error_text`로 두면 상태 행이 "트리 연결이 끊겼다: 연결이 끊겼습니다. 다시 연결한다 · 다시 연결하면 다시 연다"로 같은 말이 겹친다. 그 노드의 실패 행은 그대로 `query_error_text`다. 3단계 테스트 `lost_connection_fails_new_requests`를 이에 맞춰 고쳤다.
- **`PanelRow::Node`에 `expandable`을 넣었다.** `navigate`가 저장소 없이 펼칠 수 있는지 알게 하려는 것이다(열은 펼칠 수 없다).
- **측정 연결 행은 연결된 뒤에만 보인다.** 연결 중이거나 실패하면 그 행이 없다. 트리를 붙일 곳이라서다.
- **화면 테스트의 id**: 이름은 `("tree-name", id)` `Label`에서 읽는다. 계획은 `("tree-node", id)`의 값을 읽는다고 했지만, `div`는 값을 주지 않는다. `("tree-node", id)`는 누르는 행이다. 실패 행은 행 `("tree-failed-row", 칸)`을 누르고 글자 `("tree-failed", 칸)`을 읽는다. 목록은 `conn-rows`를 스크롤한다.
  - **(5단계에서 바로잡음)** 처음에는 "테스트 도우미의 `click(id)`가 그 요소에만 누르기를 보내 글자를 눌러도 행이 반응하지 않는다"고 적었다. 틀렸다. 도우미는 요소 가운데 위치로 누른다. 진짜 원인은 긴 실패 문구가 줄을 바꾸지 않고 패널 밖으로 넘쳐, 글자 가운데가 패널 밖에 있었던 것이다. 5단계에서 실패 행과 상태 행의 글자가 패널 폭에서 줄을 바꾸게 고쳤고, 테스트는 다시 글자를 누른다.
- **기존 내보내기 테스트 4개의 결과를 5만 행에서 50만 행으로 늘렸다**(3단계의 `reconnect_during_export_removes_file`과 같은 이유).
  - 증상: 전체 테스트에서 `read_only_block_during_export_removes_file`이 `assertion failed: !path.exists()`로 실패했다. 그때 app 테스트가 49초 걸렸다(따로 돌리면 24~25초이고 모두 통과).
  - 원인: 2.5초짜리 내보내기 도중에 무언가 한다고 가정하는데, PC가 바쁘면 그 전에 내보내기가 끝난다.
  - 고친 것: 결과를 50만 행으로 늘렸다. 모두 곧바로 취소하므로 테스트 시간은 늘지 않는다. 제품 코드는 그대로다.

## 3. 테스트와 확인 결과

**RED**: `cargo test -p dadb-app --no-run`

```
error[E0432]: unresolved import `super::parse_probe_expand`
error[E0432]: unresolved imports `super::LiveRow`, `super::Nav`, `super::NavKey`, `super::PanelRow`, `super::TreeKey`, `super::changed_span`, `super::column_detail_text`, `super::navigate`, `super::panel_rows`, `super::relation_kind_text`
error[E0560]: struct `Probes` has no field named `expand`
error[E0599]: no method named `parent` found for struct `CatalogTree` in the current scope
error[E0599]: no method named `retry` found for struct `CatalogTree` in the current scope
error[E0599]: no method named `selected_node` found for reference `&ConnectionPanel` in the current scope
```

**GREEN**: 새 테스트 36개와 고친 테스트가 통과했다. 처음에는 `failed_load_shows_retry_row` 하나가 실패했다(위 2절, 글자가 아니라 행을 누르게 고침).

```
test result: ok. 36 passed; 0 failed; 1 ignored; …   (4단계 테스트만 골라 돌림, 고친 뒤)
```

- `panel_rows`: `rows_put_tree_under_live_connection`, `collapsed_live_connection_hides_tree`, `placeholder_rows_follow_state`, `probe_row_comes_first`, `tree_status_row_when_unavailable_or_lost`, `columns_are_not_expandable`, `navigation_moves_expands_and_climbs`, `detail_texts`, `changed_span_keeps_common_ends`
- `catalog_tree`: `retry_reloads_failed_without_more_interest`, `parent_follows_the_tree`
- `main_view`: `tree_shows_schemas_under_connected_item`, `expanding_schema_loads_relations`, `only_schema_is_expanded_on_connect`, `collapse_and_reexpand_while_loading`, `failed_load_shows_retry_row`, `lost_catalog_keeps_loaded_nodes_and_editor`, `tree_expands_while_query_runs`, `tree_expands_while_result_is_open`, `selection_survives_load`, `buttons_follow_connection_rows_only`, `keyboard_moves_and_expands`, `enter_on_connection_row_connects_once`, `bidi_names_are_drawn_clean`, `probe_mode_shows_probe_row_and_expands_schema`
- `probe_connect`: `probe_expand_reads_schema_name`

**1만 행 측정**(release, 헤드리스. 그리기(GPU)는 빠지고 레이아웃과 가상 목록 비용만 든다)

`cargo test -p dadb-app --release -- --ignored ten_thousand_relation_rows_time --nocapture`

```
관계 1만 개 행 목록: 중앙값 124.7µs, 최대 213.3µs
```

`cargo test -p dadb-app --release -- --ignored ten_thousand_relations_frame_time --nocapture`(창 1280×800, fake 카탈로그 `big`에 관계 1만 개, 600px씩 500번 휠). 높이 힌트를 넣은 뒤 세 번:

```
관계 1만 개: 다시 그리기 중앙값 펼치기 전 507.6µs, 뒤 1.0401ms. 펼치기 8.2596ms. 휠 프레임 중앙값 4.5815ms, 최대 8.0667ms, 맨 위 행 9980/10003, 끝 행 보임 true
관계 1만 개: 다시 그리기 중앙값 펼치기 전 565.2µs, 뒤 1.0153ms. 펼치기 10.3427ms. 휠 프레임 중앙값 4.6753ms, 최대 7.5227ms, 맨 위 행 9980/10003, 끝 행 보임 true
관계 1만 개: 다시 그리기 중앙값 펼치기 전 684.3µs, 뒤 1.8979ms. 펼치기 8.0752ms. 휠 프레임 중앙값 4.8971ms, 최대 11.5735ms, 맨 위 행 9980/10003, 끝 행 보임 true
```

- 다시 그리기 프레임(창 전체)이 펼치기 전 0.5~0.7 ms에서 펼친 뒤 1.0~1.9 ms가 된다. 보이는 트리 행 비용이다.
- 휠로 내리는 프레임은 새로 보이는 행을 재느라 더 든다. 중앙값 4.6~4.9 ms, 최대 7.5~11.6 ms로 한 프레임(16.7 ms) 안이다. 높이 힌트를 넣기 전에는 끝까지 가지 못했다(맨 위 행 3,999/10,003).

**실제 DB**(release, 이 작업용 컨테이너 `dadb-measure-t24`)
- `pwsh scripts/prepare_big_schema.ps1 -Container dadb-measure-t24`: `스키마 500개, big의 테이블 10000개(열 20개씩)를 만들었다: 49.9초`. 다시 돌려도 지우고 다시 만든다(`100.5초`).
- `pwsh scripts/measure_memory.ps1 -Runs 1 -Connect postgres@localhost:55442/postgres -Password … -Container dadb-measure-t24 -Expand big`: `Private Bytes 111.3`(3단계의 펼치기 전 105.5 MB보다 5.8 MB 많다). 판정 통과. 5회 측정은 6단계에서 한다.

**전체 확인**
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과. 처음에는 넷이 걸려 고쳤다. 밑줄로 시작하는 필드를 쓴 것, `Option<Option>`, 100줄 넘는 `render`, 같은 몸통의 갈래다.
- `cargo test --workspace`: 모두 통과

```
test result: ok. 313 passed; 0 failed; 3 ignored   (dadb-app)
test result: ok. 93 passed; 0 failed; 2 ignored    (dadb-core)
그 밖의 단위·통합 테스트: 모두 ok
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 5단계는 관계·열 행의 더블클릭·Enter(이름 넣기)와 오른쪽 클릭 메뉴를 더한다. `activate`와 `render_node`의 클릭 처리에 갈래가 늘어난다.
- `catalog_model` 모듈의 임시 `#[allow(dead_code)]`는 `refresh`를 쓰는 5단계에서 지운다.
- **작업지시자 확인이 필요한 것**(실제 앱): 너비 끌기(최소·최대), `big` 스키마(관계 1만 개) 펼치기·접기와 휠·스크롤 막대로 끝까지 내리기, 키보드 이동, 실행 중 펼치기. 6단계 보고서와 최종 보고서에도 남긴다.
