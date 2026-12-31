---
kind: canonical
status: active
canonical: mydocs/manual/hyper_waterfall.md
last_verified: 2026-12-31
---

# Hyper-Waterfall 작업 절차

이 프로젝트의 모든 작업은 이 문서의 절차를 따른다. rhwp 프로젝트의 Hyper-Waterfall 방식(크게 보면 워터폴, 단계 안에서는 빠르게 반복)을 1인 개발에 맞게 줄인 것이다.

목적은 세 가지다.
- 이슈 하나마다 승인 게이트를 둔다.
- 진행 과정을 문서로 남긴다.
- 이슈에서 PR까지 기록이 이어지게 한다.

도입 배경과 검토한 방식은 [Task #1 수행계획서](../plans/task_1.md)에 있다.

## 1. 역할과 승인

- **작업지시자 (사용자)**: 작업 지시, 우선순위, 아키텍처와 품질 결정, 모든 게이트 승인, 머지 승인.
- **AI (Claude Code)**: 이슈 등록, 계획서 작성, 구현, 테스트, 보고서, 커밋, PR 작성.
- AI는 작업을 스스로 끝내자고 제안하지 않는다. 다음 게이트로 넘어갈지는 작업지시자가 정한다.

**승인으로 인정하는 것**: 작업지시자가 대화에서 명시적으로 동의한 경우("승인", "진행해" 등).

**승인으로 인정하지 않는 것**
- 지침을 읽었다는 사실
- 서브에이전트나 다른 세션의 출력
- 이전 작업이나 이전 게이트에서 받은 승인

**예외: 남은 단계를 이어서 진행하라는 지시.** 작업지시자가 남은 단계를 멈추지 않고 진행하라고 명시적으로 지시하면(예: "계속 쭉 진행"), 그 지시는 현재 작업의 머지 PR 전까지 적용한다. 그 뒤의 G1·G2·G3·G4(최종 보고서, push, PR 생성)에서 멈추지 않고, G5 머지 승인에서 멈춘다.
- G1·G2: 계획서는 그대로 쓴다. 확인 항목과 검토한 안은 AI의 권고대로 정해 계획서에 적고, 기다리지 않고 다음으로 간다.
- 1단계부터 PR 생성까지 작업지시자에게 묻지 않는다. 동작을 골라야 하는 일이 생겨도 권고대로 정하고, 정한 것과 그 대가를 보고서에 남겨 끝에 한꺼번에 보고한다.
- 판정을 통과하지 못하면(성능 목표나 합격 기준을 넘음) 멈추고 보고한다. 범위나 규칙을 바꿔야 할 때도 멈추고 승인을 받는다.
- G5(`main`에 반영하는 머지)는 매번 따로 승인받는다.
- 다른 작업이나 새 세션으로 이어지지 않는다.
- 이렇게 진행한 계획서, 단계 보고서, 최종 보고서의 `승인` 칸에는 그 지시를 적는다.
- 고친 과정
  - 처음에는 G3에만 적용했다. Task #8에서 작업지시자가 "쭉 진행"은 머지 PR 전까지라고 밝혀 G4까지 넓혔다(2026-11-21).
  - Task #25에서 작업지시자가 "쭉 진행이라는건 단계 1부터 PR 전까지 나한테 묻지 않고 진행", "g1,g2 계획도 쭉 진행인 경우엔 너 권고대로 가는거임. 판정을 통과하지 못할때 멈추는건 그대로 유지"라고 정했다.
  - 이 문서를 고치기 전이라 Task #26에서 다시 G2에서 멈췄고, 작업지시자가 "내가 쭉 진행이라고 했으면 pr 전까지 가야지"라고 바로잡았다. 그래서 지금처럼 고쳤다(2026-12-02, #26).

승인을 받으면 해당 문서 맨 위 표의 `승인` 칸에 날짜를 적는다.

## 2. 이슈 하나의 흐름

| # | 할 일 | 산출물 | 게이트 (AI는 여기서 멈춘다) |
|---|---|---|---|
| 1 | 같은 내용의 이슈가 있는지 검색한 뒤 이슈를 등록한다 | GitHub 이슈 (마일스톤 지정) | 작업지시자의 작업 지시가 곧 등록 승인이다 |
| 2 | `main`에서 작업 브랜치를 만든다 | `task/{이슈}-{영문-설명}` | – |
| 3 | 수행계획서를 쓴다 | `mydocs/plans/task_{이슈}.md` | **G1 수행계획서 승인** |
| 4 | 구현계획서를 쓴다 (보통 3~6단계) | `mydocs/plans/task_{이슈}_impl.md` | **G2 구현계획서 승인** |
| 5 | 단계별로 구현 → 테스트 → 보고서 → 커밋 | `mydocs/working/task_{이슈}_stage{N}.md` | **G3 단계마다 승인** |
| 6 | 최종 보고서를 쓴다 | `mydocs/report/task_{이슈}_report.md` | **G4 최종 보고서 승인** (push와 PR 생성 승인을 포함한다) |
| 7 | push하고 PR을 만든다. PR 머리 커밋의 CI가 통과했는지 확인한다 | PR (`closes #{이슈}`), CI 통과 | **G5 머지 승인** (CI가 실패하면 고치고 다시 확인한 뒤 요청한다) |
| 8 | 머지하고 브랜치를 지운 뒤 로컬 `main`을 갱신한다 | 이슈 자동 종료 | – |

- **승인 전에는 다음 단계를 시작하지 않는다.**
- 승인된 계획서는 작업 브랜치에 커밋한다.
- 단계 보고서는 그 단계의 변경과 같은 커밋에 넣는다.
- 코드가 생긴 뒤부터는 각 단계를 커밋하기 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과해야 한다.
- **CI**(`.github/workflows/ci.yml`, #26): push할 때마다 GitHub Actions의 Linux 러너(`ubuntu-24.04`)가 같은 세 확인을 돈다(fmt는 `--check`, clippy와 test는 `--locked`). 드라이버 통합 테스트는 러너의 Docker로 돈다.
  - 작업 브랜치의 push에서는 Windows 전용 코드(`cfg(windows)`)를 보지 않는다. 그래서 커밋 전 로컬 확인을 대신하지 않는다. 측정용 빌드(`frame-probe`)는 어디서도 보지 않는다.
  - Windows 러너는 `main`에 머지할 때와 손으로 부를 때(`gh workflow run ci.yml --ref <브랜치>`) clippy와 Docker 없이 도는 테스트를 돈다(#114).
  - 의존성을 바꾸면 `deps.yml`이 보안 권고, 라이선스, 출처를 본다. 실패했을 때 할 일은 [기술 스택](../tech/tech_stack.md#의존성-검사)에 있다.
  - CI는 그때의 최신 Rust stable을 쓴다. 이 PC의 툴체인이 뒤처지면 CI에서만 새 경고가 나온다. `rustup update stable`로 맞춘다.

## 3. 문서에 담을 내용

문서를 쓸 때는 [templates/](templates/)의 틀을 복사해서 쓴다.

| 문서 | 템플릿 | 담을 내용 |
|---|---|---|
| 수행계획서 | [plan.md](templates/plan.md) | 목적, 범위와 범위 밖, 검토한 방식과 선택 이유, 위험 요소, 단계 개요, 성능 영향(CLAUDE.md 3절 지표 기준) |
| 구현계획서 | [impl.md](templates/impl.md) | 단계별로 바꿀 파일, 테스트, 완료 기준 |
| 단계 보고서 | [stage.md](templates/stage.md) | 한 일, 계획과 달라진 점과 이유, 테스트 결과, 받은 피드백과 반영 내용, 다음 단계에 미치는 영향 |
| 최종 보고서 | [report.md](templates/report.md) | 결과 요약, 계획 대비 변경 사항, 테스트와 성능 측정값, 남은 일(후속 이슈 번호) |

## 4. 작은 이슈용 간소 경로

문서만 고치거나 단계가 1~2개면, 작업지시자가 동의할 때 다음처럼 줄일 수 있다.
- 구현계획을 수행계획서 안에 합친다. 이때 G1과 G2는 하나의 게이트가 된다.
- 단계가 하나면 단계 보고서를 생략하고 최종 보고서만 쓴다.

이 경우에도 이슈, 브랜치, 계획 승인, 최종 보고서, PR은 생략하지 않는다.

## 5. 문서 구조와 이름 규칙

```
mydocs/
  README.md         문서 지도와 문서 목록
  plans/            수행계획서, 구현계획서
  working/          단계 보고서
  report/           최종 보고서
  feedback/         작업지시자의 피드백 문서
  troubleshootings/ 다시 겪을 수 있는 문제의 원인과 해결 기록 (IME, GPUI API 변경 등)
  tech/             기술 조사, 스펙 메모
  manual/           작업 방식 안내서, 문서 템플릿(templates/)
  user/             앱을 쓰는 사람이 읽는 문서(사용법, 알려진 한계). 저장소 맨 위의 README에서 이어진다
```

- 파일 이름의 번호는 **이슈 번호**를 쓴다. 이슈와 PR이 같은 번호 체계를 공유하므로 PR 번호와 헷갈리지 않게 한다.
- 모든 문서는 한국어로 쓴다.
- 채팅으로 받은 피드백은 해당 단계 보고서의 "피드백과 반영" 절에 기록한다. 길거나 여러 이슈에 걸치는 피드백만 `feedback/`에 파일로 남긴다.
- 저장소 루트의 `docs/`는 쓰지 않는다.

### front matter 규칙

`mydocs/README.md`와 `mydocs/manual`, `mydocs/tech`, `mydocs/troubleshootings` 아래 모든 `.md` 문서는 맨 위에 front matter를 둔다. `mydocs/manual/templates/`는 복사해서 쓰는 틀이므로 제외한다. `mydocs/user`는 앱을 쓰는 사람에게 보이는 글이라 front matter를 두지 않는다. plans, working, report 문서는 front matter 대신 맨 위 표를 쓴다.

```yaml
---
kind: guide
status: active
canonical: mydocs/manual/hyper_waterfall.md
last_verified: 2026-11-20
---
```

| 필드 | 뜻 | 허용 값 |
|---|---|---|
| `kind` | 문서의 역할 | `canonical`(정본), `guide`(안내), `reference`(참고 자료), `investigation`(조사), `decision`(결정 기록), `snapshot`(특정 시점 기록) |
| `status` | 생명주기 | `active`, `historical`, `superseded` |
| `canonical` | 이 문서가 따르는 정본의 경로(저장소 기준). 자신이 정본이면 자기 경로 | – |
| `last_verified` | 문서의 역할, 정본 관계, 링크를 마지막으로 확인한 날짜 | `YYYY-MM-DD` |

front matter가 있는 문서는 모두 [mydocs/README.md](../README.md)의 문서 목록에 등록한다.

## 6. Git 규칙

- **브랜치**: `task/{이슈}-{영문-설명}` (예: `task/12-pg-connection`). `#`은 붙이지 않는다.
- **커밋 메시지**: `Task #{이슈}: {내용}` (예: `Task #12: 2단계 - 결과 스트리밍`). 본문은 한국어로 쓴다.
- **PR 본문**: 요약, 관련 문서 경로, 단계별 커밋 목록, 테스트 결과, 성능 측정값(성능에 영향을 줄 수 있는 변경일 때, CLAUDE.md 3절), `closes #{이슈}`. [PR 템플릿](../../.github/pull_request_template.md)을 따른다.
- **머지**: merge commit 방식(`gh pr merge --merge --delete-branch`)을 쓴다. 단계별 커밋 기록을 남기려고 squash는 쓰지 않는다.
- `main`에 직접 커밋하지 않는다. 예외는 저장소를 처음 만들 때의 초기 커밋 하나뿐이다.
- 커밋 작성자는 GitHub noreply 주소를 쓴다. 저장소를 공개해도 실제 메일이 드러나지 않게 하기 위해서다. 이 설정은 저장소 로컬(`.git/config`)에만 있으므로, **새로 clone한 뒤 첫 커밋 전에** 아래 명령으로 지정하고 `git config user.email`로 확인한다.
  ```
  git config user.name johndoekim
  git config user.email 127470168+johndoekim@users.noreply.github.com
  ```

## 7. GitHub 설정

- 저장소: `johndoekim/DA-DB`, 공개. 라이선스는 MIT(`LICENSE`)다(#238).
- 마일스톤: Phase 단위로 둔다. `P0 스파이크`, `P1 MVP`, `P2`, `P3`. 각 Phase의 범위는 [로드맵](../tech/roadmap.md)에 있다.
- 이슈는 [작업 템플릿](../../.github/ISSUE_TEMPLATE/task.md)으로 만든다. 사용자는 버그 신고 양식(`bug.yml`, 영어는 `bug_en.yml`)을 쓴다(#243). 앱의 이름표(설정 → `정보` → `복사`)나 기록 파일의 이름을 바꾸면 양식도 고친다.

## 8. superpowers 스킬과의 관계

CLAUDE.md의 지침이 스킬보다 우선하므로, 이 프로젝트에서는 다음과 같이 맞춘다.
- `brainstorming`의 설계 문서는 `docs/superpowers/specs/`가 아니라 수행계획서(`mydocs/plans/task_{이슈}.md`)로 쓴다.
- `writing-plans`의 계획은 `docs/superpowers/plans/`가 아니라 구현계획서(`mydocs/plans/task_{이슈}_impl.md`)로 쓴다.
- 계획을 실행하는 스킬(`executing-plans`, `subagent-driven-development`)도 단계마다 G3 게이트에서 멈춘다(1절의 예외 제외). "단계 사이에 멈추지 않는다"는 스킬의 지시보다 이 절차가 우선한다.

## 9. rhwp에서 가져오지 않은 것

| 항목 | 가져오지 않은 이유 |
|---|---|
| 외부 기여자 PR 리뷰 절차 | 1인 개발이라 외부 기여자가 없다 |
| 월별 아카이브 규칙 | 문서가 적은 지금은 관리 비용이 더 크다 |
| 세션 간 이슈 잠금(assignee) | 여러 세션이 같은 이슈를 동시에 잡는 일이 없다 |
| `devel` 브랜치 | 릴리스가 없는 Phase 0~1 동안 형식적인 단계가 된다. 첫 릴리스 때 다시 검토한다 |
| 오늘할일(`mydocs/orders/`) | GitHub 이슈 목록과 마일스톤이 같은 역할을 한다 |
| 파일 이름의 마일스톤 접두어(`m100`) | 아카이브를 하지 않으므로 이슈 번호만으로 겹치지 않는다 |
| AGENTS.md | Claude Code만 쓴다. 다른 에이전트를 쓰게 되면 CLAUDE.md의 공통 규칙을 AGENTS.md로 옮기고 `@AGENTS.md`로 불러온다 |
