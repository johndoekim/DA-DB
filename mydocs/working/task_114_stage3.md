# Task #114 3단계 보고서: Windows CI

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

- **Windows 작업**(`ci.yml`): `main`에 머지할 때와 손으로 부를 때, Windows 러너에서 clippy와 Docker 없이 도는 테스트를 돈다.
- **액션 고정**: `actions/checkout`(v7.0.1)과 `Swatinem/rust-cache`(v2.9.3)를 커밋 SHA로 고정했다.
- **문서**: 무엇이 언제 도는지([작업 절차](../manual/hyper_waterfall.md), `CLAUDE.md` 9절), 검사가 실패하면 할 일과 액션을 올리는 방법([기술 스택](../tech/tech_stack.md#의존성-검사)).

## 2. 계획과 달라진 점

Windows 작업에서 `cargo fmt`는 뺐다. 결과가 OS와 상관없고, 같은 push에서 Linux 작업이 이미 본다.

## 3. 테스트와 확인 결과

**GitHub에서는 아직 확인하지 못했다.** 계정의 결제 문제로 CI 작업이 시작되지 않는다. 대신 워크플로의 명령을 이 PC에서 Docker를 끊은 채(`DOCKER_HOST`를 없는 주소로) 돌렸다.

| 확인 | 결과 |
|---|---|
| `actionlint`(워크플로 둘) | 통과 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 통과 |
| Docker 없이 도는 테스트(core, config, app, 드라이버 목록, net, sqlite) | 2,145 passed, 0 failed, 16 ignored |
| 컨테이너를 쓰는 크레이트의 단위 테스트(postgres, sqlserver, ssh의 `--lib`) | 193 passed, 0 failed |
| 대조: Docker가 필요한 테스트(postgres `read_only`) | 5개 모두 실패. Docker가 실제로 끊겨 있었다 |

`dadb-driver-mysql`은 단위 테스트도 컨테이너를 써서 뺐다. Linux 작업이 돈다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 러너에서 처음 돌 때 고칠 것이 나올 수 있다. 결제 문제가 풀리면 `gh workflow run ci.yml`로 먼저 불러 본다.
- 태그를 올리면 패키지를 만들어 릴리스 초안에 붙이는 일은 #113 뒤에 한다. 그 PR이 이슈를 닫는다.
