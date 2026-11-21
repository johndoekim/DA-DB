# Task #8 5단계 보고서: 문서와 마무리

| 항목 | 값 |
|---|---|
| 이슈 | #8 |
| 브랜치 | `task/8-pg-driver-cancel` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_8.md](../plans/task_8.md) |
| 구현계획서 | [task_8_impl.md](../plans/task_8_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21, PR 생성까지)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **[기술 스택](../tech/tech_stack.md)**
  - PostgreSQL을 따로 한 행으로 뺐다: `tokio-postgres`, 고른 이유, 수행계획서 3.1절 링크.
  - MySQL/MariaDB·SQLite 행은 "`sqlx` 후보, Phase 1에서 확인"으로 고쳤다.
  - 통합 테스트 행(`testcontainers-modules`, Docker 필요)을 더했다.
- **[로드맵](../tech/roadmap.md)** P0-3 행: 크레이트를 바꾼 결과와 취소 측정값(최대 30ms)을 적었다.
- **[아키텍처](../tech/architecture.md)**: 1·3단계 반영분을 코드와 맞춰 다시 읽었다. 다음 세 가지를 더했다.
  - 버린 결과의 동작(남은 행을 받아서 버림)
  - 취소 경합
  - 한 번에 문장 하나
- **[Rust 코딩 지침](../manual/rust_style.md)**
  - 5절: `tests/` 도우미는 `expect("이유")`, 통합 테스트는 Docker가 필요하고 `#[ignore]`로 빼지 않는다(측정용만 예외), `mod common`에 `#[allow(dead_code, reason)]`
  - 8절: 드라이버 크레이트의 `must_use_candidate`는 0곳이라 그대로 켠다. 조사가 붙은 제품 이름은 `doc_markdown`에 걸리므로 띄어 쓴다.
- **[CLAUDE.md](../../CLAUDE.md) 9절**: `cargo test --workspace` 줄에 "드라이버 통합 테스트는 Docker가 켜져 있어야 한다"를 붙였다.

## 2. 계획과 달라진 점

없음.

## 3. 테스트와 확인 결과

- `cargo fmt --all --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo test --workspace`: 84개 통과, 1개 무시(측정용 `measure_receive_time`)
- C1: 템플릿 자리표시자 5건만(판정에서 뺌). C2, C3, C4: 출력 없음
- 고친 문서의 `last_verified`와 문서 목록 날짜는 이미 2026-11-21이다.

### 실행 파일 크기

`cargo build --release -p dadb-app`의 `target/release/dadb-app.exe`

| 시점 | 바이트 | MB |
|---|---|---|
| 1단계 전(`main`) | 39,201,280 | 37.4 |
| 5단계 | 39,214,592 | 37.4 |
| 차이 | +13,312 | +0.03% |

드라이버는 아직 app에 들어가지 않는다. 늘어난 13KB는 core의 새 타입(`ColumnKind`, 에러, trait)과 app의 열 너비 코드다. 콜드 스타트와 대기 메모리는 다시 재지 않았다(수행계획서 7절: 크게 달라지지 않으면 재지 않는다).

### 새로 들어온 크레이트

`git diff main -- Cargo.lock`에서 새로 생긴 고유 패키지는 **65개**다.

- **드라이버가 실행 시에 쓰는 것 11개**(#9에서 app에 들어간다): `tokio-postgres`, `postgres-protocol`, `postgres-types`, `fallible-iterator`, `hmac`, `md-5`, `stringprep`, `unicode-normalization`, `whoami`, `cmov`, `ctutils`. `tokio`, `futures-util`, `async-trait`, `bytes` 등은 GPUI 의존성 트리에 이미 있었다.
- **나머지 54개는 dev 전용이거나 다른 플랫폼 전용이다.** 대부분 `testcontainers` 쪽(`bollard`, `tonic`, `prost`, `axum`, `hyper-named-pipe`, `jiff` 등)이다. 배포 빌드에는 들어가지 않는다.

드라이버를 app에 연결하는 #9에서 실행 파일 크기, 콜드 스타트, 대기 메모리를 다시 잰다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

마무리(최종 검토, 최종 보고서, PR)로 간다. 최종 보고서 남은 일에 다음을 적는다.

- **#9로 넘길 것**: 런타임 연결, 드라이버 등록과 Cargo feature, 버린 결과의 자동 취소, 받아 둔 행 먼저 돌려주기, TLS 필요 여부, 실행 중 표시를 `execute`부터 하기
- **Phase 1로 넘길 것**: 해석하지 않는 타입(interval, 배열, timetz 등), 바이트 기준 묶음, 오래 열린 결과 정책, 여러 문장, 왕복 줄이기(`query_typed_raw`)
