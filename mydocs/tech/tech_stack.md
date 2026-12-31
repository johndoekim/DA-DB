---
kind: decision
status: active
canonical: mydocs/tech/tech_stack.md
last_verified: 2026-12-31
---

# 기술 스택

드라이버를 추가하거나 의존성을 고를 때 이 표를 따른다. 표에 없는 크레이트를 새로 넣을 때는 CLAUDE.md 8절(코딩 규칙)에 따라 바이너리 크기와 시작 시간에 주는 영향을 확인한다.

DB 드라이버는 표에 적힌 것도 후보로 본다. 그 DB 작업을 시작할 때 크레이트가 계속 관리되는지, 실행 중인 쿼리를 서버에서 멈추는 취소를 지원하는지 다시 확인하고 이 표를 고친다. 각 DB를 어느 Phase에서 지원하는지는 [로드맵](roadmap.md)에 있다.

| 영역 | 선택 | 비고 |
|---|---|---|
| UI | **GPUI Kit** (`gpui-kit`, 구 gpui-component) | GPUI와 GPUI Component를 짝 맞춘 버전으로 함께 가져온다. crates.io 정확한 버전으로 고정([GPUI 작업 시 주의](../manual/gpui_guide.md)). DataTable(가상 스크롤), 코드 에디터(Tree-sitter, LSP), 독 레이아웃 기본 제공. SQL 문법 강조는 `tree-sitter-sql` 기능으로 켠다 |
| 비동기 | GPUI executor + 드라이버용 tokio 런타임 | tokio는 첫 연결 때 만드는 멀티 스레드 런타임(작업 스레드 2)이다(#9). 연결마다 세션 작업이 화면과 채널로 주고받는다([아키텍처](architecture.md#app과-드라이버-연결), [GPUI 작업 시 주의](../manual/gpui_guide.md)) |
| TLS | `rustls` 0.23(암호 구현 `ring`) + `tokio-postgres-rustls` + `rustls-platform-verifier` | #19에서 정했다. 검증 실패를 OS와 상관없이 같은 갈래로 받아 알아들을 수 있는 문구로 바꾸고, Linux에서 OpenSSL이 필요 없다. CA 파일이 없으면 OS가 검증한다(Windows는 OS 인증서 체인 API: 필요할 때 루트를 내려받고 폐기를 확인한다). 실행 파일 +1,586,688 B(+3.8%). 미리 잰 값으로 `native-tls`(SChannel)는 +104,448 B였지만, 실패가 OS 에러 코드와 OS 문장으로만 와서 OS마다 따로 대응해야 한다([Task #19 수행계획서](../plans/task_19.md) 4.1절). `aws-lc-rs`는 C 빌드 도구가 필요해 쓰지 않는다. 공급자는 설정마다 넘기고 프로세스 기본값은 건드리지 않는다. #27에서 모드별 설정과 인증서 실패 분류를 공용 크레이트 `dadb-driver-net`으로 옮겨 MySQL 드라이버도 쓴다(`tokio-rustls` 0.26, 기본 기능을 꺼 `aws-lc-rs`를 막는다). 암호가 걸린 클라이언트 키는 `pkcs8`(RustCrypto)로 푼다(#182). `russh`가 이미 같은 버전을 쓰고 3DES와 SHA-1도 잠금 파일에 있어 새 패키지는 없다 |
| PostgreSQL | `tokio-postgres` | Phase 0(#8)에서 `sqlx`에서 바꿨다. `CancelToken`으로 로그인 없이 서버에 취소 요청을 보내고, 결과를 받는 쪽이 가져간 만큼만 읽는다. `sqlx`(v0.9.1)에는 서버 측 취소 요청 기능이 없다. 근거는 [Task #8 수행계획서](../plans/task_8.md) 3.1절. 결과는 바이너리로 받아 드라이버가 `Value`로 바꾼다([아키텍처](architecture.md#postgresql-드라이버의-타입-대응)) |
| MySQL/MariaDB | `mysql_common` =0.38.2(기본 기능 끔) + 드라이버가 직접 짠 연결 | #27에서 정했다. 패킷 해석과 인증 암호만 `mysql_common`(네트워크 입출력이 없는 크레이트)에 맡기고, 연결·주고받기는 tokio로 직접 한다. `mysql_async`와 `sqlx-mysql`은 다중 문장과 LOCAL INFILE을 끌 수 없고(`sqlx`는 서버 측 취소도 없다), TLS 검증과 공급자 설정이 PostgreSQL과 달라진다. 직접 짜서 능력 플래그를 정하고, `next_chunk`가 당길 때만 행을 읽고, TLS를 공용 크레이트로 맞춘다. 취소는 새 연결로 `KILL QUERY`. 새 외부 패키지는 `mysql_common`, `sha1`, `btoi`, `saturating`, `num-bigint` 0.5(RSA)이고 C 빌드 도구가 필요 없다(`flate2`는 `rust_backend`). 실행 파일 +471,552 B(+1.0%). 0.x라 올릴 때는 따로 커밋한다. 근거는 [Task #27 수행계획서](../plans/task_27.md) 4.1절 |
| SQLite | `rusqlite` =0.43.0(기본 기능 끔, `bundled`·`hooks`) + 연결마다 전용 스레드 | #28에서 정했다. SQLite 3.54.1을 함께 빌드한다(C 컴파일러는 `ring`이 이미 쓴다). 취소 핸들(`sqlite3_interrupt`), 잠금 대기 처리기, 진행 처리기, 둘째 문장 거절이 공개 API에 있다. 드라이버의 `unsafe`는 UTF-8이 아닌 열 이름을 읽는 파일 하나(`names.rs`)뿐이다. `sqlx-sqlite`는 안에서 같은 C 라이브러리를 쓰면서 의존성이 더 많고 PostgreSQL·MySQL에서 `sqlx`를 쓰지 않아 공유 이점이 없다. `turso`(Rust로 다시 쓴 SQLite)는 0.8.4(2026-12 확인)라 사용자 DB 파일을 맡기기에 이르다. 새 외부 패키지는 `rusqlite`, `libsqlite3-sys`, `fallible-iterator` 0.3, `fallible-streaming-iterator`, `vcpkg`(빌드 때만)다. 실행 파일 +1,901,056 B(+4.1%). 0.x라 올릴 때는 따로 커밋하고, 올리면 키워드 테스트(`tests/keywords.rs`)가 목록이 맞는지 본다. 근거는 [Task #28 수행계획서](../plans/task_28.md) 4.1절 |
| 드라이버 통합 테스트 | `testcontainers-modules` (dev 전용) | 실제 DB를 Docker 컨테이너로 띄운다. `cargo test --workspace`에 Docker가 필요하다. MySQL 드라이버는 MySQL 9.7·MariaDB 12.3(그때의 LTS)에서 전체를, MySQL 8.4·MariaDB 11.8(이전 LTS)에서 연결·실행·취소·읽기 전용·예약어와 키워드를 시험한다(#27). SQLite 드라이버는 임시 폴더의 실제 파일로 시험하고 Docker가 필요 없다(#28) |
| CI | GitHub Actions, `ubuntu-24.04`와 `windows-2025` 러너 | #26에서 정했다(`.github/workflows/ci.yml`). push할 때마다 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`를 돈다. 드라이버 통합 테스트는 러너의 Docker로 돈다. Rust는 그때의 최신 stable이고, 빌드 캐시는 `Swatinem/rust-cache`다(캐시 사용 약 6분, 없으면 약 16분). GPUI가 Linux에서 쓰는 시스템 패키지: `pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libfontconfig-dev libfreetype-dev`. Windows 러너는 #114에서 더했다. `main`에 머지할 때와 손으로 부를 때(`gh workflow run ci.yml --ref <브랜치>`) clippy와 Docker 없이 도는 테스트를 돈다. 비공개 저장소는 Windows 러너의 사용 시간을 두 배로 세고, Windows 러너의 Docker는 Linux 이미지(`postgres`)를 띄우지 못하기 때문이다([Task #114 수행계획서](../plans/task_114.md) 3절). 작업 브랜치의 Windows 전용 코드(`cfg(windows)`)는 단계마다 이 PC에서 확인한다 |
| 의존성 검사 | `cargo-deny` 0.22.3 | #114에서 정했다. 보안 권고, 라이선스, 출처를 `deny.toml` 하나로 본다. 아래 [의존성 검사](#의존성-검사) |
| SQL Server | 드라이버가 TDS 7.4를 직접 말한다 + `encoding_rs` | #76에서 정했다. #59에서 고른 `tiberius-ng`를 쓰지 않기로 바꿨다. `tiberius-ng` 0.14.0(2026-12-19 확인)은 행 수와 트랜잭션 상태를 주지 않고, `execute`가 `sp_executesql`이라 `#임시`·`USE`·`SET`이 세션에 남지 않고, 인증서 실패가 글뿐이고, 검증하지 않는 TLS 모드에는 프로세스 기본 암호 공급자가 필요하다. 원래 `tiberius`(prisma)는 API가 같고 aws-lc-rs를 켠다. Microsoft의 `mssql-tds`는 TCP를 스스로 열어 SSH 터널을 넣을 수 없고 TLS가 Schannel·OpenSSL이다. 필요한 프로토콜은 로그인, SQL 배치, 결과 토큰, Attention뿐이고 공개 명세([MS-TDS](https://learn.microsoft.com/openspecs/windows_protocols/ms-tds/))가 있어 MySQL 드라이버(#27)처럼 직접 짰다. TLS는 공용 크레이트 `dadb-driver-net`을 쓴다. 새 외부 패키지는 없다(`encoding_rs`는 GPUI와 파일 인코딩(#81)이 이미 쓴다). Windows 계정 로그인(#181)은 Windows에 든 SSPI를 GPUI가 이미 쓰는 `windows` 크레이트로 부른다. `sspi` 크레이트는 크고, 지금 로그인한 계정의 자격을 쓰지 못해 비밀번호를 받아야 해서 넣지 않았다. 통합 테스트는 2022를 자동으로, 2017과 2025는 `--include-ignored`로 돈다(이미지가 크다). 근거는 [Task #76 수행계획서](../plans/task_76.md) 3.1절, 동작은 [아키텍처](architecture.md#sql-server-드라이버의-연결과-실행) |
| Oracle | `oracledb` (Oracle 공식) | Phase 4(#78, 2026-12-24에 Phase 3에서 옮겼다), **시작 조건이 있다**: 다른 스레드에서 실행 중인 호출을 멈추는 공개 API가 생기면 시작한다(#59에서 작업지시자가 정했다). 순수 Rust 드라이버라 Instant Client가 필요 없어 기본 빌드에 넣는 것이 목표다. #59에서 다시 확인했다(2026-12-07). 26.0.0-beta.6(2026-11-12)이고 몇 주마다 베타를 낸다. 취소 API가 없다. `set_call_timeout`은 호출 전에 걸어야 하고, 실행 중에 부르면 같은 잠금에 막혀 호출이 끝날 때까지 기다린다. 업스트림 [#24](https://github.com/oracle/rust-oracledb/issues/24)가 열려 있고, 관리자는 async API와 함께 풀겠다고 했다(2026-09-20). 다른 세션의 `ALTER SYSTEM CANCEL SQL`은 beta.6부터 듣지만 보통 사용자에게 없는 권한이 필요하다. API가 동기라 SQLite처럼 연결마다 전용 스레드를 둔다. `rustls`를 기본 기능으로 가져와 aws-lc-rs가 따라오고, 루트 인증서는 내장 목록(`webpki-roots`)이다. 시작할 때 다시 본다. 읽기 전용은 `SET TRANSACTION READ ONLY`가 트랜잭션마다 걸어야 하는 것으로 보여 #78 첫 단계에서 확인한다(#59 최종 검토. 확인하지 않았다). 다른 안인 `oracle`(ODPI-C 기반, 실행 시 Instant Client 필요)은 `break_execution`으로 취소할 수 있지만 마지막 커밋이 2025-03이다. 통합 테스트 이미지는 `gvenzl/oracle-free:23-slim-faststart`(비공식, testcontainers 모듈 `oracle`)이고 amd64 압축 1,333 MB다 |
| ClickHouse | 드라이버가 HTTP와 `RowBinaryWithNamesAndTypes`를 직접 말한다 | #185에서 정했다. 새 외부 패키지는 없다. 처음 안인 `clickhouse` 크레이트는 결과를 미리 정한 구조체로 받아 열을 모르는 SQL 클라이언트에 맞지 않고, 연결을 스스로 열어 SSH 터널을 넣을 수 없다. 원본 TCP 프로토콜(9000)은 서버 버전에 따라 바뀌고 그 포트를 열지 않은 서버가 많다. DBeaver의 연결도 HTTP 포트다. TLS와 연결은 공용 크레이트 `dadb-driver-net`을 쓴다. 통합 테스트는 26.12와 25.8(LTS)에서 돈다(이미지 `clickhouse/clickhouse-server`). 근거는 [Task #185 수행계획서](../plans/task_185.md), 동작은 [아키텍처](architecture.md#clickhouse-드라이버) |
| DuckDB | 공식 라이브러리 v2.0.1의 C API를 `libloading`으로 직접 부른다 | #186에서 정했다. 새 외부 패키지는 없다(`libloading`은 GPUI가 이미 쓴다). 처음 안인 `duckdb` 크레이트의 `bundled`는 실행 파일을 두 배 가까이 키우고, C++ 엔진 전체를 매번 빌드하고, `arrow` 크레이트들이 딸려 온다. 라이브러리는 실행 파일 옆에 두고 DuckDB에 처음 연결할 때 부른다. 버전과 SHA-256은 `scripts/fetch_duckdb.ps1`에 고정한다. 올릴 때는 그 스크립트, `engine.rs`의 `ENGINE_VERSION`, `ffi.rs`의 선언, `third_party_notices.ps1`과 `packaging/licenses/duckdb.txt`를 함께 고친다. C API v2는 함수 대부분이 아직 바뀔 수 있어 v1을 쓴다. 근거는 [Task #186 수행계획서](../plans/task_186.md) 3절에 있다 |
| MongoDB | `mongodb` (공식) | Phase 4. 표 형태가 아닌 전용 결과 화면 필요 |
| Redis | `redis` | Phase 4. 전용 화면 필요 |
| SSH 터널 | `russh` =0.65.4(기본 기능 끔, `ring`·`rsa`) | #29에서 정했다. 순수 Rust이고 tokio 위에서 돈다. 시스템 `ssh`를 실행하는 안, `ssh2`(libssh2), `russh`를 고쳐 쓰는 안과 견준 것은 [Task #29 수행계획서](../plans/task_29.md) 4.1절에 있다. 흐름 제어 문제 때문에 SSH 세션을 둘 쓴다([아키텍처](architecture.md#ssh-터널)). 실행 파일 +3.9 MB(48.0 → 51.9 MB), 패키지 +73개(대부분 RustCrypto). **올릴 때 확인할 것**: ① [RustSec](https://rustsec.org/advisories/) 권고(2026년에만 6건이라 자주 올린다) ② `cargo test -p dadb-ssh`와 5분 멈춤 시험(`cargo test -p dadb-ssh --release --test openssh -- --ignored`) ③ 흐름 제어([#730](https://github.com/warp-tech/russh/pull/730), [#840](https://github.com/warp-tech/russh/pull/840))가 고쳐졌으면 세션을 하나로 줄일지 ④ 처리기 trait에 서버가 여는 채널이 늘었으면 거절한다(기본 구현은 받아들인다) ⑤ 시간으로 하는 키 교환이 여전히 꺼져 있는지(`login.rs`의 `limits`. 켜지면 5분 멈춤이 끊길 수 있다) ⑥ SSH 에이전트(#183)에 쓰는 `AgentClient`와 `authenticate_publickey_with`의 순서(서버가 키를 받겠다고 한 뒤에만 서명을 청한다). Pageant는 `russh`가 이미 부르던 `pageant` 크레이트를 쓴다 |
| 자격 증명 | `keyring-core` + OS별 저장소(`windows-native-keyring-store`) | OS 키체인 사용. 비밀번호를 평문 설정 파일에 저장하지 않는다. 묶음 크레이트 `keyring` 대신 공통 크레이트와 저장소를 직접 쓴다(#18): 필요한 저장소만 들어가고, 저장소를 주입해 테스트에서 메모리 키체인을 쓴다. Windows 항목은 보관 범위 `Local`(이 PC에만). macOS·Linux 저장소는 그 OS에서 확인할 수 있을 때 더한다. `windows-native-keyring-store`는 기본 기능 `search`(정규식으로 항목 찾기, `regex`)를 끈다(#72). 앱은 항목을 찾지 않는다 |
| 비밀값 지우기 | `zeroize` 1.9(기본 기능 끔, `alloc`) | `Password`를 버릴 때 내용을 0으로 덮는다(#72). 키링·`russh`·`rustls`가 이미 쓰던 크레이트라 새 패키지가 없다(`Cargo.lock`은 dadb-core의 의존성 줄만 는다) |
| DBeaver 비밀번호 파일 풀기 | `aes` 0.9, `cbc` 0.2 | DBeaver 가져오기(#74)가 `credentials-config.json`(AES-128-CBC, PKCS#7 채우기)을 푼다. `russh`가 이미 같은 버전을 써서(`pkcs5`, `aes-gcm`) 새 패키지가 없다(`Cargo.lock`은 dadb-config의 의존성 줄만 는다) |
| 설정 | `serde` + `toml` 1, `dirs` | 연결 목록 `connections.toml`(`dadb-config`, #18). 실행 파일 몫은 `toml` 약 32 KB. OS 설정 폴더는 `dirs::config_dir()` |

UI 프레임워크로 GPUI를 고른 이유는 [배경 조사](background_research.md#ui-프레임워크-비교-gpui를-고른-이유)에 있다.

## 의존성 검사

`.github/workflows/deps.yml`이 `cargo deny check`를 돈다. `Cargo.toml`·`Cargo.lock`·`deny.toml`이 바뀐 push, 매주 월요일 아침, 손으로 부를 때다. 이 PC에서는 같은 판을 설치해(`cargo install --locked cargo-deny@0.22.3`) 같은 명령으로 돈다.

실패하면 다음과 같이 한다.

| 실패 | 할 일 |
|---|---|
| 보안 권고(`advisories`) | 고친 판으로 올린다(`cargo update -p <크레이트>`). 올라가지 않으면 함께 올릴 크레이트를 찾는다(`cargo update -p <크레이트> --precise <판> --dry-run`). 고친 판이 없으면 우리가 그 코드를 쓰는지 보고, 쓰지 않을 때만 `deny.toml`의 `ignore`에 까닭과 지울 때를 적는다 |
| 배포가 철회된 판(`yanked`, 경고) | 다음에 의존성을 고칠 때 올린다 |
| 라이선스(`licenses`) | 실행 파일로 배포할 수 있는지, 고지할 것이 있는지 보고 허용 목록에 더한다. GPL처럼 앱의 소스 공개를 요구하는 것은 넣기 전에 작업지시자에게 묻는다 |
| 쓰지 않는 라이선스(`license-not-encountered`) | 허용 목록에서 지운다 |
| 출처(`sources`) | crates.io의 크레이트로 바꾼다. git 의존성은 쓰지 않는다 |

**Linux 전용 크레이트만 올려도 Windows 쪽이 바뀔 수 있다**(#240). `cargo update`가 버전 범위가 넓은 크레이트(`winapi-util`, `dirs-sys` 등)의 `windows-sys` 연결을 다른 버전으로 옮긴다. 올린 뒤 `third_party_notices.ps1 -Check`가 다르다고 하면 `Cargo.lock`의 `diff`에서 `windows-sys` 줄을 찾아 원래 버전으로 되돌리고, `cargo metadata --locked`로 맞는지 본다.

**제3자 고지**: 의존성을 바꾸면 `pwsh scripts/third_party_notices.ps1`로 `packaging/THIRD-PARTY-NOTICES.txt`를 다시 만들어 함께 커밋한다(#119). 같은 워크플로가 의존성과 맞는지 본다. 방법은 [Windows 배포 파일 만들기](../manual/windows_package.md) 5절에 있다.

**GitHub 액션**은 커밋 SHA로 고정하고 판을 주석으로 적는다. 태그는 나중에 다른 코드로 옮길 수 있기 때문이다. 저절로 올라가지 않으므로 워크플로를 고칠 때 새 판이 있는지 본다. 태그가 가리키는 SHA는 `gh api repos/<주인>/<이름>/commits/<태그> --jq .sha`로 찾는다. `cargo-deny`를 올릴 때는 워크플로의 판과 SHA-256을 함께 바꾼다.
