# Task #27 6단계 보고서: 연결 설정의 두 모양(core·config)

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

연결 설정을 네트워크 DB와 파일 DB 두 모양으로 넓혔다(수행계획서 3.11절). 화면은 지금처럼 네트워크 모양만 만들고, DB 고르기와 파일 칸은 7단계다.

**core**
- `ConnectionConfig { target: Target, access }`, `Target::{Network(NetworkTarget), File(FileTarget)}`, `TargetKind::{Network, File}`, `Target::kind()`. `NetworkTarget`은 지금까지의 칸(호스트, 포트, 사용자, 비밀번호, DB, TLS)이고, `FileTarget`은 경로 하나다.
- `Driver::name()`, `Driver::target_form() -> TargetForm`, `TargetForm::{Network(NetworkDefaults), File}`, `NetworkDefaults { port, user, database }`.
- `Transport::Local`(네트워크를 거치지 않는 연결).
- `ConnectError::UnsupportedTarget`("이 드라이버로 열 수 없는 연결 대상입니다").

**드라이버**
- PostgreSQL: `PostgreSQL`, `Network { 5432, "postgres", "postgres" }`. MySQL: `MySQL/MariaDB`, `Network { 3306, "root", "" }`. 둘 다 `Target::File`을 받으면 `UnsupportedTarget`.
- MySQL 연결 계층(`establish`, `handshake`)과 취소 핸들은 `NetworkTarget`을 받는다.

**config**(연결 목록 파일 형식 4)
- `ConnectionProfile { id, name, driver, target: ProfileTarget, access, tag }`, `ProfileTarget::{Network(NetworkProfile), File { path }}`. `ConnectionProfile::network()`, `password_storage()`(파일은 `None`), `config(Option<Password>)`.
- `ProfileInput.kind`, `ProfileInput.path`, `FieldError::EmptyPath`("파일 경로를 입력한다"). 이름을 비우면 연결 대상(파일은 경로)을 이름으로 쓴다.
- 연결 라벨: 네트워크는 DB가 비면 `/DB`를 붙이지 않는다(`root@localhost:3306`), 파일은 경로.
- `secret_change(previous, next: Option<PasswordStorage>, typed)`: 키체인 항목이 있던 연결이 비밀번호 없는 대상이 되면 항목을 지운다.
- 파일: `FORMAT_VERSION = 4`. 파일 항목은 `path`만 두고 네트워크 칸을 두지 않는다. 섞이면 `{n}번째 연결: path와 host를 함께 쓸 수 없다…`, 네트워크 항목에 칸이 빠지면 `{n}번째 연결: {칸} 칸이 없다`로 읽지 않는다. 형식 3 파일은 그대로 네트워크 항목으로 읽고 다음 저장 때 형식 4로 쓴다. 측정 예시 파일(`scripts/fixtures/measure_connections.toml`)도 형식 4로 올렸다.

**app**(동작은 그대로)
- 연결 흐름: `password_storage()`가 `None`(파일)이면 비밀번호를 얻지 않고 바로 연결한다(화면에서 파일 연결을 만드는 길은 7단계).
- 상태 줄: `Transport::Local`이면 암호화 표시 없이 `연결됨: 이름`(읽기 전용이면 ` · 읽기 전용`).
- 연결 에러 문구: `UnsupportedTarget` → "연결 설정이 드라이버와 맞지 않는다. 연결을 새로 만든다". 읽기 전용 실패 문구를 DB에 매이지 않게 고쳤다: "읽기 전용을 걸지 못했다. 연결 풀러나 프록시를 거친다면 세션 설정(PostgreSQL은 시작 매개변수 options)을 넘기도록 설정한다".
- 대화상자·측정 연결·가짜 드라이버·시험 코드가 새 모양을 쓴다. 가짜 드라이버는 `가짜 DB`, 네트워크 모양이다(7단계에서 이름과 모양을 바꿀 수 있게 한다).

## 2. 계획과 달라진 점

- **시험 코드의 설정 바꾸기**: PostgreSQL·MySQL 통합 테스트는 `config.tls = …`처럼 칸을 바꾸는 곳이 많아, 시험 도우미(`tests/common/mod.rs`)에 `NetConfig` trait(`net()`, `net_ref()`)을 두고 그 자리들을 기계적으로 바꿨다. 크레이트 안 MySQL 시험은 `NetworkTarget`을 바로 쓴다.
- **읽기 전용 실패 문구**: 계획에 없던 변경이다. 지금 문구("시작 매개변수(options)")는 PostgreSQL에만 맞아 MySQL 연결에서 틀린 안내가 된다. app에 DB 이름 분기를 두지 않고 두 DB에 맞는 한 문구로 고쳤다.
- `secret_change`의 `next`가 `Option`이 됐다(파일 대상).
- 작업 중 시험 코드를 고치는 스크립트가 함수 반환 타입(`-> ConnectionConfig {`)까지 리터럴로 읽어 시험 파일을 망가뜨렸다. git에서 되돌리고 반환 타입을 빼는 규칙으로 다시 돌렸다. 앱 파일 셋은 손으로 고쳤다. 최종 결과는 컴파일과 시험으로 확인했다.
- 5단계 커밋에서 `cargo fmt`를 마지막에 돌리지 않아 `tests/keywords.rs`·`catalog.rs`의 줄 맞춤이 이 커밋에 들어 있다.

## 3. 테스트와 확인 결과

새·고친 시험
- core: `password_is_hidden_in_debug`(새 모양), `target_kinds`
- config `profile.rs`: `file_profile_needs_path`, `file_profile_label_is_path`, `network_label_without_database`, `file_config_has_no_password`, `config_keeps_password_as_typed`(`None`이면 빈 비밀번호), `secret_change_follows_the_table`(파일 대상 두 줄 추가)
- config `file.rs`: `version_3_file_becomes_version_4`, `version_4_file_with_file_entry_is_read`(쓴 파일에 네트워크 칸이 없음, 다시 읽어도 같음), `mixed_entry_is_refused`(4가지), `network_entry_missing_field_is_refused`, `newer_version_is_refused`(형식 5), 측정 예시 파일(형식 4)
- 드라이버: `file_target_is_unsupported`(PostgreSQL `tests/connect.rs`, MySQL `tests/query.rs`)
- app: `local_transport_has_no_encryption_mark`, `connect_error_texts`(문구 둘)

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
cargo test --workspace --no-fail-fast
  처음: dadb-app 397 passed; 1 failed(connect_error_texts — 일부러 고친 읽기 전용 문구, 시험 기대값을 고침)
  그 밖 모두 ok: dadb-core 146, dadb-config 60, dadb-driver-mysql 39+4+2+3+…, PostgreSQL 전부
cargo test -p dadb-app
  test result: ok. 399 passed; 0 failed; 4 ignored
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 7단계: 대화상자가 `Driver::target_form()`으로 칸을 고르고 `ProfileInput.kind`·`path`를 채운다. 가짜 드라이버에 이름과 모양을 줄 수 있게 한다. 레지스트리에 MySQL을 등록한다.
- 8단계 아키텍처 문서: 연결 설정(두 모양), 연결 목록 파일 형식 4, `Transport::Local`, `UnsupportedTarget`.
