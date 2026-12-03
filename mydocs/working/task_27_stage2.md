# Task #27 2단계 보고서: 공용 네트워크 크레이트와 MySQL 연결(통신 확인)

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

**판정: 통과.** 직접 짠 연결 계층(C안)으로 MySQL 9.7·8.4, MariaDB 12.3·11.8 네 버전 모두에 연결하고, TLS 다섯 모드와 인증서 검증 실패, 두 인증 방식(캐시 빠른 인증, TLS 전체 인증, 평문 RSA 전체 인증 포함), 지원하지 않는 방식 안내, 다른 연결의 `KILL QUERY`를 확인했다. A안으로 돌아갈 일은 없다.

**공용 네트워크 크레이트**(`crates/drivers/net`, `dadb-driver-net`)
- PostgreSQL 드라이버의 `net.rs`(TCP 연결)와 `tls.rs`의 공용 부분(검증기 셋, CA 파일 읽기, rustls 에러를 `TlsFailure`로 바꾸기)을 옮겼다. 공개 함수: `connect_tcp`, `open_tcp`, `client_config(mode) -> Result<rustls::ClientConfig, TlsFailure>`, `certificate_failure`, `other_failure`, `load_ca_roots`.
- 옮긴 테스트 3개(CA 파일 에러, 여러 인증서, 인증서 에러 갈래)와 새 테스트 `config_is_built_for_modes_without_files`.
- PostgreSQL 드라이버에는 tokio-postgres에 묶인 것(`ssl_mode`, `connector`, 핸드셰이크 진행 기록)만 남겼다. `connector`는 `MakeRustlsConnect::new(client_config(mode)?)`다. PostgreSQL 드라이버의 직접 의존성에서 `rustls-platform-verifier`가 빠졌다.

**MySQL 드라이버 크레이트**(`crates/drivers/mysql`, `dadb-driver-mysql`, 연결 계층만)
- `packet.rs`: 패킷 틀(3바이트 길이 + 순번, 16 MiB 넘는 내용 잇기와 나누기). 읽은 내용을 안에 두고 빌려줘 행마다 할당하지 않는다. 스트림 타입을 받는 제네릭이라 메모리 스트림으로 시험한다.
- `stream.rs`: 평문·TLS 스트림.
- `capabilities.rs`: 클라이언트 능력. `CLIENT_MULTI_STATEMENTS`, `CLIENT_LOCAL_FILES`는 늘 없다. `CLIENT_LONG_PASSWORD`는 서버와 상관없이 켠다(MariaDB 서버는 이 비트를 알리지 않는데, 켜 두면 MariaDB 확장 능력을 읽지 않는 클라이언트로 본다).
- `auth.rs`: `mysql_native_password`, `caching_sha2_password` 응답(`mysql_common`의 `scramble_native`·`scramble_sha256`), 전체 인증용 XOR.
- `handshake.rs`: `establish(config)` = TCP → 서버 인사 → 모드별 TLS(`Prefer`는 서버에 TLS가 없으면 평문, `Require` 이상은 `ServerRefused`) → 인증 응답(연결 속성 `program_name=DA-DB`) → 인증 전환 한 번 → `caching_sha2_password` 이어 가기(TLS면 비밀번호 그대로, 평문이면 공개키 요청 뒤 `mysql_common::crypto::encrypt`). 결과 `Established { packets, capabilities, connection_id, transport, auth, addr }`. `/`로 시작하는 호스트는 `Unreachable`.
- `command.rs`: 결과 없는 문장 하나(`run_command`). OK·ERR, 결과 집합을 받아서 버리기(`CLIENT_DEPRECATE_EOF` 있고 없음), LOCAL INFILE 요청에 빈 패킷으로 답하고 에러.
- `error.rs`: 에러 패킷 → `ServerError`(SQLSTATE가 없으면 `HY000`, `native_code`), 세션을 끝내는 에러(1053, 1927, 4031)는 `ConnectionLost`, TLS 실패 갈래.
- `test_support.rs`(시험 전용): 네 버전 컨테이너(testcontainers `mysql`·`mariadb` 모듈, 사용자 `dadb`), 시험 CA와 서버 인증서.

**의존성**: `mysql_common = "=0.38.2"`(기본 기능 끔), `tokio-rustls`(이미 있던 0.26, 기본 기능을 꺼 aws-lc-rs를 막음), `flate2`의 `rust_backend`(2절), `testcontainers-modules`의 `mysql`·`mariadb` 기능(dev). `Cargo.lock`에 새로 생긴 외부 패키지는 `mysql_common`, `sha1`, `btoi`, `saturating`, `num-bigint` 0.5.1(이미 있던 0.4.8과 다른 판, RSA에 쓴다) 다섯이다. C 빌드 도구가 필요한 패키지는 없다.

## 2. 계획과 달라진 점

- **`flate2`의 순수 Rust 백엔드를 켰다.** `mysql_common`의 기본 기능을 끄면 `flate2`에 압축 백엔드가 없어 빌드되지 않는다(`No compression backend selected`). 압축 프로토콜은 쓰지 않지만 `flate2 = { features = ["rust_backend"] }`를 더했다. GPUI가 이미 같은 `flate2`를 쓰고 있어 새 패키지는 아니다. `mysql_async`의 `minimal-rust` 기능과 같은 방법이다(수행계획서 위험 2의 "끌 수 없는 기능" 확인).
- **실행 파일 크기는 7단계에서 잰다.** 이 단계에서는 드라이버를 레지스트리에 넣지 않아 앱 실행 파일에 들어가지 않는다. 등록 전후의 앱 크기로 드라이버 몫을 본다.
- **연결 계층 시험은 크레이트 안(`src/tests.rs`)에 뒀다.** `Driver` 구현은 3단계라 `tests/`의 통합 테스트는 아직 부를 공개 API가 없다. `Driver`로 볼 시험(실행, 값, 취소 등)은 3단계부터 `tests/`에 둔다.
- **`Established.auth`(인증이 어느 길로 끝났는지)를 더했다.** 평문 RSA 전체 인증(G1 확인 항목)이 실제로 그 길을 탔는지 시험으로 확인하려는 것이다.
- **`mysql_native_password` 알려진 값 시험은 뺐다.** 계획은 "`mysql_common` 함수와 같은 값"이었는데 같은 함수를 두 번 부르는 시험이라 아무것도 확인하지 않는다. 방식 이름, 빈 비밀번호, 응답 길이, XOR를 단위 테스트로 보고, 실제 인증은 네 서버로 확인했다.
- 크레이트 안에 아직 쓰지 않는 연결 계층이 있어, 테스트가 아닌 빌드에서 `dead_code`를 `expect`로 두었다(`lib.rs`). 3단계에서 `Driver`가 쓰면 `expect`가 채워지지 않아 경고가 나므로 그때 지운다.
- `packet.rs`의 테스트는 구현과 함께 써서 먼저 실패하는 것을 보지 않았다. 나머지 모듈은 테스트를 먼저 쓰고 컴파일 실패를 본 뒤 구현했다.

## 3. 테스트와 확인 결과

구현 전: `cargo test -p dadb-driver-mysql --lib`가 `client_capabilities`, `method`·`scramble`·`xor_with_nonce`, `query_error`·`server_error`, `run_command`, `establish`가 없어 컴파일 실패했다(모듈마다 따로 확인).

```
cargo test -p dadb-driver-mysql --lib
test tests::socket_path_is_unreachable ... ok
test tests::server_without_tls ... ok
test tests::unsupported_auth_method_is_reported ... ok
test tests::mariadb_previous_basics ... ok
test tests::mariadb_latest_basics ... ok
test tests::mysql_latest_basics ... ok
test tests::mysql_previous_basics ... ok
test tests::tls_modes_and_failures ... ok
test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 38.67s
```

시험이 확인한 것
- 네 버전(`*_basics`): 평문 연결, 연결 번호, 인증 길(MySQL 첫 연결은 `Sha2FullRsa`, 두 번째는 `Sha2Fast`, MariaDB는 `Native`), 다중 문장 거절(1064), `LOAD DATA LOCAL INFILE` 거절 뒤 연결 계속 사용, "가능하면"이 서버가 만든 인증서로 TLS, 틀린 비밀번호 1045(문구에 비밀번호 없음), 다른 연결의 `KILL QUERY`로 `DO SLEEP(30)`이 10초 안에 멈춤.
- `tls_modes_and_failures`(MySQL 9.7, 시험 CA): 첫 연결의 TLS 전체 인증(`Sha2FullTls`), 다섯 모드의 전송, 모르는 CA → `UnknownIssuer`, IP로 붙은 `VerifyFull` → `NameMismatch { host: "127.0.0.1", presented: ["localhost"] }`, 같은 IP의 `VerifyCa`는 TLS.
- `server_without_tls`(MariaDB 12.3 `--skip-ssl`): `Require` → `ServerRefused`, `Prefer` → 평문.
- `unsupported_auth_method_is_reported`(MariaDB 12.3 `ed25519` 사용자): 인증 전환 요청 → `UnsupportedMethod`(지원 방식 두 이름).
- 메모리 스트림: LOCAL INFILE 요청에 순번 2의 빈 패킷으로 답함, 소켓 닫힘 → `ConnectionLost`, 패킷 틀의 순번·잇기·꽉 찬 마지막 조각.

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings   # 경고 없음
cargo test --workspace                                   # exit=0
test result: ok. 145 passed (dadb-core)
test result: ok. 398 passed; 4 ignored (dadb-app)
test result: ok. 25 passed (dadb-driver-mysql)
test result: ok. 4 passed (dadb-driver-net)
PostgreSQL 단위·통합 테스트(TLS, 연결 포함) 모두 ok, 실패 0
```

`SLEEP`만 하는 문장(`DO SLEEP(30)`)은 `KILL QUERY`로 멈추면 에러 없이 끝난다(MySQL·MariaDB 문서의 동작). 그래서 시험은 "곧 끝남"과 "에러라면 1317"을 본다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계는 `establish`와 `Packets`, `classify`·`terminator`·`skip_result_set`·`refuse_local_infile`(command.rs)을 결과 스트림에 쓴다. `lib.rs`의 `dead_code` `expect`를 지운다.
- **`SELECT SLEEP(n)` 취소**: SLEEP만 하는 문장은 KILL을 받아도 에러 없이 `1`을 돌려준다. 4단계에서 사용자가 취소한 실행이 정상 결과로 끝나는 경우로 다룬다(화면은 지금처럼 "결과가 먼저 끝나 `Done`"). 취소 시험은 SLEEP만 하는 문장이 아니라 1317로 멈추는 쿼리로 하고, 4단계에서 그 쿼리를 서버로 확인해 고른다.
- 4단계 취소 연결은 `Established.addr`로 `open_tcp` + `handshake`를 쓴다.
