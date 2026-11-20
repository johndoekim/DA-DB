# Task #3 수행계획서: 이슈 템플릿 이름 수정

| 항목 | 값 |
|---|---|
| 이슈 | #3 |
| 브랜치 | `task/3-fix-issue-template-name` |
| 마일스톤 | P0 스파이크 |
| 작성일 | 2026-11-20 |
| 경로 | 작은 이슈용 간소 경로 (작업지시자 동의 2026-11-20). 구현계획을 이 문서에 합쳐 G1·G2를 한 게이트로 처리하고, 단계가 하나이므로 단계 보고서는 쓰지 않는다 |
| 승인 | 2026-11-20 (G1·G2) |

## 1. 목적

Task #1(PR #2)에서 만든 이슈 템플릿 `.github/ISSUE_TEMPLATE/task.md`가 GitHub에서 인식되게 한다.

**현재 증상**
- `main`에 머지한 뒤 GraphQL `repository.issueTemplates`가 빈 목록을 돌려준다.
- 같은 PR로 추가한 PR 템플릿은 정상으로 인식된다.

**원인 판단**
- GitHub 문서에 "The template name must be more than 3 characters."라는 규칙이 있다.
- 현재 템플릿 이름은 `name: 작업`으로 2자다.
- 다른 저장소의 Markdown 템플릿(rust-lang/rust, cli/cli, microsoft/vscode)은 같은 API로 인식되고, 이름이 모두 3자를 넘는다.

## 2. 범위

**포함**
- `.github/ISSUE_TEMPLATE/task.md`의 `name`을 `작업 (Hyper-Waterfall)`로 바꾼다.
- 원인과 확인 방법을 `mydocs/troubleshootings/github_issue_template_name.md`에 기록하고, `mydocs/README.md` 문서 목록에 등록한다.

**범위 밖**
- `labels: []` 표기 변경. 다른 저장소에서는 `labels: ''`나 쉼표로 구분한 문자열을 쓴다. 이 표기도 원인 후보지만, 문서에 나온 규칙이 아니어서 이번에는 바꾸지 않는다. 이름만 바꿔서 해결되지 않으면 후속 이슈로 다룬다.
- Task #1 최종 보고서에 남긴 작은 개선 6건.

## 3. 검토한 방식

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `name`만 바꾼다 | 해결되면 원인이 이름 길이였다고 확정할 수 있다 | 해결되지 않으면 이슈와 PR을 한 번 더 거쳐야 한다 | **채택** |
| B | `name`과 `labels` 표기를 함께 바꾼다 | 한 번에 해결될 가능성이 높다 | 무엇이 원인이었는지 알 수 없어 troubleshooting 기록이 부정확해진다 | 제외 |

## 4. 위험 요소

- **머지 전에는 결과를 확인할 수 없다.** GitHub는 기본 브랜치(`main`)의 템플릿만 읽는다. 그래서 머지 전에는 이름 길이 같은 로컬 확인만 하고, 실제 인식 여부는 머지 후 GraphQL 조회로 확인한다.
- **머지 후 확인 결과는 PR 코멘트로 남긴다.** 결과를 `main`의 문서에 쓰려면 다시 커밋해야 하기 때문이다. 작업 절차상 기록은 저장소 문서와 PR에만 남긴다.
- 확인에 실패하면 B안의 `labels` 표기 변경을 후속 이슈로 등록한다.

## 5. 구현 (1단계)

- [ ] **1. 실패 확인**: 템플릿 front matter의 `name` 값이 3자 이하라서 실패하는 확인을 먼저 실행한다.
  ```powershell
  $n = ((Get-Content .github/ISSUE_TEMPLATE/task.md -Encoding utf8) -match '^name: ')[0] -replace '^name: ',''
  "name='$n' 길이=$($n.Length) 통과=$($n.Length -gt 3)"
  ```
  예상: `name='작업' 길이=2 통과=False`
- [ ] **2. 수정**: `name: 작업` → `name: 작업 (Hyper-Waterfall)`. 다른 줄은 바꾸지 않는다.
- [ ] **3. 통과 확인**: 1번 명령을 다시 실행한다. 예상: `길이=20 통과=True`
- [ ] **4. troubleshooting 기록**: `mydocs/troubleshootings/github_issue_template_name.md`
  - front matter: `kind: investigation`, `status: active`, `canonical: mydocs/troubleshootings/github_issue_template_name.md`, `last_verified: 2026-11-20`
  - 절: 증상 / 원인 / 확인 방법(GraphQL 조회 명령, 다른 저장소와의 비교) / 해결 / 재발 방지("Markdown 이슈 템플릿의 `name`은 3자를 넘게 쓴다. 템플릿을 바꾸면 머지 후 `issueTemplates`로 인식 여부를 확인한다")
  - 머지 후 확인 결과는 이 문서가 아니라 PR 코멘트로 남긴다는 점을 적는다.
- [ ] **5. 문서 목록 등록**: `mydocs/README.md` 문서 목록에 한 줄 추가
- [ ] **6. 공통 확인**: [Task #1 구현계획서](task_1_impl.md)의 C1~C4(깨진 링크, front matter, 문서 목록, BOM)를 실행한다. 모두 출력이 없어야 한다.
- [ ] **7. 커밋**: `Task #3: 이슈 템플릿 이름을 3자 초과로 수정`

## 6. 마무리

- [ ] **1. 최종 보고서**: `mydocs/report/task_3_report.md` 작성, 커밋 `Task #3: 최종 보고서`
- [ ] **2. G4 게이트에서 멈춘다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **3. push와 PR 생성** (`closes #3`)
- [ ] **4. G5 게이트에서 멈춘다.**
- [ ] **5. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
- [ ] **6. 머지 후 확인**: 아래 명령의 결과에 `task.md`가 있어야 한다. 결과를 PR 코멘트로 남긴다.
  ```powershell
  gh api graphql -f query='query { repository(owner:"johndoekim", name:"DA-DB") { issueTemplates { name filename } } }'
  ```
  실패하면 `labels` 표기 변경을 후속 이슈로 등록한다(작업지시자에게 먼저 알린다).

## 7. 성능 영향

해당 없음 (GitHub 설정 파일과 문서만 바뀐다).
