# Task #8 최종 보고서: Driver trait과 PostgreSQL 드라이버 (스트리밍, 쿼리 취소)

| 항목 | 값 |
|---|---|
| 이슈 | #8 |
| 브랜치 | `task/8-pg-driver-cancel` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_8.md](../plans/task_8.md) |
| 구현계획서 | [task_8_impl.md](../plans/task_8_impl.md) |
| 단계 보고서 | [1단계](../working/task_8_stage1.md), [2단계](../working/task_8_stage2.md), [3단계](../working/task_8_stage3.md), [4단계](../working/task_8_stage4.md), [5단계](../working/task_8_stage5.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21, PR 생성까지)으로 G4에서 멈추지 않음. 2026-11-21 G5 승인(머지) |

## 1. 결과 요약

실행 중인 쿼리를 서버에서 실제로 멈출 수 있음을 확인했다. core에 Driver·Connection trait과 상황별 에러를 만들고, PostgreSQL 드라이버로 결과를 묶음 단위로 받는다.

**판정**

| 항목 | 기준 | 결과 | 판정 |
|---|---|---|---|
| 쿼리 취소 | `SELECT pg_sleep(60)` 취소 뒤 1초 안에 그 백엔드의 `state`가 `active`에서 벗어나고 연결 유지(로드맵 합격 기준의 서버 쪽) | release 10회 **최대 30.2ms**, 중앙값 28.9ms. 같은 pid로 다음 쿼리 성공 | **통과** |
| 묶음 단위 스트리밍 | 결과 전체를 메모리에 올리지 않는다(CLAUDE.md 5절) | 10만 행 × 20열을 1,000행 묶음 100개로 받음. 1천만 행 쿼리는 받는 쪽이 멈추자 서버가 168,969행(1.7%)에서 멈춤 | **통과** |

UI가 다음 프레임에 취소 상태로 바뀌는지는 화면을 연결하는 P0-4(#9)에서 잰다.

**만든 것**
- **PostgreSQL 크레이트를 `sqlx`에서 `tokio-postgres`로 바꿨다.**
  - `sqlx`(v0.9.1)는 취소에 쓰는 pid와 secret key를 받아 두기만 하고 쓰지 않는다. 그래서 서버에 취소 요청을 보낼 수 없다.
  - `tokio-postgres`의 `CancelToken`은 로그인 없이 취소 요청을 보낸다. 결과도 받는 쪽이 가져간 만큼만 읽는다.
  - 작업지시자가 B안으로 정했다.
- **core 계약**
  - `Driver`, `Connection`, `ResultStream`, `CancelHandle`(`async-trait`). 취소 핸들은 연결과 따로 있다. 결과 스트림은 연결을 빌리므로, 한 연결에 결과가 하나만 열리는 것을 컴파일러가 막는다.
  - 열이 없는 결과는 `Execution::Command { rows_affected }`로 받는다.
  - 상황별 에러: `ConnectError`(`Unreachable`, `Rejected`), `QueryError`(`Cancelled`, `Server`, `ConnectionLost`, `Unexpected`), `CancelError`. `ServerError`는 SQLSTATE, 메시지, 위치를 담는다.
  - `ConnectionConfig`와 `Password`(`Debug`로 찍어도 나오지 않음)
  - `ColumnKind`: app이 PostgreSQL 타입 이름 대신 이것으로 열 너비와 정렬을 정한다.
- **PostgreSQL 드라이버**
  - 연결 시간 제한 10초를 주소 조회, TCP, 인증까지 연결 전체에 건다.
  - prepare 뒤 실행한다. 묶음 단위로 당겨 받는다.
  - 사용자가 요청한 취소만 `Cancelled`로 본다. `statement_timeout`은 서버 에러다.
  - 바이너리 → `Value` 변환 19종(순수 함수): numeric, 날짜·시각 기준일 보정, float4 가장 짧은 표기, jsonb 등. 해석하지 않는 타입은 `(interval)`처럼 타입 이름으로 보여 준다.
- **통합 테스트 26개**(testcontainers, `postgres:18-alpine`)와 **드라이버 단위 테스트 12개**. 식 45개는 우리 표시 문자열이 서버의 `::text` 결과와 같은지 비교한다.

## 2. 계획 대비 변경 사항

**계획하면서 바꾼 것** (G2에서 승인)
- 컨테이너는 테스트 파일마다 하나가 아니라 테스트마다 하나 띄운다. `static`에 둔 컨테이너는 지워지지 않고 남기 때문이다.

**단계 중에 바꾼 것** (단계 보고서 2절)
- **오래 걸리는 쿼리는 `next_chunk`가 아니라 `execute`에서도 기다린다**(2단계).
  - 서버는 출력 버퍼(약 8KB)가 차거나 문장이 끝날 때 응답을 보낸다. 그래서 `SELECT pg_sleep(60)`은 `execute`가 60초를 기다린다.
  - 테스트는 실행과 첫 묶음 받기를 한 덩어리로 취소한다.
  - 2단계 보고서는 이유를 "첫 행이 나올 때 응답한다"로 적었는데 틀렸다. 최종 검토에서 바로잡았다(아래).
- `Decoder` 변형을 2단계에 다 두지 않고 3단계에서 테스트와 함께 더했다.
- 도메인 열의 DB 타입 이름은 바탕 타입 이름(`int4`)이다. 서버가 RowDescription에서 도메인을 바탕 타입으로 알린다(3단계).
- 문서 주석의 "PostgreSQL은"을 "PostgreSQL 서버는"으로 쓴다. clippy `doc_markdown`이 조사가 붙은 제품 이름을 코드 식별자로 보기 때문이다. [Rust 코딩 지침](../manual/rust_style.md) 8절에 적었다.

**최종 검토** (opus 검토자, 브랜치 전체, 판정 "고친 뒤 머지", 치명 0·중요 3·사소 9)

| 지적 | 처리 |
|---|---|
| 중요: 연결 시간 제한이 TCP 연결에만 걸려, 연결을 받기만 하고 응답하지 않는 상대(뒤쪽이 죽은 SSH 터널 등)에서 끝없이 기다린다 | 고침. 연결 전체를 `tokio::time::timeout`으로 감쌌다. `unresponsive_server_times_out` RED(15초 넘게 기다림) → GREEN(10초에 `Unreachable`) |
| 중요: 스트리밍 테스트의 `state == active` 판정은 결과를 미리 다 읽어 오는 구현에서도 참이다 | 고침. "받지 않는 동안 서버가 행 만들기를 멈추는가"를 시퀀스로 센다. 탐침: 미리 읽어 가는 클라이언트는 옛 판정을 통과하고 새 판정에서 실패했다(500ms에 274,599 → 858,545행). 사이 버퍼(Docker 포트 포워딩, 소켓 약 15MB)가 차는 데 약 1초가 걸려서, 생산이 멈출 때까지 기다리는 판정으로 했다 |
| 중요: `execute`가 기다리는 이유를 적은 계약 문서가 틀렸다 | 고침. core 문서와 아키텍처를 "출력 버퍼가 차거나 문장이 끝날 때"로 바꿨다. `small_slow_rows_arrive_when_the_statement_ends`는 옛 주장(1초 안)대로 쓰면 실패하고(1.505초), 맞는 동작(5행이 1.5초 뒤 한꺼번에)으로 통과한다 |
| 사소 → 중요로 올림: core 문서의 `Value::Decimal`·`Other` 주석이 아키텍처와 다르고, `execute`의 `# Errors`에 `Unexpected`가 빠졌다 | 고침. 다음 드라이버 작성자가 읽는 계약 문서라서 올렸다 |
| 사소 8건 | 4절 남은 일에 적었다. float4 1e6 이상의 표시(`1234567`, PostgreSQL은 `1.234567e+06`)는 값이 같아 그대로 둔다 |

## 3. 테스트와 성능 측정값

**최종 확인**
- `cargo fmt --all --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo test --workspace`: **86개 통과, 1개 무시**(측정용 `measure_receive_time`)
  - app 22, core 26, 드라이버 단위 12
  - 통합: connect 5, cancel 6, query 9, streaming 4, types 2
- 문서 확인 C1~C4: C1은 템플릿 자리표시자 5건만(판정에서 뺌), C2~C4는 출력 없음
- 통합 테스트에는 Docker가 필요하다([CLAUDE.md](../../CLAUDE.md) 9절, 지침 5절).

**성능** (release, Windows, Docker Desktop의 `postgres:18-alpine`)

| 지표 | 변경 전 | 변경 후 | 비고 |
|---|---|---|---|
| 쿼리 취소(서버) | 없음 | 최대 30.2ms, 중앙값 28.9ms (10회) | 기준 1초. 상태를 10ms마다 확인해서 잰 값이다 |
| 10만 행 × 20열 수신 | 없음 | 중앙값 386ms (5회) | 목표 없음. 이 가운데 196ms는 서버가 값을 만드는 시간이다 |
| 실행 파일 | 39,201,280 B | 39,214,592 B (+13 KB, 0.03%) | 드라이버는 아직 app에 들어가지 않는다 |
| 콜드 스타트, 대기 메모리, 10만 행 스크롤 | - | 다시 재지 않음 | app 변경이 열 너비 기준뿐이다. #9에서 드라이버를 연결한 뒤 잰다 |

**새 의존성**: `Cargo.lock`에 고유 패키지 65개가 늘었다.
- 드라이버가 실행 시에 쓰는 것은 11개다(`tokio-postgres`, `postgres-protocol`, `postgres-types` 등). `tokio`, `futures-util`, `async-trait`은 GPUI 쪽에 이미 있었다.
- 나머지는 `testcontainers` dev 전용이거나 다른 플랫폼 전용이다.

## 4. 남은 일

GitHub 이슈 등록이나 #9 본문 반영은 작업지시자가 정한다.

**#9(화면과 드라이버 연결)에서 할 것**
- tokio 런타임과 GPUI 연결, 드라이버 등록(Cargo feature). app은 드라이버 크레이트를 직접 의존하지 않는다.
- 실행 중 표시는 `execute`를 부른 때부터 한다. 작은 행을 천천히 내는 쿼리는 문장이 끝날 때 한꺼번에 오므로, "받아 둔 행 먼저 보여 주기"로는 첫 화면이 빨라지지 않는다.
- 결과 스트림이나 연결을 버리기 전에 취소한다. 연결을 drop해도 서버 쿼리는 끝까지 돌고, 다 받지 않은 결과를 버리면 남은 행을 모두 받아서 버린다(최종 검토 사소 4).
- 취소 버튼은 실행 내내 다시 누를 수 있게 둔다. `execute`가 시작되기 전이나 prepare 직후에 보낸 취소는 서버가 쉬고 있어 무시된다(최종 검토 사소 5).
- TLS가 필요한지 정한다. 필요하면 크레이트는 실행 파일 크기를 재고 고른다.
- #7에서 넘어온 것: 측정 스크립트의 틈, 한글 조합 중 Ctrl+Enter
- 드라이버를 연결한 뒤 실행 파일 크기, 콜드 스타트, 대기 메모리, mimalloc을 다시 잰다.

**Phase 1로 넘길 것**
- 해석하지 않는 타입의 표시(interval, 배열, timetz, inet, money, 범위·복합 타입)
- 바이트 기준 묶음: 지금은 행 수로만 자르므로 큰 값이 많으면 묶음 하나가 커진다
- 다 받지 않은 결과를 오래 열어 둘 때의 정책: 서버에서 쿼리가 `active`로 남아 VACUUM을 막을 수 있다
- 여러 문장 실행, `COPY`, 트랜잭션 화면
- 왕복 줄이기(`query_typed_raw`): 사용자 정의 타입에서 멈추지 않는지 확인한 뒤
- 연결 끊김 판정을 SQLSTATE 목록 대신 severity(FATAL/PANIC)로 하기

**최종 검토에서 미룬 사소한 것**
- `COPY … FROM STDIN` 뒤 연결이 끊긴다. 아키텍처 에러 표는 `Unexpected`의 예로 COPY를 들어, 연결을 계속 쓸 수 있는 것처럼 읽힌다.
- `SELECT $1`처럼 매개변수가 든 SQL이 `Unexpected`("드라이버가 예상하지 못한 응답")로 온다. 분명한 메시지가 필요하다.
- `"char"` 열에 상위 비트 값이 오면 결과 전체가 실패하고, 메시지에 열 이름이 없다.
- `numeric` 변환이 셀마다 `Vec`를 할당한다(핫패스).
- 클라이언트 쪽 인증 방식 미지원도 `ConnectError::Unreachable`("서버에 연결하지 못했습니다")로 보인다.
- 아키텍처의 "취소 경합" 항목에 "`execute` 시작 전의 취소는 무시된다"를 더한다.

**작업 절차 문서** (G5 승인 때 반영함)
- 작업지시자가 "쭉 진행"은 "머지 PR 전까지"라고 밝혔다(G3와 G4에서 멈추지 않고 G5에서 멈춤). G5 승인 때 따로 작업을 만들지 말고 이 작업에서 고치라고 지시해, [CLAUDE.md](../../CLAUDE.md) 4절과 [작업 절차](../manual/hyper_waterfall.md) 1절을 고쳤다.
