# Task #53 3단계 보고서: 실제 앱 확인, 측정, 문서

| 항목 | 값 |
|---|---|
| 이슈 | #53 |
| 브랜치 | `task/53-commit-rollback-notice` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_53.md](../plans/task_53.md) |
| 구현계획서 | [task_53_impl.md](../plans/task_53_impl.md) |
| 작성일 | 2026-12-06 |
| 승인 | 작업지시자의 "응 그대로 쭉 진행해" 지시(2026-12-06)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **실제 앱 확인**(release, 자식 세션, 확인용 PostgreSQL 18 컨테이너 `dadb-tx53`, `127.0.0.1:55453`): 임시 스크립트로 측정 모드 연결에 SQL을 치고 상태 줄을 UI Automation으로 읽고 앱 창을 찍었다. 스크립트는 저장소에 두지 않았다([자식 세션](../manual/child_session.md) 5절).
  - 이슈의 예: `BEGIN` → 큰 결과(뷰 `big`, 100만 행)를 연 채(더 받을 행이 남음) → `COMMIT`
  - 여러 문장: `BEGIN` → 에러(`SELECT 1 FROM nope`) → `COMMIT; SELECT 1`을 모두 골라 실행
  - 정상: `BEGIN` → `COMMIT`
- **쿼리 취소**: `check_cancel.ps1`을 자식 세션에서 5회 돌렸다(같은 컨테이너).
- **PostgreSQL 결과 받기 시간**: `main`(별도 worktree)과 이 브랜치를 번갈아 6번씩 쟀다.
- **문서**: [아키텍처](../tech/architecture.md)
  - Driver trait: `Execution::Command`의 `outcome`, `CommandOutcome`, 결과 갈래의 뜻
  - app과 드라이버 연결: 여러 문장 실행이 롤백으로 끝난 커밋에서 멈춤, 실행 시간, 실행 상태 표의 `CommandDone`
  - PostgreSQL 드라이버: 태그로 아는 방법, 마지막 응답 주기, 상태 칸으로는 알 수 없는 까닭, 받기 시간
  - MySQL·SQLite 드라이버: COMMIT이 늘 `Done`인 까닭
  - `last_verified`를 2026-12-06으로 고치고 [문서 목록](../README.md)도 맞췄다.
  - [로드맵](../tech/roadmap.md)에는 이 작업이 따로 적혀 있지 않아 고치지 않았다.
- 확인용 컨테이너와 `main` worktree는 끝난 뒤 지웠다. 작업지시자의 측정 컨테이너(`dadb-measure`)에는 손대지 않았다.

## 2. 계획과 달라진 점

- **받기 시간을 6번씩 쟀다**(계획은 3번씩). 처음 3번은 이 브랜치가 세 번 모두 조금 느렸다(중앙값 376.2 ms → 382.5 ms, +1.7%). 순서 탓인지 보려고 순서를 바꿔(이 브랜치 먼저) 3번 더 쟀다. 4회째에는 `main`이 더 느렸다(3.2절).
- **확인용 컨테이너를 처음에 모든 주소(0.0.0.0)에 열었다가** 바로 지우고 `127.0.0.1`에만 열어 다시 띄웠다. 측정 컨테이너와 같게 하려는 것이다.

## 3. 테스트와 확인 결과

### 3.1 실제 앱(자식 세션)

```
[자식 세션 7] check_commit_rollback.ps1 실행
연결됨: 측정 연결
BEGIN 뒤 상태 줄: 완료: 영향받은 행 0 · 2 ms
BEGIN 뒤 연결 상태 줄: 연결됨: postgres@localhost:55453/postgres · 암호화 안 됨 · 트랜잭션 안
큰 결과를 연 채 상태 줄: 1,000행 받음(더 있음, 5분 동안 더 받지 않으면 닫는다) · 59 ms
큰 결과를 연 채 연결 상태 줄: 연결됨: postgres@localhost:55453/postgres · 암호화 안 됨 · 트랜잭션 안
열린 결과 뒤 COMMIT 상태 줄: 커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다) · 81 ms
열린 결과 뒤 COMMIT 연결 상태 줄: 연결됨: postgres@localhost:55453/postgres · 암호화 안 됨
찍음: D:\BAK\Source\DA-DB\target\screen\task53-20261206-125619\1-commit-after-open-result.png
에러 뒤 상태 줄: 오류: relation "nope" does not exist (SQLSTATE 42P01) (15번째 글자) · 1 ms
에러 뒤 연결 상태 줄: 연결됨: postgres@localhost:55453/postgres · 암호화 안 됨 · 실패한 트랜잭션(ROLLBACK 필요)
찍음: D:\BAK\Source\DA-DB\target\screen\task53-20261206-125619\2-failed.png
스크립트 실행 뒤 상태 줄: 문장 1/2에서 멈춤: 커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다) · 7 ms
스크립트 실행 뒤 연결 상태 줄: 연결됨: postgres@localhost:55453/postgres · 암호화 안 됨
찍음: D:\BAK\Source\DA-DB\target\screen\task53-20261206-125619\3-script-stopped.png
정상 COMMIT 뒤 상태 줄: 완료: 영향받은 행 0 · 2 ms
정상 COMMIT 뒤 연결 상태 줄: 연결됨: postgres@localhost:55453/postgres · 암호화 안 됨
[자식 세션] 종료 코드 0
```

- 이슈의 예가 재현됐다. 결과를 연 채 COMMIT을 실행하기 직전 연결 상태 줄은 "트랜잭션 안"이었고(실패 상태를 미리 볼 틈이 없음), COMMIT 뒤 상태 줄이 롤백을 알린다.
- 찍은 화면(`1-commit-after-open-result`, `3-script-stopped`)에서 상태 줄 문구가 결과 표 위에 잘리지 않고 보인다. 색은 다른 문구와 같은 흐린 색이다(수행계획서 범위 밖).
- 정상 COMMIT은 지금처럼 "완료: 영향받은 행 0"이다(PostgreSQL 명령의 행 수 0은 범위 밖, 최종 보고서에 후속 제안).

### 3.2 PostgreSQL 10만 행 받는 시간(release, `measure_receive_time`, 회마다 5번 받은 중앙값)

| 회 | 순서 | `main` | 이 브랜치 |
|---|---|---|---|
| 1 | `main` 먼저 | 376.2 ms | 382.5 ms |
| 2 | `main` 먼저 | 376.2 ms | 383.5 ms |
| 3 | `main` 먼저 | 375.9 ms | 378.2 ms |
| 4 | 이 브랜치 먼저 | 389.1 ms | 377.6 ms |
| 5 | 이 브랜치 먼저 | 378.0 ms | 389.9 ms |
| 6 | 이 브랜치 먼저 | 380.1 ms | 381.7 ms |
| 여섯 회의 중앙값 | | **377.1 ms** | **382.1 ms** |

- 차이는 +5.0 ms(+1.3%)로 멈춤 기준(5%)보다 작다. 4회째에는 `main`이 더 느렸다.
- 서버가 값을 만드는 몫(`EXPLAIN ANALYZE`)도 회마다 191~206 ms로 15 ms쯤 흔들린다. 차이는 이 흔들림 안이다.
- 관찰기가 행(`DataRow`)마다 하는 일은 머리를 다 읽었을 때 비교 두 개(`C`인지, 길이가 13인지)가 는 것뿐이다. 본문은 지금처럼 건너뛴다.

### 3.3 쿼리 취소(자식 세션, `check_cancel.ps1`, 5회)

```
1회: 다음 프레임 31 ms('취소됨(0행 받음)'), UI 취소됨 62 ms, 서버 멈춤 3 ms(state=idle), 연결 유지 예 (pid 108)
2회: 다음 프레임 31 ms('취소됨(0행 받음)'), UI 취소됨 62 ms, 서버 멈춤 15 ms(state=idle), 연결 유지 예 (pid 118)
3회: 다음 프레임 31 ms('취소됨(0행 받음)'), UI 취소됨 62 ms, 서버 멈춤 17 ms(state=idle), 연결 유지 예 (pid 128)
4회: 다음 프레임 30 ms('취소됨(0행 받음)'), UI 취소됨 62 ms, 서버 멈춤 7 ms(state=idle), 연결 유지 예 (pid 139)
5회: 다음 프레임 32 ms('취소됨(0행 받음)'), UI 취소됨 63 ms, 서버 멈춤 7 ms(state=idle), 연결 유지 예 (pid 149)

요약 (5회)
  다음 프레임: 최대 32 ms
  서버 멈춤: 최대 17 ms, 중앙값 7 ms (20ms 간격 확인이라 실제보다 길게 나온다)
판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): 통과
```

자식 세션은 화면이 원격 데스크톱(32 Hz)을 거친다. 판정은 상태(다음 프레임의 상태 줄)라 자식 세션에서 돌려도 된다([성능 측정](../manual/perf_measurement.md) 2절).

### 3.4 재지 않은 지표

[성능 측정](../manual/perf_measurement.md) 1절 기준이다.

- **콜드 스타트, 대기 메모리**: 재지 않았다. 의존성을 더하지 않았고(`Cargo.lock` 그대로), 시작할 때 하는 일과 첫 화면이 바뀌지 않았다.
- **10만 행 스크롤**: 재지 않았다. 결과 표를 그리는 길이 바뀌지 않았다. 상태 줄 문구는 실행이 끝날 때만 바뀐다.
- **한글 입력**: 재지 않았다. 입력란과 에디터가 바뀌지 않았다.

### 3.5 코드 확인

- 이 단계에서는 코드를 바꾸지 않았다. `cargo fmt --all --check`와 `cargo clippy --workspace --all-targets -- -D warnings`가 통과한다. 전체 테스트는 2단계 커밋에서 통과했다(48개 묶음).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 검토(새 검토자)와 최종 보고서로 넘어간다.
