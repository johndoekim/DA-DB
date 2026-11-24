# Task #19 1단계 보고서: core 타입과 TLS 연결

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

- **의존성**
  - 워크스페이스: `rustls` 0.23(`ring`, `std`, `tls12`, 기본 기능 끔), `tokio-postgres-rustls` 0.14(`ring`), `rustls-platform-verifier` 0.7, dev 전용 `rcgen` 0.14
  - 드라이버에만 넣었다. core, config, app에는 TLS 크레이트가 없다.
- **core**
  - `TlsMode::{Disable, Prefer, Require, VerifyCa { ca_file }, VerifyFull { ca_file: Option<_> }}`. `ConnectionConfig.tls`
  - `TlsFailure`(9갈래)와 `ConnectError::Tls(TlsFailure)`. `Driver::connect` 문서의 `# Errors`에 더했다.
- **드라이버 `tls.rs`**(새 파일)
  - `ssl_mode`: `Disable`, `Prefer`는 그대로, 나머지 셋은 `Require`
  - `connector`: 모드마다 검증기를 고른다.

    | 모드 | 검증기 |
    |---|---|
    | 가능하면, 필수(끔도) | `NoVerification`. 인증서를 검증하지 않고 핸드셰이크 서명만 확인한다 |
    | CA만 | `CaChainOnly`. `verify_server_cert_signed_by_trust_anchor`로 체인과 유효 기간만 본다 |
    | 전체 | CA 파일이 있으면 `WebPkiServerVerifier`, 없으면 `rustls_platform_verifier::Verifier` |

    공급자는 `ring::default_provider()`를 설정마다 넘긴다. 설정은 연결할 때 만든다.
  - `load_ca_roots`: PEM 묶음의 인증서를 모두 읽는다. 다음 경우는 `CaFile`로 알린다.
    - 파일이 없음: "파일이 없다"
    - 인증서가 하나도 없음(빈 파일, DER 파일): "PEM 인증서가 없다"
    - 그 밖: PEM 에러 문구
- **드라이버 연결과 취소**
  - `connect`는 CA 파일을 읽지 못하면 서버에 닿기 전에 `ConnectError::Tls`로 돌려준다.
  - 취소 핸들은 연결과 같은 커넥터를 들고 그 커넥터로 취소 요청을 보낸다. TLS 연결이면 취소 키가 평문으로 나가지 않는다.
- **app**
  - `connect_error_text`가 `ConnectError::Tls`의 모든 갈래를 구현계획서 문구표대로 바꾼다.
  - 측정 모드 연결은 `Disable`이다. `DADB_PROBE_TLS`는 5단계에서 넣는다.
- **config**: `ConnectionProfile::config()`는 3단계 전까지 `Disable`을 넘긴다. 저장된 연결의 동작은 바뀌지 않았다.
- **테스트 도우미**
  - `tests/common/tls.rs`(새 파일)
    - `TestCa`: rcgen으로 CA를 만들고 서버 인증서를 발급한다. IP 이름은 IP 항목으로 넣는다. 만료 인증서도 만든다.
    - `start_tls_postgres`: TLS를 켠 컨테이너를 띄운다.
    - `ssl_in_use`: `pg_stat_ssl`로 연결이 TLS인지 본다.
  - `common::start_postgres`의 설정 모드를 `Prefer`로 바꿨다. 기존 통합 테스트 전부가 "TLS를 시도했다가 평문으로 붙는" 경로를 지난다(검토 4번).
- **기술 스택**: TLS 행을 고른 크레이트, 고른 이유, 실제 증가분, native-tls와의 비교로 바꿨다.

## 2. 계획과 달라진 점

- **`tls_failure_texts`의 "문구에 비밀번호가 없다" 단언을 뺐다.** `TlsFailure`는 비밀번호를 담지 않으므로 이 단언은 늘 참이다(동어반복 테스트, [Rust 지침](../manual/rust_style.md) 5절). 대신 2단계 통합 테스트에서 실제 드라이버 TLS 에러의 `Debug`에 비밀번호가 없는지 확인한다.
- **취소 테스트의 쿼리**: `SELECT pg_sleep(30)` 대신 기존 취소 테스트와 같은 `SELECT pg_sleep(60)`과 `cancel_during` 도우미를 썼다. 확인하는 것은 같다: 1초 안에 멈추고, 같은 백엔드로 연결이 남는다.
- **테스트 컨테이너**: 구현계획서의 초기화 스크립트 방식이 그대로 동작했다(아래 3.2). 대안은 필요 없었다.

## 3. 테스트와 확인 결과

### 3.1 실패 확인(구현 전)

```
cargo test -p dadb-driver-postgres --lib
error[E0432]: unresolved imports `dadb_core::TlsFailure`, `dadb_core::TlsMode`
error[E0432]: unresolved imports `super::load_ca_roots`, `super::ssl_mode`

cargo test -p dadb-driver-postgres --test tls --no-run
error[E0432]: unresolved imports `dadb_core::TlsFailure`, `dadb_core::TlsMode`
error[E0560]: struct `ConnectionConfig` has no field named `tls`
error[E0599]: no variant, associated function, or constant named `Tls` found for enum `ConnectError` in the current scope
8 error[E0609]: no field `tls` on type `ConnectionConfig`

cargo test -p dadb-app connection_panel --no-run
error[E0432]: unresolved import `dadb_core::TlsFailure`
error[E0599]: no variant, associated function, or constant named `Tls` found for enum `ConnectError` in the current scope
```

### 3.2 통과 확인

```
cargo test -p dadb-driver-postgres --test tls
test missing_ca_file_is_ca_file_error ... ok
test prefer_falls_back_to_plaintext_without_server_tls ... ok
test prefer_uses_tls_when_server_offers_it ... ok
test require_accepts_self_signed_certificate ... ok
test disable_mode_connects_in_plaintext ... ok
test verify_ca_accepts_other_name_with_ca_file ... ok
test verify_full_with_ca_file_connects ... ok
test cancel_works_over_tls ... ok
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 11.89s
```

`prefer_uses_tls_when_server_offers_it`가 통과하므로 초기화 스크립트가 TLS를 켰다.

```
cargo test --workspace
test tls::tests::ssl_mode_follows_tls_mode ... ok
test tls::tests::ca_file_errors_name_the_problem ... ok
test tls::tests::ca_file_with_several_certificates_is_read ... ok
test connection_panel::tests::tls_failure_texts ... ok
(모든 test result: ok. 실패 0. 무시 1개는 기존 측정용 테스트)
```

- `cargo fmt --all`: 적용
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 경고 없음
- `cargo tree -i aws-lc-rs`: `package ID specification aws-lc-rs did not match any packages`
- 문서 확인 C1~C4: C2~C4는 출력 없음. C1은 템플릿의 자리표시 링크 5개(`task_{이슈}.md` 등)만 나온다. `main`에도 있는 것으로 이번 변경과 관계없다.

### 3.3 실행 파일 크기와 콜드 스타트

release 빌드, `measure_startup.ps1` 10회. 같은 날 같은 기기에서 변경 전 빌드(`1751bd3`)와 견줬다.

| 지표 | 변경 전 | 변경 후 | 차이 | 멈추는 기준 |
|---|---|---|---|---|
| 실행 파일 | 41,354,240 B | 42,940,928 B | +1,586,688 B(+3.8%) | 미리 잰 값 1,689,088 B + 1 MB를 넘으면 멈춤: 통과 |
| 콜드 스타트 중앙값 | 181 ms | 187.5 ms | +6.5 ms(+3.6%) | 10% 넘게 늘면 멈춤: 통과 |
| 콜드 스타트 최댓값 | 192 ms | 201 ms | | |

- 실제 증가분이 미리 잰 값보다 약 100 KB 작다. 작은 프로그램과 달리 tokio-postgres와 겹치는 코드가 이미 있어서다.
- 콜드 스타트 차이(+6.5 ms)는 시작 경로가 바뀌지 않았으므로 실행 파일이 커진 몫과 편차로 본다. #18 기준값(227 ms)보다 두 빌드 모두 낮다. 측정 날의 기기 상태 차이다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계: 지금은 TLS 핸드셰이크 실패가 모두 `connect_error`를 거쳐 `Unreachable`로 간다. 2단계에서 `connect_failure`로 갈래를 나눈다. `PgConnection::new(client, tls)`에 전송 방식을 더한다.
- 3단계: `ConnectionProfile::config()`의 임시 `Disable`을 프로필 값으로 바꾼다.
