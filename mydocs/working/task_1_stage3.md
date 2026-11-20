# Task #1 3단계 보고서: CLAUDE.md를 진입점으로 다시 쓰기

| 항목 | 값 |
|---|---|
| 이슈 | #1 |
| 브랜치 | `task/1-adopt-hyper-waterfall` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_1.md](../plans/task_1.md) |
| 구현계획서 | [task_1_impl.md](../plans/task_1_impl.md) |
| 작성일 | 2026-11-20 |
| 승인 | 2026-11-20 (1단계 승인 때 "계속 쭉 진행"으로 2·3단계 연속 진행 지시, G4에서 사후 확인) |

## 1. 한 일

CLAUDE.md를 구현계획서의 구성표대로 다시 썼다. **203행 → 95행.**

| 절 | 내용 |
|---|---|
| 머리말 | 원본 3행 + 진입점 설명과 `mydocs/README.md` 링크 |
| 1~2 | 원문 그대로 |
| 3. 성능 목표 | DBeaver 열을 뺀 표, 아래 문장 원문 그대로, DBeaver 비교 링크 |
| 4. 작업 절차 | 역할, G1~G5 흐름, "승인 전에는 다음 단계를 시작하지 않는다", 승인 인정 기준, 문서 경로, 커밋 규칙, superpowers 스킬 규칙 |
| 5. 아키텍처 원칙 | 크레이트 구성과 스택 요약(새로 씀), 원칙 다섯 줄 원문 그대로, architecture·tech_stack 링크 |
| 6. 현재 단계 | "현재 Phase 0", 범위 밖 기능 규칙 원문 그대로, roadmap 링크 |
| 7~9 | 원본 §7, §10, §11 원문 그대로 (절 번호만 바뀜) |
| 10. 작업별 진입점 | 언제 어떤 문서를 읽는지 표 |

## 2. 계획과 달라진 점

1. **승인 규칙에 "여러 게이트를 이어서 넘기라는 지시"를 더했다.** CLAUDE.md 4절과 `hyper_waterfall.md` 1절에 넣었다. 1단계 승인 때 받은 "계속 쭉 진행"을 어디까지의 승인으로 볼지 규칙에 없었다. 이번에는 G3까지의 승인으로 보고, 저장소 밖에 영향을 주는 G4(push, PR)와 G5(머지)는 따로 확인하기로 했다. 같은 상황이 다시 생길 때 판단이 갈리지 않도록 이 해석을 규칙으로 적었다. **작업지시자의 확인이 필요하다.**
2. **원본 줄 대조를 계획보다 엄격하게 했다.** 계획의 명령은 `mydocs/` 전체를 대조 대상으로 삼는다. 그런데 plans와 working에는 원본 문장을 인용한 곳이 있어서, CLAUDE.md에서 빠진 줄이 그 인용 때문에 "있음"으로 잡힐 수 있다. 그래서 plans, working, report는 대조 대상에서 뺐다.
3. 대조에서 예상한 누락은 6줄이 아니라 tokio 행 1줄이다. 2단계에서 원본 §3 표를 `background_research.md`에 그대로 옮겼기 때문이다(2단계 보고서 2절).

## 3. 테스트와 확인 결과

**다시 쓰기 전 (실패 확인)**
```
--- 행 수 (100 이하)
CLAUDE.md: 203 행
--- 진입점 내용 (모두 True)
G1 : False
G2 : False
G3 : False
G4 : False
G5 : False
승인 전에는 다음 단계를 시작하지 않는다 : False
docs/superpowers/ : False
mydocs/manual/hyper_waterfall.md : False
mydocs/manual/gpui_guide.md : False
mydocs/manual/ime_checklist.md : False
--- 원본 줄 대조 (허용: tokio 행 하나)
RESULT: FAIL
```

**다시 쓴 후**
```
--- 행 수 (100 이하)
CLAUDE.md: 95 행
--- 진입점 내용 (모두 True)
G1 : True
G2 : True
G3 : True
G4 : True
G5 : True
승인 전에는 다음 단계를 시작하지 않는다 : True
docs/superpowers/ : True
mydocs/manual/hyper_waterfall.md : True
mydocs/manual/gpui_guide.md : True
mydocs/manual/ime_checklist.md : True
--- 원본 줄 대조 (허용: tokio 행 하나)
| 비동기 | GPUI executor + 드라이버용 tokio 런타임 | 아래 "GPUI 작업 시 주의" 참고 |
RESULT: PASS
```
대조에서 나온 한 줄은 `tech_stack.md`에서 참조를 링크(`[GPUI 작업 시 주의](../manual/gpui_guide.md) 참고`)로 바꾼 행이다. 내용이 빠진 것은 아니다.

**공통 확인 C1~C4**
```
--- C1 깨진 상대 링크
--- C2 front matter 누락
--- C3 문서 목록 누락
--- C4 BOM
RESULT: PASS
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서에 CLAUDE.md 행 수 변화(203 → 95)를 측정값으로 남긴다.
- 2절 1번(여러 게이트를 넘기라는 지시의 해석)은 G4에서 작업지시자의 확인을 받는다.
