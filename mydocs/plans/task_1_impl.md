# Task #1 구현계획서: Hyper-Waterfall 작업 방식 도입과 CLAUDE.md 분할

| 항목 | 값 |
|---|---|
| 이슈 | #1 |
| 브랜치 | `task/1-adopt-hyper-waterfall` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_1.md](task_1.md) |
| 작성일 | 2026-11-20 |
| 승인 | 2026-11-20 (실행 방식: 이 세션에서 직접 실행) |

> **실행하는 에이전트에게:** superpowers:executing-plans(또는 subagent-driven-development)로 단계별로 실행한다. 체크박스(`- [ ]`)로 진행을 표시한다. **각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다.**

**목표:** 이슈마다 게이트를 거치는 작업 절차를 문서와 템플릿으로 만들고, CLAUDE.md를 짧은 진입점과 `mydocs/` 상세 문서로 나눈다.

**구성:** 1단계에서 작업 절차 안내서, 문서 템플릿, GitHub 템플릿을 만든다. 2단계에서 CLAUDE.md의 상세 섹션을 `mydocs/manual`, `mydocs/tech`로 옮겨 적는다. 3단계에서 CLAUDE.md를 짧은 진입점으로 다시 쓰고, 옮긴 내용이 빠지지 않았는지 확인한다. 2단계와 3단계를 나눈 이유는 옮긴 문서는 승인하면서 새 CLAUDE.md의 구성은 반려할 수 있게 하기 위해서다.

**도구:** Markdown, git, gh, PowerShell(확인 명령)

**수행계획서:** [mydocs/plans/task_1.md](task_1.md)

## 공통 제약

- 모든 문서는 한국어로 쓴다. 인코딩은 UTF-8(BOM 없음), 줄바꿈은 LF(`.gitattributes`가 처리).
- 문서 사이의 링크는 상대 경로로 쓴다.
- **옮기는 본문은 문장을 고치지 않는다.** 제목 수준, 절 번호, 문서 사이 상호 참조만 고친다.
- `mydocs/README.md`와 `mydocs/manual`, `mydocs/tech`, `mydocs/troubleshootings` 아래 모든 `.md` 문서는 front matter를 가진다. 단, `mydocs/manual/templates/`는 복사해서 쓰는 틀이라 제외한다.
  ```yaml
  ---
  kind: guide            # canonical | guide | reference | investigation | decision | snapshot
  status: active         # active | historical | superseded
  canonical: mydocs/manual/hyper_waterfall.md   # 이 문서가 따르는 정본 경로(저장소 기준)
  last_verified: 2026-11-20
  ---
  ```
- front matter가 있는 문서는 모두 `mydocs/README.md`의 문서 목록에 한 줄씩 등록한다.
- 커밋 메시지: `Task #1: {N}단계 - {요약}`. 본문은 한국어로 쓰고 마지막 줄에 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`를 붙인다. 메시지는 파일로 넘긴다(`git commit -F <파일>`). PowerShell에서 here-string으로 넘기면 실패한다.
- 단계 보고서는 그 단계의 변경과 같은 커밋에 넣는다.
- AGENTS.md는 만들지 않는다. Claude Code만 쓰기 때문이다. 다른 에이전트를 쓰게 되면 그때 CLAUDE.md의 공통 규칙을 AGENTS.md로 옮기고 `@AGENTS.md`로 불러온다.

## 공통 확인 명령

각 단계의 확인 단계에서 이 명령을 쓴다. 저장소 루트에서 PowerShell로 실행한다.

**C1. 깨진 상대 링크** (출력이 없어야 통과)
```powershell
Get-ChildItem -Recurse -File -Include *.md -Path CLAUDE.md, mydocs, .github -ErrorAction SilentlyContinue | ForEach-Object {
  $f = $_
  [regex]::Matches((Get-Content $f -Raw -Encoding utf8), '\]\(([^)#\s]+)(#[^)]*)?\)') |
    ForEach-Object { $_.Groups[1].Value } |
    Where-Object { $_ -notmatch '^(https?|mailto):' -and -not (Test-Path (Join-Path $f.DirectoryName $_)) } |
    ForEach-Object { "$($f.FullName): $_" }
}
```

**C2. front matter 누락** (출력이 없어야 통과)
```powershell
@(Get-Item mydocs/README.md) + @(Get-ChildItem -Recurse -File -Filter *.md mydocs/manual, mydocs/tech, mydocs/troubleshootings -ErrorAction SilentlyContinue |
  Where-Object { $_.FullName -notmatch '[\\/]templates[\\/]' }) | Where-Object {
  $h = Get-Content $_ -TotalCount 6 -Encoding utf8
  -not ($h[0] -eq '---' -and ($h -match '^kind: ') -and ($h -match '^status: ') -and ($h -match '^canonical: ') -and ($h -match '^last_verified: '))
} | ForEach-Object FullName
```

**C3. 문서 목록 누락** (출력이 없어야 통과)
```powershell
$readme = Get-Content mydocs/README.md -Raw -Encoding utf8
Get-ChildItem -Recurse -File -Filter *.md mydocs/manual, mydocs/tech, mydocs/troubleshootings -ErrorAction SilentlyContinue |
  Where-Object { $_.FullName -notmatch '[\\/]templates[\\/]' } |
  ForEach-Object { [IO.Path]::GetRelativePath((Resolve-Path mydocs), $_.FullName) -replace '\\','/' } |
  Where-Object { -not $readme.Contains("($_)") }
```

**C4. BOM 검사** (출력이 없어야 통과)
```powershell
Get-ChildItem -Recurse -File -Include *.md, *.yml -Path CLAUDE.md, mydocs, .github -ErrorAction SilentlyContinue | Where-Object {
  $b = [IO.File]::ReadAllBytes($_.FullName); $b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB -and $b[2] -eq 0xBF
} | ForEach-Object FullName
```

## 검토 시 주의할 점

테스트로 직접 잡히지 않지만 실제로 문제가 되기 쉬운 경우들이다. 각 항목을 확인하는 단계를 표시했다.

1. **다음 세션의 Claude가 게이트에서 멈추지 않는 경우.** 안내서는 링크만 걸어 두면 읽히지 않을 수 있다. 그래서 G1~G5와 "승인 전에는 다음 단계를 시작하지 않는다"는 문장은 CLAUDE.md 본문에 있어야 한다. → 3단계 4번
2. **옮기다가 내용이 빠지는 경우.** → 3단계 5번(원본 줄 대조)
3. **superpowers 스킬이 여전히 `docs/superpowers/`에 문서를 만드는 경우.** → 3단계 4번(CLAUDE.md에 명시했는지 확인)
4. **상대 링크가 깨지는 경우.** 특히 `mydocs/manual/templates/`에서 위로 올라가는 링크. → 각 단계 C1
5. **GPUI·IME 지침을 옮긴 뒤 아무도 읽지 않는 경우.** 진입점에 "언제 읽는지"가 없으면 링크만 남는다. → 3단계 4번(작업별 진입점에 읽을 시점을 적었는지 확인)

---

## 1단계: 작업 절차 안내서와 템플릿

**파일**
- 생성: `mydocs/README.md`, `mydocs/manual/hyper_waterfall.md`
- 생성: `mydocs/manual/templates/plan.md`, `impl.md`, `stage.md`, `report.md`
- 생성: `.github/ISSUE_TEMPLATE/task.md`, `.github/pull_request_template.md`
- 생성: `mydocs/feedback/.gitkeep`, `mydocs/troubleshootings/.gitkeep`
- 생성: `mydocs/working/task_1_stage1.md`

**다른 단계와 주고받는 것**
- 만드는 것: `mydocs/README.md`의 문서 목록 표(열: `경로 | kind | status | canonical | last_verified`). 2단계에서 줄을 추가한다. `hyper_waterfall.md`의 경로는 3단계 CLAUDE.md에서 링크한다.

- [ ] **1. `mydocs/manual/hyper_waterfall.md` 작성**
  - front matter: `kind: canonical`, `status: active`, `canonical: mydocs/manual/hyper_waterfall.md`
  - 내용은 수행계획서 4~9절(역할과 승인, 이슈 하나의 흐름과 G1~G5 표, 문서별 내용, 작은 이슈용 간소 경로, 문서 구조와 이름 규칙, Git 규칙, GitHub 설정, superpowers 스킬과의 관계)을 계획서가 아닌 **지침** 문장으로 다시 쓴다. "~한다" 체로 쓴다.
  - 추가할 절: "rhwp에서 가져오지 않은 것"(수행계획서 2절의 목록과 이유), "front matter 규칙"(공통 제약의 kind·status 허용값, 적용 범위, templates 제외).
  - 마일스톤은 "CLAUDE.md 6절"이 아니라 `mydocs/tech/roadmap.md`를 가리킨다(2단계에서 생김. 1단계 C1에서는 이 링크 하나만 깨진 것으로 나와도 된다).
  - 단계를 커밋하기 전 cargo 명령 세 가지를 통과해야 한다는 규칙은 "코드가 생긴 뒤부터"라는 조건까지 같이 적는다.
- [ ] **2. 문서 템플릿 4개 작성** (`mydocs/manual/templates/`)
  - 네 파일 모두 맨 위에 표를 둔다. 행: 이슈, 브랜치, 마일스톤, 작성일, 승인. `impl.md`, `stage.md`, `report.md`에는 수행계획서 링크 행을 추가한다.
  - `plan.md`(수행계획서) 절: 목적 / 범위(가져오는 것, 범위 밖) / 검토한 방식(표: 안, 내용, 장점, 단점, 결정) / 위험 요소 / 단계 개요 / 성능 영향(CLAUDE.md 3절 지표 기준, 해당 없으면 "해당 없음")
  - `impl.md`(구현계획서) 절: 목표 / 공통 제약 / 검토 시 주의할 점 / 단계별(파일, 할 일 체크박스, 확인 명령과 통과 기준, 단계 보고서, 커밋)
  - `stage.md`(단계 보고서) 절: 한 일 / 계획과 달라진 점과 이유 / 테스트·확인 결과(명령과 출력) / 피드백과 반영 / 다음 단계에 미치는 영향
  - `report.md`(최종 보고서) 절: 결과 요약 / 계획 대비 변경 사항 / 테스트와 성능 측정값 / 남은 일(후속 이슈 번호)
  - 각 절 아래에 무엇을 쓰는지 한 줄 안내를 `<!-- -->` 주석으로 둔다.
- [ ] **3. GitHub 템플릿 작성**
  - `.github/ISSUE_TEMPLATE/task.md`: YAML 머리(`name: 작업`, `about: 게이트를 거치는 작업 하나`, `title: ""`, `labels: []`) + 절: 배경 / 목표 / 완료 조건(체크박스: 수행계획서 승인, 구현계획서 승인, 단계별 보고서 승인, 최종 보고서 승인, PR 머지) / 범위 밖
  - `.github/pull_request_template.md`: 절: 요약 / 관련 문서(수행계획서, 구현계획서, 단계 보고서, 최종 보고서 경로) / 단계별 커밋 / 테스트 결과 / 성능 측정값(해당 시, CLAUDE.md 3절) / 마지막 줄 `closes #`
- [ ] **4. `mydocs/README.md` 작성**
  - front matter: `kind: guide`, `status: active`, `canonical: mydocs/README.md`
  - 절: 시작 순서(CLAUDE.md → 이 문서 → 작업에 맞는 문서) / 폴더 역할(수행계획서 6절의 트리) / 메타 규칙(front matter 필드 설명, `hyper_waterfall.md`의 front matter 규칙 절로 링크) / 문서 목록(표)
  - 문서 목록에 이 단계의 두 문서(`README.md`, `manual/hyper_waterfall.md`)를 등록한다. 경로 열은 제목을 표시 글자로 하고 상대 경로로 연결한 마크다운 링크로 쓴다.
- [ ] **5. 빈 폴더 유지 파일 생성**: `mydocs/feedback/.gitkeep`, `mydocs/troubleshootings/.gitkeep` (빈 파일)
- [ ] **6. 확인**: C1(`roadmap.md` 링크 하나만 나와야 함), C2, C3, C4 실행. C1을 제외한 나머지는 출력이 없어야 한다.
- [ ] **7. 단계 보고서 작성**: `templates/stage.md`를 복사해 `mydocs/working/task_1_stage1.md`에 쓴다. 확인 명령의 출력을 그대로 붙인다.
- [ ] **8. 커밋**: `Task #1: 1단계 - 작업 절차 안내서와 템플릿`
- [ ] **9. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 2단계: CLAUDE.md 상세 섹션을 mydocs로 옮기기

이 단계에서는 새 문서만 만든다. CLAUDE.md는 3단계에서 고친다. 원본은 초기 커밋 `fa753bf`의 CLAUDE.md(약 203행)다.

**파일**
- 생성: `mydocs/tech/tech_stack.md`, `mydocs/tech/architecture.md`, `mydocs/tech/roadmap.md`, `mydocs/tech/background_research.md`
- 생성: `mydocs/manual/ime_checklist.md`, `mydocs/manual/gpui_guide.md`
- 수정: `mydocs/README.md` (문서 목록에 6줄 추가)
- 생성: `mydocs/working/task_1_stage2.md`

**옮기는 위치** (원본 행 번호 기준)

| 원본 | 새 문서 | kind | 비고 |
|---|---|---|---|
| 머리말 인용 두 번째 줄(4행 "> 2026-11-19 조사 기준. …"), §3 표의 "참고: DBeaver" 열, 부록 A(148~203행) | `tech/background_research.md` | snapshot | 4행은 문서 맨 위에 그대로 둔다. DBeaver 수치는 "성능 목표 비교" 절에 지표·목표·DBeaver 세 열 표로 둔다 |
| §4 기술 스택(32~47행) | `tech/tech_stack.md` | decision | tokio 행의 "아래 'GPUI 작업 시 주의' 참고"는 `../manual/gpui_guide.md` 링크로 바꾼다 |
| §5 구조 트리(50~59행 코드 블록), Driver trait 초안(69~91행) | `tech/architecture.md` | canonical | "원칙"(61~68행)은 CLAUDE.md에만 남기고, 이 문서에서는 CLAUDE.md 5절로 링크한다 |
| §6 단계별 범위(92~100행) | `tech/roadmap.md` | canonical | 원문 줄은 그대로 두고, 아래에 "GitHub 마일스톤 대응" 표(Phase 0 → P0 스파이크, Phase 1 → P1 MVP, Phase 2 → P2, Phase 3 → P3)를 따로 추가한다 |
| §8 IME 체크리스트(107~117행) | `manual/ime_checklist.md` | guide | 체크박스 그대로 |
| §9 GPUI 작업 시 주의(118~125행) | `manual/gpui_guide.md` | guide | |

- 6개 문서 모두 `canonical`은 자기 경로, `status: active`, `last_verified: 2026-11-20`으로 쓴다.
- 행 번호는 시작과 끝 제목을 기준으로 한 값이다. 실제로 옮길 때는 `git show fa753bf:CLAUDE.md`로 원문을 보고 제목 단위로 옮긴다.

- [ ] **1. 위 표대로 6개 문서 작성.** 공통 제약에 따라 문장은 고치지 않는다.
- [ ] **2. `mydocs/README.md` 문서 목록에 6줄 추가.**
- [ ] **3. 확인**: C1~C4 실행. 모두 출력이 없어야 한다(1단계의 `roadmap.md` 링크도 이제 통과해야 함).
- [ ] **4. 단계 보고서**: `mydocs/working/task_1_stage2.md`
- [ ] **5. 커밋**: `Task #1: 2단계 - CLAUDE.md 상세 섹션을 mydocs로 이동`
- [ ] **6. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 3단계: CLAUDE.md를 진입점으로 다시 쓰기

**파일**
- 수정: `CLAUDE.md` (전체 다시 쓰기, 목표 100행 이하)
- 생성: `mydocs/working/task_1_stage3.md`

**새 CLAUDE.md 구성**

| 절 | 내용 | 출처 |
|---|---|---|
| 머리말 | 원본 3행("> Rust + GPUI로 만드는 … 개발 지침.") 그대로 + "Claude Code가 자동으로 읽는 진입점이다. 상세 문서는 `mydocs/README.md`에서 찾는다." | 원본 3행 + 새로 씀 |
| 1. 프로젝트 한 줄 요약 | 원문 그대로 | 원본 §1 |
| 2. 포지셔닝 | 원문 그대로 | 원본 §2 |
| 3. 성능 목표 | 표에서 "참고: DBeaver" 열만 빼고 그대로, 아래 문장 그대로. DBeaver 비교는 `background_research.md` 링크 | 원본 §3 |
| 4. 작업 절차 (Hyper-Waterfall) | 아래 "4절에 꼭 들어갈 것" 참고. 상세는 `mydocs/manual/hyper_waterfall.md` 링크 | 새로 씀 |
| 5. 아키텍처 원칙 | 원본 "원칙" 5줄 그대로. 구조 트리와 Driver trait은 `architecture.md`, 기술 스택은 `tech_stack.md` 링크. 스택 한 줄 요약(UI: GPUI + gpui-component, 비동기: GPUI executor + tokio) | 원본 §5 원칙 + 새로 씀 |
| 6. 현재 단계 | "현재 Phase 0 (마일스톤 P0 스파이크)." + 원본 §6 마지막 문장("현재 단계 범위를 벗어나는…") 그대로 + `roadmap.md` 링크 | 원본 §6 일부 |
| 7. 안전 장치 | 원문 그대로 | 원본 §7 |
| 8. 코딩 규칙 | 원문 그대로 | 원본 §10 |
| 9. 명령어 | 원문 그대로 | 원본 §11 |
| 10. 작업별 진입점 | 문서별로 "언제 읽는지"를 붙인 링크 목록: GPUI·gpui-component 코드를 작성하거나 고치기 전 → `gpui_guide.md` / GPUI 업데이트, 에디터·입력 컴포넌트 변경 후 → `ime_checklist.md` / 드라이버를 추가하거나 의존성을 고를 때 → `tech_stack.md` / core 타입이나 Driver trait을 고칠 때 → `architecture.md` / 기능 범위를 판단할 때 → `roadmap.md` / 경쟁 제품, 프레임워크 선택 배경이 필요할 때 → `background_research.md` / 새 작업을 시작할 때 → `hyper_waterfall.md` | 새로 씀 |

**4절에 꼭 들어갈 것** (안내서에만 두면 읽히지 않을 수 있으므로 본문에 직접 쓴다)
- 작업지시자와 AI의 역할 한 줄씩
- G1~G5 흐름을 한 줄씩: G1 수행계획서 승인, G2 구현계획서 승인, G3 단계마다 승인, G4 최종 보고서 승인(push·PR 생성 포함), G5 머지 승인
- "승인 전에는 다음 단계를 시작하지 않는다." "AI는 작업을 스스로 끝내자고 제안하지 않는다."
- 승인으로 인정하는 것과 인정하지 않는 것(수행계획서 4절)
- 브랜치 `task/{이슈}-{영문-설명}`, 커밋 `Task #{이슈}: {내용}`, 문서 경로 `mydocs/plans/task_{이슈}.md` 등 이름 규칙 한 줄
- superpowers 스킬: brainstorming 설계는 수행계획서로, writing-plans 계획은 구현계획서로 쓰고 `docs/superpowers/`는 쓰지 않는다. 계획 실행 스킬도 단계마다 멈춘다.
- `main`에 직접 커밋하지 않는다.

- [ ] **1. 위 구성대로 CLAUDE.md 다시 쓰기.**
- [ ] **2. 행 수 확인**: `(Get-Content CLAUDE.md -Encoding utf8).Count` → 100 이하
- [ ] **3. 확인**: C1~C4 실행, 모두 출력이 없어야 한다.
- [ ] **4. 진입점 내용 확인** (검토 시 주의할 점 1·3·5): 아래 명령의 출력이 모두 `True`여야 한다.
  ```powershell
  $c = Get-Content CLAUDE.md -Raw -Encoding utf8
  'G1','G2','G3','G4','G5','승인 전에는 다음 단계를 시작하지 않는다','docs/superpowers/','mydocs/manual/hyper_waterfall.md','mydocs/manual/gpui_guide.md','mydocs/manual/ime_checklist.md' | ForEach-Object { "$_ : $($c.Contains($_))" }
  ```
- [ ] **5. 원본 줄 대조** (검토 시 주의할 점 2): 원본의 내용 줄 가운데 새 CLAUDE.md와 `mydocs/` 어디에도 없는 줄을 찾는다.
  ```powershell
  [Console]::OutputEncoding = [Text.Encoding]::UTF8
  $orig = git show fa753bf:CLAUDE.md | ForEach-Object { $_.Trim() } | Where-Object { $_ -and $_ -notmatch '^(#|---|```|\|[-| ]+\|$)' }
  $all = ((@(Get-Item CLAUDE.md) + @(Get-ChildItem -Recurse -File -Filter *.md mydocs)) | ForEach-Object { Get-Content $_ -Raw -Encoding utf8 }) -join "`n"
  $orig | Where-Object { -not $all.Contains($_) }
  ```
  통과 기준: 출력되는 줄은 공통 제약에서 허용한 수정(제목·번호·상호 참조)과 아래 예상 목록뿐이어야 한다. 출력 전체와 줄마다 사유를 단계 보고서에 적는다.
  - 예상: §3 표의 머리행과 행 4개(DBeaver 열을 빼서 줄이 바뀜. 수치가 `background_research.md`에 있는지 따로 확인), §4 tokio 행(참조를 링크로 바꿈). 이 6줄 밖의 줄이 나오면 누락이므로 고친다.
- [ ] **6. 단계 보고서**: `mydocs/working/task_1_stage3.md` (4·5번 출력 포함)
- [ ] **7. 커밋**: `Task #1: 3단계 - CLAUDE.md를 진입점으로 다시 쓰기`
- [ ] **8. G3 게이트에서 멈추고 승인을 요청한다.**

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `templates/report.md`를 복사해 `mydocs/report/task_1_report.md` 작성. CLAUDE.md 행 수 변화(분할 전 → 후)를 측정값으로 남긴다.
- [ ] **2. 커밋**: `Task #1: 최종 보고서`
- [ ] **3. G4 게이트에서 멈추고 승인을 요청한다.** (승인에는 push와 PR 생성이 포함된다)
- [ ] **4. push와 PR 생성**: `git push -u origin task/1-adopt-hyper-waterfall` 후 `gh pr create --base main --title "Task #1: Hyper-Waterfall 작업 방식 도입과 CLAUDE.md 분할" --body-file <파일>`. 본문은 1단계에서 만든 PR 템플릿 항목을 따르고 `closes #1`로 끝난다.
- [ ] **5. G5 게이트에서 멈추고 머지 승인을 요청한다.**
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, 이어서 `git switch main`, `git pull`. 이슈 #1이 닫혔는지 `gh issue view 1 --json state`로 확인한다.
