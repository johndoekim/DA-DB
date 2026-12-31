# Task #240 최종 보고서: zbus와 zvariant의 보안 권고 고치기

| 항목 | 값 |
|---|---|
| 이슈 | #240 |
| 브랜치 | `task/240-zbus-advisories` |
| 마일스톤 | P3 |
| 수행계획서 | [task_240.md](../plans/task_240.md)(구현계획을 합쳤다) |
| 작성일 | 2026-12-31 |
| 승인 | 2026-12-31 작업지시자가 PR까지 쭉 진행하라고 지시했다 |

## 1. 결과 요약

- `zbus`를 5.19.2와 6.11.1로, `zvariant`를 5.15.2로 올려 권고 두 건(RUSTSEC-2026-0740, RUSTSEC-2026-0741)을 없앴다. `deny.toml`에서 넘긴 것은 없다.
- Linux에서만 쓰는 크레이트다. Windows 배포본에 들어가는 것은 바뀌지 않았다.

## 2. 계획 대비 변경 사항

`cargo update`만 했을 때는 Windows 쪽도 바뀌었다. `winapi-util`, `dirs-sys`, `anstyle-query`, `anstyle-wincon`의 `windows-sys` 연결이 0.61.2에서 0.48.0이나 0.101.0으로 옮겨 가, 배포본에 `windows-sys` 0.48.0이 새로 들어올 뻔했다. 네 줄을 원래 버전으로 되돌렸다. 다음에도 생길 수 있어 [기술 스택](../tech/tech_stack.md#의존성-검사)에 적었다.

## 3. 테스트와 성능 측정값

| 확인 | 결과 |
|---|---|
| 의존성 검사(CI의 `cargo deny`) | 통과 |
| `cargo metadata --locked` | 고친 `Cargo.lock`이 맞다 |
| Windows의 의존성 트리(시험과 빌드용 포함) | 전과 832줄이 모두 같다. 켜는 기능(feature)도 같다 |
| `third_party_notices.ps1 -Check` | 통과. 고지를 다시 만들 필요가 없다 |
| `cargo fmt --all -- --check` | 통과 |
| Linux의 clippy와 전체 시험 | PR의 CI에 남는다 |

Windows의 clippy와 시험은 로컬에서 다시 돌리지 않았다. 소스와 의존성이 `main`(`7c4d521`)과 같고, 그 커밋의 Windows CI가 통과했다.

성능: 해당 없음. Windows 실행 파일에 들어가는 것이 그대로다.

## 4. 남은 일

없음
