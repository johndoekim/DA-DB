# Task #69 5단계 보고서: 테스트 빈틈과 실제 앱 확인

| 항목 | 값 |
|---|---|
| 이슈 | #69 |
| 브랜치 | `task/69-ddl-object-info` |
| 마일스톤 | P2 |
| 수행계획서 | [task_69.md](../plans/task_69.md) |
| 구현계획서 | [task_69_impl.md](../plans/task_69_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 테스트 빈틈

1~4단계를 돌아보고 화면 시험을 더하거나 넓혔다(`main_view/tests/object_panel.rs`).

| 빈틈 | 시험 |
|---|---|
| 패널 요청이 연결 끊김으로 실패할 때 트리에 끊김을 남기는 길(`note_failure`)을 화면에서 본 적이 없다 | `lost_connection_fails_request_and_tree`: 에러를 보이고, 트리 상태 줄이 끊겼다고 보이고, 새로고침이 꺼진다. 끊긴 뒤 다른 관계를 열면 보내지 않고 원인을 보인다 |
| 겹쳐 정의한 함수의 인자가 화면에서 드라이버까지 가는지 | `function_opens_with_its_arguments`: `ddl:public:Functions:add_one(n integer)`로 부르고, 머리 줄이 `함수 add_one(n integer)`, 없는 DDL은 사라졌다고 알린다 |
| 스키마에서 Alt+Enter | `alt_enter_opens_object_ddl`에 더함: 패널이 열리지 않고 DDL·정보 조회가 없다 |
| 다시 연결한 뒤의 패널 | `disconnect_keeps_text_without_refresh`에 더함: 다시 연결해도 패널은 옛 연결의 것이라 새로고침이 꺼진 채다 |
| 새 탭에 열기 뒤 포커스 | `copy_and_open_in_new_tab`에 더함: 새 탭의 에디터로 간다 |
| 실제 앱에서 찾은 아래 결함 | `unnamed_object_row_uses_full_width` |

새 시험은 고친 코드를 되돌리면 실패하는지 봤다(3절).

### 실제 앱(자식 세션, `capture_app.ps1 -Seed scripts/fixtures/tree_seed`)

릴리스 빌드로 찍었다. 캡처는 저장소에 넣지 않는다(`target/screen/<시각>/`). 테마를 정하지 않은 캡처는 OS 설정(어둡게)이다.

| 확인 | 단계 | 결과 | 캡처 |
|---|---|---|---|
| 정보 보기(어둡게) | `트리 운영\|연결\|rclick:orders\|정보 보기` | 작업 영역 오른쪽에 패널. `테이블 main.orders`, 탭 `열 제약 인덱스 트리거 DDL`, `행 수 – · 크기 –`(SQLite, `sqlite_stat1` 없음), 열 넷 | `20261210-140449` |
| DDL 보기, 복사, 다른 프로그램(밝게) | `rclick:orders\|DDL 보기\|복사\|clipboard` | SQL 색, 줄 번호, 긴 줄 접기, `소유자·권한·정책은 넣지 않는다`. 다른 프로세스가 테이블·인덱스 둘·트리거 둘의 DDL 전체를 읽었다 | `140512` |
| Alt+Enter(객체) | `orders\|key:right\|인덱스\|key:right\|key:down\|key:alt+enter` | `인덱스 orders_customer`, 둘째 줄 `main.orders`, 탭 줄 없이 DDL | `140539` |
| 닫기 | `정보 보기\|닫기` | 패널이 사라지고 작업 영역이 넓어진다 | `140552` |
| 연결 패널 너비 | 위 넷과 아래의 접근성 사각형 비교 | 패널을 열든 닫든 `+ 새 연결` 225,39,84,32, `main` 16,133,293,30으로 같다 | 위 넷 |
| 새 탭에 열기와 Ctrl+Enter(읽기 전용·운영) | `트리 운영\|연결\|rclick:order_totals\|DDL 보기\|새 탭에 열기\|key:ctrl+enter` | 새 탭 `새 SQL 3`이 `트리 운영`을 쓴다(운영 띠, `탭 2`). 첫 문장을 그 연결에서 실행해 `view order_totals already exists` | `140615` |
| 새 탭에 열기와 Ctrl+Enter(쓰기, 밝게) | `트리 쓰기\|연결\|…` 같은 단계 | 새 탭이 `트리 쓰기`를 쓰고 같은 에러가 서버에서 온다 | `140627` |
| 묶음 탭 | `정보 보기\|제약` | 이름 없는 제약이 이름 자리에 설명으로 보인다. **외래 키 설명이 160 px에서 잘렸다**(아래 결함) | `140651` |
| 고친 뒤 묶음 탭(밝게) | 같은 단계 | `외래 키 (customer_id) → main.customers`가 다 보인다 | `141118` |

캡처를 찍을 때 앱의 메모리는 106~114 MB(Private Bytes)였다. DDL 탭을 연 캡처가 114 MB로 가장 컸다. 판정용 측정은 6단계에서 한다.

**찾은 결함**: 목록 줄은 이름에 160 px까지 주고 나머지를 흐린 설명에 준다. 이름 없는 객체는 설명을 이름 자리에 두고 설명 칸이 비어, 긴 설명이 160 px에서 잘렸다. 설명이 없는 줄은 이름이 줄 너비를 다 쓰게 고쳤다(`object_panel.rs`의 `list_row`).

**못 한 것**

- **경계 끌기**: `capture_app.ps1`에 끌기 단계가 없다. 객체 패널과 작업 영역 사이 경계(`work-split`)를 끌어 너비를 바꾸는 것은 보지 못했다. GPUI Kit 나눔의 끌기 코드는 연결 패널 경계와 같다.
- **한글 조합**: 자식 세션에서 한글 입력 모드로 바꾸면 원래 세션과 함께 쓰는 사용자 설정이 바뀔 수 있어 하지 않았다. 패널 에디터가 한글 조합·입력으로 바뀌지 않는 것은 화면 시험(`typing_in_panel_editor_changes_nothing`)으로 봤다.
- **PostgreSQL·MySQL 실제 서버**: 자식 세션 확인은 SQLite(`tree_seed`)로 했다. 서버 DB의 DDL·정보 조회는 2·3단계 통합 시험(Docker)으로 봤다. 측정용 PostgreSQL 컨테이너는 6단계 측정에서 쓴다.
- **큰 DDL**: 1 MiB를 넘는 DDL은 화면 시험(`long_ddl_is_cut_in_panel_only`)으로 봤다. 실제 앱의 메모리는 6단계에서 큰 테이블로 잰다.

## 2. 계획과 달라진 점

- 실제 앱 확인에서 결함 하나(이름 없는 객체 줄 너비)를 찾아 이 단계에서 고쳤다.
- 새 탭에 열기 뒤 실행은 계획의 "임시 DB" 대신 `tree_seed`의 SQLite 파일을 썼다. 확인은 그 연결에서 실행되는지까지라 DB를 바꾸지 않는 실패(이미 있는 뷰)로 충분했다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-app --bin dadb-app object_panel: 20 passed(4단계 17에 새 시험 셋)
되돌림 확인
  catalog_model의 note_failure 부르기를 빼면: lost_connection_fails_request_and_tree FAILED, 되돌림
  list_row가 늘 이름 너비를 줄이면: unnamed_object_row_uses_full_width FAILED(160px), 되돌림
cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings: 통과
cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings: 통과

cargo test --workspace --no-fail-fast -- --test-threads=4
→ 결과 54묶음(테스트 바이너리 46개와 문서 테스트 8개), 1622 통과, 0 실패, 20 무시(측정용)

cargo test -p dadb-app --features frame-probe --target-dir target/frame-probe
test result: ok. 830 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out
```

문서 확인(C1~C4): C1은 전부터 있던 항목(템플릿과 지난 단계 보고서)뿐이고 C2~C4는 없다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 6단계 측정은 이 단계의 릴리스 빌드(줄 너비 수정 포함)로 한다.
