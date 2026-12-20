# Task #68 4단계 보고서: 트리 폴더와 객체 노드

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

### 트리 작업과 모델(`catalog_session.rs`, `catalog_model.rs`)

- 트리 작업을 띄울 때 연결에게 부모 여섯 가지(스키마, 관계 종류 다섯)의 묶음 표를 읽어 `CatalogSession`이 든다(`GroupTable`). 묶음 표는 연결을 맺은 뒤 바뀌지 않으므로 한 번만 읽는다.
- 모델은 트리 연결이 열리면 묶음 표를 트리에 넣는다. 연결을 맺는 동안 기다린 불러오기는 스키마 목록과 `search_path`뿐이라, 관계 목록보다 묶음 표가 먼저 들어간다.
- 새 조회 `LoadTarget::Objects { schema, relation, group }`와 결과 `Loaded::Objects`. 트리 작업은 이것을 `Connection::objects`로 부른다.
- 24-9: 트리 작업이 시작하는 요청 번호가 늘기만 한다는 불변식을 주석으로 적고 `debug_assert`로 확인한다. `Begin::Cancelled => continue`가 이 불변식에 기댄다. 깨지면 뒤 요청이 앞 요청의 취소에 걸려 이벤트 없이 건너뛰어진다.

### 트리 저장소(`catalog_tree.rs`)

- 노드 종류 둘을 더했다.
  - `NodeKind::Group(묶음)`: 폴더. 노드 이름은 비어 있다.
  - `NodeKind::Object { detail, naming }`: 객체. 내용(`ObjectDetail`)은 `Box`에 둔다. 객체가 아닌 노드도 종류의 크기만큼 자리를 차지하므로, 관계 1만 개인 스키마의 노드를 작게 두려는 것이다. `Naming::Unnamed`면 노드 이름이 빈 글이다(SQLite 제약).
- 관계 목록을 넣을 때 스키마의 폴더를 앞에, 열 목록을 넣을 때 그 관계 종류의 폴더를 뒤에 둔다. 묶음 표가 비어 있으면 폴더가 없다(이전과 같은 트리).
- 폴더를 원하면 그 자리의 객체 조회가 나간다(스키마 폴더는 `relation: None`).
- 새로고침 앞뒤의 자식을 맞추는 열쇠(`MatchKey`)를 이름에서 종류별로 바꿨다.
  - 스키마·관계·열: 이름
  - 폴더: 묶음
  - 이름 있는 객체: 이름과 함수 인자(같은 이름으로 겹쳐 정의한 함수)
  - 이름 없는 객체: 내용
  - 열쇠까지 같은 것이 여럿이면(내용까지 같은 이름 없는 제약) 나온 차례끼리 맞춘다.
- 24-10: 사라진 노드는 번호를 다시 쓰지 않으려 칸을 남기되 이름을 놓는다. 자식 목록은 전부터 놓았다.
- 24-12: 트리 연결이 끊기면 원인 글자(트리 상태 행)와 함께 끊긴 그 조회의 실패 문구를 둔다. 끊긴 뒤의 요청과 다시 시도는 그 문구로 실패한다. 전에는 두 번째부터 드라이버 원문(`fake catalog lost` 같은)으로 바뀌었다.

### 행과 화면(`panel_rows.rs`, `connection_panel.rs`)

- 24-13: `PanelRow::Node.expandable: bool` → `fold: Fold { Expandable, Leaf }`. 폴더는 펼칠 수 있고 객체는 아니다.
- 24-13: `PanelLive.auto_expanded: bool` → `auto_expand: AutoExpand { Waiting, Done }`.
- 폴더 이름(`group_text`): 함수, 프로시저, 시퀀스, 제약, 인덱스, 트리거.
- 객체 행 오른쪽의 흐린 글(`object_detail_text`)
  - 함수 `(인자)`, 집계 `(인자) · 집계`, 윈도 `(인자) · 윈도`, 프로시저 `(인자)`, 시퀀스 없음
  - 인덱스 `기본 키 (열)`, `고유 (열)`, `(열)`
  - 제약 `기본 키 (열)`, `고유 (열)`, `외래 키 (열) → 스키마.관계`, `검사`, `배제`
  - 트리거 `BEFORE INSERT, UPDATE`, `INSTEAD OF DELETE`. 사건을 모르면 때만 보인다.
  - 이름 없는 객체는 이 글을 이름 자리에 보이고 흐린 글은 없다.
- 이름 넣기·복사(`name_text`): 함수·프로시저·시퀀스는 `스키마.이름`, 제약·인덱스·트리거는 이름만(따옴표는 방언 규칙). 폴더와 이름 없는 객체는 넣을 이름이 없다.
- Enter·두 번 누르기: 스키마와 폴더는 펼치거나 접고, 관계·열·객체는 이름을 넣는다. 이름 없는 객체는 아무것도 하지 않는다.
- 오른쪽 클릭 메뉴: 폴더는 새로고침만, 객체는 이름 복사만이다. 이름 없는 객체의 이름 복사는 꺼 둔 채로 보인다.

### 자동완성(`completion_items.rs`)

- 이름으로 자식을 찾을 때(`find_child`) 스키마와 관계만 본다. 폴더와 객체가 관계·열 찾기에 섞이지 않는다. 관계 후보와 열은 전부터 종류로 걸렀다.

### core

- `ObjectDetail`과 그 안의 타입에 `Hash`. 트리가 이름 없는 객체를 내용으로 맞출 때 쓴다.
- 24-13: `sql_check`의 `StatementArea.terminated: bool` → `ending: Ending { Semicolon, Open }`.

## 2. 계획과 달라진 점

- **24-10은 이름만 놓는다.** 칸 자체를 지우면 번호로 노드를 읽는 곳(그린 뒤 늦게 연 메뉴)이 사라진 칸을 만날 수 있어 칸은 남겼다. 열 타입과 객체 내용은 짧아 그대로 둔다.
- **24-12 확인을 화면 테스트로도 했다.** 구현계획서는 저장소 테스트만 적었다. 실패 행을 누르는 경로가 같은 문구를 보이는지 가짜 드라이버로도 본다.

## 3. 테스트와 확인 결과

테스트를 먼저 쓰고 구현 전에 컴파일하면 실패한다:

```
cargo check -p dadb-app --tests
error[E0004]: non-exhaustive patterns: `catalog_session::Loaded::Objects(_)` not covered
error[E0432]: unresolved import `crate::catalog_tree::GroupTable`
error[E0432]: unresolved imports `super::GroupTable`, `super::Naming`
error[E0599]: no method named `set_groups` found for struct `CatalogTree` in the current scope
error[E0599]: no variant named `Object` found for enum `NodeKind`
error[E0599]: no variant, associated function, or constant named `Group` found for enum `NodeKind` in the current scope
```

새 테스트

- 저장소(`catalog_tree.rs`)
  - `folders_come_before_relations_and_after_columns`: 스키마 폴더는 관계 앞, 테이블 폴더는 열 뒤, 뷰는 폴더가 없다.
  - `empty_group_table_means_no_folders`
  - `folder_loads_objects_of_its_place`: 스키마·관계 폴더의 조회, 객체는 자식이 없다.
  - `same_name_functions_keep_their_nodes`: 자리가 바뀌어도 인자로 맞춘다.
  - `unnamed_objects_match_by_what_they_are`: 내용으로 맞추고, 같은 내용은 차례로 맞춘다.
  - `refresh_reloads_expanded_folders`: 펼친 폴더는 다시 불러오고 접은 폴더는 `Stale`, 폴더 번호는 그대로다.
  - `group_table_reads_each_parent`
  - `removed_node_releases_its_name`(24-10)
  - `lost_connection_fails_new_requests`(24-12, 기대를 바꿈: 끊긴 뒤의 요청·다시 시도도 처음 실패 문구)
- 트리 작업(`catalog_session.rs`): `reads_groups_and_loads_objects`
- 행(`panel_rows.rs`): `folders_expand_and_objects_do_not`, `folder_routine_and_index_texts`, `constraint_and_trigger_texts`
- 자동완성: `folders_and_objects_stay_out_of_names`(관계 `함수`와 같은 이름의 함수)
- 화면(가짜 드라이버, `main_view/tests/tree_objects.rs`)
  - `folders_show_their_objects`: 폴더 이름, 객체 이름과 흐린 글, 펼치지 않은 폴더는 조회하지 않는다.
  - `object_names_are_inserted`: 폴더 두 번 누르기로 펼침, 함수 `public.add_one`, 인덱스 Enter로 `users_pkey`, 이름 복사
  - `unnamed_constraint_has_nothing_to_insert`: 이름 자리 `기본 키 (id)`, 두 번 누르기·Enter·꺼진 메뉴 항목이 에디터와 클립보드를 바꾸지 않는다.
  - `refresh_reloads_open_folders`: 폴더·관계·스키마 새로고침이 펼친 폴더를 다시 불러온다.
  - `retry_after_lost_keeps_failure_text`(24-12)

```
cargo test -p dadb-app -- catalog_tree:: panel_rows:: completion_items:: catalog_session::
test result: ok. 79 passed; 0 failed; 3 ignored; 0 measured; 691 filtered out

cargo test -p dadb-app -- tree_objects
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 773 filtered out
```

전체 확인:

```
cargo fmt --all                                         → 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings   → 경고 없음
cargo test --workspace --no-fail-fast                   → 결과 51묶음(테스트 바이너리 43개와 문서 테스트 8개), 1554 통과, 0 실패, 20 무시(측정용)
```

측정용 빌드(frame-probe)의 코드는 바꾸지 않았다. 측정용 빌드 확인은 측정 시나리오를 더하는 6단계에서 한다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 실제 앱 확인에서 새 폴더와 객체 행을 밝게·어둡게 찍는다. SQLite 연결이면 테이블에 제약·인덱스·트리거 폴더, 뷰에 트리거 폴더가 보여야 한다.
- 6단계 측정에서 노드 크기가 늘었는지 본다. `NodeKind`의 가장 큰 갈래는 전과 같은 열(`Column`)이다. 객체 내용은 `Box`에 두어 크기를 늘리지 않았다.
