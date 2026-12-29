# Task #189 구현계획서: 글자 크기, 날짜·숫자 형식, 테마 고르기

| 항목 | 값 |
|---|---|
| 이슈 | #189 |
| 수행계획서 | [task_189.md](task_189.md) |
| 작성일 | 2026-12-30 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1단계: 표시 형식과 설정 파일

**파일**: `crates/core/src/value.rs`, `crates/core/src/value/format.rs`(새), `crates/config/src/settings.rs`

- `DisplayFormat { date: DateOrder, digits: DigitGrouping }`. 몇 바이트의 `Copy` 값이고 기본값은 지금 형식이다
- `Value::display_text`에 `DisplayFormat`을 넘긴다. `write_plain`과 `edit_text`는 고치지 않는다
- 자르는 글자 수(`max_chars`)는 형식을 적용한 글로 센다
- 설정 형식 8: `[display]`에 `theme`, `editor_font`, `editor_size`, `results_font`, `results_size`, `date`, `digits`. 크기가 8~32 밖이면 잘못된 파일로 본다(다른 항목과 같은 규칙)

**시험**: 형식마다 음수, 0, 소수, 지수, 64비트를 넘는 정수, 기원전, 다섯 자리 연도, 시간대 오프셋. 배열과 JSON 안의 값은 그대로다. `write_plain`과 `edit_text`가 형식과 상관없이 같다. 옛 형식의 파일

## 2단계: 테마, 글꼴, 크기

**파일**: `crates/app/src/{main_view,kit,theme,sql_editor,result_panel,value_panel,shortcuts}.rs`, `crates/app/src/fonts.rs`(새)

- 테마: 확인용 환경 변수, 설정, OS 순서로 정한다. 설정이 바뀌면 바로 다시 정한다
- 에디터: GPUI Kit `Editor`의 `font_family`와 `text_size`로 준다. 줄 높이는 컴포넌트가 크기에 맞춘다
- 결과 표: `DataTable`의 줄 높이(`Size::Size`)와 셀의 글자 크기를 함께 준다. 셀에 만들 글자 수(`CHAR_WIDTH_PX`)와 처음 열 너비도 크기에 비례한다. 빨리 넘길 때 그리는 막대의 자리도 맞춘다
- 글꼴: 저장한 글꼴이 설치되어 있는지는 창을 띄운 뒤 백그라운드에서 본다. 있으면 바꾼다. 없으면 기본 글꼴로 두고 설정 창에 알린다
- 단축키: #188의 표에 `view.larger`, `view.smaller`, `view.reset_size`를 더한다. 자리는 에디터와 결과 표다

**시험**: 설정과 OS의 바뀜에 따른 테마, 크기에 따른 줄 높이와 글자 수, 단축키가 포커스가 있는 쪽만 바꾸는지, 8과 32에서 멈추는지

## 3단계: 설정 창

**파일**: `crates/app/src/settings_dialog.rs`, `settings_dialog/display.rs`(새), `crates/app/src/{result_panel,value_panel}.rs`, `result_panel/edit.rs`

- `화면` 묶음: 테마, 에디터 글꼴과 크기, 결과 표 글꼴과 크기, 날짜 형식, 천 단위 구분. 날짜와 숫자는 고른 형식의 예를 옆에 보인다
- 글꼴 목록은 이 묶음을 처음 열 때 읽는다. 목록에서 글로 찾는다
- 결과 표와 값 패널의 `행` 탭이 같은 형식을 쓴다. 저장 충돌 창은 값을 글자마다 견주는 곳이라 지금 형식 그대로 둔다
- "복사, 편집, 내보내기에는 쓰지 않습니다"를 형식 아래에 적는다

**시험**: 저장하면 열린 결과 표가 바로 바뀐다. 취소하면 그대로다. 복사와 셀 편집의 글은 바뀌지 않는다. 화면 읽기 이름

## 4단계: 확인과 문서

- 화면 PNG: 크기 8·32, 어두운 테마, 영어
- `main`과 번갈아 콜드 스타트, 대기 메모리, 10만 행 스크롤(기본 형식, 바꾼 형식)
- README, `architecture.md`, `roadmap.md`, 최종 보고서
