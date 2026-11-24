# Task #18 1단계 보고서: `dadb-config` 프로필과 파일

| 항목 | 값 |
|---|---|
| 이슈 | #18 |
| 브랜치 | `task/18-connection-management` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_18.md](../plans/task_18.md) |
| 구현계획서 | [task_18_impl.md](../plans/task_18_impl.md) |
| 작성일 | 2026-11-24 |
| 승인 | 2026-11-24 (G3) |

## 1. 한 일

- **새 크레이트 `dadb-config`** (`crates/config`, 워크스페이스 멤버). core처럼 `#![warn(missing_docs)]`를 켰다.
- **`profile.rs`**
  - `ConnectionId(pub u64)`
    - 파일에는 10진 문자열로 쓰고 읽는다(TOML 정수는 `i64`다).
    - `new_unique(existing, now)`는 epoch 나노초로 만들고, 이미 있는 id면 1씩 올린다.
  - `PasswordStorage { Keychain, Ask }`: 파일에는 `"keychain"`, `"ask"`로 쓴다.
  - `ConnectionProfile`: id, 이름, 드라이버, 호스트, 포트, 사용자, DB, 비밀번호 저장 방식. 모르는 칸을 받지 않는다(`deny_unknown_fields`).
    - `target()`: `사용자@호스트:포트/DB`
    - `config(password)`: 드라이버에 넘길 `ConnectionConfig`를 만든다.
  - `ProfileInput`, `build_profile(id, driver, input)`
    - 검증은 app의 `config_from_fields`와 같다: 호스트는 비울 수 없고 포트는 1~65535다. 앞뒤 공백을 지운다.
    - 이름이 비면 연결 대상을 이름으로 쓴다.
  - `FieldError::text()`: 문구는 지금 화면과 같다.
  - `connection_label(config)`: app에서 옮겨 올 라벨 함수다. app은 3단계에서 이 함수로 바꾼다.
  - `SecretChange { Keep, Set(Password), Delete }`와 `secret_change(previous, next, typed)`: 수행계획서 3.2절 표 그대로다.
- **`file.rs`**
  - `parse_connections`
    - 먼저 TOML 표로 읽어 `version`을 본다. 없거나 정수가 아니거나 1보다 작으면 `Format`, 이 빌드(1)보다 크면 `NewerVersion`이다.
    - 그다음 모르는 칸을 받지 않는 구조체로 읽는다.
    - id가 겹치면 `Format`이다.
  - `render_connections`: 첫 줄 안내 주석, `version = 1`, `[[connections]]`. 실제 출력은 다음과 같다.

    ```toml
    # DA-DB 연결 목록. 비밀번호는 이 파일에 없고 OS 키체인에 있다.
    version = 1

    [[connections]]
    id = "1764000000000000001"
    name = '운영 "PG" \ 1'
    driver = "postgres"
    host = "localhost"
    port = 5432
    user = "postgres"
    database = "postgres"
    password = "keychain"
    ```

  - `load_connections(dir)`: 파일이 없으면 빈 목록이다.
  - `save_connections(dir, profiles)`
    - 폴더를 만들고, `connections.toml.{프로세스 id}.tmp`에 다 쓴 뒤(`sync_all`) 이름을 바꾼다.
    - 실패하면 임시 파일만 치우고 원래 에러를 돌려준다.
  - `default_config_dir()`: `dirs::config_dir()` 아래 `DA-DB`
  - `LoadError { Io, Syntax, NewerVersion { found }, Format }`, `SaveError { Io }`: 문구는 한국어다.
- **워크스페이스 의존성**: `serde`(derive), `toml` 1, `dirs` 6, `keyring-core` 1, `windows-native-keyring-store` 1, `tempfile` 3
  - 키체인 두 크레이트는 2단계에서 쓴다.
  - `Cargo.lock`에 새로 생긴 패키지는 `dadb-config`뿐이다. `toml` 1.2.1과 `dirs` 6.0.0은 이미 잠금 파일에 있었다. 다만 둘 다 GPUI의 매크로를 통해서만 들어와 있었으므로, app이 쓰기 시작하는 3단계부터 실행 파일에 들어간다.

## 2. 계획과 달라진 점

- **테스트를 몇 개 더했다**
  - `field_error_texts`: 문구 고정
  - `connection_id_displays_as_decimal`
  - `hand_written_file_is_read`: 손으로 쓴 파일 모양 그대로
  - `unknown_top_level_field_is_refused`: 맨 위의 모르는 칸
  - `load_error_names_the_problem`
  - 구현계획서의 `missing_version_is_refused`는 `missing_or_bad_version_is_refused`로 넓혔다. 빈 파일, `version` 없음, 문자열 `"1"`, `0`을 함께 본다.
- **Windows 시각 해상도**: Windows의 `SystemTime`은 100 ns 단위다. `new_unique_skips_existing_ids`의 시각을 100의 배수(1,200 ns)로 바꿨다. 1,234 ns는 1,200 ns로 잘려 처음에 실패했다. 실제 id도 100 단위로 커지지만 고유성에는 영향이 없다.
- **`render_connections`의 `# Panics` 절**: TOML로 바꾸는 일은 실패하지 않으므로 `expect`를 썼다. clippy `missing_panics_doc`이 걸려서, 패닉하지 않는 이유를 문서에 적었다([Rust 코딩 지침](../manual/rust_style.md) 8절).
- **실행 파일 크기**: app이 아직 이 크레이트를 쓰지 않아서 이번에는 재지 않았다. 계획대로 3단계에서 잰다.

## 3. 테스트와 확인 결과

`cargo test -p dadb-config`

```
test file::tests::missing_or_bad_version_is_refused ... ok
test file::tests::newer_version_is_refused ... ok
test file::tests::duplicate_ids_are_refused ... ok
test file::tests::hand_written_file_is_read ... ok
test file::tests::syntax_error_is_refused ... ok
test file::tests::round_trip_keeps_every_field ... ok
test profile::tests::build_profile_requires_host_and_numeric_port ... ok
test profile::tests::config_keeps_password_as_typed ... ok
test file::tests::unknown_field_is_refused ... ok
test profile::tests::connection_id_displays_as_decimal ... ok
test file::tests::rendered_file_starts_with_notice_and_version ... ok
test file::tests::unknown_top_level_field_is_refused ... ok
test profile::tests::connection_label_never_contains_password ... ok
test profile::tests::empty_name_becomes_target ... ok
test profile::tests::field_error_texts ... ok
test profile::tests::new_unique_skips_existing_ids ... ok
test profile::tests::secret_change_follows_the_table ... ok
test file::tests::missing_file_is_empty_list ... ok
test file::tests::save_then_load_returns_same ... ok
test file::tests::load_error_names_the_problem ... ok
test file::tests::save_failure_keeps_previous_file ... ok
test result: ok. 21 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
```

- 테스트를 먼저 쓰고 돌렸을 때는 타입이 없어 컴파일에 실패했다(`unresolved imports ... profile::ConnectionId` 등 5건).
- `cargo fmt --all`: 바뀐 것 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과(exit 0). 처음에는 `missing_panics_doc`, `duration_suboptimal_units` 두 건이 걸려 고쳤다.
- `cargo test --workspace`(Docker 29.0.1): 모두 통과. 크레이트별 결과 줄은 다음과 같다.

```
test result: ok. 74 passed; 0 failed; 0 ignored    (dadb-app)
test result: ok. 21 passed; 0 failed; 0 ignored    (dadb-config)
test result: ok. 26 passed; 0 failed; 0 ignored    (dadb-core)
test result: ok. 12 passed; 0 failed; 0 ignored    (dadb-driver-postgres 단위)
test result: ok. 6 passed; 0 failed; 0 ignored     (통합: cancel)
test result: ok. 5 passed; 0 failed; 0 ignored     (통합: connect)
test result: ok. 9 passed; 0 failed; 0 ignored     (통합: query)
test result: ok. 4 passed; 0 failed; 1 ignored     (통합: streaming, 측정용 1개 무시)
test result: ok. 2 passed; 0 failed; 0 ignored     (통합: types)
test result: ok. 1 passed; 0 failed; 0 ignored     (dadb-drivers)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계는 `ConnectionId`(필드 공개)로 키체인 항목 이름 `connection/{id}/password`를 만든다.
- 3단계에서 app의 `connection_bar.rs`를 지울 때, 검증은 `build_profile`, 라벨은 `connection_label`로 바꾼다. 문구는 같다.
- Windows에서 새 id는 100의 배수다. 화면이나 테스트에서 id 값을 가정하지 않는다.
