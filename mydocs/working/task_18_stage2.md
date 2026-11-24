# Task #18 2단계 보고서: 키체인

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

- **`crates/config/src/keychain.rs`**
  - `KEYCHAIN_SERVICE = "DA-DB"`. 항목 사용자 이름은 `connection/{id}/password`다. Windows 자격 증명 관리자에는 `connection/{id}/password.DA-DB`로 보인다.
  - `Keychain`
    - `platform()`: Windows는 자격 증명 관리자이고, 항목마다 `persistence = "Local"`(이 PC에만)을 준다. 그 밖의 OS는 `unsupported()`다.
    - `unsupported()`: 모든 호출이 `KeychainError::Unsupported`다.
    - `is_supported()`
    - `get_password`: 항목이 없으면 `Ok(None)`이다.
    - `set_password`: 빈 비밀번호도 쓴다.
    - `delete_password`: 항목이 없으면 그냥 넘어간다.
    - 저장소는 `OnceLock`으로 처음 쓸 때 만든다. 앱을 띄울 때는 만들지 않는다.
    - 막히는 호출을 그대로 노출한다. 한 스레드로 모으는 일은 app(3단계 `IoWorker`)이 맡는다. 모듈 문서에 이 약속을 적었다.
  - `KeychainError { Unsupported, Access(String), BadValue }`
    - `keyring_core` 에러에서 바꾼다. 비밀값 바이트를 담은 갈래(`BadEncoding`, `BadDataFormat`)는 그 바이트를 버리고 `BadValue`로 바꾼다.
    - `keyring_core::Error`는 `#[non_exhaustive]`다. 아는 갈래를 모두 적고, `_` 갈래는 내용 없이 "알 수 없는 키체인 오류"로 둔다.
  - 기능 `test-support`(테스트에서는 늘 켜짐)
    - `Keychain::in_memory()`: `keyring_core` mock 저장소다. 같은 키체인 안에서는 항목이 남는다.
    - `fail_next(id, InjectedFailure::{Access, BadValue})`: 그 항목의 다음 호출 한 번을 실패하게 한다. 3·4단계 헤드리스 테스트가 쓴다.
- **의존성**: `dadb-config`에 `keyring-core`, Windows에서만 `windows-native-keyring-store`
  - `Cargo.lock`에 새로 생긴 패키지는 `keyring-core` 1.1.0과 `windows-native-keyring-store` 1.1.0 둘이다.
  - 하위 의존성(`log`, `byteorder`, `zeroize`, `windows-sys` 0.61.2)은 이미 잠금 파일에 있었다.
  - 실행 파일 크기는 app이 쓰기 시작하는 3단계에서 잰다.

## 2. 계획과 달라진 점

- **테스트를 더했다**
  - `entries_are_separate_per_connection`: 한 연결을 지워도 다른 연결의 항목은 남는다.
  - `injected_failure_happens_once`: 실패를 건 다음 호출만 실패한다. 4단계의 "읽기 실패 뒤 묻기" 테스트가 이 성질에 기댄다.
  - `in_memory_keychain_is_supported`
- **확인 명령**: 구현계획서의 `cmdkey /list:DA-DB-test*`는 쓸 수 없다. 항목 이름이 `connection/…/password.DA-DB-test-…`로 서비스가 뒤에 붙기 때문이다. 대신 `cmdkey /list` 전체에서 `DA-DB`를 찾았다. 이 방법이 실제 항목을 잡는지도 확인했다. 같은 이름 규칙의 임시 항목을 만들었더니 잡혔고, 바로 지웠다(3절).
- **`keyring-core` 버전**: 소스로 확인한 것은 1.0.1이었는데 잠금 파일에는 1.1.0이 들어갔다(`"1"` 요구 범위의 최신). 쓰는 API가 그대로라 테스트가 모두 통과했다.

## 3. 테스트와 확인 결과

테스트를 먼저 쓰고 돌렸을 때(`cargo test -p dadb-config keychain`)는 타입이 없어 컴파일에 실패했다.

```
error[E0432]: unresolved imports `super::InjectedFailure`, `super::KEYCHAIN_SERVICE`, `super::Keychain`, `super::KeychainError`
```

구현 뒤 `cargo test -p dadb-config`

```
test keychain::tests::access_error_is_reported ... ok
test keychain::tests::bad_value_error_has_no_secret ... ok
test keychain::tests::delete_missing_entry_is_ok ... ok
test keychain::tests::delete_removes_entry ... ok
test keychain::tests::empty_password_is_kept ... ok
test keychain::tests::entries_are_named_by_connection_id ... ok
test keychain::tests::entries_are_separate_per_connection ... ok
test keychain::tests::in_memory_keychain_is_supported ... ok
test keychain::tests::injected_failure_happens_once ... ok
test keychain::tests::missing_entry_is_none ... ok
test keychain::tests::password_round_trip ... ok
test keychain::tests::unsupported_keychain_refuses_everything ... ok
test keychain::tests::windows_keychain_round_trip ... ok
(1단계 테스트 21개 생략, 모두 ok)
test result: ok. 34 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.04s
```

- `windows_keychain_round_trip`은 실제 자격 증명 관리자를 썼다. 서비스 이름은 `DA-DB-test-{나노초}`다.
  - 한글이 섞인 비밀번호를 쓰고 읽었다.
  - 항목의 `persistence` 속성이 `Local`이었다.
  - 빈 비밀번호를 쓰고 읽었다.
  - 지운 뒤에는 `None`이었다.
- **남은 항목 확인**(PowerShell)

  ```
  > (cmdkey /list | Select-String 'DA-DB').Count
  0
  ```

  확인 방법이 실제 항목을 잡는지 보려고 같은 이름 규칙의 임시 항목을 만들었다가 지웠다.

  ```
  > cmdkey /generic:'connection/1/password.DA-DB-probe' /user:'connection/1/password' /pass:'x'
  > (cmdkey /list | Select-String 'DA-DB').Line
      Target: LegacyGeneric:target=connection/1/password.DA-DB-probe
  > cmdkey /delete:'connection/1/password.DA-DB-probe'
  > (cmdkey /list | Select-String 'DA-DB').Count
  0
  ```

  전체 테스트를 돌린 뒤에도 0이었다.
- `cargo fmt --all`: 바뀐 것 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과(exit 0)
- `cargo clippy -p dadb-config --all-targets --features test-support -- -D warnings`: 통과(exit 0)
- `cargo test --workspace`(Docker 29.0.1): 모두 통과

  ```
  test result: ok. 74 passed; 0 failed; 0 ignored    (dadb-app)
  test result: ok. 34 passed; 0 failed; 0 ignored    (dadb-config)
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

- app은 `dadb-config`를 기능 없이 의존하고, dev-dependencies에서만 `test-support`를 켠다. 헤드리스 테스트는 `Keychain::in_memory()`를 `Arc`로 넘긴다.
- `fail_next`의 실패는 한 번만 일어난다. 4단계 테스트는 실패를 건 바로 다음 읽기가 실패한다고 본다.
- 키체인 호출은 막힐 수 있고 순서를 지켜야 한다. 3단계의 `IoWorker` 한 스레드로만 부른다.
- `cargo test --workspace`가 이 PC의 실제 자격 증명 관리자를 잠깐 쓴다(테스트 전용 이름을 쓰고 지운다). CI(#26)에서는 그때 다시 본다.
