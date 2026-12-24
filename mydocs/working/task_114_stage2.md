# Task #114 2단계 보고서: 의존성 검사

| 항목 | 값 |
|---|---|
| 이슈 | #114 |
| 브랜치 | `task/114-windows-ci` |
| 마일스톤 | P3 |
| 수행계획서 | [task_114.md](../plans/task_114.md) |
| 구현계획서 | [task_114_impl.md](../plans/task_114_impl.md) |
| 작성일 | 2026-12-24 |
| 승인 | 작업지시자의 Phase 3 연속 진행 지시(2026-12-22, 2026-12-24)로 진행 |

## 1. 한 일

- **보안 권고가 있던 크레이트를 고친 판으로 올렸다**: `serde_json` 1.0.157, `url` 2.5.9(`form_urlencoded` 1.2.3과 함께), `p521` 0.14.1, `ecdsa` 0.17.1.
- **배포가 철회된 판도 올렸다**: `serde`·`serde_core`·`serde_derive` 1.0.230, `pin-project-lite` 0.2.19.
- **`deny.toml`**: 보안 권고, 라이선스, 출처를 보는 `cargo-deny` 설정. 관리가 끝난 `chrono`(RUSTSEC-2026-0543)만 까닭을 적고 넘긴다. 취약점은 아니다.
- **`.github/workflows/deps.yml`**: 의존성 파일이 바뀐 push, 매주 월요일 아침, 손으로 부를 때 `cargo deny check`를 돈다. 내려받은 도구는 SHA-256으로 확인한다.
- **MySQL 드라이버의 lib 시험**: 컨테이너가 뜨기를 기다리는 한도를 180초로 늘렸다. 같은 드라이버의 `tests/`는 이미 180초다(#75).

## 2. 계획과 달라진 점

- `cargo update -p url`만으로는 `url`이 올라가지 않았다. 새 판이 `form_urlencoded` 1.2.3을 요구해 둘을 함께 올렸다.
- `serde`와 `pin-project-lite`는 계획에 없었다. 쓰던 판의 배포가 철회돼 검사가 경고를 내서 올렸다.
- MySQL 시험의 한도는 이 단계의 전체 시험에서 드러나 고쳤다(3절).

## 3. 테스트와 확인 결과

**의존성 검사**: `cargo deny check`가 경고 없이 통과한다(`advisories ok, bans ok, licenses ok, sources ok`). 막아야 할 때 막는지도 봤다.

| 바꿔 본 것 | 결과 |
|---|---|
| 허용 목록에서 `BSL-1.0`을 뺌 | 실패 |
| 쓰지 않는 라이선스를 허용 목록에 더함 | 실패 |
| `chrono` 예외를 뺌 | 실패 |

**전체 확인**

| 확인 | 결과 |
|---|---|
| `cargo fmt --all --check` | 통과 |
| `cargo clippy --workspace --all-targets -- -D warnings`(일반, 측정용) | 통과 |
| 전체 시험(Linux) | 2,629 passed, 0 failed, 42 ignored |
| 전체 시험(Windows) | 2,629 passed, **3 failed**, 42 ignored |

Windows의 실패 셋은 MySQL 드라이버의 lib 시험이다. MySQL 컨테이너가 기본 한도 60초 안에 뜨지 않아 본문까지 가지 못했다(`WaitContainer(StartupTimeout)`). SQL Server 컨테이너와 Linux 빌드가 함께 돌던 때다. 한도를 늘린 뒤 그 묶음은 63개가 모두 통과했다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- `chrono`를 다른 크레이트로 바꾸는 일은 새 이슈로 제안한다.
- 앱의 지표(실행 파일 크기, 콜드 스타트, 대기 메모리)는 3단계 뒤 최종 빌드로 재고 최종 보고서에 적는다.
