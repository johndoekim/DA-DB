# Task #65 5단계 보고서: 확인과 문서

| 항목 | 값 |
|---|---|
| 이슈 | #65 |
| 브랜치 | `task/65-completion-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_65.md](../plans/task_65.md) |
| 구현계획서 | [task_65_impl.md](../plans/task_65_impl.md) |
| 작성일 | 2026-12-09 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 1.1 실제 앱 확인(자식 세션, release, 임시 PostgreSQL 18)

- 임시 컨테이너(무작위 비밀번호, 끝난 뒤 지움, 포트 47000)에 스키마 둘을 만들었다.
  - `big`: 테이블 5,000개
  - `sales`: `orders`, `order_items`, `customers`
- 처음에는 한 `DO` 블록으로 만들다가 잠금 한도(`max_locks_per_transaction`)에 걸렸다. 문장마다 따로 실행(`\gexec`)해 만들었다.
- 측정 연결(`-Connect`)과 에디터 글 시드(스크래치, 저장소에 넣지 않음)로 띄웠다.

| 캡처 | 조작 | 확인한 것 |
|---|---|---|
| `t65-wait2`(어둡게) | 트리에서 `big`을 고르고 오른쪽 키로 펼친 뒤, 에디터 `SELECT * FROM sales.` 끝에서 `o` | 25-19: `big`의 테이블 5,000개가 트리에 펼쳐지고, 그사이 기다린 `sales`의 관계 셋이 메뉴에 채워졌다(`order_items`, `orders`, `customers`) |
| `t65-star-menu`(밝게) | `SELECT *` 바로 뒤에서 Ctrl+Space | 25-12: 열을 불러온 뒤 "열 6개로 펼치기 · 모든 열" 메뉴가 떴다 |
| `t65-star-done`(밝게) | 위에서 Enter | `SELECT o.id, o.customer_id, o.total, c.id, c.name, c.email FROM sales.orders o JOIN sales.customers c …` |
| `t65-cte`(어둡게) | `WITH recent AS (SELECT id, total AS amount FROM sales.orders) SELECT * FROM recent WHERE recent.` 끝에서 `a` | 25-14: `amount · CTE · recent` |

- 첫 캡처(`t65-wait`)에서는 `big`을 눌러 고르기만 해 펼쳐지지 않았다. 오른쪽 키(`ExpandRow`)를 더해 다시 찍었다.
- `capture_app.ps1`에 단계 두 가지를 더했다.
  - 키 `space`, `period`(`.`): Ctrl+Space와 `.`을 보내려고
  - `wait:<밀리초>`: 메뉴가 늦게 채워지기를 기다렸다 Enter를 누르려고

### 1.2 한글 입력(`check_ime.ps1 -Connect … -Container …`, 자식 세션)

- 값 비교 케이스가 모두 통과했다. 에디터 C1~C10, 검색칸, 대화상자 입력란이다.
- 에디터 C9(`SELECT 1 AS ` 뒤 한글 조합 중 Ctrl+Enter)는 서버에서 실행한 SQL도 `SELECT 1 AS 한글`이다. 열 별칭 자리(25-10)가 메뉴를 띄우지 않아도 그대로다.
- C10 캡처에 `sel`로 뜬 메뉴가 보인다. 문장 맨 앞에서 소문자로 쳐서 `select`(소문자)다(25-13).
- 조합 표시(C1 캡처의 밑줄 그은 `한ㄱ`)는 지금과 같다.

### 1.3 25-18 Microsoft IME "Shift+Space로 한/영 전환"(코드 확인)

- 앱(`crates/app`)과 GPUI Kit 입력란(`gpui-base`·`gpui-component`의 input)에는 `shift-space` 바인딩이 없다. 공백 바인딩은 단추·체크박스·팝오버에만 있다.
- 설정이 켜져 있으면 IME가 Shift+Space를 먹어 앱에 키가 오지 않는다. 꺼져 있으면 Shift+Space는 공백 글자로 들어간다.
- 공백 글자는 메뉴를 닫고 후보를 넣지 않는다(기존 테스트 `space_closes_menu`). 어느 쪽도 메뉴를 띄우거나 후보를 넣지 않는다.
- 자식 세션은 같은 사용자라 IME 설정을 바꾸면 작업지시자의 입력도 바뀐다. 그래서 설정은 바꾸지 않았다.
- 설정을 켠 상태로 직접 볼 때: Windows 설정 > 시간 및 언어 > 언어 > 한국어 > Microsoft 입력기 > "Shift+Space로 한/영 전환"을 켜고, 에디터에서 `sel`로 메뉴를 띄운 뒤 Shift+Space를 누른다. 메뉴가 닫히거나 그대로이고 후보가 들어가지 않으면 된다.

### 1.4 문서

- `mydocs/tech/architecture.md` "자동완성" 절
  - 구성에 `scope`, `StatementIndex`, `KeywordCase`를 더했다.
  - 맥락: 중첩 주석, 함수 괄호의 `FROM`, `FOR/DO/ON UPDATE`, `DISTINCT ON`, `*` 자리, 보이는 관계(쿼리 블록, CTE·파생 테이블과 그 열)
  - 보이고 넣기: 공백 규칙, 키워드 대소문자, `*` 펼치기
  - 띄우기: 열 별칭 자리. 이름 불러오기: 실패만 끝났으면 다시 채우지 않음
  - 성능: 커서 문장만 나누기와 측정값
- `mydocs/manual/child_session.md`: 캡처 키(`ctrl+space`, `period`)
- `scripts/capture_app.ps1`: 위 1.1

### 1.5 바이너리 크기

- main(`a1dfb4d`) 53,124,608 B → 이 브랜치(`5b29907`) 53,170,688 B: +46,080 B(+0.09%). release, 같은 도구 사슬.
- 새 의존성은 없다. 범위 판정과 검사점 코드다.

## 2. 계획과 달라진 점

- `capture_app.ps1`에 키 두 개와 `wait:` 단계를 더했다(계획에 없음). 실제 앱에서 Ctrl+Space, `.`, 늦게 채워지는 메뉴를 확인하려고 더했다.
- 25-19는 계획대로 실제 앱에서 봤다. 다만 트리와 자동완성이 같은 트리 연결의 조회를 기다리는 순서는 화면으로 볼 수 없다. 두 쪽이 모두 채워지는 것만 확인했다(순서는 화면 테스트 `tree_view_keeps_load_after_completion_withdraws` 등이 지킨다).

## 3. 테스트와 확인 결과

- 위 1.1~1.3
- 코드는 4단계 커밋에서 바꾸지 않았다(스크립트와 문서만). 전체 테스트는 4단계 결과(통과 1,419)를 그대로 본다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 검토, 최종 보고서, PR
