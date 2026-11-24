# Task #18 4단계 보고서: 저장된 연결로 연결

| 항목 | 값 |
|---|---|
| 이슈 | #18 |
| 브랜치 | `task/18-connection-management` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_18.md](../plans/task_18.md) |
| 구현계획서 | [task_18_impl.md](../plans/task_18_impl.md) |
| 작성일 | 2026-11-24 |
| 승인 | 2026-11-24 (G3, 작업지시자 "그럼 그냥 여기서 진행해": 측정은 이 PC에서) |

## 1. 한 일

- **`connection_dialog.rs`: 비밀번호 묻기**
  - `PasswordPrompt`는 연결 이름, 가린 비밀번호 입력란, 묻는 이유를 든다.
  - `open_password_prompt`
    - 제목은 `{이름}에 연결`이다.
    - 이유가 있으면 `conn-prompt-reason`에 보인다.
    - 연결(`conn-prompt-connect`, Enter도 같다)을 누르면 친 비밀번호로 연결한다.
    - 취소(`conn-prompt-cancel`)하면 아무것도 바꾸지 않는다.
    - 연 직후 비밀번호 칸에 포커스를 준다.
    - 여기서 친 비밀번호는 저장하지 않는다.
- **`main_view.rs`: `connect_saved`를 채웠다(수행계획서 3.5절 그림)**
  - 키체인 방식
    - `read_password` 결과가 `Some`이면 연결한다.
    - `None`(항목 없음)이면 이유 없이 묻는다.
    - `Err`이면 `키체인에서 비밀번호를 읽지 못했다: {원인}`을 이유로 묻는다.
  - "연결할 때 묻기": 기다리던 키체인 읽기(`pending`)를 버리고 묻는다.
  - 묻는 동안 연결 상태는 바꾸지 않는다. 연결을 누르면 그때 지금 연결을 닫고 연결한다(`start_connect`).
  - `prompt: Option<Entity<PasswordPrompt>>`: 화면 테스트가 비밀번호를 채울 때 쓴다.
- **3단계에서 이미 만든 동작은 테스트로 고정했다**
  - 연결된 항목 편집: 세션과 상태를 그대로 둔다.
  - 연결된 항목 삭제: 연결을 끊고 실행 중이면 취소한다.
  - 없는 드라이버: 연결할 수 없다.
  - 겹친 연결 요청: 나중 것만 연결한다.
  - 측정 모드 연결: 목록과 키체인을 거치지 않는다.
  - #9 M-5: 연결된 상태에서 검증이 실패해도 연결 상태와 세션이 그대로다.

## 2. 계획과 달라진 점

- **테스트를 하나 더했다: `prompt_request_drops_pending_keychain_read`**
  - 계획의 `later_connect_request_wins`(A·B 둘 다 키체인)는 앞 요청을 버리지 않게 일부러 틀려도 통과했다. 키체인 읽기가 들어온 순서대로 끝나서 B가 늘 마지막에 이긴다.
  - 문제가 실제로 드러나는 경우는 "A(키체인)를 누른 직후 B(연결할 때 묻기)"다. 앞 요청을 버리지 않으면 B의 비밀번호를 묻는 동안 A가 뒤에서 연결된다.
  - 이 경우를 테스트로 더했고, 같은 방법으로 틀린 코드를 잡는 것을 확인했다(3절).
- **비밀번호 묻기가 떴는지는 `conn-prompt-connect` 버튼으로 본다.** 구현계획서의 `conn-prompt-password`는 입력란을 감싼 `div`의 id라 헤드리스 테스트가 찾지 못한다([GPUI 작업 시 주의](../manual/gpui_guide.md)). 입력란에는 접근성 이름 `비밀번호`를 붙였다.
- **실제 앱 확인은 `dadb-measure` 대신 새 컨테이너 `dadb-task18`로 했다.**
  - 포트 55433, 비밀번호는 실행마다 무작위로 만들고 화면·파일에 남기지 않았다. 끝나면 지웠다.
  - 5432 포트의 다른 컨테이너(`tqm-postgres`, 다른 프로젝트)는 건드리지 않았다.
  - 화면 조작은 UI Automation과 시스템 입력으로 하는 일회용 스크립트로 했다. 저장소에는 넣지 않았다.
- **구현계획서의 확인 명령 `cmdkey /list:connection*`는 쓰지 않았다.** 2단계와 같은 이유로 `cmdkey /list` 전체에서 항목 이름을 찾았다.

## 3. 테스트와 확인 결과

**처음 실패 확인**
- 테스트를 먼저 더한 뒤에는 `prompt` 필드가 없어 컴파일에 실패했다(`error[E0609]: no field prompt on type &MainView`).
- 어느 테스트가 새 기능 때문에 실패하는지 가리려고, 비밀번호를 채우는 도우미만 잠깐 빈 몸체로 바꿔 3단계 코드로 돌렸다.
  - 비밀번호 묻기 테스트 4개(`ask_storage_*`, `missing_keychain_*`, `keychain_read_failure_*`, `cancelling_prompt_*`)는 실패했다(대화상자가 뜨지 않음).
  - 나머지 7개는 통과했다. 3단계에서 이미 만든 동작이다.

**테스트가 실제로 잡는지 확인**(코드를 일부러 틀렸다가 되돌림)

| 틀린 코드 | 테스트 | 결과 |
|---|---|---|
| 연결된 항목을 지울 때 연결을 끊지 않음 | `deleting_connected_profile_disconnects` | 실패(`left: Connected { name: "로컬 PG" }`, `right: Disconnected`) |
| 키체인 읽기를 `pending`에 두지 않고 떼어 냄(`detach`) | `later_connect_request_wins` | **통과**(위 2절의 이유) |
| "연결할 때 묻기"에서 기다리던 읽기를 버리지 않음 | `prompt_request_drops_pending_keychain_read` | 실패(`left: Connected { name: "A" }`, `right: Disconnected`) |

**`cargo test -p dadb-app`**: 97개 모두 통과했다. 이번 단계 테스트는 다음과 같다.

```
test main_view::tests::ask_storage_prompts_and_connects ... ok
test main_view::tests::cancelling_prompt_keeps_current_connection ... ok
test main_view::tests::deleting_connected_profile_disconnects ... ok
test main_view::tests::editing_connected_profile_keeps_session ... ok
test main_view::tests::empty_saved_password_connects_without_prompt ... ok
test main_view::tests::invalid_edit_while_connected_keeps_connection ... ok
test main_view::tests::keychain_read_failure_prompts_with_reason ... ok
test main_view::tests::later_connect_request_wins ... ok
test main_view::tests::missing_keychain_entry_prompts ... ok
test main_view::tests::probe_connect_bypasses_store ... ok
test main_view::tests::prompt_request_drops_pending_keychain_read ... ok
test main_view::tests::unknown_driver_cannot_connect ... ok
test result: ok. 97 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.47s
```

**공통 확인**
- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과(exit 0)
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과(exit 0)
- `cargo test --workspace`(Docker 29.0.1): 모두 통과

  ```
  test result: ok. 97 passed; 0 failed; 0 ignored    (dadb-app)
  test result: ok. 34 passed; 0 failed; 0 ignored    (dadb-config)
  test result: ok. 26 passed; 0 failed; 0 ignored    (dadb-core)
  test result: ok. 12 passed; 0 failed; 0 ignored    (dadb-driver-postgres 단위)
  test result: ok. 6 passed; 0 failed; 0 ignored     (통합: cancel)
  test result: ok. 5 passed; 0 failed; 0 ignored     (통합: connect)
  test result: ok. 9 passed; 0 failed; 0 ignored     (통합: query)
  test result: ok. 4 passed; 0 failed; 1 ignored     (통합: streaming, 측정용 1개 무시)
  test result: ok. 2 passed; 0 failed; 0 ignored     (통합: types)
  test result: ok. 1 passed; 0 failed; 0 ignored     (dadb-drivers)
  ```

**실제 앱 확인**: release, `postgres:18-alpine`, `DADB_CONFIG_DIR`는 `target/measure/task18-real-20261124-163618/config`

```
입력 방법: 비밀번호=키 입력, 사용자=SetValue, 연결 이름=SetValue, 포트=SetValue, 호스트=SetValue, DB=SetValue
파일에 이름이 있다: 통과
파일에 비밀번호가 없다: 통과
자격 증명 관리자에 connection/1795505780584282000/password.DA-DB: 통과
재시작 뒤 목록에 남음: 통과
상태 '연결됨: 로컬 테스트': 통과
SELECT 1 → 1행 × 1열: 통과
앱 창이 뒤로 밀려 다시 앞으로 가져온다(전경 창: 24318276)
실패 문구: 연결 실패: password authentication failed for user "postgres" (SQLSTATE 28P01)
실패 문구에 28P01: 통과
실패 문구에 비밀번호 없음: 통과
파일에서 사라짐: 통과
자격 증명 관리자에서 사라짐: 통과
```

- 흐름: 새 연결 대화상자로 저장(이름 `로컬 테스트`, 비밀번호는 키체인) → 앱 재시작 → 목록 항목 두 번 클릭으로 연결 → 에디터에서 `SELECT 1`, Ctrl+Enter → 편집으로 비밀번호를 틀리게 바꿔 다시 연결 → 삭제
- 항목 12개가 모두 통과했다. 스크립트가 마지막에 찍은 "판정" 줄은 일회용 스크립트의 변수 이름 실수로 잘못 나왔다. 실패 개수 변수에 실패 문구를 덮어썼다.
- 끝난 뒤 자격 증명 관리자의 `DA-DB` 항목은 0개였고, 컨테이너는 지웠다.
- 캡처(`1-form`, `2-connected`, `3-wrong-password`, `4-deleted`)는 위 폴더에 있다(커밋하지 않음).
- **앞선 두 번의 시도**
  - 첫 시도는 잘못된 비밀번호 단계에서 앱 창이 맨 앞이 아니어서 스크립트가 멈췄다.
  - 둘째 시도는 삭제 확인을 대화상자가 나타나는 중에 눌러 클릭이 무시됐다. 삭제 단계만 DB 없이 따로 돌려 보니 정상이었다. 그래서 대화상자가 다 뜬 뒤(0.6초) 누르게 고쳤다.
  - 두 번 모두 남은 키체인 항목은 스크립트가 지웠고, 컨테이너도 지웠다.
- **알게 된 것**
  - 확인 대화상자 안의 버튼(`DialogAction` 안)은 UI Automation `InvokePattern`이 없다. 마우스 클릭으로는 눌린다. 패널 버튼과 `+ 새 연결`에는 `InvokePattern`이 있다.
  - 가린 비밀번호 입력란은 `ValuePattern.SetValue`가 듣지 않아 키 입력으로 넣었다. 나머지 입력란은 `SetValue`로 들어갔다.
  - 연결에 실패해도 결과 표에는 이전 연결의 마지막 결과(`SELECT 1`)가 남는다. #9부터 있던 동작이다(세션을 버릴 때 다 받은 결과는 지우지 않는다).
  - 두 실행 모두 같은 단계(`SELECT 1` 직후 목록 항목 클릭)에서 다른 창(핸들 24318276)이 맨 앞에 와 있었다. 앱이 포커스를 넘긴 것인지는 확인하지 못했다. 한글 입력 확인(`check_ime.ps1`)은 키를 보낼 때마다 맨 앞인지 보므로, 5단계 전체 실행에서 다시 나오면 원인을 본다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 연결 흐름은 이제 수행계획서 3.5절과 같다. 5단계는 측정 스크립트와 `check_ime.ps1`에 예시 설정 폴더를 넘기고 측정한다.
- 확인 대화상자의 버튼은 UI Automation으로 누를 수 없다. 5단계 스크립트가 대화상자 버튼을 눌러야 하면 마우스 클릭을 쓰고, 대화상자가 다 뜬 뒤에 누른다.
- 측정 모드 연결은 목록·키체인을 거치지 않는 것을 테스트로 고정했다(`probe_connect_bypasses_store`).
