# Task #115 3단계 보고서: 사건 넣기

| 항목 | 값 |
|---|---|
| 이슈 | #115 |
| 브랜치 | `task/115-crash-log` |
| 마일스톤 | P3 |
| 수행계획서 | [task_115.md](../plans/task_115.md) |
| 구현계획서 | [task_115_impl.md](../plans/task_115_impl.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 1. 한 일

연결, 실행, 저장 실패가 로그에 한 줄씩 남는다. 화면 테스트가 남긴 줄이다(시각과 걸린 시간은 뺐다).

```
connecting connection=1 driver=fake via=direct
connect failed connection=1 error=rejected sqlstate=28P01
connecting connection=2 driver=fake via=direct
connected connection=2
run started run=1 connection=2 statements=1
run ended run=1 end=rows rows=5
run started run=2 connection=2 statements=2
run failed run=2 statement=2 error=server sqlstate=42601
run started run=3 connection=2 statements=1
run failed run=3 statement=1 error=connection-lost
disconnected connection=2
```

- **연결은 이번 실행에서 몇 번째로 맺은 것인지로만 가리킨다.** 이름, 주소, 사용자는 남기지 않는다.
- **에러는 갈래와 코드만 남긴다.** 우리가 나눈 갈래, SQLSTATE, DB의 에러 번호, OS의 에러 번호다. SQLSTATE 칸은 영문자와 숫자 다섯 자가 아니면 버린다.
- **실행은 시작과 끝 두 줄이다.** 문장이 몇 개든 늘지 않는다. 결과 묶음이 올 때는 행 수만 세고 남기지 않는다.
- **저장 실패**는 무엇(연결 목록, 키체인, SQL 보존, 화면 배치, 설정, 실행 기록, SQL 파일)을 왜(OS의 에러) 못 썼는지 남는다. 파일의 이름과 경로는 남기지 않는다. SQL 보존은 실패하면 되풀이해 쓰므로 처음 실패만 남긴다.

## 2. 계획과 달라진 점

- 커밋·롤백 단추와 셀 편집 저장도 실행의 끝으로 남긴다. 같은 이벤트 길로 오므로 따로 자리가 늘지 않았다.
- 연결 테스트(연결 대화상자의 단추)는 남기지 않는다. 결과가 바로 화면에 보인다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-app
test result: ok. 1355 passed; 0 failed; 8 ignored
```

- 에러 갈래 테스트는 글이 들어가는 칸마다 이메일 주소를 넣고, 남는 줄 전체가 정해 둔 글과 같은지 본다.
- 화면 테스트도 남은 줄 전체를 비교한다. 새로 섞이는 글이 있으면 실패한다.

fmt와 clippy(`app`)를 통과했다. 전체 테스트는 4단계에서 돌린다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

없음
