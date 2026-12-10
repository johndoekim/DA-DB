# Task #68 5단계 보고서: 테스트 빈틈과 실제 앱 확인

| 항목 | 값 |
|---|---|
| 이슈 | #68 |
| 브랜치 | `task/68-tree-object-kinds` |
| 마일스톤 | P2 |
| 수행계획서 | [task_68.md](../plans/task_68.md) |
| 구현계획서 | [task_68_impl.md](../plans/task_68_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 테스트 빈틈(24-11, `main_view/tests/tree_gaps.rs`)

#60 리뷰에서 남긴 빈틈을 가짜 드라이버 화면 테스트로 메웠다.

- `reconnect_cancels_outstanding_tree_load`: 트리 조회가 나가 있는 동안 다시 연결하면 그 조회는 취소되고 옛 모델과 함께 버려진다. 새 트리는 그 조회를 기다리지 않고 열린다.
- `reconnect_while_tree_connects_drops_the_first`: 트리 연결을 맺는 중에 다시 연결하면, 앞 연결이 늦게 맺어져도 스키마 목록과 `search_path`는 새 트리 연결만 부른다(각 1번).
- `menus_show_their_items`: 메뉴 문구
  - 열린 연결 행: 연결, 편집, 삭제, 끊기, 새로고침
  - 연결하지 않은 행: 연결, 편집, 삭제
  - 스키마: 이름 복사, 새로고침
  - 관계: 이름 복사, `SELECT` 넣기, 새로고침
- `one_undo_removes_an_insert`: 이름 넣기와 `SELECT` 넣기가 각각 Ctrl+Z 한 번으로 사라지고 앞서 친 글은 남는다.
- 메뉴 항목 이름을 읽는 도우미 `menu_texts`를 두고, 4단계 테스트 둘에도 썼다. 이름 없는 제약의 메뉴는 `이름 복사` 하나, 폴더 메뉴는 `새로고침` 하나다.

### 트리 행의 글 배치(`connection_panel.rs`)

실제 앱에서 찾은 문제를 고쳤다. 이름 없는 외래 키(`외래 키 (customer_id) → main.customers`)처럼 긴 글이 패널 끝에서 말줄임표 없이 잘렸다. 이름 글이 줄어들지 않았고, 흐린 글도 줄어드는 자리가 없었다.

- 흐린 글이 있는 행: 이름은 행의 70%까지 줄지 않고, 흐린 글이 남은 자리에서 줄며 말줄임표로 끝난다. 열이 많은 인덱스(`orders_customer (customer_id, creat…`)에서도 이름이 다 보인다.
- 흐린 글이 없는 행(이름 없는 객체, 스키마, 폴더): 이름이 줄며 말줄임표로 끝난다.
- 처음에는 흐린 글을 행의 60%까지로 막고 이름을 줄였다. 그러자 인덱스 이름이 `orders_custo…`로 잘리고 흐린 글이 다 보여 순서를 바꿨다.

### 화면 확인 도구(`scripts/capture_app.ps1`, `scripts/fixtures/tree_seed/`)

- `capture_app.ps1`에 단계 셋을 더했다.
  - `rclick:<이름>`: 오른쪽 클릭(메뉴)
  - `dclick:<이름>`: 두 번 누르기
  - `clipboard`: 그때 클립보드의 글을 출력한다. 앱이 복사한 글을 다른 프로그램이 읽는지 본다.
- 이름으로 요소를 기다리는 부분을 `Wait-Named`로 뺐다. 누르기와 마우스 단계가 함께 쓴다.
- `tree_seed`
  - 같은 SQLite 파일(`tree.db`)에 연결 둘: `트리 운영`(읽기 전용, 운영 태그), `트리 쓰기`(쓸 수 있다)
  - DB(`tree.sql`로 만들었다): 제약·인덱스(식 인덱스 포함)·트리거(한글 이름 포함)가 든 테이블, `WITHOUT ROWID` 테이블, `INSTEAD OF` 트리거가 든 뷰
  - 탭 둘. 탭 2는 `트리 쓰기`로 새 테이블을 만드는 `CREATE TABLE refunds …`다.
- [child_session.md](../manual/child_session.md)에 새 단계와 `tree_seed`를 적었다.

## 2. 계획과 달라진 점

- **트리 행의 글 배치를 고쳤다.** 구현계획서에 없던 일이다. 실제 앱 확인에서 찾았다.
- **`clipboard` 단계를 더했다.** "다른 프로그램에 붙여 넣기"는 다른 프로세스(`Get-Clipboard`)가 클립보드를 읽는 것으로 확인했다.
- **꺼진 메뉴 항목은 결과로 확인한다.** GPUI Kit 0.10.0의 메뉴 항목은 꺼져 있어도 접근성 정보에 꺼짐을 싣지 않는다. 테스트도 화면 자동화(UI Automation)도 꺼짐을 읽지 못한다. 이름 없는 제약의 `이름 복사`는 눌러도 클립보드가 그대로인 것으로 본다. 화면 읽기 프로그램 사용자에게는 꺼짐이 알려지지 않는다(최종 보고서의 남은 일).
- **24-11 테스트는 처음부터 통과했다.** 이미 있는 동작을 덮는 테스트라 구현을 바꾸지 않았다.

## 3. 테스트와 확인 결과

### 테스트

```
cargo test -p dadb-app -- tree_gaps tree_objects
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 774 filtered out
```

전체 확인:

```
cargo fmt --all                                         → 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings   → 경고 없음
cargo test --workspace --no-fail-fast                   → 결과 51묶음(테스트 바이너리 43개와 문서 테스트 8개), 1558 통과, 0 실패, 20 무시(측정용)
```

측정용 빌드(frame-probe)의 코드는 바꾸지 않았다.

### 실제 앱(자식 세션, `capture_app.ps1 -Seed scripts/fixtures/tree_seed`)

릴리스 빌드로 찍었다. 캡처는 저장소에 넣지 않는다(`target/screen/<시각>/`).

| 확인 | 단계 | 결과 | 캡처 |
|---|---|---|---|
| 읽기 전용·운영 연결의 트리 | `트리 운영\|연결` | 운영 태그와 `읽기 전용`이 보이고 `main`이 저절로 펼쳐진다 | `20261210-075107` |
| 새 폴더와 객체(밝게) | `orders`, 제약·인덱스·트리거를 `key:right`로 펼침 | 테이블은 열 뒤에 제약·인덱스·트리거, 뷰는 트리거만. 이름 없는 제약은 `기본 키 (id)`, `외래 키 (customer_id) → main.customers` | `075124`(고치기 전), `075712` |
| 새 폴더와 객체(어둡게) | 같은 단계와 뷰 펼치기 | 같은 배치, 흐린 글 색이 어두운 테마를 따른다 | `075138`(고치기 전), `075923` |
| 키보드 이동 | `orders\|key:right\|key:down\|key:down\|key:enter` | →로 펼치고 ↓로 열 `customer_id`를 골라 Enter로 커서 자리에 넣는다. 넣은 뒤 포커스는 에디터로 간다 | `075503` |
| 폴더 안 객체 넣기, ← | `인덱스\|key:right\|key:down\|key:enter`, `트리거\|key:right\|key:down\|key:left` | 인덱스 이름은 따옴표 없이 `orders_customer`. 객체에서 ←는 부모 폴더로 간다 | `075551` |
| 이름 복사, 다른 프로그램 | `rclick:customers\|이름 복사\|clipboard`, 인덱스도 같게 | 다른 프로세스가 `main.customers`, `orders_customer`를 읽었다 | `075712` |
| `SELECT` 넣기 뒤 Ctrl+Enter | `rclick:orders\|SELECT 넣기\|key:ctrl+enter`(어둡게) | `SELECT * FROM main.orders LIMIT 200;`이 들어가고 실행되어 2행 | `075738` |
| 다른 연결로 바꾼 뒤 새로고침 | 탭 2를 `트리 쓰기`로 연결해 `CREATE TABLE refunds …` 실행, `rclick:main\|새로고침` | 새로고침한 `트리 운영`에 `refunds 테이블`이 보이고, 새로고침하지 않은 `트리 쓰기` 트리에는 아직 없다 | `075827` |
| 다시 연결 단추 | 폴더를 펼친 채 `● 트리 운영\|연결` | 트리가 새로 선다. `main`만 저절로 펼쳐지고 앞서 펼친 `orders`는 접힌다(새 모델이라 펼침 상태가 이어지지 않는 #60 동작) | `075857` |

캡처를 찍을 때 앱의 메모리는 106 MB 안팎(Private Bytes)이었다. 판정용 측정은 6단계에서 한다.

못 한 것

- **경계 끌기**: `capture_app.ps1`에 끌기 단계가 없다. #68은 경계 코드를 바꾸지 않았다. 행 글 배치는 기본 패널 너비에서만 봤다.
- **한글 조합 중 넣기**: 자식 세션에서 한글 입력 모드로 바꾸면 원래 세션과 함께 쓰는 사용자 설정이 바뀔 수 있어 하지 않았다. 에디터의 조합 처리는 이번에 바꾸지 않았다.
- 트리 조회가 나가 있는 순간의 다시 연결은 순간을 맞추기 어려워 가짜 드라이버 테스트(`reconnect_cancels_outstanding_tree_load`)로만 봤다.

확인하며 본 것

- SQLite의 검사(CHECK) 제약(`orders.total`)은 제약 폴더에 보이지 않는다. 수행계획서 3.4절에서 정한 한계(`pragma`가 알려 주지 않는다)와 같다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 트리 스크롤 측정(`T2`)은 이번에 바꾼 행 글 배치로 돈다.
- 최종 보고서의 남은 일에 GPUI Kit 메뉴 항목의 꺼짐 접근성을 적는다.
