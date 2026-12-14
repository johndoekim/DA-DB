# Task #75 6단계 보고서: 측정, 문서, 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #75 |
| 브랜치 | `task/75-exec-driver-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_75.md](../plans/task_75.md) |
| 구현계획서 | [task_75_impl.md](../plans/task_75_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **측정**: 자식 세션에서 `main`(`7c2be2e`)과 번갈아 쟀다(3절).
- **문서**
  - `mydocs/tech/architecture.md`
    - Driver trait: `execute`의 취소 표시 계약, `Connection::close`, `ResultStream::fully_read`, 끝 인사(`close_quietly`, `CLOSE_WAIT`).
    - 세션 이벤트: `CancelNotice`, `Chunk`의 `fully_read`. 취소 문(`CancelGate`)의 22-2·22-14, 오래 열린 결과의 `fully_read`, 스트리밍 표.
    - 끊김: `ServerClosed`, `lost_reason`. 위험 문장: `Risk.at`, 확인 창 미리 보기(`risk_preview`), MySQL `TRUNCATE PARTITION`, `creates_program`.
    - PostgreSQL 절: 놓은 결과(`ReadyLog::abandon`, 빈 질의), 끊긴 까닭(`Farewell`), 읽기 전용 확인 중 끊김, 범위 밖 `timestamp`, money, 길이 0인 배열 차원, 글로 보이는 새 타입, `MAX_NESTING`.
    - MySQL 절: 읽기 전용 확인 중 끊김, 끝 인사 `COM_QUIT`, `KEEP_CAPACITY`, 취소 표시 확인, 취소 연결(DB 없음, `COM_QUIT`), `TIME`·`DATETIME` 넘침.
    - SQLite 절: 미리 읽기가 끝나면 `fully_read`.
  - `mydocs/tech/roadmap.md`: #75 완료 메모. #76·#77·#78의 드라이버가 따를 것(`execute`의 취소 표시, `close`, `fully_read`).
- **최종 검토**: 새 서브에이전트(읽기만)에게 `7c2be2e..HEAD`와 `architecture.md`를 맡겼다(3절).

## 2. 계획과 달라진 점

- 최종 검토 반영으로 코드를 고쳤다(3절 표의 1~5). 측정은 반영 전 코드로 했다. 반영한 것은 시작 경로와 결과 표 그리기를 건드리지 않고, 실행 경로에는 원자 값 읽기 하나(보내기 직전 표시 확인)를 더했다.
- PostgreSQL 통합 테스트 `cancel_while_discarding_does_not_run_next`를 다음 쓰기 둘(`INSERT`, 머리글 있는 `COPY (INSERT … RETURNING) TO STDOUT`)로 돌게 넓혔다. 검토 2를 고치자 `INSERT`만으로는 놓은 결과 기다리기(`take_abandoned`, `Drop`)를 빼도 잡히지 않았다. `INSERT`는 prepare 왕복 뒤 보내기 직전 확인에서도 막히기 때문이다. 머리글 있는 `COPY`는 prepare 없이 곧바로 보내 기다리기만이 막는다.

## 3. 테스트와 확인 결과

### 성능(자식 세션, `scratchpad/measure75.ps1`)

`main`은 `target/wt-main` 작업 트리(`7c2be2e`)에서 같은 도구 사슬로 빌드했다. 쿼리 취소는 묶음마다 5회 2묶음, 콜드 스타트는 묶음마다 20회(앞 1회 버림) 빈 설정 폴더 4묶음, 대기 메모리는 연결한 상태(`postgres@localhost:55432/postgres`, 컨테이너 `dadb-measure`)로 묶음마다 5회 2묶음이다. 앞서는 쪽을 묶음마다 바꿨고, 각자 자기 저장소의 측정 스크립트로 쟀다.

| 지표 | `main` | 브랜치 | 판정 |
|---|---|---|---|
| 실행 파일 크기(release) | 57,119,744 B | 57,171,456 B(+51,712 B, +0.09%). 새 의존성 없음 | 적음 |
| 쿼리 취소: 다음 프레임 최대(묶음 1~2) | 32, 32 ms | 32, 32 ms | 같다. 모든 회가 다음 프레임에 `취소됨` |
| 쿼리 취소: 서버 멈춤 중앙값(묶음 1~2) | 21, 29 ms | 18, 21 ms | 같은 범위. 1초 안 통과 |
| 쿼리 취소: 서버 멈춤 최대(묶음 1~2) | 24, 61 ms | 125, 27 ms | 1초 안. 125 ms는 한 회(20 ms 간격 확인과 `docker exec` 지연이 함께 잡힌다) |
| 쿼리 취소: 연결 유지 | 20회 모두 | 20회 모두 | 통과 |
| 콜드 스타트 중앙값(묶음 1~4) | 672.5, 364.5, 302.5, 332 ms | 553, 384.5, 300, 280.5 ms | 겹친다. 1초 미만 통과 |
| 같은 측정의 최댓값 | 848, 530, 564, 508 ms | 957, 673, 383, 314 ms | 1초 넘는 회 없음 |
| 대기 메모리 Private Bytes 중앙값(연결함, 묶음 1~2) | 100.8, 101.0 MB | 101.1, 101.0 MB | 같다. 150 MB 미만 통과 |

- 콜드 스타트 첫 묶음은 양쪽 다 느렸다(측정 컨테이너를 띄운 직후이고, 최종 검토 서브에이전트가 함께 돌았다). 2~4묶음은 300 ms 안팎으로 같다.
- 취소 경로: 실행 중인 `pg_sleep` 취소는 22-2(깨우기)·27-12(표시 확인)가 바꾼 순서를 지나지만 측정값은 `main`과 같다. 27-12의 PostgreSQL 빈 질의는 앞 결과를 끝까지 읽지 않고 놓았을 때만 보낸다.

### 최종 검토(새 서브에이전트, `git diff 7c2be2e..HEAD`와 작업 트리의 `architecture.md`, 읽기만)

깨끗하다고 본 곳: 취소 문의 깨우기(헛깨움은 `begin_with`가 다시 본다), 남은 표시가 뒤 문장을 취소하지 않음(두 드라이버 모두 보내기 전에 표시, `begin`이 나가 있는 취소를 기다린 뒤 `reset`), 앱에서 드라이버 `execute`에 닿는 모든 길이 `begin`·`begin_command`·`begin_shielded`를 거침(MySQL 카탈로그·DDL 도우미 포함), tokio-postgres가 놓은 결과의 응답을 넘기는 방식과 빈 질의(실패한 트랜잭션에서도 받는다), MySQL 버리기 뒤 확인·`close`·`KILL` 뒤 `COM_QUIT`, 값 해석의 패닉·넘침(`other.rs`, `beyond()`, `clock_micros`, `Array::new`, `write_dims`), `risk_preview`의 자르기, `creates_program`, `TRUNCATE PARTITION`, 빈 실행 막기, `fully_read`, 새 글에 비밀번호 없음, 테스트 밖 `unwrap` 없음.

| # | 지적 | 심각도 | 반영 |
|---|---|---|---|
| 1 | PostgreSQL 결과가 값 해석 실패(`Decode`)나 `Unexpected`로 끝나면 스트림이 `Finished`가 되어 `Drop`이 `abandon`을 부르지 않는다. 서버는 남은 행을 계속 보내므로 27-12의 경합이 그대로 남는다(예: 33겹 값. 검토는 SQL_ASCII DB의 UTF-8 아닌 값도 들었지만 그 값은 서버가 22021로 막는다). `PgCopyStream`도 같다 | 위험 | 고침. 결과를 읽다 난 에러가 서버 에러·취소·끊김이 아니면 놓은 결과로 적는다(`note_read_error`). 테스트 `cancel_after_decode_error_does_not_run_next` |
| 2 | PostgreSQL `execute`는 `before_send`에서 한 번만 표시를 보고, 그 뒤 `BEGIN`·prepare·money 소수 자리 왕복을 한다. 그 사이 닿은 취소는 쉬는 백엔드라 서버가 무시해 문장이 실행된다(지연이 큰 연결·SSH 터널). core 계약과 어긋난다 | 위험 | 고침. 문장(`query_raw`, `copy_out`)을 보내기 직전에 다시 본다(`refuse_if_requested`). 그 틈을 결정적으로 만들 방법이 없어 따로 테스트하지 않았다(위 2절의 `INSERT` 경우가 이 확인으로도 막힌다) |
| 3 | `money_scale`의 `SimpleQueryRow::get(0)`은 칸이 없는 행에서 패닉한다(호환 엔진·풀러) | 위험 | 고침. `try_get(0).ok().flatten()`. 칸이 없으면 지금처럼 `Unexpected` 에러다 |
| 4 | 실패한 취소 알림이 `취소 요청이 실패했다: 취소 요청을 보내지 못했습니다: …`로 되풀이된다. PostgreSQL 시간 초과는 `deadline has elapsed`(영어)다 | 사소 | 고침. `CancelReport::Failed`에 원인 글만 담는다(`취소 요청이 실패했다: 가짜 취소 실패`). PostgreSQL 시간 초과도 MySQL처럼 `취소 요청이 시간 안에 끝나지 않았다` |
| 5 | 셀 편집 저장은 자기 실행 번호를 쓰는데 결과 패널의 `started`는 쿼리 실행만 적어, 저장 취소의 느림·실패 알림이 보이지 않는다 | 사소 | 고침. `begin_save`도 `started`를 적는다. 테스트 `failed_save_cancel_is_noticed`(`저장을 취소하는 중… · 취소 요청이 실패했다: 가짜 취소 실패`, 다시 취소할 수 있다) |
| 6 | `architecture.md`: 읽기 전용 확인의 `ReadOnlyNotApplied` 조건이 좁게 적혔다(끊김이 아닌 에러도 해당). 다중 범위는 두 겹으로 센다. 끝 인사는 세션 작업이 패닉하면 부르지 않는다 | 문서 | 고침 |
| 7 | `cancel_connection_opens_without_database`(비공개 칸 `config.database`)와 `shown_types_decode_to_text`(`Decoder::Shown` 변형)가 내부를 본다 | 사소 | 두었다. Docker 없이 도는 단위 테스트이고, 동작은 통합 테스트(`cancel_after_database_dropped`, `types.rs`의 서버 `::text` 비교)가 본다 |
| 8 | MySQL 읽기 버퍼가 1 MiB보다 큰 패킷마다 줄었다 다시 는다 | 사소 | 두고 `architecture.md`에 적었다. 그런 행은 드물고, 다시 늘리는 비용은 그 패킷(1 MiB 넘음)을 받는 데 비해 작다 |

**변이 확인**(검토 반영분, `scratchpad/mut75_6.sh`·`mut75_6b.sh`). 모두 잡혔고 되돌린 파일은 원래와 같다.

| 되돌린 곳 | 잡은 테스트 |
|---|---|
| 검토 1 `note_read_error`의 `abandon` | `cancel_after_decode_error_does_not_run_next` |
| 27-12 `Drop`의 `abandon`(넓힌 테스트로 다시) | `cancel_while_discarding_does_not_run_next` |
| 27-12 `before_send`의 놓은 결과 기다리기(다시) | `cancel_while_discarding_does_not_run_next`, `cancel_after_decode_error_does_not_run_next` |
| 검토 5 `begin_save`의 `started` | `failed_save_cancel_is_noticed` |
| 검토 4 원인 글만 담기 | `failed_cancel_is_reported`, `slow_or_failed_cancel_is_reported`, `failed_cancel_is_noticed` |

검토 1의 첫 테스트(다음 문장이 `INSERT`뿐)는 `abandon`을 빼도 통과했다. 검토 2의 확인이 같은 경우를 막아서다. 그래서 다음 문장에 prepare 없는 `COPY`를 더했다(2절).

### 전체 확인

```text
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계, 최종 코드)
59 suites, 2265 passed, 0 failed, 23 ignored
  5단계 끝(고친 뒤 2263)보다 2개 늘었다(cancel_after_decode_error_does_not_run_next, failed_save_cancel_is_noticed).
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서와 PR.
