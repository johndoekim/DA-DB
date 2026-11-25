# Task #20 4단계 보고서: 운영·읽기 전용 표시

| 항목 | 값 |
|---|---|
| 이슈 | #20 |
| 브랜치 | `task/20-safety-guards` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_20.md](../plans/task_20.md) |
| 구현계획서 | [task_20_impl.md](../plans/task_20_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "쭉 진행" 지시(2026-11-25)로 멈추지 않고 진행 |

## 1. 한 일

- **편집 대화상자**(`connection_dialog.rs`)
  - DB 칸 아래에 체크 상자 두 개를 뒀다. 각각 아래에 설명 한 줄이 있다.
    - `운영 DB`(`conn-form-production`): "목록과 작업 영역에 빨간색으로 보인다"
    - `읽기 전용`(`conn-form-read-only`): "DB가 쓰기를 거절한다. 실수를 막는 장치이고 DB 권한을 대신하지 않는다"
  - `set_production`: 켜면 읽기 전용도 켠다. 작업지시자가 정한 B안이다. 끄면 읽기 전용은 그대로 둔다.
  - `set_read_only`
  - 체크 상자 부분은 `render_marks`로 뗐다. `render`가 100줄을 넘어 clippy `too_many_lines`에 걸렸기 때문이다.
- **연결 패널**(`connection_panel.rs`)
  - `ConnectionStatus::Connected`에 `access`, `tag`. 둘 다 연결할 때의 값이다.
  - 상태 줄: 읽기 전용이면 `연결됨: {이름} · TLS · 읽기 전용`
  - 목록 항목
    - 운영이면 이름 앞에 `운영` 표시를 붙인다(`("conn-tag", i)`, 테마 위험 색 배경).
    - 읽기 전용이면 연결 대상 뒤에 ` · 읽기 전용`을 붙인다.
    - 목록은 저장된 설정을 보인다.
  - `needs_reconnect(profile, status)`(순수 함수)
    - 연결된 항목의 저장된 `access`·`tag`가 연결할 때와 다르면 상태 줄 아래에 `다시 연결하면 반영된다`를 보인다.
  - `production_band_text(name, access)`(순수 함수): 운영 띠 문구
  - `SAFETY_NOTICE`("테스트용 DB에만 연결한다(안전 장치 없음)")와 `conn-notice`를 지웠다.
- **메인 화면**(`main_view.rs`)
  - 운영 연결에 연결된 동안 에디터 위에 빨간 띠를 둔다(`prod-band`). 문구는 `운영 · {이름} · 읽기 전용` 또는 `· 쓰기 가능`이다.
  - `start_connect`가 연결 이름과 표시를 `ConnectLabel`로 받는다.
    - 저장된 연결은 프로필의 값을 쓰고, 측정 모드 연결은 `Untagged`다.
    - 인자가 8개가 되어 clippy `too_many_arguments`에 걸려 묶었다.
  - 상태의 `access`는 세션(`Session::access()`)에서 받는다.
- **세션**: `Session::access()`를 화면이 쓰기 시작해 2단계의 임시 lint 예외를 지웠다. `dialect()`의 예외는 5단계에서 지운다.

## 2. 계획과 달라진 점

- **실제 앱 확인을 5단계로 옮겼다.**
  - 실제 PostgreSQL에 저장된 연결로 붙어 확인하려면 UI Automation 작업 스크립트가 필요하다. 그 스크립트가 할 일은 목록 항목 누르기, 비밀번호 넣기, SQL 실행이다.
  - 5단계 확인 창도 같은 스크립트로 확인한다. 따로 짜지 않으려고 합쳤다.
  - 표시 자체는 이 단계 헤드리스 테스트가 확인한다.
- **`status_shows_read_only`의 연결은 TLS 연결이다.**
  - 계획은 `Disable` 연결의 `· 암호화 안 됨 · 읽기 전용`을 봤다.
  - 새 연결 대화상자의 기본 TLS가 "가능하면"이라 가짜 드라이버에서 `· TLS · 읽기 전용`이 된다. 그대로 확인했다.
  - 평문 + 읽기 전용 문구는 `connection_panel` 단위 테스트 `status_texts`가 확인한다.
- **`window_has_no_safety_notice`**: 안내가 없는 것만 보면 패널이 안 그려진 경우에도 통과한다. 그래서 상태 줄(`conn-status`)이 있는지도 함께 본다.

## 3. 테스트와 확인 결과

**실패 확인** (구현 전)

```
$ cargo test -p dadb-app --no-run
error[E0432]: unresolved import `super::needs_reconnect`
error[E0559]: variant `ConnectionStatus::Connected` has no field named `access`   (14곳)
error[E0559]: variant `ConnectionStatus::Connected` has no field named `tag`   (14곳)
error[E0599]: no method named `read_only_checked` found for reference `&ConnectionForm` in the current scope   (2곳)
error[E0599]: no method named `set_production` found for mutable reference `&mut ConnectionForm` in the current scope   (4곳)
error[E0599]: no method named `set_read_only` found for mutable reference `&mut ConnectionForm` in the current scope   (3곳)
error: could not compile `dadb-app` (bin "dadb-app" test) due to 38 previous errors
```

**통과**

```
$ cargo test -p dadb-app
test result: ok. 119 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.79s
```

- 새 테스트
  - `connection_panel` 단위: `needs_reconnect_compares_access_and_tag`. `status_texts`에 읽기 전용 두 줄을 더했다.
  - `main_view` 헤드리스
    - `production_turns_on_read_only_in_dialog`, `turning_off_production_keeps_read_only`
    - `saved_access_reaches_driver`
    - `list_shows_production_and_read_only`
    - `production_band_shows_only_while_connected_to_production`
    - `status_shows_read_only`
    - `editing_connected_profile_shows_reconnect_hint`
  - `window_shows_safety_notice`는 `window_has_no_safety_notice`로 바꿨다.
- 기존 테스트가 직접 만든 `ConnectionStatus::Connected` 단언 9곳에 `ReadWrite`·`Untagged`를 채웠다.

**변이 확인**: `set_production`에서 읽기 전용을 켜는 줄을 빼면 두 테스트가 실패한다. `production_turns_on_read_only_in_dialog`와 `turning_off_production_keeps_read_only`다. 되돌리면 통과한다.

**전체 확인**
- `cargo fmt --all`
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
  - 처음에는 `too_many_lines`(대화상자 `render`)와 `too_many_arguments`(`start_connect`)에 걸렸다. 1절처럼 고쳤다.
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- `cargo test --workspace`(Docker): 모두 통과, 실패 0
  - app 119, config 52, core 35(+1 무시), 드라이버 단위 17, 드라이버 목록 1
  - 통합 테스트: 취소 6, 연결 5, 쿼리 9, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 2

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 확인 창은 `ConnectionStatus::Connected`의 `name`과 `tag`로 첫 줄을 만든다.
- 5단계 실제 앱 확인에 이 단계의 표시 확인을 함께 넣는다. 목록, 상태 줄, 운영 띠, 읽기 전용 연결의 쓰기 거절 문구를 본다.
- 성능 측정(6단계): 첫 화면에서 안내 문구 하나가 빠졌다. 운영 띠는 운영 연결에서만 그려지므로 측정 연결에서는 그려지지 않는다.
