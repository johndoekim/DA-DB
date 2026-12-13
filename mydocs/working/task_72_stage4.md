# Task #72 4단계 보고서: TLS·SSH 연결

| 항목 | 값 |
|---|---|
| 이슈 | #72 |
| 브랜치 | `task/72-connection-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_72.md](../plans/task_72.md) |
| 구현계획서 | [task_72_impl.md](../plans/task_72_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### CA 묶음 `crates/drivers/net/src/tls.rs` (19-3)

- `load_ca_roots`는 PEM 인증서를 모두 모은 뒤 `RootCertStore::add_parsable_certificates`로 넣는다. rustls가 받지 못하는 인증서는 건너뛴다(libpq처럼).
- 받은 것이 하나도 없으면 `TlsFailure::CaFile`의 까닭이 `읽을 수 있는 인증서가 없다(읽지 못한 인증서 {n}개)`다. PEM 블록이 없으면 지금처럼 `PEM 인증서가 없다`, PEM이 깨졌으면 지금처럼 실패한다.
- 일부만 건너뛴 묶음은 알리지 않는다(수행계획서 2절). 건너뛴 것이 서버의 CA였다면 핸드셰이크에서 "발급 기관을 모른다"로 실패한다. 이 내용을 함수 문서에 적었다.

### `@revoked` `crates/ssh/src/known_hosts.rs`, `login.rs`, core `tunnel.rs`, 앱 `tunnel.rs` (29-1)

- `known_keys` → `host_keys(files, host, port) -> HostKeys { known, revoked }`. `@revoked` 줄의 키는 호스트 패턴과 상관없이 `revoked`에 넣는다(와일드카드 `@revoked * …`도). `known`에서는 철회된 키를 뺀다.
- `Verdict::Revoked`: 내민 키가 철회된 키면 다른 판단보다 먼저 거절한다. 같은 키의 보통 줄이 있어도, 다른 파일에 있어도 그렇다.
- `host_key_algorithms(&HostKeys)`는 `known`만 보므로 철회된 키의 종류를 앞에 두지 않는다.
- core `SshFailure::RevokedHostKey(Box<HostKey>)`(`SSH 서버의 호스트 키가 철회되었습니다`). 로그인의 `check`가 돌려준다.
- 앱 알림 글: `SSH 서버({host}:{port})의 호스트 키가 known_hosts에서 철회(@revoked)된 키라 연결하지 않았다(지문 {fingerprint}). 가로채기일 수 있다. 서버 관리자에게 지금 호스트 키를 확인한다`.
- 모듈 문서를 고쳤다(`@revoked`를 보는 범위와 `OpenSSH`와의 차이).

### 버린 채널 `crates/ssh/src/lib.rs` (29-2)

- `open_stream`의 여는 작업은 터널 코어를 `Weak`로 든다. 채널이 열리면 `upgrade`해 스트림을 만들고, 터널을 쓰는 곳이 모두 없어졌으면 채널을 닫고 끝낸다.
- `unused`는 기다리는 쪽이 닫히고 `Weak::strong_count() == 0`이면 돌아온다. 버린 작업 둘이 서로를 터널을 쓰는 곳으로 세지 않는다.

### 로그인 상태 `crates/ssh/src/login.rs`, `test_server.rs` (29-3)

- `logged_in: Arc<AtomicBool>` → `state: Arc<LoginState>`. `LoginState(AtomicU8)`는 `PENDING`, `LOGGED_IN`, `ENDED` 셋이다.
  - `log_in()`: 인증 뒤 `PENDING → LOGGED_IN`을 `compare_exchange`한다. 실패(이미 `ENDED`)면 로그인이 `SshFailure::Unreachable("인증 직후 SSH 서버가 연결을 끊었다")`로 실패한다.
  - `end()`: 끊김 알림(`disconnected`, `Drop`)이 `PENDING → ENDED`를 시도한다. 이미 `LOGGED_IN`이면 `true`라 지금처럼 터널 끊김(`Link::fail`)을 알린다.
- 시험 서버 `Options.drop_after_auth: Option<usize>`: 그 순번(1부터)의 로그인은 `auth_succeeded`에서 `disconnect`한다. 서버 로그에 `dropped after auth`를 남긴다.

## 2. 계획과 달라진 점

- **`LoginState` newtype**: 계획은 `Arc<AtomicU8>`과 상수였다. 바꾸는 두 자리(`log_in`, `end`)를 메서드로 묶었다. 동작은 같다.
- **늦게 열린 채널을 닫기**: 계획은 "실패하면 채널을 버린다"였다. 세션과 함께 닫히지만 채널부터 `close()`한다.
- **29-3 테스트의 판정**: 끊김이 로그인 작업보다 먼저 닿으면 로그인 실패, 나중에 닿으면 터널 끊김이다. 둘 다 바른 결과라 테스트는 둘 중 하나면 통과로 본다. 실제로는 15번 모두 두 경우(데이터, 제어 세션) 다 로그인 실패(`인증 직후 SSH 서버가 연결을 끊었다`) 쪽이었다. 고치기 전 코드는 둘 다 아니어서(죽은 세션으로 성공) 잡힌다.
- **철회된 키만 저장된 호스트**: `bastion K`와 `@revoked * K`가 있고 서버가 다른 키 `N`을 내밀면 처음 보는 키(`New`)로 묻는다. 철회된 키는 이 호스트를 알아보는 근거가 아니어서다. `OpenSSH`는 보통 줄을 저장된 키로 세어 바뀐 키로 본다. 계획의 "known에서 철회된 키는 뺀다"를 따른 결과이며 문서(5단계)에 적는다.

## 3. 테스트와 확인 결과

### 새 테스트

- net `tls`
  - `bundle_skips_unparsable_certificates`: base64는 맞지만 인증서가 아닌 `CERTIFICATE` 블록과 맞는 CA를 이으면 루트 1개다.
  - `bundle_without_usable_certificate_fails`: 그런 블록만 있으면 `CaFile`이고 까닭에 `읽을 수 있는 인증서가 없다`와 `1개`가 있다.
- ssh `known_hosts`
  - `revoked_key_is_refused_even_with_plain_line`: 보통 줄과 `@revoked` 줄의 차례, 다른 호스트 패턴, 와일드카드와 탭, 감춘 줄과 함께, 다른 파일에 있는 `@revoked`에서 모두 `Revoked`.
  - `revoked_only_is_not_new`: `@revoked * K`만 있으면 `K`는 `Revoked`, 다른 키는 `New`. 다른 키의 보통 줄이 있으면 그 키는 `Trusted`, 세 번째 키는 `Changed`(보통 줄의 줄 번호).
  - `revoked_algorithm_is_not_preferred`: `bastion RSA`와 `@revoked * RSA`면 첫 종류가 Ed25519이고, Ed25519 키는 `New`.
  - 지금 테스트 `markers_and_wildcards_are_ignored`에서 `@revoked` 줄을 뺐다(이제 보는 줄이다).
- ssh `tests`
  - `two_abandoned_opens_do_not_keep_sessions`(29-2): 에디터 길과 트리 길에서 `stuck`을 하나씩 시간 초과시키고 길을 버리면 세션이 모두 닫힌다.
  - `drop_right_after_auth_is_a_failure`(29-3): `drop_after_auth`가 1(데이터 세션)이든 2(제어 세션)든 `open`이나 `ready()`가 `인증 직후` 로그인 실패이거나 터널이 끊긴 것으로 알린다.
- app `tunnel`: `ssh_failure_texts_tell_what_to_do`에 `RevokedHostKey`(호스트와 포트, `철회(@revoked)`, 지문, `관리자`).

고치기 전 코드에서 29-2·29-3 테스트는 둘 다 5초 기다림에서 실패했다(`두 세션이 모두 닫힌다`, `터널이 끊긴 것을 안다`). 19-3 테스트는 `invalid peer certificate: BadEncoding`으로 실패했다.

```text
test known_hosts::tests::markers_and_wildcards_are_ignored ... ok
test known_hosts::tests::revoked_algorithm_is_not_preferred ... ok
test known_hosts::tests::revoked_key_is_refused_even_with_plain_line ... ok
test known_hosts::tests::revoked_only_is_not_new ... ok
test tests::drop_right_after_auth_is_a_failure ... ok
test tests::two_abandoned_opens_do_not_keep_sessions ... ok
test tls::tests::bundle_skips_unparsable_certificates ... ok
test tls::tests::bundle_without_usable_certificate_fails ... ok
test tunnel::tests::ssh_failure_texts_tell_what_to_do ... ok
```

Docker OpenSSH 통합 테스트도 돌렸다.

```text
$ cargo test -p dadb-ssh --test openssh
test result: ok. 7 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 39.18s
```

### 전체 확인

```text
$ cargo fmt --all --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 13.20s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 13.05s
$ cargo test --workspace --no-fail-fast -- --test-threads=4
58 suites, 2012 passed, 0 failed, 21 ignored
```

clippy가 처음에 `doc_markdown`(모듈 문서의 `OpenSSH`에 백틱)과 `single_match_else`(29-3 테스트의 `match`를 `if let`으로)를 냈다.

### 변이 확인

하나씩 바꾸고 테스트를 돌린 뒤 되돌렸다(`cmp`로 확인). 8개 모두 잡혔다.

| | 바꾼 것 | 잡은 테스트 |
|---|---|---|
| M1 | 첫 실패에서 멈추기(옛 `roots.add(cert)?`) | `bundle_skips_unparsable_certificates`, `bundle_without_usable_certificate_fails` |
| M2 | `Revoked` 검사 빼기 | `revoked_key_is_refused_even_with_plain_line`, `revoked_only_is_not_new` |
| M2b | 저장된 키에서 철회된 키를 빼지 않기 | `revoked_algorithm_is_not_preferred` |
| M2c | 호스트 패턴이 맞는 `@revoked`만 보기(`OpenSSH`처럼) | `revoked_key_is_refused_even_with_plain_line` |
| M3 | 여는 작업이 터널을 강하게 듦 | `two_abandoned_opens_do_not_keep_sessions` |
| M4 | `compare_exchange` 대신 저장만 | `drop_right_after_auth_is_a_failure` |
| M4b | 끊김이 상태를 바꾸지 않음(옛 `lost`) | `drop_right_after_auth_is_a_failure` |
| M5 | 철회 알림 글을 바꿈 | `ssh_failure_texts_tell_what_to_do` |

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 문서: 아키텍처에 CA 묶음 규칙, `@revoked`의 범위(호스트 패턴을 보지 않음, 철회된 키만 있는 호스트는 처음 보는 호스트), 로그인 상태를 적는다.
