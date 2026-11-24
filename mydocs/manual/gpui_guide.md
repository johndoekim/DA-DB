---
kind: guide
status: active
canonical: mydocs/manual/gpui_guide.md
last_verified: 2026-11-25
---

# GPUI 작업 시 주의

GPUI나 GPUI Kit 코드를 작성하거나 고치기 전에 읽는다.

- **이름**: gpui-component는 GPUI Kit으로 이름이 바뀌었다(저장소 `longbridge/gpui-kit`). 앱은 `gpui-kit` 크레이트 하나만 의존한다. 이 크레이트가 GPUI(`gpui-pre`), GPUI Component, 기본 에셋을 함께 가져오므로 코드에서는 `gpui_kit::...`로 쓴다.
- **의존성 고정**: crates.io의 정확한 버전으로 고정하고(`gpui-kit = { version = "=0.10.0", ... }`) `Cargo.lock`을 커밋한다. `gpui-kit`이 짝이 맞는 GPUI 스냅샷(`gpui-pre`)을 정확한 버전으로 함께 가져온다.
  - 버전 올리기는 별도 커밋으로 분리해 깨진 곳만 고친다.
  - 막히는 버그가 릴리스되지 않은 main에만 고쳐져 있으면 그때 git `rev` 고정으로 바꾼다.
  - 헤드리스 UI 테스트용 `test-support` 기능은 `[dev-dependencies]`에서만 켠다.
  - 이렇게 정한 이유는 [Task #6 수행계획서 3.1절](../plans/task_6.md#31-의존성-고정-cratesio-정확한-버전)에 있다.
- **문서가 부족하다**: API를 추측해서 쓰지 말 것. 다음을 먼저 확인한다.
  - 받아 둔 크레이트 소스: `~/.cargo/registry/src/*/gpui-component-<버전>/src`. `gpui-kit-<버전>/tests/integration`의 UI 테스트는 실제 사용 예로 읽을 수 있다.
  - GPUI Kit 저장소의 `story` 크레이트(전체 컴포넌트 갤러리)와 `examples/`(기능별 예제 크레이트, 예: 코드 에디터는 `example-editor`)
  - Zed 소스
- **대용량 표는 `DataTable`을 쓴다**: 2026년 2월에 `Table`이 `DataTable`로 이름이 바뀌고, `Table`은 단순 표 요소가 됐다.
  - 빠르게 스크롤하면 매 프레임 보이는 셀을 모두 새로 그린다. 셀 비용을 줄이는 방법은 [Task #7 4단계 보고서](../working/task_7_stage4.md)에서 쟀다.
    - 셀 문자열은 열에 보일 만큼만 만든다.
    - `render_td`에서 셀마다 요소를 감싸지 않는다. 말줄임 같은 글자 스타일은 `render_tr`의 행에 한 번 주면 셀이 물려받는다.
    - Windows에서는 표에 한글과 영문이 모두 있는 글꼴(맑은 고딕)을 지정했다. 한글과 영문을 한 글꼴로 맞춰 보이게 하려는 것이다. 성능 효과는 1회 시험에서만 보였고 5회 측정으로는 확인되지 않았다([문제 기록](../troubleshootings/datatable_large_window_scroll.md)).
  - 프레임 작업 시간을 볼 때는 단계별 시간(layout, prepaint, paint)의 분포도 본다. 큰 창에서 넘은 프레임은 셀 비용이 아니라 간헐적인 7~10ms 정지였다(같은 문제 기록).
- **tokio 연동**: GPUI는 자체 executor를 쓴다. `tokio-postgres`처럼 tokio 기반인 드라이버는 별도 tokio 런타임에서 돌리고 결과를 채널로 GPUI 쪽에 넘긴다(#9, `crates/app/src/runtime.rs`, `session.rs`).
  - 런타임은 첫 연결 때 만든다. `runtime::spawn`이 돌려주는 `DbTask`는 GPUI 작업에서 기다릴 수 있고, 버리면 tokio 작업도 중단한다. `tokio::sync` 채널은 런타임에 묶이지 않아 GPUI 쪽에서 기다릴 수 있다.
  - 화면을 바꾸는 이벤트 처리는 `cx.spawn_in(window, ...)`과 `update_in`으로 받아 창이 필요한 일(에디터 커서 옮기기)도 한다.
  - **헤드리스 테스트**: `run_until_parked`는 tokio 스레드에서 끝나는 일을 기다리지 않는다. GPUI Kit의 `wait_for`는 테스트 시계로 기다려 마찬가지다. `cx.executor().allow_parking()`을 켜고, 조건이 맞을 때까지 `run_until_parked`와 짧은 실제 대기를 되풀이한다(`main_view.rs` 테스트의 `settle`).
- **입력란을 쓸 수 없게 할 때는 요소에 넘긴다**: `Input` 요소는 그릴 때마다 요소의 `disabled` 값(기본 `false`)을 상태에 덮어쓴다(`gpui-component` `input/input.rs`의 `state.set_disabled(self.disabled, cx)`). 상태의 `set_disabled`만 부르면 다음 그리기에서 풀린다. `Input::new(&state).disabled(...)`로 넘긴다(#19에서 찾았다. #18의 비밀번호 입력란이 이 때문에 막히지 않았다).
- **헤드리스 테스트에서 요소 찾기**: `find(id)`는 `Input`, `Button`, `Label` 같은 컴포넌트만 찾는다. 일반 `div`의 id는 경로에만 남는다. 화면 문구를 확인하려면 `Label`로 그리고 `find(id).value()`로 읽는다. 입력란은 `aria_label`로 이름을 붙이면 UI Automation(`scripts/check_ime.ps1`)에서도 찾을 수 있다.
- **표 열을 바꾸면 `TableState::refresh`**: delegate의 열 정보를 바꾼 뒤 `refresh`를 부르지 않으면 표가 열 정의(머리글, 너비)를 다시 만들지 않아 셀이 그려지지 않는다.
- 같은 스택을 쓰는 DBDelve의 구현을 참고하는 건 괜찮다. 다만 라이선스를 확인하기 전에는 코드를 복사하지 않는다.

입력 컴포넌트나 에디터를 바꿨다면 [한글(IME) 체크리스트](ime_checklist.md)로 확인한다.
