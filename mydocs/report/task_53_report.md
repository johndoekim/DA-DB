# Task #53 최종 보고서: 실패한 트랜잭션의 COMMIT이 롤백이면 알리기

| 항목 | 값 |
|---|---|
| 이슈 | #53 |
| 브랜치 | `task/53-commit-rollback-notice` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_53.md](../plans/task_53.md) |
| 구현계획서 | [task_53_impl.md](../plans/task_53_impl.md) |
| 단계 보고서 | [1단계](../working/task_53_stage1.md), [2단계](../working/task_53_stage2.md), [3단계](../working/task_53_stage3.md) |
| 작성일 | 2026-12-06 |
| 승인 | 작업지시자의 "응 그대로 쭉 진행해" 지시(2026-12-06)로 G4에서 멈추지 않고 push와 PR까지 진행. G5(머지)는 따로 승인받는다 |

## 1. 결과 요약

PostgreSQL에서 실패한 트랜잭션의 `COMMIT`(`END` 포함)이 롤백으로 끝나면, 이제 상태 줄이 "완료" 대신 **"커밋하지 못하고 롤백했다(트랜잭션이 실패 상태였다)"** 를 보인다. 이슈가 든 예(트랜잭션 안에서 결과를 연 채 COMMIT을 다시 실행)도 실제 앱에서 그렇게 보인다.

- **core**: `Execution::Command`에 결과 갈래 `outcome: CommandOutcome`(`Done`, `CommitRolledBack`)을 더했다. 커밋 문장을 가리는 순수 함수 `is_commit`(`COMMIT`, PostgreSQL·SQLite 방언의 `END`)도 더했다.
- **PostgreSQL 드라이버**: #35의 소켓 관찰기가 `CommandComplete` 태그 `ROLLBACK`도 본다. 응답 주기(`ReadyForQuery`까지)마다 그 태그가 있었는지 적고, 열 없는 결과를 다 받은 뒤 마지막 주기에 태그가 있었고 문장이 커밋 문장이면 `CommitRolledBack`으로 돌려준다.
  - 태그만 보지 않는 것은 `ROLLBACK`·`ABORT`·`ROLLBACK TO SAVEPOINT`도 같은 태그를 내기 때문이다.
  - 문장 앞뒤의 상태 칸으로 판단하지 않는 것은 이슈의 예를 놓치기 때문이다. 열린 결과를 버리고 취소한 직후라 실패 상태를 알리는 응답이 COMMIT을 보낼 때 아직 닿지 않았을 수 있다.
- **MySQL·SQLite 드라이버**: 늘 `Done`이다. 문장 에러는 그 문장만 되돌리고, 트랜잭션 전체를 되돌리는 경우(MySQL 교착, SQLite `INSERT OR ROLLBACK`)는 그 에러나 뒤 COMMIT의 에러로 알게 된다. 통합 테스트로 고정했다.
- **여러 문장 실행**: 마지막이 아닌 문장의 COMMIT이 롤백으로 끝나면 거기서 멈춘다. 상태 줄은 `문장 1/2에서 멈춤: 커밋하지 못하고 롤백했다(…)`다. 커밋된 줄 알고 쓴 뒤 문장(작업용 테이블 지우기 등)이 트랜잭션 밖에서 실행되지 않게 한다. **지금 동작이 바뀌는 유일한 곳이다.**

## 2. 계획 대비 변경 사항

"쭉 진행" 지시에 따라 수행계획서 7절 확인 항목은 모두 AI 권고대로 정했다(롤백을 아는 방법 3.1 A, core 모양 3.2 A, 여러 문장 멈춤 3.3 A, 커밋 문장 `COMMIT`·`END`, 상태 줄 문구).

실행하면서 AI가 정한 것(자세한 이유는 각 단계 보고서 2절)

| 단계 | 바꾼 것 | 이유 |
|---|---|---|
| 1 | 늦게 넘기는 프록시 도우미에서 설정을 돌려주는 함수(`late_ready_config`)를 뗐다 | 취소 테스트의 관찰용 연결이 설정을 알아야 한다 |
| 1 | "실패하는 테스트 먼저"는 변이로 확인했다 | 테스트와 구현을 함께 쓴 뒤 핵심(`is_commit` 조건, 주기마다 지우기)을 빼고 돌려 실패를 봤다 |
| 2 | 가짜 드라이버의 트랜잭션 문장 처리를 메서드로 뗐다 | clippy `too_many_lines`(106/100) |
| 3 | 받기 시간을 6번씩 쟀다(계획 3번) | 처음 3번은 이 브랜치가 모두 조금 느려, 순서를 바꿔 3번 더 쟀다. 4회째에는 `main`이 느렸다 |
| 최종 검토 | `CommandOutcome`의 기본값(`Default`)을 뺐다 | 쓰는 곳이 없고, 새 드라이버가 판단 없이 기본값을 쓸 여지만 남긴다고 검토자가 짚었다 |
| 최종 검토 | 주석 두 곳의 "지금처럼"을 뺐다 | 바뀌기 전과 견주는 표현이라 Rust 스타일 6절(작업 경과를 쓰지 않음)에 걸린다 |
| 최종 검토 | 취소된 결과 뒤 COMMIT 테스트의 주석을 고쳤다. COMMIT 직전 칸이 "트랜잭션 안"인지는 확인하지 않는다고 적었다 | 확인하려면 프록시 지연(200 ms)에 기대는 시간 의존 테스트가 된다. 결과(롤백 알림)는 어느 쪽이든 같아야 하고 그것은 확인한다 |
| 최종 검토 | 아키텍처 문서의 네 곳을 고쳤다(행 수"만", 취소 뒤 `CommandDone`의 "변경은 이미 반영", `PREPARE TRANSACTION`의 태그, MySQL `Command` 모양) | 코드와 어긋났다 |

**최종 검토**(새 검토자, 브랜치 전체): Critical·Important는 없었다. 오탐(커밋됐는데 롤백이라고 알림)이 생길 경로와 이슈의 예를 놓칠 경로를 찾지 못했다고 했다. 응답 주기의 순서(버린 결과 → 버린 문장의 Close → prepare → 실행), TLS 층, 나뉜 읽기, 원자 값을 따로 확인했다. 위 Minor 넷을 반영했다.

## 3. 테스트와 성능 측정값

**테스트**(`cargo test --workspace --no-fail-fast`, Docker 필요): 최종 검토 반영 뒤 48개 묶음 모두 통과, 실패 0

| 묶음 | 이번에 더한 것 |
|---|---|
| core | 방언마다 `is_commit` 표 테스트(주석 뒤, `COMMIT PREPARED`, `XA COMMIT`, 따옴표 이름 등) |
| PostgreSQL 단위 | `ROLLBACK` 태그(한 번에·한 바이트씩·본문 중간에서 나눠 읽기), 같은 길이의 다른 태그, 행 본문의 글자·길이가 다른 태그, 주기마다 적기와 경계를 잃은 연결 |
| PostgreSQL 통합 | 실패 상태의 `COMMIT`·`END`·주석 붙은 `commit work`·`COMMIT AND CHAIN`, 그 밖은 `Done`(정상 COMMIT, 밖의 COMMIT, 실패 상태의 `ROLLBACK`, 그 뒤 COMMIT, `ROLLBACK TO SAVEPOINT`, `ABORT`), 버리고 취소한 결과 뒤 COMMIT(늦게 넘기는 프록시), 큰 결과 뒤(평문·TLS) |
| MySQL 통합 | 네 서버(MySQL 8.4·9.7, MariaDB 11.8·12.3): 문장 에러 뒤 COMMIT, 교착 뒤 COMMIT |
| SQLite 통합 | 문장 에러 뒤 COMMIT, `INSERT OR ROLLBACK` 뒤 COMMIT(에러) |
| app | 상태 문구(하나, 마지막, 중간 첫 문장, 중간 셋째 문장, 시간), 세션(알림, 멈춤, 정상 COMMIT 뒤 계속), 헤드리스 2개(상태 줄과 연결 상태 줄, 스크립트 멈춤) |

- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과(Windows)
- 2단계에서 `main_view::tests::cancel_when_small_result_ends_shows_result`가 한 번 실패했다(`Cancelled { received: 0 }`). 혼자 6번 돌리면 모두 통과했고, #35 1단계 보고서에 같은 테스트·같은 메시지가 부하 때문으로 기록되어 있다. 열 있는 결과의 취소 경로라 이번 변경을 지나지 않는다.
- **실제 앱**(release, 자식 세션, PostgreSQL 18): 결과를 연 채 COMMIT → 롤백 문구, 실패 상태에서 `COMMIT; SELECT 1` → 멈춤 문구, 정상 COMMIT → `완료`(3단계 보고서 3.1)
- **CI(Linux)**: PR #56의 [CI 실행](https://github.com/johndoekim/DA-DB/actions/runs/47608159590)(커밋 7d1345f)에서 fmt, clippy, test 모두 통과(12분 8초). 새 PostgreSQL 통합 테스트와 Linux 전용 `unix_socket_tracks_status_and_cancels`가 돌아 통과했다(`... ok`).

**성능**(3단계 보고서 3.2~3.4)

| 지표 | 값 | 비고 |
|---|---|---|
| 쿼리 취소 | 5회 모두 통과. 다음 프레임 최대 32 ms, 서버 멈춤 최대 17 ms, 연결 유지 | 자식 세션 |
| PostgreSQL 10만 행 받기 | `main` 377.1 ms → 이 브랜치 382.1 ms(번갈아 6번씩, 회별 중앙값의 중앙값, +1.3%) | 멈춤 기준 5% 안. 4회째에는 `main`이 느렸고, 서버 몫만 191~206 ms로 흔들린다 |
| 콜드 스타트, 대기 메모리 | 재지 않음 | 의존성 추가 없음(`Cargo.lock` 그대로), 시작할 때 하는 일·첫 화면 그대로 |
| 10만 행 스크롤 | 재지 않음 | 결과 표를 그리는 길 그대로. 상태 줄 문구는 실행이 끝날 때만 바뀐다 |
| 한글 입력 | 재지 않음 | 입력란·에디터 그대로 |

## 4. 남은 일

**후속 제안**(이슈는 작업지시자가 정하면 등록한다)
- PostgreSQL에서 명령(COMMIT, BEGIN, CREATE 등)의 상태 줄이 "완료: 영향받은 행 0"이다. tokio-postgres가 태그의 마지막 단어가 숫자가 아니면 0으로 두기 때문이다. 관찰기가 태그 전체를 읽으면 고칠 수 있다(수행계획서 2절 범위 밖).

**알려진 한계**(수행계획서와 아키텍처 문서에 적음)
- `PREPARE TRANSACTION`이 롤백으로 끝나는 경우는 알리지 않는다. 2단계 커밋은 서버 기본값에서 꺼져 있다.
- 상태 줄 색은 바꾸지 않았다. 다른 문구와 같은 흐린 색이고 문구로만 알린다.
- 관찰기가 메시지 경계를 잃은 연결(지금까지 본 일 없음)에서는 알리지 않는다(놓치는 쪽으로 틀린다).
- MySQL 교착 뒤 상태 칸이 다음 응답까지 "트랜잭션 안"으로 남는 것(#35)은 그대로다.
