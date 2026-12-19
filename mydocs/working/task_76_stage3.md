# Task #76 3단계 보고서: 드라이버 연결

| 항목 | 값 |
|---|---|
| 이슈 | #76 |
| 브랜치 | `task/76-sqlserver-driver` |
| 마일스톤 | P2 |
| 수행계획서 | [task_76.md](../plans/task_76.md) |
| 구현계획서 | [task_76_impl.md](../plans/task_76_impl.md) |
| 작성일 | 2026-12-19 |
| 승인 | 2026-12-19 작업지시자의 이어서 진행 지시("Phase2 남은 이슈들을 머지까지 계속 해 가면서 쭉 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

새 크레이트 `dadb-driver-sqlserver`가 SQL Server 2017·2019·2022·2025에 연결한다. 앱의 연결 폼에 "SQL Server"(기본 포트 1433)가 보인다. `app`은 고치지 않았다.

- **TDS 7.4를 직접 말한다.** 새 외부 의존성은 없다.

| 파일 | 하는 일 |
|---|---|
| `packet.rs`, `cursor.rs` | 패킷을 읽고 쓴다. 읽기와 쓰기 모두 어디서 버려도 이어진다 |
| `stream.rs`, `prelogin.rs`, `handshake.rs` | 암호화 범위를 정하고, PRELOGIN 안에서 TLS를 맺고, 로그인한다 |
| `login.rs` | 로그인 메시지. 비밀번호가 든 버퍼는 버릴 때 0으로 덮는다 |
| `token.rs`, `types.rs`, `rows.rs`, `decode.rs`, `collation.rs` | 응답을 읽어 core `Value`로 바꾼다 |
| `error.rs` | 서버 메시지를 core 에러로 바꾼다 |
| `read_only.rs` | 읽기 전용 머리글과 보내기 전 검사 |
| `cancel.rs`, `connection.rs` | 취소와 연결의 상태 |

- **TLS 모드**: 수행계획서 3.6의 표대로다. "사용 안 함"에서도 로그인 패킷은 암호화한다. 서버가 암호화를 강제하면 "사용 안 함"이어도 전부 암호화하고 화면에도 그렇게 보인다.
- **연결 에러의 갈래**: 비밀번호 틀림(18456)과 없는 DB(4060)는 서버의 거절이다. 인증서 실패는 "모르는 발급자"와 "이름 불일치"로 나뉜다. SQL Server가 아닌 서버에 붙으면 비밀번호를 보내기 전에 그만둔다.
- **읽기 전용**: 연결할 때 머리글이 듣는지(`XACT_STATE() = -1`) 보고, 듣지 않으면 연결하지 않는다.
- **서버에 알리는 것**: 앱 이름(`DA-DB`, 트리는 `DA-DB tree`)만 알린다. PC 이름은 보내지 않는다.
- **SSH 터널**: 다른 드라이버처럼 core `Tunnel`만 안다.
- **등록**: `crates/drivers/registry`의 기능 `sqlserver`(기본으로 켬).

## 2. 계획과 달라진 점

- **"가능하면"과 "필수" 모드는 이제 TLS 핸드셰이크의 서명도 보지 않는다. PostgreSQL과 MySQL에도 적용된다.** SQL Server가 스스로 만드는 인증서가 X.509 v1이라 `webpki`가 읽지 못하고, 읽지 못하면 서명도 확인할 수 없어 연결이 실패했다. 이 두 모드는 원래 아무 인증서나 받으므로 가로채는 쪽은 자기 인증서로 서명하면 그만이다. 서명을 보아도 더 막는 것이 없어 안전은 그대로다. 인증서를 검증하는 두 모드("CA 확인", "전체 확인")는 바뀌지 않는다.
- **4·5단계의 드라이버 코드(행 읽기, 실행, 취소)도 이 커밋에 들어 있다.** 읽기 전용 확인과 세션 설정이 결과를 읽어야 하고, 취소가 연결의 쓰기 쪽 구조를 정하기 때문이다. 그 코드의 통합 테스트는 4·5단계 커밋에 있다.
- `SET TEXTSIZE`는 보내지 않는다. 로그인 메시지의 ODBC 옵션으로 이미 `-1`(제한 없음)이다.
- TLS 테스트는 `tests/tls.rs`로 나누지 않고 `tests/connect.rs`에 두었다. 서버 하나가 메모리를 1~2 GB 써서 컨테이너 수를 줄였다.
- 로그인 거절에서 서버 메시지의 언어는 서버 설정을 따른다(계획 그대로이나, 한국어 서버에서는 한국어로 온다).

## 3. 테스트와 확인 결과

이 단계의 파일만 담은 트리에서 돌렸다.

```text
$ cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo test --workspace --no-fail-fast   (묶음별 "test result" 합계)
63 suites, 2363 passed, 3 failed, 27 ignored
  실패 3개: dadb-driver-mysql --lib 의 mysql_latest_basics, mysql_previous_basics, mysql_latest_tls_modes_and_failures
  Docker가 켜져 있어야 한다: … WaitContainer(StartupTimeout)
$ cargo test -p dadb-driver-mysql --lib   (같은 트리에서 다시)
test result: ok. 63 passed; 0 failed
```

실패 셋은 MySQL 컨테이너가 60초 안에 뜨지 못한 것이다. SQL Server 컨테이너 둘과 변이 확인을 함께 돌리던 때였고, 부하가 없을 때 같은 트리에서 다시 돌려 모두 통과했다.

2022만 자동으로 돌고, 나머지 버전은 이미지가 커서 `--include-ignored`로 돌렸다.

```text
$ cargo test -p dadb-driver-sqlserver -- --include-ignored --test-threads 1
src/lib.rs        34 passed; 0 failed
tests/connect.rs   8 passed; 0 failed   (2017, 2019, 2022, 2025, 인증서, 닿지 않는 서버)
tests/tunnel.rs    2 passed; 0 failed
```

**단위 테스트**는 가짜 서버로 실제 서버에서 만들기 어려운 순서를 본다.

- 응답이 어느 바이트에서 멈추고 거기서 읽기를 버려도 다음 문장이 제 답을 받는다(응답의 모든 바이트에서).
- 한 바이트씩 와도 결과가 같다.
- 프로토콜과 맞지 않는 응답을 받으면 연결을 더 쓰지 않는다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계는 타입 대응과 실행의 통합 테스트, 5단계는 취소와 읽기 전용의 통합 테스트다. 두 단계에서 드러난 결함은 이 커밋의 코드에 이미 고쳐 넣었고, 무엇이었는지는 그 단계 보고서에 적는다.
- 트리는 #77까지 비어 있다.
