# Task #45 5단계 보고서: 문서와 마무리

| 항목 | 값 |
|---|---|
| 이슈 | #45 |
| 브랜치 | `task/45-child-session-perf` |
| 마일스톤 | P2 |
| 수행계획서 | [task_45.md](../plans/task_45.md) |
| 구현계획서 | [task_45_impl.md](../plans/task_45_impl.md) |
| 작성일 | 2026-12-20 |
| 승인 | 2026-12-19 작업지시자의 이어서 진행 지시("Phase2 남은 이슈들을 머지까지 계속 해 가면서 쭉 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- [성능 측정](../manual/perf_measurement.md): 자식 세션에서 재는 것을 기본으로 바꿨다. 무엇을 바꾸면 무엇을 재는지, 어느 세션에서 판정하는지(1절), `main`과 비교하는 방법(6.4절), 4단계에서 잰 새 기준값(8절)을 적었다.
- [자식 세션](../manual/child_session.md): 로그인 화면이 닫힌 뒤 다시 연결하는 방법, 비밀번호를 묻는 경우, Ctrl+C, 되돌리기가 하는 일을 적었다.
- CLAUDE.md 3절과 9절: 측정은 자식 세션에서 `main`과 번갈아 하고, 스크롤의 목표는 Phase를 마칠 때와 GPUI 버전을 올릴 때 원래 세션에서 판정한다.
- [로드맵](../tech/roadmap.md): #45를 마친 것과 #30을 다시 재는 조건을 고쳤다.

## 2. 계획과 달라진 점

- 최종 검토는 4단계 측정 전에 했다. 비교 스크립트의 결함이 측정값을 틀리게 할 수 있었기 때문이다. 나온 것과 고친 것은 [3단계 보고서](task_45_stage3.md) 4절에 있다.
- `main`(#76, #77을 머지한 `97e36bd`)을 합쳤다.

## 3. 테스트와 확인 결과

```text
$ cargo test --workspace --no-fail-fast
71 suites, 2,428 passed, 0 failed, 40 ignored   (Windows)
71 suites, 2,425 passed, 0 failed, 40 ignored   (Linux 컨테이너. fmt와 clippy도 통과)
$ cargo test -p dadb-app --features frame-probe
1,256 passed, 0 failed
$ pwsh scripts/tests/test_measure.ps1
시험 69개, 실패 0개   (Windows)
시험 31개, 실패 0개   (Linux)
$ pwsh scripts/tests/test_child.ps1
시험 27개, 실패 0개
```

Windows 전체 시험은 MySQL 시험을 고치기 전에 돌렸다. 고친 시험 묶음은 Windows에서 따로 돌려 통과했다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

없음
