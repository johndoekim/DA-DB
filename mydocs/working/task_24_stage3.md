# Task #24 3단계 보고서: 트리 연결과 트리 저장소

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

화면에는 아직 트리가 보이지 않는다(4단계). 연결하면 트리 연결이 열리고 스키마 목록을 불러온다.

- **트리 작업**(새 파일 `catalog_session.rs`)
  - `LoadId`, `LoadTarget`, `Loaded`, `CatalogEvent`, `CatalogSession`(버리면 `gate.close()`), `CatalogHandle { load, withdraw }`, `start(connection, cancel_wait)`
  - 요청을 받은 순서대로 하나씩 처리한다. 요청마다 `CancelGate::begin(RunId(id))`로 시작하고 `end`로 끝낸다.
  - 조회를 기다리는 동안 `tokio::select!`(`biased;`, 조회 먼저)로 명령을 받는다. 실행 중인 요청을 거두면 `gate.cancel`, 줄 서 있는 요청을 거두면 줄에서 뺀다. 거둔 요청은 이벤트를 보내지 않는다.
- **두 연결**(`session.rs`): `open(driver, config, options) -> Result<Opened, ConnectError>`, `Opened { session, events, catalog }`, `CatalogOpen { Open { session, events }, Failed(ConnectError) }`.
  - `tokio::join!(biased; driver.connect(&config), driver.connect(&config))`. 둘 다 맺은 뒤 `config`를 버린다.
  - 에디터 연결이 실패하면 그 에러, 트리 연결만 실패하면 `CatalogOpen::Failed`다.
  - 에디터 세션을 띄우는 부분을 `start_session`, `Started::into_session`으로 나눠 `connect`와 함께 쓴다. `connect`는 세션 테스트만 쓰므로 `#[cfg(test)]`다.
- **트리 저장소**(새 파일 `catalog_tree.rs`, 순수)
  - `NodeId`, `Parent { Root, Node }`, `NodeKind`, `LoadState`, `Node`, `CatalogTree`
  - `request`/`withdraw`(관심 수), `refresh`, `apply`(이름으로 맞추기, 늦은 응답 버리기), `lose`/`lost`, `target`, `find_schema`
  - 노드는 번호로 든다. 행을 만들 때 이름을 복제하지 않는다. 사라진 노드는 비우고, 그 노드를 기다리던 불러오기는 응답이 와도 버려진다.
- **트리 모델**(새 파일 `catalog_model.rs`, GPUI 엔티티): `CatalogModel::new(open, dialect, cx)`는 트리 연결이 열렸으면 이벤트를 받아 저장소에 넣는 작업을 띄우고 곧바로 스키마 목록을 요청한다. `request`, `withdraw`, `refresh`, `tree`, `dialect`, `status() -> CatalogStatus { Open, Unavailable, Lost }`.
- **MainView**: `session::open`으로 연결하고, 연결되면 `catalog: Option<Entity<CatalogModel>>`을 만든다. `disconnect`에서 버린다.
- **fake 드라이버**: `refuse_catalog`(홀수 번째 연결 시도를 53300 `sorry, too many clients already`로 거절), `connect_accesses`
- **스크립트**
  - `check_cancel.ps1`: 관찰 쿼리에 `AND query LIKE '%pg_sleep%'`을 더하고 설명을 고쳤다.
  - `measure_memory.ps1`: 앱 연결이 2개일 때 유효로 보게 고치고 설명을 고쳤다.
- **문서**: 아키텍처 "app과 드라이버 연결"의 그림에 트리 연결과 트리 작업을 더하고, 연결 둘과 트리 작업 규칙을 적었다.

## 2. 계획과 달라진 점

- **`LoadState`에 `Refreshing(LoadId)`를 더했다.** 계획은 새로고침도 `Loading`으로 두었다. 그러면 새로고침하는 동안 펼친 노드의 자식이 사라지고 "불러오는 중…" 행으로 바뀐다. 수행계획서 3.7절의 "펼쳐 둔 자식 가운데 아직 있는 것은 펼친 채로 둔다"를 지키려고, 불러온 자식을 그대로 둔 채 다시 불러오는 상태를 따로 두었다. `withdraw`는 새로고침을 거두지 않는다(자식이 이미 있다).
- **`CatalogTree::target`이 `Option<LoadTarget>`을 돌려준다.** 계획은 `LoadTarget`이었다. 열은 자식이 없어 불러올 것이 없기 때문이다.
- **`CatalogTree::parent`는 4단계에서 더한다.** 이 단계에서는 쓰는 곳이 없다.
- **`catalog_model`, `catalog_tree` 모듈에 이번 단계 동안만 `#[allow(dead_code, reason = …)]`을 두었다.** 4·5단계가 쓸 메서드를 먼저 만들었기 때문이다. 테스트 빌드와 실행 파일 빌드에서 쓰이지 않는 항목이 달라, 항목마다 `#[expect]`를 달면 한쪽 빌드에서 "기대가 채워지지 않았다"는 경고가 난다. 그래서 `main.rs`의 `mod` 선언에 두었고, 4·5단계에서 지운다.
- **기존 테스트 `reconnect_during_export_removes_file`의 결과를 5만 행에서 50만 행으로 늘렸다.**
  - 증상: 전체 테스트에서 `assertion failed: !path.exists()`로 실패했다. 따로 5번 돌리면 모두 통과했다.
  - 원인: 이 테스트는 `fake slow rows 50000`(묶음마다 50 ms, 약 2.5초)을 내보내는 도중에 다시 연결한다고 가정한다. 다시 연결에는 키체인 저장과 두 연결이 들어 있어, 테스트를 함께 돌려 바쁘면 그사이 내보내기가 끝났다.
  - 고친 것: 결과를 50만 행(약 25초)으로 늘렸다. 다시 연결하면 바로 취소되므로 테스트 시간은 늘지 않는다. 제품 코드는 그대로다.
- **기존 테스트 6개의 `connects` 기대값을 1에서 2로 고쳤다**(계획대로). 연결 한 번에 에디터 연결과 트리 연결을 맺기 때문이다. 주석을 달았다. `cancels` 기대값은 하나도 바꾸지 않고 통과했다.

## 3. 테스트와 확인 결과

**RED**: 테스트를 먼저 쓰고 `cargo test -p dadb-app --no-run`을 돌렸다.

```
error[E0432]: unresolved imports `super::CatalogEvent`, `super::CatalogSession`, `super::LoadId`, `super::LoadTarget`, `super::Loaded`, `super::start`
error[E0432]: unresolved imports `super::CatalogOpen`, `super::Opened`, `super::open`
error[E0432]: unresolved imports `super::CatalogTree`, `super::LoadState`, `super::NodeId`, `super::Parent`
error[E0432]: unresolved imports `crate::catalog_model::CatalogModel`, `crate::catalog_model::CatalogStatus`
error[E0609]: no field `catalog` on type `&MainView`
error[E0609]: no field `connect_accesses` on type `std::sync::Arc<FakeState>`
error[E0609]: no field `refuse_catalog` on type `std::sync::Arc<FakeState>`
error: could not compile `dadb-app` (bin "dadb-app" test) due to 11 previous errors
```

**GREEN**: 새 테스트 21개

```
test catalog_tree::tests::withdraw_keeps_load_while_other_interest ... ok
test catalog_tree::tests::failed_load_can_be_retried ... ok
test catalog_tree::tests::request_starts_load_once ... ok
test catalog_tree::tests::apply_fills_children_in_order ... ok
test catalog_tree::tests::lost_connection_fails_new_requests ... ok
test catalog_tree::tests::late_result_for_removed_node_is_ignored ... ok
test catalog_tree::tests::refresh_keeps_surviving_children ... ok
test catalog_tree::tests::withdraw_last_interest_reverts_loading ... ok
test catalog_session::tests::lost_connection_is_reported ... ok
test catalog_session::tests::loads_in_request_order ... ok
test session::tests::open_applies_access_to_both_connections ... ok
test session::tests::open_fails_when_editor_refused ... ok
test session::tests::open_connects_editor_and_catalog ... ok
test session::tests::open_keeps_editor_when_catalog_refused ... ok
test catalog_session::tests::dropping_catalog_session_cancels_running_load ... ok
test catalog_session::tests::withdrawing_running_load_cancels_it ... ok
test main_view::tests::connecting_loads_schema_list ... ok
test main_view::tests::disconnect_drops_catalog ... ok
test catalog_session::tests::withdrawing_queued_load_skips_it ... ok
test main_view::tests::reconnect_replaces_catalog ... ok
test main_view::tests::catalog_refused_keeps_editor ... ok

test result: ok. 21 passed; 0 failed; 0 ignored; 0 measured; 267 filtered out; finished in 0.47s
```

- `withdrawing_running_load_cancels_it`: 거둔 조회에는 이벤트가 없고, `catalog_cancels` 1, `cancels` 0이다. fake 기록에서 `cancel-end`가 둘째 조회보다 앞이다(`CancelGate` 순서).

**전체 app 테스트, 고치기 전**: `280 passed; 7 failed`. 6개는 `connects` 기대값(`left: 2, right: 1`)이고, 1개는 위의 `reconnect_during_export_removes_file`이다.

**전체 확인**
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- `cargo test --workspace`: 모두 통과

```
test result: ok. 287 passed; 0 failed; 1 ignored   (dadb-app)
test result: ok. 93 passed; 0 failed; 2 ignored    (dadb-core)
test result: ok. 52 passed; 0 failed; 0 ignored    (dadb-config)
test result: ok. 34 passed; 0 failed; 0 ignored    (dadb-driver-postgres 단위)
통합 테스트 파일 9개: 모두 ok
```

**스크립트와 회귀 확인**(release, 이 작업용 컨테이너 `dadb-measure-t24`, `postgres:18-alpine`, 포트 55442)

`pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55442/postgres -Password … -Container dadb-measure-t24`

```
1회: 다음 프레임 17 ms('취소됨(0행 받음)'), UI 취소됨 34 ms, 서버 멈춤 11 ms(state=idle), 연결 유지 예 (pid 79)
2회: 다음 프레임 17 ms('취소됨(0행 받음)'), UI 취소됨 34 ms, 서버 멈춤 22 ms(state=idle), 연결 유지 예 (pid 89)
3회: 다음 프레임 17 ms('취소됨(0행 받음)'), UI 취소됨 34 ms, 서버 멈춤 7 ms(state=idle), 연결 유지 예 (pid 100)
4회: 다음 프레임 16 ms('취소됨(0행 받음)'), UI 취소됨 33 ms, 서버 멈춤 14 ms(state=idle), 연결 유지 예 (pid 109)
5회: 다음 프레임 17 ms('취소됨(0행 받음)'), UI 취소됨 34 ms, 서버 멈춤 23 ms(state=idle), 연결 유지 예 (pid 119)

요약 (5회)
  다음 프레임: 최대 17 ms
  서버 멈춤: 최대 23 ms, 중앙값 14 ms (20ms 간격 확인이라 실제보다 길게 나온다)
판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): 통과
```

`pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55442/postgres -Password … -Container dadb-measure-t24`

```
조건: 연결함(postgres@localhost:55442/postgres, TLS 모드 disable)
1회: Private Bytes 105.5 MB, 개인 작업 집합 43.6 MB, Working Set 86.6 MB, GPU 전용 0.0 MB, GPU 공유 45.7 MB, 연결 확인
…
5회: Private Bytes 105.5 MB, 개인 작업 집합 43.5 MB, Working Set 86.5 MB, GPU 전용 0.0 MB, GPU 공유 45.6 MB, 연결 확인

중앙값(MB, 유효한 5회)
  Private Bytes:  105.5
판정(목표 150 MB 미만, Private Bytes 중앙값 기준): 통과
```

- 연결 확인은 앱 연결이 2개인지 본 것이다. 5회 모두 유효했다.
- **대기 메모리 변화**: #23 최종 보고서의 105.8 MB와 차이가 거의 없다. 트리 연결 하나와 스키마 목록(공용 스키마 하나)은 잰 범위 안에서 늘리지 않았다. 큰 스키마를 펼친 상태는 6단계에서 잰다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 4단계는 `CatalogModel`을 패널에 넘기고, `CatalogTree`의 `children`, `node`, `state`, `find_schema`, `lost`를 읽는다. `CatalogTree::parent`를 더한다.
- 4단계에서 `catalog_tree` 모듈의 `#[allow(dead_code)]`를, 5단계에서 `catalog_model` 모듈의 것을 지운다.
- 측정은 이 작업용 컨테이너(`dadb-measure-t24`, 포트 55442)로 한다. 4단계에서 여기에 큰 스키마를 만든다.
