# Task #147 구현계획서: 화면 배치와 크기 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #147 |
| 브랜치 | `task/147-layout-polish` |
| 수행계획서 | [task_147.md](task_147.md) |
| 작성일 | 2026-12-25 |
| 승인 | 2026-12-25 작업지시자가 머지까지 이어서 진행하라고 지시했다 |

모든 단계는 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과해야 한다.

## 1단계: 글자 크기와 대화상자

**바꿀 파일**

- `crates/app/src/main_view.rs`: 창의 뿌리에 14px. 기록 창의 단추 줄.
- `crates/app/src/dialog_style.rs`(새 파일): `open_dialog(window, cx, build)`(바탕 글자 14px로 여는 함수. 대화상자 모두가 이것으로 연다), `dialog_body()`(본문 덩어리 사이 12px), `main_action(button)`(늘어나지 않는 주 단추), `footer_gap()`(왼쪽 일과 오른쪽 단추 사이).
- 대화상자를 여는 파일 모두: 위 둘을 쓴다. 본문의 간격을 맞춘다.
- `crates/app/src/confirm_dialog.rs`: 위험한 SQL의 미리 보기를 고정폭 글꼴로.

**테스트**

- 다섯 창의 주 단추 너비가 같은 창의 취소 단추와 비슷하다(창 너비의 절반보다 작다).
- 위험한 SQL 확인 창에서 까닭과 SQL이 겹치거나 붙지 않는다.

## 2단계: 연결 패널

**바꿀 파일**

- `crates/app/src/connection_panel.rs`: 아래 단추 줄, 연결됨 점.
- `scripts/capture_app.ps1`, `scripts/check_ime.ps1`: 연결을 기다리는 이름(바뀌면).

**테스트**

- 이 탭이 쓰는 연결을 고르면 `다시 연결`, 아니면 `연결`이다.
- 창 너비 900(패널 200px)에서 네 단추가 모두 패널 안에 있다.

## 3단계: 창의 크기와 위치

**바꿀 파일**

- `crates/config/src/layout.rs`: `WindowLayout { x, y, width, height, state }`, 형식 3.
- `crates/app/src/window_place.rs`(새 파일): `place(saved, screens)`(남긴 자리를 지금 모니터에 맞추는 순수 함수), `saved_place(bounds)`(창 경계를 저장할 값으로 바꾸기).
- `crates/app/src/main.rs`: 창을 열 때 쓴다.
- `crates/app/src/main_view.rs`: 창이 바뀌면 잠깐 뒤에 저장한다.

**테스트**

- 형식 1·2의 파일을 읽는다. 형식 2라면서 `[window]`가 있으면 틀린 파일이다. 왕복.
- 모니터 안, 모니터 밖, 일부만 걸침, 너무 작음, 모니터보다 큼.
- 창 크기를 바꾸면 파일에 남고, 최대화하면 되돌아갈 크기가 남는다.

## 4단계: 결과 표의 행 높이와 작은 것

**바꿀 파일**

- `crates/app/src/result_panel.rs`: 행 높이. 스크롤을 재고 정한다.
- `crates/app/src/theme.rs`: 주석 색.
- `crates/app/src/value_panel.rs`: 머리 높이.

**테스트**

- 두 테마에서 주석 색의 대비가 4.5 이상이다.
- 값 패널의 탭 줄과 표 머리글의 위쪽이 같은 높이다.

## 5단계: 실제 앱 확인, 측정, 문서

- 두 테마에서 화면과 대화상자를 찍는다. 창 크기를 바꾸고 껐다 켜서 되돌아오는지 자식 세션에서 확인한다.
- 콜드 스타트·대기 메모리·스크롤을 `main`과 번갈아 잰다. 한글 입력 확인.
- 단계 보고서, 최종 보고서, 로드맵.
