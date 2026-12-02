# Task #27 7단계 보고서: DB 고르기 화면과 등록

| 항목 | 값 |
|---|---|
| 이슈 | #27 |
| 브랜치 | `task/27-mysql-driver` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_27.md](../plans/task_27.md) |
| 구현계획서 | [task_27_impl.md](../plans/task_27_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | G1 때의 지시 "응 A로 쭉 진행하자 푸쉬 전까지 ㅇㅇ"에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

새 연결 대화상자에서 DB를 고르게 했고, MySQL 드라이버를 레지스트리에 등록했다(수행계획서 3.12절). app 코드는 드라이버 이름을 모르고, 드라이버 크레이트를 직접 의존하지 않는 것도 그대로다.

**레지스트리**
- `mysql = ["dep:dadb-driver-mysql"]`, `default = ["postgres", "mysql"]`. 목록 순서는 PostgreSQL, MySQL/MariaDB다.

**app**
- 새 모듈 `driver_choice.rs`: `DriverChoice { id, name, form }`(`DriverChoice::of(&dyn Driver)`), `match_driver(drivers, profile) -> DriverMatch::{Usable, Missing, Mismatch}`, `row_target_text`(연결 행 둘째 줄). 패널의 연결 버튼, 행 두 번 누르기·Enter, `MainView`의 연결 흐름이 같은 판단을 쓴다.
- 대화상자(`connection_dialog.rs`)
  - 맨 위 `DB` 칸. 새 연결은 `conn-form-driver` 선택 상자(처음 값은 첫 드라이버), 편집은 `conn-form-driver-fixed` 이름표다. 이 빌드에 없는 드라이버의 연결을 편집하면 id를 이름으로 보인다.
  - 드라이버 모양대로 칸을 그린다. 네트워크는 지금 칸(호스트, 포트, 사용자, 비밀번호, DB 이름, TLS, CA 파일), 파일은 `conn-form-path`(`파일`)와 `conn-form-browse`(`찾아보기…`, OS 파일 열기 창에서 파일 하나). 운영 DB·읽기 전용은 두 모양에 같다.
  - DB를 바꾸면 포트·사용자·DB 이름 칸 가운데 앞 드라이버의 기본값 그대로인 칸만 새 기본값으로 바꾼다. 파일 모양으로 바꿨다 돌아와도 네트워크 칸의 값은 남는다.
  - 저장할 때 드라이버 id와 모양(`ProfileInput.kind`, `path`)은 폼에서 읽는다. 대화상자 제목(새 연결 / 연결 편집)은 편집인지로 정한다.
- 패널: 연결 행 둘째 줄이 `{드라이버 이름} · {연결 대상}`(읽기 전용이면 앞에 `읽기 전용 · `)이다. 프로필 모양이 드라이버 모양과 다르면(손으로 고친 연결 목록) 연결 버튼을 끄고 `연결 설정이 드라이버와 맞지 않는다: {driver}`를 보인다.
- 연결 흐름: 파일 모양은 비밀번호를 얻지 않고 바로 연결한다(6단계). 이번에 모양이 다르면 연결하지 않는 판단을 더했다.
- 가짜 드라이버: `FakeDriver::with_form(id, name, form)`. 파일 모양이면 경로만 받아 `Transport::Local`로 연결하고, 모양이 다른 설정은 `UnsupportedTarget`이다. `FakeDriver::default()`는 지금과 같다(`fake`, `가짜 DB`, 네트워크 5432).

## 2. 계획과 달라진 점

- **DB 이름 칸 이름**: 계획은 새 선택 칸을 `DB`로 정했는데, 지금 데이터베이스 이름 칸도 `DB`라 한 대화상자에 같은 이름표가 둘 생긴다. 선택 칸은 계획대로 `DB`로 두고 데이터베이스 이름 칸을 `DB 이름`으로 바꿨다. 한글 입력 자동 확인(`scripts/check_ime.ps1`)은 입력란을 접근성 이름으로 찾으므로 대상 이름을 `DB 이름`으로 고쳤다(그대로 두면 `DB` 선택 상자를 찾는다). [IME 체크리스트](../manual/ime_checklist.md)와 [성능 측정](../manual/perf_measurement.md) 6.2절의 대상 목록도 고쳤다.
- **찾아보기 버튼 문구**: 계획 표는 `찾아보기`인데, 같은 대화상자의 CA 파일 버튼이 `찾아보기…`라서 그것과 맞췄다.
- **입력란 찾기**: GPUI Kit 시험 도구는 `.test_support()`를 붙인 요소만 id로 찾는다. 대화상자 입력란 줄(`field()`와 포트 칸)에 붙였다. 붙이기 전에는 "호스트 칸이 없다"는 확인이 늘 참이라 아무것도 확인하지 못했다.
- **시험 도우미 `set_driver`**: 선택 상자가 고를 때처럼 값을 바꾸고 `Confirm` 이벤트를 보낸다. 폼은 실제와 같은 구독으로 받는다. `driver_index`를 일부러 망가뜨리면 시험 두 개가 실패하는 것을 확인했다.
- **대화상자 제목**: 지금은 원래 비밀번호 저장 방식이 있으면 편집으로 봤는데, 파일 연결은 그 값이 없어 편집해도 "새 연결"로 보일 뻔했다. 편집인지로 정한다.

## 3. 테스트와 확인 결과

새 시험
- `driver_choice.rs`(순수): `profile_opens_with_driver_of_same_id_and_shape`, `row_text_names_driver_or_reason`
- `main_view.rs`(화면 없이, 가짜 드라이버 셋: `가짜 PG` 5432/postgres/postgres, `가짜 MySQL` 3306/root/빈 DB, `가짜 파일`): `driver_select_lists_drivers_in_order`, `changing_driver_updates_untouched_defaults`, `file_driver_shows_path_field`, `empty_path_is_refused`, `file_connection_does_not_ask_password`(비밀번호 대화상자 없이 `Transport::Local`로 연결, 상태 줄 `연결됨: 로컬 파일`, 키체인 항목 없음, 파일에 `path`), `edit_shows_fixed_driver`, `mismatched_target_cannot_connect`, `row_shows_driver_name`
- 레지스트리: `drivers_are_registered_in_order`(`["postgres", "mysql"]`, `["PostgreSQL", "MySQL/MariaDB"]`)

처음 실행(구현 전): 레지스트리 시험은 `mysql` 기능이 없어 돌지 않았고(0 tests), app 시험은 `with_form`·`set_driver` 등이 없어 컴파일되지 않았다.

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
cargo test -p dadb-drivers   # 1 passed
cargo test -p dadb-app       # 409 passed; 0 failed; 4 ignored
cargo test --workspace --no-fail-fast   # 종료 코드 0, 실패 없음
  dadb-app 409, dadb-config 60, dadb-core 146, dadb-drivers 1, dadb-driver-net 4
  dadb-driver-mysql 39 + cancel 8 + catalog 2 + keywords 4 + query 5 + read_only 7 + streaming 2 + types 3
  dadb-driver-postgres 31 + cancel 8 + catalog 11 + connect 8 + query 15 + read_only 4 + streaming 6 + tls 16 + types 7
```

**화면 확인**(자식 세션, 릴리스 빌드)
- `target/screen/20261202-200612/dialog_first.png`: 새 연결 대화상자. 맨 위 `DB` 칸이 `PostgreSQL`, 포트 5432, 사용자·DB 이름 `postgres`.
- `target/screen/20261202-200640/dialog_db_open.png`: DB 칸을 연 모습. `PostgreSQL`, `MySQL/MariaDB` 순서.
- `target/screen/20261202-200822/dialog_mysql.png`: 키보드(아래, Enter)로 `MySQL/MariaDB`를 고른 뒤. 포트 3306, 사용자 `root`, DB 이름 빈칸으로 바뀌었다.
- 선택 상자의 항목은 UI Automation에 이름으로 보이지 않아 `capture_app.ps1 -Invoke`로 고를 수 없다. 작업용 복사본(저장소 밖)에 키 누르기 단계를 더해 찍었다. 저장소의 스크립트는 그대로다.
- 파일 모양 칸은 이 빌드에 파일 드라이버가 없어 실제 앱에서 볼 수 없다. 화면 없는 시험으로만 확인했다.

**실행 파일 크기**(릴리스, `dadb-app.exe`)

| 빌드 | 크기 |
|---|---|
| MySQL 등록 전(`default = ["postgres"]`) | 45,667,328바이트 |
| MySQL 등록 뒤 | 46,138,880바이트 |
| 차이 | +471,552바이트(약 460 KiB, +1.0%) |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 8단계: 실제 앱으로 MySQL 9.7·MariaDB 12.3에 연결해 확인하고, 측정(시작 시간, 메모리, 스크롤, 취소)을 MySQL이 등록된 빌드로 한다. IME 체크리스트에 대화상자의 새 입력란(경로)은 파일 드라이버가 없어 실제 앱에 보이지 않는다.
- 아키텍처 문서: `DriverChoice`와 `match_driver`(app이 드라이버 목록을 다루는 곳), 대화상자의 모양별 칸.
