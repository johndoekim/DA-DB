# Task #9 6단계 보고서: Phase 0 판정과 문서

| 항목 | 값 |
|---|---|
| 이슈 | #9 |
| 브랜치 | `task/9-wire-driver-verdict` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_9.md](../plans/task_9.md) |
| 구현계획서 | [task_9_impl.md](../plans/task_9_impl.md) |
| 작성일 | 2026-11-22 |
| 승인 | 작업지시자 지시 "쭉 진행"(2026-11-21)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **[Phase 0 판정](../tech/phase0_verdict.md)** (새 문서, `kind: snapshot`)
  - 판정 요약표: 한글 입력(Windows), 쿼리 취소, 콜드 스타트, 대기 메모리 통과. 10만 행 스크롤은 "초과(간헐 정지)".
  - 스크롤 초과의 처리: 로드맵 "통과하지 못했을 때"에 따라 문제 기록에 더했고, 작업지시자 결정("기록하고 진행")을 적었다.
  - 확인한 것과 확인하지 못한 것: macOS·Linux 한글 입력과 성능은 "미확인". 원격 DB, 다른 화면 조건, PostgreSQL 18 외 버전도 재지 않았다.
  - Phase 1 이슈 계획 제안 13개(P1-1~P1-13): 제목, 범위, 선행 이슈, 크기. #7·#8·#9의 남은 일을 해당 이슈에 넣었다.
- **[문제 기록](../troubleshootings/datatable_large_window_scroll.md)**: "실제 데이터로 다시 잼" 절을 더했다. 재현 명령을 측정 모드 연결로 고쳤고, 남은 후보 가운데 #9에서 한 것(결과 파일 보관, 실제 데이터 재측정)을 표시했다.
- **[아키텍처](../tech/architecture.md)**: 크레이트 구조에 `drivers/registry`(`dadb-drivers`)를 더했다. 새 절 "app과 드라이버 연결": tokio 런타임, 세션(명령·이벤트, `RunId`, 버리기 전 취소), 실행 상태 표, 다음 묶음 기준, 취소 버튼, 연결 정보.
- **[기술 스택](../tech/tech_stack.md)**: 비동기 행에 첫 연결 때 만드는 tokio 런타임(작업 스레드 2)을, 새 TLS 행에 "아직 없음(Phase 1)"을 적었다.
- **[로드맵](../tech/roadmap.md)**: P0-4 행 결과, Phase 0 합격 기준 절에 판정 문서 링크, Phase 1 진행 순서안에 이슈 제안 위치.
- **[IME 체크리스트](../manual/ime_checklist.md)**: Windows 자동 확인 스크립트(`scripts/check_ime.ps1`)와 케이스 C9.
- **[GPUI 작업 시 주의](../manual/gpui_guide.md)**: tokio 연동을 실제 방식으로 고쳤다(첫 연결 때 런타임, `DbTask`, `spawn_in`·`update_in`). 헤드리스 테스트에서 tokio 일을 기다리는 법(`allow_parking`, `settle`), `find(id)`가 찾는 요소, 열을 바꾼 뒤 `TableState::refresh`.
- **[CLAUDE.md](../../CLAUDE.md) 9절**: 측정 명령에 연결 매개변수, `check_cancel.ps1`, `check_ime.ps1`.
- **[문서 지도](../README.md)**: 판정 문서 등록, 고친 문서의 날짜.

## 2. 계획과 달라진 점

- **문제 기록(`datatable_large_window_scroll.md`)을 고쳤다.** 구현계획서 6단계 파일 목록에 없다. 로드맵 "통과하지 못했을 때"가 스크롤 원인 조사를 `mydocs/troubleshootings/`에 남기라고 하고, #7이 "실제 데이터로 다시 재기"를 이 문서의 남은 후보로 두었기 때문이다.
- **고친 문서의 `last_verified`를 2026-11-22로 했다.** 일부 문서는 측정을 기다리는 동안(2026-11-21) 미리 고쳐 두었지만, 이 단계에서 다시 확인하고 커밋했다.

## 3. 테스트와 확인 결과

문서만 고친 단계다. 코드는 5단계 커밋과 같다.

**문서 확인** (작업 절차의 C1~C4)

```
== C1
mydocs/manual/templates/impl.md: task_{이슈}.md
mydocs/manual/templates/report.md: ../plans/task_{이슈}.md
mydocs/manual/templates/report.md: ../plans/task_{이슈}_impl.md
mydocs/manual/templates/stage.md: ../plans/task_{이슈}.md
mydocs/manual/templates/stage.md: ../plans/task_{이슈}_impl.md
== C2
== C3
== C4
== done
```

C1은 템플릿 자리표시자 5건뿐이다(판정에서 뺀다). C2~C4는 출력이 없다. 판정 문서는 front matter가 있고 문서 목록에 등록됐다.

**cargo 명령** (5단계와 같은 코드)

| 명령 | 결과 |
|---|---|
| `cargo fmt --all --check` | 변경 없음 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 경고 없음 |
| `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings` | 경고 없음 |
| `cargo test --workspace` | 134개 통과, 1개 무시(측정용) |
| `cargo test -p dadb-app --features frame-probe` | 77개 통과 |

**비밀번호 확인**: 측정에 쓴 테스트 비밀번호가 저장소 파일에 없는 것을 `git grep`으로 확인했다. 문서에는 `<테스트 비밀번호>`로 적었다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 최종 보고서에서 판정 문서 승인과 Phase 1 이슈 등록을 작업지시자에게 묻는다.
- [CLAUDE.md](../../CLAUDE.md) 6절 "현재 단계"는 판정 승인 전이라 Phase 0으로 두었다.
