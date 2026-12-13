# Task #74 1단계 보고서: DBeaver 파일 읽기와 변환

| 항목 | 값 |
|---|---|
| 이슈 | #74 |
| 브랜치 | `task/74-dbeaver-import` |
| 마일스톤 | P2 |
| 수행계획서 | [task_74.md](../plans/task_74.md) |
| 구현계획서 | [task_74_impl.md](../plans/task_74_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### `crates/config/src/dbeaver.rs`(새 파일, 찾기와 읽기)

- `dbeaver_data_dir(home, data)`: OS별 `DBeaverData`. Windows·Linux는 `data/DBeaverData`, macOS는 `home/Library/DBeaverData`다. 앱이 OS 폴더를 찾아 넘긴다.
- `find_dbeaver_dir(chosen)`: `chosen`, `.dbeaver`, `General/.dbeaver`, `workspace6/General/.dbeaver` 가운데 `data-sources.json`이 있는 첫 폴더.
- `read_dbeaver(dir) -> Result<DbeaverWorkspace, DbeaverError>`
  - 기본 저장소와 추가 저장소(`data-sources-<이름>.json`, 이름순)를 읽는다. 저장소마다 비밀번호 파일(`credentials-config-<이름>.json`)을 푼다.
  - 기본 파일이 없거나 JSON이 틀리면 오류다. 추가 저장소나 비밀번호 파일의 문제는 알림(`notices`)으로 남긴다.
  - `DbeaverError`의 글은 경로와 행·열만 담는다.
- `write_dbeaver_fixture(dir, data_sources, credentials)`(`test` 또는 `test-support` 기능): DBeaver 앱과 같은 방식으로 암호화한 비밀번호 파일까지 만든다. 앱의 화면 테스트가 쓴다.

### `dbeaver/credentials.rs`(비밀번호 파일 풀기)

- AES-128-CBC와 PKCS#7(`aes 0.9`, `cbc 0.2`), DBeaver의 고정 키, 파일 앞 16바이트를 IV로 쓴다.
- 푼 바이트는 `Zeroizing<Vec<u8>>`에 둔다. 비밀번호는 `Password`로 옮긴다. 계정 형(`StoredSecrets`)에는 `Debug`가 없다.
- 오류(`CredentialError`)는 고정 문구다. `serde_json`의 오류 글은 값을 담을 수 있어 쓰지 않는다.

### `dbeaver/source.rs`(연결 파일 읽기)

- `serde_json::Value`로 읽은 뒤 쓰는 칸만 꺼낸다(`connections`, `connection-types`). 모르는 칸은 무시하고, 칸이 모자라면 그 연결만 `plan`이 막는다.
- 포트는 글(`"5432"`)과 실수(`22.0`)를 모두 받는다.
- `configuration`의 평문 `user`·`password`(옛 판)도 읽는다.

### `dbeaver/plan.rs`(변환과 적용, 순수 함수)

- DB 대응 표: (`postgresql`, `postgres-jdbc`|`postgresql`) → `postgres`, (`mysql`, `mysql8`|`mysql5`) → `mysql`, (`sqlite`|`generic`, `sqlite_jdbc`) → `sqlite`.
  - 표에 없으면 `지원하지 않는 DB(SQL Server)`처럼 이름을 보인다. 모르는 DB는 `provider/driver`다.
  - 표에 있지만 이 빌드에 없으면 `이 빌드에 PostgreSQL 드라이버가 없다`다.
- `plan_import(workspace, drivers, list, keychain) -> ImportPlan`: 행마다 이름, 폴더 경로, DB, 운영 표시, 읽기 전용, 상태(`Ready`, `Duplicate`, `Blocked(까닭)`), 알림. 폴더 경로·이름 순이다.
  - 프로필은 `build_profile`(대화상자와 같은 검증)로 만든다. 검증 실패 글(`호스트를 입력한다` 등)이 그대로 막힌 까닭이 된다.
- 운영 표시: `prod`는 운영. 사용자 유형은 실행 확인이나 데이터 변경 확인이 켜져 있거나, id·이름에 `prod`·`운영`이 있으면 운영. 정의를 찾지 못한 유형도 운영이다. 기본 유형이 아니면 근거를 알림에 넣는다.
- 커밋: `bootstrap.autocommit`이 있으면 그 값, 없으면 유형의 `auto-commit`(`prod`는 수동)이다.
- SSH: 비밀번호 방식과 키 파일 방식을 옮긴다. 키 방식에 저장된 키 암호가 없으면 빈 키 암호를 키체인에 둔다(DA-DB 새 연결과 같다).
  - 막는 것: 에이전트, 키 내용(`keyValue`)만 있는 키, 점프 서버, `remoteHost`·`remotePort` 지정.
  - SSH가 아닌 켜진 처리기 가운데 이름에 `ssl`이 든 것은 TLS `필수`와 알림이고, 그 밖(프록시 등)은 막는다.
- 비밀번호: 키체인을 쓸 수 있고 `save-password`이고 값이 있으면 키체인, 아니면 "연결할 때 묻기"다. 저장했다는데 값이 없으면 알린다.
- 알림: 드라이버 속성(이름), 시작 설정, 기본이 아닌 인증 방식, 빈 폴더 이름, 같은 이름의 연결.
- `apply_import(list, plan, chosen, now) -> ImportOutcome`
  - 폴더는 경로로 찾고 없으면 만든다. 같은 위 폴더 아래 같은 이름이면 다시 쓴다.
  - 이름이 겹치면 `이름 (2)`부터 빈 번호를 붙이고, 새 id를 준다.
  - 키체인 일(`SecretChanges::set`)과 찾거나 만든 폴더를 돌려준다.
- `dbeaver_driver_ids()`: 앱 테스트가 빌드의 드라이버 id와 맞춰 볼 표의 id.

### 그 밖

- `profile.rs`: `SecretChanges::set(password, ssh_password, ssh_passphrase)`(있는 것은 `Set`, 없는 것은 `Keep`).
- 의존성: 작업 공간에 `aes = "0.9"`, `cbc = "0.2"`. `dadb-config`에 `aes`, `cbc`, `zeroize`.
  - `Cargo.lock`은 `dadb-config`의 의존 목록 세 줄만 늘었다. 새 패키지는 없다(`aes 0.9.4`, `cbc 0.2.1`은 이미 `russh`를 거쳐 빌드에 있다).
- `clippy.toml`의 `doc-valid-idents`에 `DBeaver`를 더했고, `rust_style.md`의 같은 목록도 맞췄다.

## 2. 계획과 달라진 점

- **폴더 표를 읽지 않는다**: DBeaver의 `folders` 표는 쓰지 않는다. 고른 연결의 `folder` 경로로 폴더를 만들기 때문이다(수행계획서 3.5절, 고른 연결이 든 폴더만 만든다). 그래서 `parent` 꼴(옛 형식) 처리도 두지 않았다.
- **파일 나누기**: 구현계획서의 세 파일(`source`, `credentials`, `plan`)에 더해 테스트를 `dbeaver/tests.rs`와 `dbeaver/plan/tests.rs`로 뺐다.
- **`DbeaverWorkspace`의 연결 유형**: 처음 읽은 저장소의 정의를 남긴다(추가 저장소가 같은 id를 다시 적어도 바꾸지 않는다).
- **SSH 키 암호**: 계획서에는 "저장했다는데 없는 비밀번호는 알린다"만 있었다. 키 방식은 키 암호가 없는 키가 흔하다. 그래서 알리지 않고 빈 키 암호를 저장한다(DA-DB 새 연결의 기본과 같다). SSH 비밀번호 방식은 알린다.
- **공급자 속성은 알리지 않는다**: 실제 파일의 `provider-properties`는 DBeaver 화면 설정(`@dbeaver-show-all-schemas@`)과 SQL Server 옵션이었다. 모든 연결에 알림이 붙어 쓸모가 없어 드라이버 속성(`properties`)만 알린다.

## 3. 테스트와 확인 결과

```text
$ cargo test -p dadb-config
test result: ok. 188 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s)
$ cargo fmt --all --check
(출력 없음)
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
58 suites, 2100 passed, 0 failed, 22 ignored   (#73 끝의 2068 + 새 테스트 32, 무시는 실제 DBeaver 폴더 확인 1개가 늘었다)
```

새 테스트 33개(무시 1개 포함, 실행 32개):
- `credentials.rs`: `decrypts_dbeaver_credentials`, `wrong_key_or_broken_file_is_error`, `credential_errors_hide_values`
- `source.rs`: `reads_connections_and_folders`, `missing_fields_block_only_that_connection`, `json_error_has_position_only`, `plain_password_in_configuration_is_read`
- `plan/tests.rs`: `maps_supported_drivers`, `table_ids_are_listed`, `unsupported_and_missing_drivers_are_blocked`, `url_configuration_is_read`, `connection_types_map_to_tag`, `commit_follows_bootstrap_then_type`, `read_only_is_kept`, `ssh_password_and_key_are_mapped`, `unsupported_tunnels_are_blocked`, `tls_handler_sets_require_and_notes`, `passwords_follow_save_flag_and_keychain`, `duplicate_names_start_unselected`, `notes_list_unmoved_settings`, `invalid_profile_is_blocked`, `empty_name_uses_target_and_empty_folder_parts_are_noted`, `items_are_sorted_by_folder_then_name`, `apply_creates_and_reuses_folders`, `apply_numbers_duplicate_names`, `apply_returns_secrets_for_chosen_only`
- `dbeaver/tests.rs`: `finds_workspace_from_parent_folders`, `data_dir_follows_os`, `reads_connections_with_credentials`, `reads_extra_storages_with_their_credentials`, `missing_or_broken_credentials_are_notices`, `missing_and_broken_main_file_are_errors`, `real_workspace`(무시)

**실제 DBeaver 파일 확인**(이 PC의 DBeaver 25.3.2 작업 공간, 수와 분류만 출력):

```text
$ cargo test -p dadb-config real_workspace -- --ignored --nocapture
연결 11개, 작업 공간 알림 0개
비밀번호 파일에서 DB 비밀번호를 읽은 연결 11개
행 상태: {
    "가져올 수 있음(PostgreSQL)": 7,
    "막힘: 지원하지 않는 DB(SQL Server)": 4,
}
알림 분류: {
    "드라이버 속성 3개": 3,
}
운영 표시 0개
```

- 비밀번호 파일 풀기가 실제 파일에서 맞았다(11개 모두 비밀번호를 읽었다).
- SSH 키 터널이 있는 PostgreSQL 연결 하나도 가져올 수 있음에 들었다.
- 연결 유형이 모두 `dev`라 운영 표시는 없다.

**변이 확인**(하나씩 망가뜨리고 `cargo test -p dadb-config dbeaver`를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| M1 | `prod`를 운영이 아니게 | `connection_types_map_to_tag` |
| M2 | 정의를 찾지 못한 유형을 운영이 아니게 | `connection_types_map_to_tag` |
| M3 | SSH 에이전트를 비밀번호 방식으로 받음 | `unsupported_tunnels_are_blocked` |
| M4 | 점프 서버 검사를 `> 5`로 | `unsupported_tunnels_are_blocked` |
| M5 | 같은 경로의 폴더를 찾지 않음 | `apply_creates_and_reuses_folders` |
| M6 | 같은 이름을 `Duplicate`로 두지 않음 | `duplicate_names_start_unselected` |
| M7 | 추가 저장소가 기본 비밀번호 파일을 씀 | `reads_extra_storages_with_their_credentials` |
| M8 | TLS 처리기에서 `필수`로 두지 않음 | `tls_handler_sets_require_and_notes` |
| M9 | `save-password`를 보지 않음 | `passwords_follow_save_flag_and_keychain` |
| M10 | 모든 처리기를 TLS 처리기로 봄 | `unsupported_tunnels_are_blocked` |

비밀번호 오류 글 숨기기는 변이로 보지 않았다. `CredentialError`가 값을 담을 자리가 없는 고정 문구 열거형이라, 값을 넣으려면 형을 바꿔야 한다. 테스트(`credential_errors_hide_values`, `json_error_has_position_only`, `missing_and_broken_main_file_are_errors`)는 깨진 JSON, 틀린 형, 객체가 아닌 값에서 오류 글에 비밀번호가 없음을 본다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계 앱은 `read_dbeaver`를 `dadb-io`에서 부르고, `plan_import`에 `DriverChoice`의 `(id, form)`과 지금 목록, `keychain_supported()`를 넘긴다.
- `apply_import`의 `ImportOutcome.secrets`를 저장소의 키체인 일(`SecretJob`) 목록으로 바꾼다. `persist`가 일 여러 개를 받게 고친다.
- 화면 테스트의 DBeaver 씨앗은 `write_dbeaver_fixture`로 만든다(`test-support` 기능).
- 앱 테스트에서 `dbeaver_driver_ids()`가 모두 이 빌드의 드라이버 id인지 본다.
