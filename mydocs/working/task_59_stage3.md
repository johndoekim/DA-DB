# Task #59 3단계 보고서: P2 이슈 등록과 문서 맞추기

| 항목 | 값 |
|---|---|
| 이슈 | #59 |
| 브랜치 | `task/59-p2-issue-split` |
| 마일스톤 | P2 |
| 수행계획서 | [task_59.md](../plans/task_59.md) |
| 구현계획서 | [task_59_impl.md](../plans/task_59_impl.md) |
| 작성일 | 2026-12-07 |
| 승인 | 작업지시자 지시 "응 승인 후 쭉 진행해"와 "응 쭉 진행해줘"(2026-12-07)에 따라 멈추지 않는다(작업 절차 1절 예외) |

## 1. 한 일

### 1.1 등록한 이슈

[작업 템플릿](../../.github/ISSUE_TEMPLATE/task.md)으로 로드맵 표 순서대로 등록했다. 마일스톤은 모두 `P2`다. 본문에는 배경, 목표(범위와 P1 남은 일), 선행 이슈, 크기(어림), 잴 것, 순서는 로드맵을 따른다는 줄, 완료 조건, 범위 밖을 적었다. 뒤 이슈를 가리키는 곳이 있어 두 번에 나눴다. 먼저 제목 번호(`Phase 2-N`)로 만들고, 다 만든 뒤 이슈 번호로 바꿨다.

| 이슈 | 제목 | 선행 |
|---|---|---|
| #60 | Phase 2-1: 테마(OS의 밝게·어둡게 따르기) | - |
| #61 | Phase 2-2: 에디터 탭 | - |
| #62 | Phase 2-3: 여러 연결 동시 사용(탭마다 연결) | #61 |
| #63 | Phase 2-4: 수동 커밋 모드 | #62 |
| #64 | Phase 2-5: 실행 기록 | #62 |
| #65 | Phase 2-6: 자동완성 다듬기 | - |
| #66 | Phase 2-7: 값 패널과 레코드 보기 | - (등록 때 #30, 최종 검토에서 고침) |
| #67 | Phase 2-8: 결과 필터 | #30 |
| #68 | Phase 2-9: 트리 객체 종류 늘리기 | - |
| #69 | Phase 2-10: DDL 보기와 객체 정보 | #68 |
| #70 | Phase 2-11: 셀 편집 1 - 결과 열의 출처와 바꾸는 SQL | - (등록 때 #68, 최종 검토에서 고침) |
| #71 | Phase 2-12: 셀 편집 2 - 편집 화면과 저장 | #63, #66, #67, #70 (등록 때 #67 없음, 최종 검토에서 더함) |
| #72 | Phase 2-13: 연결·키체인·TLS·SSH 다듬기 | - |
| #73 | Phase 2-14: 연결 폴더 | #72 |
| #74 | Phase 2-15: DBeaver 연결 정보 가져오기 | #73 |
| #75 | Phase 2-16: 실행·드라이버 다듬기 | - |
| #76 | Phase 2-17: SQL Server 드라이버 1 - 연결·실행·취소 | #75 |
| #77 | Phase 2-18: SQL Server 드라이버 2 - 카탈로그·DDL·편집·수동 커밋 | #63, #69, #70, #76 |
| #78 | Phase 2-19: Oracle 드라이버(시작 조건 있음) | #63, #69, #70 (등록 때 #77, 최종 검토에서 고침) |

### 1.2 기존 이슈와 마일스톤

- **#30**: 마일스톤을 `P1 MVP`에서 `P2`로 옮겼다. 본문 끝에 "#59에서 더한 것" 절을 붙였다. 진행 상태(1단계 도중 멈춤), P1 남은 일 18-2·23-9·21-6, #66·#67 전에 마친다는 것을 적었다. 제목(`Phase 1-14: …`)은 Phase 0 판정 4절의 P1-14와 이어지도록 그대로 두었다.
- **#45**: 본문 끝에 "#59에서 더한 것" 절을 붙였다. 측정·자식 세션 스크립트의 P1 남은 일 22개, 크기(L), 잴 것을 적었다.
- **P1 MVP 마일스톤**: 열린 이슈가 0인 것을 확인하고 닫았다(닫힌 이슈 26).

### 1.3 문서

- `mydocs/tech/roadmap.md`
  - Phase 2 진행 순서안 표의 이슈 칸에 #60~#78 링크를 넣고, 선행 칸과 범위 글의 `2-N`을 이슈 번호로 바꿨다. 표 아래 "선행 칸의 `2-N`" 설명은 등록 기록(#60~#78, 제목 번호는 등록할 때의 순서)으로 바꿨다.
  - Phase 1 진행 순서안에 #30을 옮기고 P1 MVP 마일스톤을 닫았다는 문장을 더했다.
- `CLAUDE.md` 6절: 현재 단계를 Phase 2(마일스톤 `P2`)로 바꾸고, P2 이슈와 순서가 로드맵의 Phase 2 진행 순서안에 있다고 적었다. 현재 단계를 P1으로 적은 다른 문서는 없었다(`mydocs/plans`, `working`, `report`의 지난 기록은 찾지 않았다).
- `mydocs/working/task_59_stage2.md`: C1에 걸리던 설명 문장의 링크 표기를 바꿨다(diff 인용은 그대로).

## 2. 계획과 달라진 점

- **등록 전에 순서를 고쳤다.** 이슈를 만들기 전, 서브에이전트가 알려 준 #30 브랜치의 1단계 중간 기록을 읽었다. 그 결과 #45를 맨 앞에서 #30 뒤로 옮겼다(2단계 보완 커밋, [2단계 보고서](task_59_stage2.md) 1.3절 끝). 새 이슈의 제목 번호와 그 사이 순서는 바뀌지 않았다.
- 구현계획서 3단계 3번은 #30의 마일스톤만 바꾸는 것이었다. 본문에도 P1 남은 일과 진행 상태를 붙였다(2단계 보고서 5절에서 정한 일).

## 3. 테스트와 확인 결과

C1~C4:

```
== C1 깨진 상대 링크
D:\BAK\Source\DA-DB\mydocs\manual\templates\impl.md: task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\working\task_43_stage5.md: child_session.md
D:\BAK\Source\DA-DB\mydocs\working\task_49_stage2.md: phase0_verdict.md
D:\BAK\Source\DA-DB\mydocs\working\task_59_stage2.md: tech_stack.md
D:\BAK\Source\DA-DB\mydocs\working\task_59_stage2.md: tech_stack.md
== C2 front matter 누락
== C3 문서 목록 누락
== C4 BOM
== 끝
```

- 템플릿 다섯 줄은 자리표시자, #43·#49 두 줄은 지난 보고서의 인용이다. `task_59_stage2.md`의 둘 가운데 설명 문장의 것은 위 실행 뒤 고쳤고, 남은 하나는 diff 인용(코드 블록) 안이다.
- `git diff --name-only main`: `CLAUDE.md`, `mydocs/README.md`, `mydocs/plans/task_59.md`, `mydocs/plans/task_59_impl.md`, `mydocs/tech/roadmap.md`, `mydocs/tech/tech_stack.md`, `mydocs/working/task_59_stage1.md`, `mydocs/working/task_59_stage2.md`와 이 보고서. 코드와 스크립트는 없다.
- 로드맵의 바꾼 줄에서 날짜(`2026-12-07` 등)가 이슈 번호로 잘못 바뀐 곳이 없는지 찾았다(`12-#`, `-#숫자`: 0건).
- `gh issue list --milestone P2 --state open`: #30, #45, #59, #60~#78 모두 22개.
- 마일스톤: `P0 스파이크` open(열린 이슈 0, 닫힌 이슈 10), `P1 MVP` closed(0, 26), `P2` open(22, 0), `P3` open(0, 0).
- 이슈 본문 확인: #62 본문의 선행 이슈와 범위 밖이 `#61`, `#73`, `#63`으로 바뀐 것을 봤다. 19개 모두 두 번째 편집 전에 `@@`가 남지 않았는지 스크립트가 확인했다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 최종 검토는 등록한 이슈 본문(#60~#78, #30·#45의 덧붙인 절)도 함께 본다.
- 최종 보고서 맨 앞에 순서 표를 두고, 로드맵에 없는 기능 제안 목록(1단계 보고서 1.2절)과 이 PC에서 정리할 것(Docker 볼륨 둘, 종료된 컨테이너 하나), 작업지시자만 볼 수 있는 Actions 사용량(26-3)을 적는다.
- `P0 스파이크` 마일스톤은 열린 이슈 없이 열려 있다. 이번 범위가 아니어서 닫지 않았다. 최종 보고서에 적는다.
