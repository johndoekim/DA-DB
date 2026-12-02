# Task #26 4단계 보고서: 문서

| 항목 | 값 |
|---|---|
| 이슈 | #26 |
| 브랜치 | `task/26-ci` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_26.md](../plans/task_26.md) |
| 구현계획서 | [task_26_impl.md](../plans/task_26_impl.md) |
| 작성일 | 2026-12-02 |
| 승인 | G3 생략: 작업지시자 지시 "승인 후 쭉 진행"(2026-12-01, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

| 문서 | 고친 것 |
|---|---|
| [작업 절차](../manual/hyper_waterfall.md) | 1절 "쭉 진행" 예외: 그 뒤의 G1·G2·G3·G4에 적용한다. G1·G2의 확인 항목과 검토한 안은 AI의 권고대로 정하고, PR 생성까지 묻지 않는다. 판정을 통과하지 못하거나 범위·규칙을 바꿔야 하면 멈추고, G5는 따로 승인받는다. 고친 과정(#8, #25, #26의 작업지시자 말)을 적었다. 2절 표 7행: PR 머리 커밋의 CI가 통과했는지 확인한 뒤 G5를 요청한다. 2절 목록: CI가 무엇을 도는지, Windows 전용 코드를 보지 않으므로 로컬 확인을 대신하지 않는다는 것, 툴체인이 뒤처지면 CI에서만 경고가 나온다는 것. `last_verified` 2026-12-02 |
| CLAUDE.md | 4절 흐름: "**G5** 머지 승인(PR의 CI 통과 뒤)". 4절 예외: 작업 절차 1절과 같게. 9절 명령어: CI 설명 한 줄과 `gh run list` |
| PR 템플릿 | "테스트 결과"에 `- CI:` 줄(머리 커밋의 실행 링크와 결과) |
| [성능 측정](../manual/perf_measurement.md) | 1절 끝 "스크립트 공통": `-Exe` 경로 규칙, 결과 파일을 새로만 만든다는 것, 창을 열지 못하면 종료 코드 1과 메시지 상자, 스크립트는 시간 초과로 끝낸다. 3절 인자 범위와 시간 초과 때 정리. 4절 인자 범위, 개인 작업 집합 조회 실패 때 판정 계속. `last_verified` 2026-12-02 |
| [기술 스택](../tech/tech_stack.md) | CI 줄: 러너, 도는 명령, 캐시와 시간, Linux 시스템 패키지, Windows 러너를 두지 않은 이유. `last_verified` 2026-12-02 |

## 2. 계획과 달라진 점

- **"쭉 진행" 예외를 G1까지 넓혔다.**
  - 구현계획서 4단계 1번은 "G2(구현계획서)에서도 멈추지 않는다"였다.
  - #25에서 작업지시자가 "g1,g2 계획도 쭉 진행인 경우엔 너 권고대로 가는거임"이라고 했으므로, 그 말대로 G1·G2 모두로 적었다.
- `last_verified`는 고친 날(2026-12-02)로 적었다. 구현계획서는 2026-12-01이었다.
- 로드맵의 "4. CI(…)도 후보로 둔다(#26)"는 고치지 않았다. 같은 "진행 순서안"의 다른 항목(#18~#25)도 끝난 표시를 하지 않으므로 맞춘다. [Phase 0 판정](../tech/phase0_verdict.md)의 #26 줄도 그때의 이슈 계획이라 그대로 둔다.

## 3. 테스트와 확인 결과

**남은 문구 찾기**(`mydocs/manual`, `mydocs/tech`, `mydocs/README.md`, `CLAUDE.md`, `.github`)

```
검색어: 창을 열지 못 | cx.quit | 종료 코드가? 0 | 덮어 | G1·G2와 G5는 | G1·G2는 매번 | 후보로 둔다(#26) | -Runs 0
mydocs/manual/gpui_guide.md:32       (입력란 disabled 덮어쓰기: 상관없음)
mydocs/manual/perf_measurement.md:63 (이번에 쓴 문구)
mydocs/manual/perf_measurement.md:86 (이번에 쓴 문구)
mydocs/manual/perf_measurement.md:213 (프로파일러 저널: 상관없음)
mydocs/tech/architecture.md:331      (연결 파일: 상관없음)
mydocs/tech/phase0_verdict.md:111    (그때의 이슈 계획: 그대로 둔다)
mydocs/tech/roadmap.md:41            (2절대로 그대로 둔다)
```

- 새 링크 `[Task #26 수행계획서](../plans/task_26.md)`(기술 스택)가 가리키는 파일이 있다.
- 새로 만든 front matter 문서가 없어 [문서 목록](../README.md)은 고치지 않았다.

**로컬 확인(Windows, 1.96)**

```
cargo fmt --all --check                                → fmt=0
cargo clippy --workspace --all-targets -- -D warnings  → clippy=0
cargo test --workspace                                 → test=0 (dadb-app 395 passed; 4 ignored, 실패 0)
```

**3단계 커밋의 CI**: [46691677049](https://github.com/johndoekim/DA-DB/actions/runs/46691677049)(`284b2ae`) **통과**, 6분 47초

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 마무리: 새 검토자가 브랜치 전체를 검토하고 최종 보고서를 쓴다. 이 커밋의 CI 결과는 최종 보고서에 적는다.
