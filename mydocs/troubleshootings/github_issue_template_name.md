---
kind: investigation
status: active
canonical: mydocs/troubleshootings/github_issue_template_name.md
last_verified: 2026-11-20
---

# GitHub 이슈 템플릿이 인식되지 않음 (템플릿 이름 3자 이하)

관련 이슈: #3 (원인이 된 변경: #1, PR #2)

## 증상

- Task #1에서 추가한 `.github/ISSUE_TEMPLATE/task.md`가 `main`에 머지된 뒤에도 새 이슈 화면에 나타나지 않았다.
- GraphQL `repository.issueTemplates`가 빈 목록(`[]`)을 돌려줬다.
- 같은 PR로 추가한 `.github/pull_request_template.md`는 `pullRequestTemplates`에 정상으로 나왔다.
- 파일 자체는 `main`에 있었다(`repos/{owner}/{repo}/contents/.github/ISSUE_TEMPLATE` 조회로 확인).

## 원인

템플릿 front matter의 `name`이 `작업`으로 **2자**였다. GitHub 문서([이슈 템플릿 구성](https://docs.github.com/en/communities/using-templates-to-encourage-useful-issues-and-pull-requests/configuring-issue-templates-for-your-repository))에는 "The template name must be more than 3 characters."라고 되어 있다.

**근거**
- 다른 저장소의 Markdown 이슈 템플릿은 같은 GraphQL 조회로 모두 인식됐고, 이름이 모두 3자를 넘었다(`Regression`, `Bug report`, `Feature request`). 비교한 저장소는 rust-lang/rust, cli/cli, microsoft/vscode다.
- 남은 원인 후보는 `labels: []`(빈 YAML 배열) 표기다. 다른 저장소는 `labels: ''`나 쉼표로 구분한 문자열을 쓴다. #3에서는 원인을 가리기 위해 이름만 바꿨다. 이름만 바꾼 결과가 어떤지는 #3의 PR 코멘트에 남긴다.

## 확인 방법

GitHub는 **기본 브랜치의 템플릿만** 읽는다. 따라서 작업 브랜치에서는 확인할 수 없고, 머지한 뒤에 확인한다.

```powershell
# 이 저장소에서 인식된 이슈·PR 템플릿
gh api graphql -f query='query { repository(owner:"johndoekim", name:"DA-DB") { issueTemplates { name filename } pullRequestTemplates { filename } } }'

# 비교용: 다른 저장소의 템플릿 파일 목록과 인식된 목록
gh api repos/cli/cli/contents/.github/ISSUE_TEMPLATE --jq 'map(.name)'
gh api graphql -f query='query { repository(owner:"cli", name:"cli") { issueTemplates { filename } } }'
```

머지 전에는 이름 길이만 로컬에서 확인할 수 있다.

```powershell
$n = ((Get-Content .github/ISSUE_TEMPLATE/task.md -Encoding utf8) -match '^name: ')[0] -replace '^name: ',''
"name='$n' 길이=$($n.Length) 통과=$($n.Length -gt 3)"
```

## 해결

`name: 작업` → `name: 작업 (Hyper-Waterfall)` (20자). 다른 줄은 바꾸지 않았다.

## 재발 방지

- Markdown 이슈 템플릿의 `name`은 **3자를 넘게** 쓴다. 한글 이름은 짧아지기 쉬우므로 특히 주의한다.
- 이슈·PR 템플릿을 추가하거나 바꾸면, **머지 후** 위의 GraphQL 조회로 인식 여부를 확인하고 결과를 PR 코멘트로 남긴다.
