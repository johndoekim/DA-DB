# Task #158 2단계 보고서: 연결된 행 목록과 새 탭

| 항목 | 값 |
|---|---|
| 이슈 | #158 |
| 브랜치 | `task/158-related-rows` |
| 마일스톤 | P4 |
| 수행계획서 | [task_158.md](../plans/task_158.md) |
| 구현계획서 | 수행계획서 5절에 합쳤다(간소 경로) |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- 셀 메뉴의 `연결된 행 열기…`와 `F4`. 트리 연결(`LoadTarget::Links`)에서 열의 출처, 가진 외래 키, 참조하는 외래 키를 읽어 목록 창(`linked_rows.rs`)에 보인다. 고른 셀의 열이 든 외래 키가 맨 앞이고 미리 골라져 있어, 외래 키 셀에서 `F4`, `Enter`면 바로 열린다.
- 고르면 데이터 보기(#154)와 같은 길로 새 탭에서 `SELECT * FROM 스키마.이름 WHERE 열 = 값;`을 실행한다. 보던 탭과 결과는 그대로다.
- 그렇게 연 탭을 고른 채로 닫으면 연 탭으로 돌아간다(`SqlTab::opened_from`). 작업 공간 파일에는 남기지 않는다.
- 열 수 없는 줄은 흐리게 두고 까닭을 보인다: 열이 결과에 없음, 겹친 열의 값이 다름, NULL, 값 대신 타입 이름만 받음.
- README의 기능과 단축키, 아키텍처 문서, 로드맵을 고쳤다.

## 2. 계획과 달라진 점

- **고정한 결과에서는 열지 않는다.** 고정 탭은 다른 연결에서 받은 결과일 수 있어, 지금 연결에서 열면 다른 DB의 행이 보인다.
- **답이 오기 전에 다른 탭으로 갔으면 창을 띄우지 않는다.** 하던 일을 끊지 않으려는 것이다.
- 파일 이름을 `links_dialog.rs`에서 `linked_rows.rs`로, `result_panel/links.rs`에서 `result_panel/linked.rs`로 바꿨고, 화면을 잇는 코드는 `main_view/linked.rs`에 나눴다.

## 3. 테스트와 확인 결과

```text
dadb-app
test main_view::tests::linked::nothing_linked_or_failed_lookup_is_told ... ok
test main_view::tests::linked::late_answer_does_not_interrupt_another_tab ... ok
test main_view::tests::linked::read_only_connection_opens_linked_rows ... ok
test main_view::tests::linked::f4_and_enter_open_target_and_closing_returns ... ok
test main_view::tests::linked::menu_opens_referencing_rows ... ok
test main_view::tests::linked::refusals_do_not_ask_the_server ... ok
test main_view::tests::linked::edited_and_null_values ... ok
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 1507 filtered out; finished in 3.99s
```

전체 확인(Windows, Linux) 결과는 최종 보고서에 적는다. 실제 앱 화면은 자식 세션 로그인이 필요해 찍어 보지 않았다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

없음(마지막 단계)
