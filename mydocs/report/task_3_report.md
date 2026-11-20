# Task #3 최종 보고서: 이슈 템플릿 이름 수정

| 항목 | 값 |
|---|---|
| 이슈 | #3 |
| 브랜치 | `task/3-fix-issue-template-name` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_3.md](../plans/task_3.md) (간소 경로: 구현계획 포함, 단계 보고서 없음) |
| 작성일 | 2026-11-20 |
| 승인 | 2026-11-20 (G4·G5를 함께 승인: push, PR 생성, 머지) |

## 1. 결과 요약

- `.github/ISSUE_TEMPLATE/task.md`의 `name`을 `작업`(2자)에서 `작업 (Hyper-Waterfall)`(20자)로 바꿨다. GitHub 문서의 "템플릿 이름은 3자를 넘어야 한다"는 규칙에 맞춘 것이다. 다른 줄은 바꾸지 않았다.
- 증상, 원인, 확인 방법, 재발 방지를 [troubleshooting 문서](../troubleshootings/github_issue_template_name.md)에 기록하고 문서 목록에 등록했다.

| 커밋 | 내용 |
|---|---|
| `7dd68ec` | 수행계획서 |
| `0d06d8b` | 이슈 템플릿 이름 수정, troubleshooting 기록 |
| `3f1eac8` | 최종 보고서 |

## 2. 계획 대비 변경 사항

없음.

## 3. 테스트와 확인 결과

**이름 길이 확인** (수행계획서 5절 1·3번)
```
수정 전: name='작업' 길이=2 통과=False
수정 후: name='작업 (Hyper-Waterfall)' 길이=20 통과=True
```

**공통 확인 C1~C4**: 깨진 상대 링크 0, front matter 누락 0, 문서 목록 누락 0, BOM 0.

**GitHub 인식 여부**: 머지 전에는 확인할 수 없다(GitHub는 기본 브랜치의 템플릿만 읽음). 머지 후 GraphQL `issueTemplates` 조회로 확인하고 결과를 PR 코멘트로 남긴다.

**성능 측정값**: 해당 없음.

## 4. 남은 일

- 머지 후 GitHub 인식 여부 확인 (수행계획서 6절 6번). 인식되지 않으면 `labels: []` 표기 변경을 후속 이슈로 등록한다(작업지시자에게 먼저 알린다).
- Task #1 최종 보고서에 남긴 작은 개선 6건은 이번 범위 밖이다.
