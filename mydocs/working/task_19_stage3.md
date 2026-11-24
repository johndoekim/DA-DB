# Task #19 3단계 보고서: 연결 파일 형식 2

| 항목 | 값 |
|---|---|
| 이슈 | #19 |
| 브랜치 | `task/19-tls-connection` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_19.md](../plans/task_19.md) |
| 구현계획서 | [task_19_impl.md](../plans/task_19_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "쭉 진행" 지시(2026-11-24)로 멈추지 않고 진행 |

## 1. 한 일

- **`dadb-config` `profile.rs`**
  - `TlsKind`
    - 갈래: `Disable`, `Prefer`, `Require`, `VerifyCa`, `VerifyFull`
    - 화면 순서 `ALL`, 새 연결 기본값 `NEW_CONNECTION`(가능하면)
    - `of(&TlsMode)`, `uses_ca_file()`
    - `label()`, `description()`: 구현계획서 문구표 그대로
    - 파일 값(`disable`, `prefer`, `require`, `verify-ca`, `verify-full`)으로도 쓴다.
  - `ConnectionProfile.tls: TlsMode`. serde derive는 뗐다. 파일 형식은 `file.rs`가 맡는다.
  - `config()`는 1단계의 임시 `Disable` 대신 프로필의 모드를 넘긴다.
  - `ProfileInput`에 `tls: TlsKind`, `ca_file: String`
  - `build_profile`
    - CA 파일의 앞뒤 공백을 지운다.
    - 검증 모드가 아니면 CA 파일을 버린다.
    - "전체"에서 비우면 OS로 검증한다.
    - "CA만"에서 비우면 `FieldError::CaFileRequired`("CA만 검증하려면 CA 파일을 지정한다")
- **`dadb-config` `file.rs`**
  - `FORMAT_VERSION = 2`
  - 파일의 연결 하나는 `ProfileRecord`로 읽고 쓴다. 지금 칸들에 `tls`와 `tls_ca_file`(없으면 쓰지 않음)을 더했다. 모르는 칸은 받지 않는다.
  - 읽을 때 이렇게 거른다. 둘 다 몇 번째 연결인지와 함께 형식 오류로 알린다.
    - 검증 모드가 아닌데 `tls_ca_file`이 있으면 거른다.
    - `verify-ca`에 `tls_ca_file`이 없으면 거른다.
  - `upgrade_v1`: 형식 1 파일은 연결마다 `tls = "disable"`을 넣어 읽는다. 다음 저장 때 형식 2로 쓴다. 형식 1에 TLS 칸이 이미 있으면 손으로 잘못 고친 파일로 보고 읽지 않는다.
  - 형식 2에서 `tls`가 빠지면 읽지 않는다. 기본값으로 채우면 손으로 고친 파일이 조용히 평문이 되기 때문이다.
- **측정용 예시 파일** `scripts/fixtures/measure_connections.toml`: 형식 2, 연결 10개 모두 `tls = "disable"`
- **app**: 편집 폼이 편집할 연결의 TLS 종류와 CA 경로를 들고 있다가 저장할 때 그대로 넘긴다. 새 연결은 `가능하면`이다. 고르는 화면은 4단계에서 만든다. 그래서 이 커밋에서 편집해도 저장된 모드가 바뀌지 않는다.

## 2. 계획과 달라진 점

- **파일 값 타입**: 계획의 `TlsFileValue`를 따로 만들지 않았다. `TlsKind`에 serde(`kebab-case`)를 붙여 파일 값으로 썼다. 화면의 종류와 파일 값이 같은 다섯 갈래라 중복을 없앴다.
- **CA 경로를 문자열로 쓴다**: 파일의 `tls_ca_file`은 `String`으로 읽고 쓴다. `PathBuf`를 직렬화하면 UTF-8이 아닐 때 실패해 `render_connections`의 "실패하지 않는다"가 깨진다. 경로는 화면 문자열과 TOML(둘 다 UTF-8)에서만 오므로 잃는 것이 없다.
- **테스트를 묶었다**: 계획의 거절 테스트 넷(`missing_tls_is_refused` 등)을 `bad_tls_fields_are_refused` 한 테스트의 다섯 경우로 묶었다. `version_2_file_is_read`(형식 2를 손으로 쓴 파일, 홑따옴표 경로)와 `tls_kind_texts`(화면 문구)를 더했다.
- **기존 app 테스트를 고쳤다**: `unreadable_file_is_not_overwritten`이 "이 앱보다 새 형식"으로 `version = 2`를 썼는데, 이제 지금 형식이라 읽혔다. `FORMAT_VERSION + 1`로 바꿔 형식을 올릴 때마다 깨지지 않게 했다.
- **예시 파일 테스트에 단언을 더했다**: `measurement_fixture_is_readable`이 예시 파일이 지금 형식인지와 모두 `Disable`인지 본다. 형식 1도 읽히지만, 측정이 이전 코드를 거치지 않게 하려는 것이다.

## 3. 테스트와 확인 결과

### 3.1 실패 확인(구현 전)

```
cargo test -p dadb-config --no-run
error[E0432]: unresolved import `super::TlsKind`
2 error[E0560]: struct `ConnectionProfile` has no field named `tls`
error[E0560]: struct `ProfileInput` has no field named `ca_file`
error[E0560]: struct `ProfileInput` has no field named `tls`
2 error[E0599]: no variant, associated function, or constant named `CaFileRequired` found for enum `FieldError` in the current scope
error[E0609]: no field `ca_file` on type `ProfileInput`
3 error[E0609]: no field `tls` on type `ConnectionProfile`
error[E0609]: no field `tls` on type `ProfileInput`
```

예시 파일 단언을 더한 뒤, 예시 파일을 고치기 전:

```
thread 'file::tests::measurement_fixture_is_readable' panicked at crates\config\src\file.rs:630:9:
예시 파일을 지금 형식으로 고친다
```

### 3.2 통과 확인

```
cargo test --workspace
test file::tests::measurement_fixture_is_readable ... ok
test file::tests::bad_tls_fields_are_refused ... ok
test file::tests::round_trip_keeps_tls_fields ... ok
test file::tests::version_1_with_tls_field_is_refused ... ok
test file::tests::version_1_file_becomes_disable ... ok
test file::tests::version_2_file_is_read ... ok
test profile::tests::build_profile_builds_tls_mode ... ok
test profile::tests::field_error_texts ... ok
test profile::tests::tls_kind_of_mode_round_trips ... ok
test profile::tests::tls_kind_texts ... ok
test main_view::tests::unreadable_file_is_not_overwritten ... ok
(test result: ok 15개, 실패 0)
```

- `round_trip_keeps_tls_fields`: 여섯 모드(전체는 CA 파일 있음·없음 둘)를 `C:\인증서 폴더\ca "1".pem` 경로로 왕복한다(검토 3번).
- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 경고 없음

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계: 편집 폼의 `tls`·`ca_file` 칸을 선택 상자와 입력란으로 바꾼다. `ProfileInput`과 `build_profile`은 그대로 쓴다.
- 형식 1 파일을 쓰는 #18 빌드에서 이 빌드로 넘어오면, 다음 저장 때 형식 2가 된다. 그 파일은 #18 빌드에서 읽히지 않는다("더 새 버전의 앱이 쓴 파일"). #18의 호환 규칙 그대로다.
