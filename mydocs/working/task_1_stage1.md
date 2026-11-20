# Task #1 1단계 보고서: 작업 절차 안내서와 템플릿

| 항목 | 값 |
|---|---|
| 이슈 | #1 |
| 브랜치 | `task/1-adopt-hyper-waterfall` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_1.md](../plans/task_1.md) |
| 구현계획서 | [task_1_impl.md](../plans/task_1_impl.md) |
| 작성일 | 2026-11-20 |
| 승인 | 2026-11-20 ("계속 쭉 진행") |

## 1. 한 일

| 파일 | 내용 |
|---|---|
| `mydocs/manual/hyper_waterfall.md` | 작업 절차 정본. 역할과 승인, 이슈 하나의 흐름(G1~G5), 문서별 내용, 간소 경로, 문서 구조와 이름 규칙, front matter 규칙, Git 규칙, GitHub 설정, superpowers 스킬과의 관계, rhwp에서 가져오지 않은 것 |
| `mydocs/manual/templates/plan.md` | 수행계획서 틀 |
| `mydocs/manual/templates/impl.md` | 구현계획서 틀 (단계마다 G3에서 멈추는 체크박스 포함) |
| `mydocs/manual/templates/stage.md` | 단계 보고서 틀 |
| `mydocs/manual/templates/report.md` | 최종 보고서 틀 |
| `.github/ISSUE_TEMPLATE/task.md` | 이슈 템플릿: 배경, 목표, 완료 조건(게이트 체크박스), 범위 밖 |
| `.github/pull_request_template.md` | PR 템플릿: 요약, 관련 문서, 단계별 커밋, 테스트 결과, 성능 측정값, `closes #` |
| `mydocs/README.md` | 문서 지도: 시작 순서, 폴더 역할, 메타 규칙, 문서 목록(2건 등록) |
| `mydocs/feedback/.gitkeep`, `mydocs/troubleshootings/.gitkeep` | 빈 폴더 유지 |

## 2. 계획과 달라진 점

1. **C1(깨진 링크 검사)에서 `mydocs/manual/templates/`를 제외했다.** 템플릿의 링크(예: `../plans/task_{이슈}.md`)는 복사한 문서가 놓일 위치(plans, working, report)를 기준으로 쓴 것이라, 템플릿 위치에서 검사하면 항상 깨진 것으로 나온다. front matter 검사(C2)에서 템플릿을 제외한 것과 같은 이유다. 복사한 문서는 여전히 C1로 검사한다. 이에 따라 구현계획서 "검토 시 주의할 점" 4번(템플릿에서 위로 올라가는 링크)은 복사본을 C1로 검사하는 것으로 대신한다.
2. **`hyper_waterfall.md`의 "rhwp에서 가져오지 않은 것"에 두 줄을 더했다.** 파일 이름의 마일스톤 접두어(`m100`)와 AGENTS.md다. 둘 다 수행계획서 11절과 구현계획서 공통 제약에서 이미 정한 내용이고, 안내서에도 근거를 남기려고 옮겨 적었다.
3. **`hyper_waterfall.md` 6절에 커밋 작성자 규칙을 한 줄 더했다.** 수행계획서 10절의 작업지시자 결정(noreply 주소)을 규칙으로 옮긴 것이다.
4. 공통 확인 명령 C1~C4는 git이 무시하는 작업 폴더(`.superpowers/sdd/task_1_impl/check.ps1`)에 스크립트로 저장해 2·3단계에서 다시 쓴다. 저장소에는 커밋하지 않는다.

## 3. 테스트와 확인 결과

**작성 전 (실패 확인)**: `mydocs/README.md`가 없어서 C2가 실패했다.
```
--- C1 깨진 상대 링크
--- C2 front matter 누락
mydocs/README.md 없음
--- C3 문서 목록 누락
--- C4 BOM
RESULT: FAIL
```

**작성 후**: C1에는 구현계획서의 예상대로 2단계에서 만들 `roadmap.md` 링크 하나만 나온다.
```
--- C1 깨진 상대 링크
D:\BAK\Source\DA-DB\mydocs\manual\hyper_waterfall.md: ../tech/roadmap.md
--- C2 front matter 누락
--- C3 문서 목록 누락
--- C4 BOM
RESULT: PASS
```

GitHub 이슈·PR 템플릿은 기본 브랜치(`main`)에 머지된 뒤에야 GitHub 화면에 나타난다. 따라서 화면에서 확인하는 것은 PR 머지 후로 미룬다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계에서 `mydocs/tech/roadmap.md`를 만들면 C1의 남은 출력이 사라져야 한다.
- 2단계에서 만드는 6개 문서는 `mydocs/README.md` 문서 목록 표에 한 줄씩 추가한다.
