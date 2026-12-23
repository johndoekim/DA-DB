# Task #124 1단계 보고서: 연결 테스트의 비밀번호

| 항목 | 값 |
|---|---|
| 이슈 | #124 |
| 브랜치 | `task/124-usability-polish` |
| 마일스톤 | P3 |
| 수행계획서 | [task_124.md](../plans/task_124.md) |
| 구현계획서 | [task_124_impl.md](../plans/task_124_impl.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 1. 한 일

비밀번호를 연결할 때 묻는 연결도 비밀번호를 넣고 테스트한다.

1. `연결 테스트`를 누르면 대화상자 안에 `테스트에 쓸 비밀번호` 칸이 열리고 포커스가 간다. 이때는 서버에 연결하지 않는다.
2. 값을 넣고 단추를 다시 누르거나 Enter를 치면 그 값으로 시도한다. Enter로 연결이 저장되지 않는다.
3. SSH 비밀번호나 키 암호도 묻기로 뒀으면 칸이 함께 열린다.

친 값은 저장하지 않고 대화상자를 닫으면 버린다. 키체인에 저장하기로 바꾸면 칸과 값이 바로 사라진다. 결과 글에는 비밀값이 없다.

## 2. 계획과 달라진 점

비워 두면 비밀번호가 "없이"가 아니라 "빈 비밀번호로" 시도한다. 실제로 연결할 때 묻는 창을 비워 둔 것과 같게 맞췄다. 안내 글도 그렇게 적었다.

## 3. 테스트와 확인 결과

| 볼 것 | 테스트(`main_view::tests::connection_test`) |
|---|---|
| 칸만 연 누름은 서버에 가지 않고, 넣은 값으로 연결하고, 저장해도 그 값이 남지 않는다 | `asked_password_is_taken_in_dialog` |
| 비워 두면 빈 비밀번호로 시도한다 | `empty_asked_password_is_tried` |
| Enter는 테스트다 | `enter_in_asked_password_runs_the_test` |
| 실패 글에 비밀번호가 없다 | `asked_password_stays_out_of_the_result` |
| 키체인에 두기로 바꾸면 칸이 사라진다 | `saving_password_closes_the_asked_field` |
| SSH 비밀번호는 따로 묻는다 | `asked_ssh_password_gets_its_own_field` |

앱 테스트 전체의 결과는 [3단계 보고서](task_124_stage3.md)에 있다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

없음
