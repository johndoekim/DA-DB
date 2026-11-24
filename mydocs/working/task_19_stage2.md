# Task #19 2단계 보고서: 실패 분류와 암호화 여부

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

- **core**: `Transport { Plain, Tls }`, `Connection::transport()`. 설정한 모드가 아니라 실제로 맺은 연결의 값이다.
- **드라이버 `tls.rs`**
  - `HandshakeProgress`: 연결 하나의 핸드셰이크가 `NotStarted → Started → Done` 가운데 어디까지 갔는지 원자적으로 기록한다.
  - `TrackedConnect`: rustls 커넥터를 감싼다. 핸드셰이크를 시작할 때 `Started`, 성공하면 `Done`을 기록한다. 연결마다 새로 만든다. 취소 요청은 감싸지 않은 커넥터로 보낸다.
  - `certificate_failure`: rustls 인증서 에러를 `TlsFailure`로 바꾼다. 날짜는 UTC 날짜로 바꾼다.

    | rustls 에러 | `TlsFailure` |
    |---|---|
    | `UnknownIssuer` | `UnknownIssuer` |
    | `NotValidForName`, `NotValidForNameContext` | `NameMismatch` |
    | `Expired`, `ExpiredContext` | `Expired` |
    | `NotValidYet`, `NotValidYetContext` | `NotYetValid` |
    | `Revoked` | `Revoked` |
    | 그 밖 | `None` |

  - `presented_name`: rustls가 `DnsName("db.example.test")`, `IpAddress(10.0.0.6)` 모양으로 주는 인증서 이름에서 이름만 꺼낸다. 디렉터리 이름처럼 호스트와 견줄 수 없는 이름은 뺀다.
- **드라이버 `error.rs` `connect_failure`**
  1. 원인 체인에서 rustls 에러를 찾는다. `io::Error::get_ref`를 거쳐 내려간다. 인증서 갈래가 있으면 그 갈래로 `Tls`
  2. 필수·검증 모드이고, 핸드셰이크를 시작하지 않았고, 서버 에러·네트워크 에러·끊김이 아니면 `Tls(ServerRefused)`
  3. 핸드셰이크를 시작했다가 실패했으면 `Tls(Other)`
  4. 그 밖에는 지금처럼 `Rejected`·`Unreachable`
- **드라이버 연결**: 연결이 끝났을 때 핸드셰이크가 `Done`이면 `Transport::Tls`, 아니면 `Plain`이다. 연결할 때 쿼리를 더 보내지 않는다.
- **app**
  - 가짜 드라이버: `Disable`이면 `Plain`, 아니면 `Tls`
  - `Session::transport()`: 세션이 연결의 값을 받아 둔다.

## 2. 계획과 달라진 점

- **`ServerRefused` 조건에 "네트워크 에러·끊김이 아니면"을 더했다.** 계획은 "서버 에러가 아니면"까지만 적었다. TCP 연결이 거부되거나 끊겨도 핸드셰이크를 시작하지 못하므로, 그대로 두면 "서버가 TLS를 지원하지 않는다"로 잘못 안내한다.
- **인증서 이름을 꺼내는 `presented_name`을 더했다.** rustls가 이름을 `Debug` 모양으로 줘서, 그대로 두면 화면에 `DnsName("…")`이 보인다. 통합 테스트(`verify_full_rejects_other_name`)가 이 모양으로 실패해서 알았다. 단위 테스트를 rustls가 실제로 주는 모양으로 고친 뒤(실패 확인) 구현했다.
- **`Session::transport()`에 임시 lint 예외를 뒀다.** 4단계에서 상태 줄이 쓰기 전까지 bin에서는 쓰이지 않는다. `#[cfg_attr(not(test), expect(dead_code, reason = …))]`라서, 4단계에서 쓰면 `expect`가 경고를 내 예외가 남지 않는다. 테스트 빌드에서는 쓰여서 `cfg_attr`로 감쌌다.
- **1단계에서 미룬 비밀번호 확인**: 실패 테스트가 쓰는 `connect_err` 도우미가 확인한다. 실패 테스트 다섯 개 모두 에러의 `Debug`에 비밀번호(`s3cr3t-tls-pw`)가 없는지 본다.
- **처음부터 통과한 테스트**: `verify_full_accepts_ip_address_in_certificate`가 확인하는 동작은 1단계 설정으로 이미 됐다. `tls12_only_server_is_accepted`의 연결 부분도 마찬가지다. 이 단계에서 컴파일 실패는 확인했지만 동작 자체의 실패는 보지 못했다. 회귀를 막는 테스트로 둔다(검토 1번).

## 3. 테스트와 확인 결과

### 3.1 실패 확인(구현 전)

```
cargo test -p dadb-driver-postgres --test tls --no-run
error[E0432]: unresolved import `dadb_core::Transport`
4 error[E0599]: no method named `transport` found for struct `Box<dyn dadb_core::Connection>` in the current scope

cargo test -p dadb-driver-postgres --lib --no-run
error[E0432]: unresolved import `super::certificate_failure`

cargo test -p dadb-app session --no-run
error[E0432]: unresolved import `dadb_core::Transport`
2 error[E0599]: no method named `transport` found for struct `Session` in the current scope
```

구현 뒤 첫 실행에서 `verify_full_rejects_other_name`이 실패했다.

```
thread 'verify_full_rejects_other_name' panicked at crates\drivers\postgres\tests\tls.rs:197:13:
["DnsName(\"db.example.test\")"]
```

단위 테스트를 이 모양으로 고친 뒤 실패를 확인했다.

```
  left: ["DnsName(\"db.example.test\")", "IpAddress(10.0.0.6)", "DirectoryName"]
 right: ["db.example.test", "10.0.0.6"]
```

### 3.2 통과 확인

```
cargo test --workspace
test tls::tests::certificate_errors_map_to_failures ... ok
test verify_full_rejects_expired_certificate ... ok
test verify_full_rejects_other_name ... ok
test verify_ca_rejects_certificate_from_other_ca ... ok
test verify_full_accepts_ip_address_in_certificate ... ok
test verify_full_with_ca_file_connects ... ok
test verify_full_without_ca_file_rejects_unknown_issuer ... ok
test verify_ca_accepts_other_name_with_ca_file ... ok
test require_fails_when_server_has_no_tls ... ok
test tls12_only_server_is_accepted ... ok
test transport_reports_actual_encryption ... ok
test session::tests::session_keeps_connection_transport ... ok
(tls 테스트 파일: test result: ok. 16 passed; 0 failed; finished in 23.58s. 모든 test result: ok)
```

- `verify_full_without_ca_file_rejects_unknown_issuer`는 OS 검증기(Windows) 경로다. 테스트 CA는 OS 저장소에 없으므로 `UnknownIssuer`가 나온다. OS 검증기가 `CERT_E_UNTRUSTEDROOT`를 rustls 갈래로 바꿔 준다는 것을 확인했다.
- `cargo fmt --all --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 경고 없음
- `cargo tree -i aws-lc-rs`: `did not match any packages`

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계: `ConnectionStatus::Connected`에 `Session::transport()` 값을 넣는다. 이때 `session.rs`의 `cfg_attr(... expect(dead_code ...))`를 지운다.
- 이름 불일치는 CA 파일로 검증할 때만 인증서 이름이 나온다. OS 검증기는 이름 없이 `NotValidForName`만 준다. 화면 문구는 두 경우를 모두 다룬다(1단계 `tls_failure_texts`).
