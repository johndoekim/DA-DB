# Task #49 2단계 보고서: 로드맵 반영과 후속 이슈

| 항목 | 값 |
|---|---|
| 이슈 | #49 |
| 브랜치 | `task/49-dbeaver-gap` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_49.md](../plans/task_49.md) |
| 구현계획서 | [task_49_impl.md](../plans/task_49_impl.md) |
| 작성일 | 2026-12-04 |
| 승인 | 작업지시자 지시 "머지 완료 됐으니 작업 진행 쭉 해줘"(2026-12-04)에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

- **배치**: [조사 문서 6절](../tech/dbeaver_gap.md#6-로드맵과-대조)의 차이 26개에 배치 기준 1~5를 적용했다. 표에 "배치"와 "이유" 칸을 더했다.

  | 배치 | 항목(번호) |
  |---|---|
  | P1 | SQL 보존과 파일 열기·저장(1) |
  | P2 | 에디터 탭(2)과 여러 연결 동시 사용(3), 연결 폴더(4), 수동 커밋 모드(6), 결과 필터(7), 값 패널과 레코드 보기(8), 트리 객체 종류(9), DDL 보기와 객체 정보(10), 테마 고르기(24의 일부) |
  | P3 | SQL 만들기(12), SQL 포맷(13), 실행 계획 보기(16), 내보내기 형식 늘리기(17, XLSX 빼고) |
  | Phase 미정 후보 | 연결 유형(5), 테이블 만들기·고치기(11), 템플릿(14), 변수·매개변수(15), XLSX 내보내기(17의 일부), 가져오기(18), DB 간 옮기기(19), 백업·복원(20), ER 다이어그램(21), 세션·락 관리와 대시보드(22), 프록시(23), 단축키와 설정 화면(24의 일부), macOS·Linux(25), AI 채팅(26) |
  | 넣지 않음 | 26개 가운데는 없다. DBeaver 유료판 전용 기능(조사 문서 5절)을 넣지 않음으로 적었다 |

- **[로드맵](../tech/roadmap.md)**
  - Phase별 범위 표의 기능 칸에 P1~P3 항목을 더했다. P3의 기능 칸은 `–`였다.
  - 표 아래에 #49에서 더한 기능이 무엇인지 한 줄로 적었다. 처음 계획(#5)에 있던 기능과 나눠 보이게 했다.
  - "DBeaver와의 차이 배치 (2026-12)" 절을 새로 두었다. 배치 기준, Phase 미정 후보(항목과 다시 볼 조건), 넣지 않음이 있다.
  - P1 진행 순서안에 #50을 더했다. 맨 위 안내 문단에 새 절의 링크를 더했다. `last_verified`를 2026-12-04로 바꿨다.
- **후속 이슈**: [#50 Phase 1-19: SQL 보존과 파일 열기·저장](https://github.com/johndoekim/DA-DB/issues/50)(마일스톤 `P1 MVP`). 같은 내용의 이슈가 없는지 "저장", "파일", "에디터", "SQL 보존"으로 검색했고, 계획서·보고서에서 "파일 열기", "에디터 내용" 등을 찾았다. 겹치는 것은 없었다.
- [문서 지도](../README.md)의 로드맵 `last_verified`를 2026-12-04로 바꿨다.

**테마 근거**: "테마 고르기는 작다"는 이유는 GPUI Kit(`gpui-component` 0.10.0)의 `src/theme/mod.rs`에 `ThemeMode { Light, Dark }`와 `Theme::change`가 있는 것을 보고 적었다.

## 2. 계획과 달라진 점

- **로드맵 맨 위 안내 문단도 고쳤다.** 구현계획서 2단계 4번은 지운 줄이 "Phase 표의 기능 칸, P1 진행 순서안, `last_verified`"뿐이어야 한다고 했다. 안내 문단 끝에 새 절 링크를 한 문장 더해서 그 줄도 바뀌었다. 원래 문장은 그대로 남아 있다(3절 diff).
- **24번(테마, 단축키, 환경 설정)과 17번(내보내기 형식)을 나눠 배치했다.** 한 항목 안에서도 크기와 성능 영향이 달라서다. 테마는 GPUI Kit에 이미 있고, 설정 화면은 설정할 거리가 아직 없다. JSON·SQL INSERT는 CSV 경로를 그대로 쓰고, XLSX는 새 의존성이 든다.
- **"넣지 않음"에 26개 가운데 든 것이 없다.** 26개가 모두 DBeaver 무료판에 있는 기능에서 나왔기 때문이다. 유료판 전용 기능을 "넣지 않음"으로 로드맵에 적어, 기준 3이 무엇을 빼는지 보이게 했다.

## 3. 테스트와 확인 결과

**로드맵에서 지운 줄**(2단계 4번)
```
$ git diff main -- mydocs/tech/roadmap.md | grep '^-' | grep -v '^---'
-last_verified: 2026-11-23
-기능 범위를 판단할 때 이 문서를 본다. 현재 단계와 범위 밖 기능을 다루는 규칙은 [CLAUDE.md 6절](../../CLAUDE.md)에 있다. 이 문서의 내용을 정한 이유와 검토한 안은 [Task #5 수행계획서](../plans/task_5.md)에 있다.
-| Phase 1, MVP | PostgreSQL, MySQL/MariaDB, SQLite | 연결 관리(키체인 저장), 스키마 트리, SQL 에디터(문법 강조, 기본 자동완성), 결과 테이블(정렬, 복사, CSV 내보내기), 쿼리 취소, SSH 터널, 안전 장치(CLAUDE.md 7절: 읽기 전용 모드, 운영 DB 태그와 색상, 위험한 쿼리 실행 전 확인) |
-| Phase 2 | SQL Server, Oracle | DBeaver 연결 정보 가져오기, 셀 편집, 실행 기록 |
-| Phase 3 | ClickHouse, DuckDB, MongoDB(전용 화면), Redis(전용 화면) | – |
-판정을 승인하고(2026-11-22) 이슈 #17~#29로 나눴다. #17 조사 뒤 #30을 더했다(2026-11-23). 이슈마다의 범위는 [Phase 0 판정](phase0_verdict.md) 4절에 있다.
```
지운 여섯 줄은 모두 같은 줄에 내용을 더해 다시 썼다. 원래 내용(P2의 세 기능 포함)은 남아 있다. Phase 0 진행 순서, 합격 기준, 통과하지 못했을 때, 마일스톤 대응은 바뀌지 않았다.

**C1~C4**
```
== C1
D:\BAK\Source\DA-DB\mydocs\manual\templates\impl.md: task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\working\task_43_stage5.md: child_session.md
== C2
== C3
== C4
```
1단계와 같다. 템플릿 자리표시자 5건과 `main`에 원래 있던 인용 한 건이다(1단계 보고서 3절).

**앵커**: C1은 `#…`를 보지 않으므로, 이번에 바꾼 다섯 문서의 앵커 링크를 GitHub 방식 슬러그(소문자, 글자·숫자·공백·`-`·`_` 말고는 지우고, 공백은 `-`)로 대상 문서의 제목과 맞춰 보았다. 14개 모두 `OK`다.
```
mydocs/tech/roadmap.md -> #dbeaver와의-차이-배치-2026-12 : OK
mydocs/tech/roadmap.md -> background_research.md#지원-db-선정-근거-2026-11 : OK
mydocs/tech/roadmap.md -> #dbeaver와의-차이-배치-2026-12 : OK
mydocs/tech/roadmap.md -> dbeaver_gap.md#6-로드맵과-대조 : OK
mydocs/tech/roadmap.md -> #phase별-범위 : OK
mydocs/tech/roadmap.md -> ../plans/task_49.md#33-로드맵에-배치하는-방식 : OK
mydocs/tech/roadmap.md -> dbeaver_gap.md#5-dbeaver-유료판-전용-기능-참고 : OK
mydocs/tech/dbeaver_gap.md -> background_research.md#성능-목표-비교 : OK
mydocs/tech/dbeaver_gap.md -> roadmap.md#dbeaver와의-차이-배치-2026-12 : OK
mydocs/plans/task_49.md -> ../tech/background_research.md#성능-목표-비교 : OK
mydocs/plans/task_49_impl.md -> ../manual/hyper_waterfall.md#5-문서-구조와-이름-규칙 : OK
mydocs/plans/task_49_impl.md -> task_1_impl.md#공통-확인-명령 : OK
mydocs/plans/task_49_impl.md -> task_49.md#33-로드맵에-배치하는-방식 : OK
mydocs/working/task_49_stage1.md -> ../tech/dbeaver_gap.md#6-로드맵과-대조 : OK
```

**바뀐 파일**
```
$ git diff --name-only main
mydocs/README.md
mydocs/plans/task_49.md
mydocs/plans/task_49_impl.md
mydocs/tech/dbeaver_gap.md
mydocs/tech/roadmap.md
mydocs/working/task_49_stage1.md
```
`mydocs/` 밖은 바뀌지 않았다.

**P1 열린 이슈**
```
$ gh issue list --milestone "P1 MVP" --state open
50	Phase 1-19: SQL 보존과 파일 열기·저장
49	Phase 1-18: DBeaver 대비 기능 차이 조사와 로드맵 반영
36	Phase 1-16: 연결을 바꾸면 결과 패널 비우기
35	Phase 1-15: 커밋하지 않은 트랜잭션이 있을 때 연결 바꾸기 확인
30	Phase 1-14: 결과 표 그리기 비용 줄이기(스크롤 여유)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 배치는 작업지시자의 우선순위 결정에 속한다. 최종 보고서 맨 앞에 배치 표를 두어 G5 전에 바꿀 수 있게 한다. 배치를 바꾸면 로드맵의 Phase 표와 "DBeaver와의 차이 배치" 절, 조사 문서 6절의 표를 함께 고친다. P1에서 빼면 #50도 닫거나 마일스톤을 옮긴다.
- P2가 길어졌다. 처음 계획의 다섯 항목(DB 둘, 연결 가져오기, 셀 편집, 실행 기록)에 여덟 묶음이 더해졌다. P2를 시작할 때 이슈로 나누면서 순서를 정해야 한다.
