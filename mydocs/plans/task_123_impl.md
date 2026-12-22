# Task #123 구현계획서: 화면 상태와 설정 기억하기

| 항목 | 값 |
|---|---|
| 이슈 | #123 |
| 브랜치 | `task/123-remember-ui-state` |
| 마일스톤 | P3 |
| 수행계획서 | [task_123.md](task_123.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자가 Phase 3 이슈를 머지까지 이어서 진행하라고 지시했다 |

**목표:** 앱을 다시 열어도 탭의 연결, 옆 패널의 너비, 폴더의 펼침, 내보내기에서 고른 값이 그대로다.

## 공통 제약

- 앱을 여는 것만으로 DB에 연결하지 않고, 비밀번호를 묻지 않고, 키체인을 읽지 않는다.
- 파일 형식: `workspace.toml` 4, `layout.toml` 2, `settings.toml` 2. 옛 형식은 읽고 다음 저장 때 새 형식으로 쓴다. 옛 버전 번호의 파일에 새 칸이 있으면 읽지 않는다.
- 파일은 `dadb-io` 스레드에서 쓴다. 끌기는 끝날 때 한 번만 쓴다.
- 연결 이름, 호스트, SQL의 내용은 새로 남기지 않는다. 연결과 폴더는 id만 남긴다.

## 검토 시 주의할 점

1. 되살린 연결을 그사이 지웠다. 탭은 `연결 없음`이고, 실행하면 연결되어 있지 않다고 알린다 → 4단계 테스트
2. 연결 목록을 읽지 못한 실행에서 작업 공간을 저장해도 남긴 연결 id가 그대로다 → 4단계 테스트
3. 연결 목록을 읽기 전의 빈 목록 때문에 접은 폴더를 잊는다 → 2단계 테스트
4. 손으로 고친 너비가 범위를 넘는다(0, 매우 큰 값) → 2단계 테스트
5. 한 편집 탭에서 값 패널 너비를 바꾼 뒤 다른 편집 탭으로 가도 같은 너비다 → 2단계 테스트

---

## 1단계: 파일 형식

**파일**: `crates/config/src/workspace.rs`, `layout.rs`, `settings.rs`(테스트는 각 파일의 테스트 모듈)

- [ ] **1. 작업 공간 형식 4**: `SavedTab::connection: Option<ConnectionId>`. 10진 문자열로 쓴다(연결 목록 파일과 같다). 테스트: 왕복, 형식 3 이하에 `connection`이 있으면 거절, 형식 3을 읽으면 `None`
- [ ] **2. 화면 배치 형식 2**: `UiLayout`에 `value_panel: ValuePanelLayout { width: Option<u32>, open: Option<ValuePanelTab> }`, `object_panel_width: Option<u32>`, `collapsed_folders: Vec<FolderId>`를 더한다. `UiLayout`과 `LoadedLayout`은 `Copy`가 아니게 된다. `ValuePanelTab::{Value, Record}`. 테스트: 왕복, 형식 1을 읽으면 연결 패널 값이 그대로이고 새 칸은 처음 값, 형식 1에 새 칸이 있으면 `Invalid`
- [ ] **3. 설정 형식 2**: `Settings::export: ExportSettings { format, separator, encoding }`. 표 이름은 `[export]`. 테스트: 왕복, 형식 1을 읽으면 자동완성 값이 그대로이고 내보내기는 처음 값, 모르는 형식 이름이면 `Invalid`
- [ ] **4. 확인, 단계 보고서, 커밋**: `Task #123: 1단계 - 파일 형식`

## 2단계: 패널 너비와 폴더 펼침

**파일**: `crates/app/src/panel_layout.rs`, `value_panel.rs`, `result_panel.rs`, `main_view.rs`, `connection_panel.rs`, `main_view/tests/layout.rs`

- [ ] **1. 값 패널**: `ValuePanelState`에 너비를 더한다. 결과 패널마다 `ResizableState`를 두고, 끌기가 끝나면 전역의 너비를 바꾼다. 전역의 너비가 바뀌면 다른 결과 패널은 잰 너비를 비워(`ResizableState::clear`) 새 너비로 나눈다. `MainView`가 전역을 보고 열림, 탭, 너비가 바뀌면 배치 파일에 쓴다
- [ ] **2. 객체 패널**: `MainView`가 `ResizableState`를 들고, 끌기가 끝나면 `object_panel_width`를 쓴다. 닫았다 열어도 그 너비다
- [ ] **3. 너비 범위**: `panel_width(saved, default, range)`로 넓혀 세 패널이 함께 쓴다
- [ ] **4. 폴더**: 연결 패널이 접은 폴더로 시작하고(`ConnectionPanel::new`의 인자), 바뀌면 `PanelEvent::FoldersChanged`를 보낸다. `forget_removed_folders`는 목록을 읽은 뒤(`StoreState::Ready`)에만 지운다
- [ ] **5. 확인, 단계 보고서, 커밋**: `Task #123: 2단계 - 패널 너비와 폴더 펼침`

## 3단계: 내보내기에서 고른 값

**파일**: `crates/app/src/export_dialog.rs`, `result_panel.rs`, `settings.rs`, `main_view/tests/export.rs`

- [ ] **1. 처음 값**: 내보내기 창은 전역 설정의 형식, 구분자, 인코딩으로 열린다. 테이블 이름은 지금처럼 결과 패널이 기억한다. 범위는 기억하지 않는다
- [ ] **2. 남기기**: `저장 위치 고르기…`를 누르면 바뀐 값만 `save_settings`로 쓴다. 설정 창이 떠 있어도 서로의 값을 덮지 않는다(설정 창은 자동완성 값만 바꾼다). 테스트: 한 탭에서 고른 값이 다른 탭의 창에도 나온다, 설정 창을 연 채 내보내기를 고르고 [저장]해도 둘 다 남는다
- [ ] **3. 확인, 단계 보고서, 커밋**: `Task #123: 3단계 - 내보내기에서 고른 값`

## 4단계: 탭의 연결

**파일**: `crates/app/src/sql_tab.rs`, `sql_workspace.rs`, `main_view.rs`, `query_state.rs`, `main_view/tests/workspace.rs`

- [ ] **1. 남기기**: `SqlTab::saved`가 저장된 연결의 id를 넣는다(측정 모드 연결은 넣지 않는다). `set_connection`과 `forget_connection`은 탭의 연결이 바뀌었으면 작업 공간을 저장한다
- [ ] **2. 되살리기**: 되살린 탭의 `connection`은 `LiveKey::Saved(id)`다. 열린 연결을 만들지 않는다
- [ ] **3. 이름**: `connection_choices`는 열린 연결이 없으면 연결 목록에서 이름을 찾는다. 목록에도 없으면 `연결 없음`이다. id는 지우지 않는다
- [ ] **4. 실행했을 때**: 가리키는 연결이 있으면 "{이름}에 연결되어 있지 않다"고 알린다
- [ ] **5. 테스트**: 연결을 고른 탭 둘을 되살리면 이름이 보이고 드라이버는 불리지 않는다. 한 탭에서 연결하면 같은 연결을 가리키던 다른 탭도 바로 쓴다. 연결을 끊으면 다시 열어도 `연결 없음`이다. "검토 시 주의할 점" 1, 2
- [ ] **6. 확인, 단계 보고서, 커밋**: `Task #123: 4단계 - 탭의 연결`

## 5단계: 확인, 측정, 문서

**파일**: `mydocs/tech/architecture.md`, `mydocs/working/task_123_stage5.md`

- [ ] **1. 전체 확인**: fmt, clippy(측정용 빌드 포함), `cargo test --workspace`
- [ ] **2. 실제 앱**: 자식 세션에서 패널을 바꾸고 끈 뒤 다시 열어 화면을 견준다. 밝게·어둡게 찍는다
- [ ] **3. 측정**: 콜드 스타트와 대기 메모리를 앞 이슈의 빌드와 번갈아 잰다. 값 패널을 연 채로 시작하는 상태도 잰다
- [ ] **4. 문서, 단계 보고서, 커밋**: `Task #123: 5단계 - 확인과 문서`

## 마무리: 최종 보고서와 PR

- [ ] 최종 검토 → 최종 보고서 → push와 PR(`closes #123`) → CI → 머지
