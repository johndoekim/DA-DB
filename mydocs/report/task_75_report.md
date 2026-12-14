# Task #75 최종 보고서: 실행·드라이버 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #75 |
| 브랜치 | `task/75-exec-driver-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_75.md](../plans/task_75.md) |
| 구현계획서 | [task_75_impl.md](../plans/task_75_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12, "여기부터 시작해서 올라와있는 모든 이슈를 다 처리할떄까지 계속 머지를 해가면서 쭉 진행해줘")로 G4(최종 보고서, push, PR 생성)까지 진행. G5(머지)도 같은 지시로 CI 통과 뒤 진행 |

## 1. 결과 요약

P1에서 남긴 실행·드라이버 쪽 일 21개를 고쳤다. 단계 보고서: [1](../working/task_75_stage1.md), [2](../working/task_75_stage2.md), [3](../working/task_75_stage3.md), [4](../working/task_75_stage4.md), [5](../working/task_75_stage5.md), [6](../working/task_75_stage6.md). 설계는 [아키텍처](../tech/architecture.md)의 "Driver trait", "app과 드라이버 연결", 드라이버 절에 있다.

- **PostgreSQL 값**(1단계)
  - 범위 밖 `timestamp`(294247년 뒤)는 결과 전체의 에러 대신 서버와 같은 글(`Value::Other`)로 보인다. `timestamptz`는 UTC와 `+00`으로 보인다.
  - 길이 0인 배열 차원은 빈 배열이다. 차원 곱이 넘치지 않는다.
  - 배열·범위·복합·`record`의 중첩은 32겹(`MAX_NESTING`)까지 읽고, 넘으면 그 결과만 `Decode` 에러다.
  - money 소수 자리를 단순 질의로 물어 왕복이 한 번이다.
  - `macaddr`·`macaddr8`, `bit`·`varbit`, `pg_lsn`, 기하 타입 7개, `tsvector`를 서버 출력과 같은 글로 보인다.
- **MySQL 드라이버**(2단계)
  - 연결을 버리기 전에 끝 인사(`COM_QUIT`)를 보낸다. core에 `Connection::close`를 더했고, 앱의 세션·트리 세션·연결 시험이 1초(`CLOSE_WAIT`)까지 부른다.
  - 취소 연결은 DB 없이 연다. 프로필의 DB를 지웠거나 권한을 잃어도 취소가 된다.
  - 큰 패킷을 받은 뒤 읽기 버퍼를 1 MiB로 줄인다.
  - `TIME`·`DATETIME`이 `i64` 마이크로초를 넘으면 서버 글로 둔다.
  - TLS 시험을 MariaDB에서도, 늦은 `KILL` 시험을 이전 LTS에서도 돈다.
- **문장 판별과 확인 창**(3단계)
  - MySQL `ALTER TABLE … TRUNCATE PARTITION`을 실행 전에 묻는다.
  - MySQL 문장 나누기는 `CREATE`·`ALTER` 뒤 객체 종류가 저장 프로그램일 때만 본문 모드를 켠다. `begin`·`end`·`event` 같은 이름이 문장을 합치지 않는다.
  - 확인 창은 위험한 키워드가 있는 줄을 보인다(core `Risk.at`).
- **연결 끊김과 읽기 전용**(4단계)
  - 서버가 끊으며 보낸 까닭을 화면에 보인다(`연결이 끊겼습니다(서버: terminating connection due to administrator command)`). PostgreSQL은 쉬는 동안 끊긴 연결의 까닭도 얻는다.
  - 읽기 전용 확인 중 연결이 끊기면 연결 풀러 안내가 아니라 연결 실패다.
  - `drivers/net`의 "tokio-postgres와 같다"는 주석을 실제 동작으로 고쳤다.
- **실행과 취소**(5단계, 6단계 최종 검토 반영)
  - 취소 문(`CancelGate`)의 `cancel`·`close`가 기다리는 `begin`을 깨운다. 5초를 채우지 않는다.
  - core 계약: 취소 표시가 있으면 `execute`는 새 문장을 보내지 않고 `Cancelled`다. 앞 결과를 버리는 동안 누른 취소가 앞 문장에만 닿고 다음 문장(`INSERT` 등)이 실행되던 것을 막았다.
    - MySQL은 앞 결과를 버린 뒤 본다.
    - PostgreSQL은 끝까지 읽지 않고 놓은 결과(값 해석 실패로 끝난 결과 포함)가 끝나기를 빈 질의로 기다린 뒤, 그리고 문장 앞의 왕복 뒤 보내기 직전에 다시 본다.
  - 느리거나(3초 넘음) 실패한 취소 요청을 결과 패널의 알림 줄에 더한다(`취소 요청이 4.2초 걸렸다`, `취소 요청이 실패했다: …`). 셀 편집 저장의 취소도 같다.
  - 드라이버가 남은 행을 모두 받아 둔 결과(`ResultStream::fully_read`, SQLite 미리 읽기)는 5분 쉬어도 닫지 않고 상태 줄에 `(더 있음)`만 보인다.
  - 보낼 문장이 없는 실행은 시작하지 않는다. 한글 뒤 둘째 문장 에러 위치 화면 테스트와 가짜 드라이버의 쉬는 연결 취소를 고쳤다.

## 2. 계획 대비 변경 사항

- **1단계**
  - 21-4의 배열 시험은 `record[]`가 tokio-postgres에서 의사 타입이라 `record` 안의 `int4[]`로 대신했다.
  - `undecodable_value_names_the_column`은 범위 밖 `timestamp`가 이제 성공이라 33겹 `ROW`로 해석 실패를 만든다.
- **2단계**
  - 27-17 시각 넘침은 `OutOfRange` 에러 대신 서버 글(`Value::Other`)로 두었다. 하루를 넘는 `TIME`과 같은 길이다.
  - 27-11은 `lib.rs` 대신 `MySqlCancelHandle::new` 한 곳에서 DB를 비운다.
  - MySQL 컨테이너가 많아 준비 한도를 넘자 서버마다 컨테이너 하나에서 경우를 차례로 보게 묶고(11개 → 9개), 준비 한도를 180초로 늘렸다.
- **3단계**: `ALGORITHM`·`SQL SECURITY`는 뷰에만 붙어 건너뛰지 않는다. 확인 창 코드는 고치지 않았다(미리 보기 글만 바뀜). `statement_preview`는 두고 `risk_preview`를 더했다.
- **4단계**: `ConnectError`에 새 변형을 두지 않았다(`Unreachable`·`Rejected`로 충분). 21-10은 PostgreSQL만 고쳤다(MySQL·MariaDB는 끊기 전 에러 패킷을 이미 서버 에러 글로 보인다). 쉬는 동안 끊긴 PostgreSQL 연결의 까닭은 계획에 없던 길(연결 작업의 결과를 `Farewell`에 남김)로 얻었다.
- **5단계**
  - 느린 취소의 세션 시험은 빼고 취소 문 단위 시험이 본다(취소 문은 실제 시간으로 잰다).
  - PostgreSQL은 계획의 "앞 결과를 먼저 끝까지 닫는다" 대신 놓은 결과를 적고 빈 질의로 끝을 기다린다. 놓은 스트림을 연결에 남기면 tokio-postgres의 한 칸 응답 채널 때문에 연결 작업이 멈춘다.
  - `ResultPanel::add_run_notice`는 알림을 바꾸지 않고 더한다.
  - PostgreSQL 통합 테스트 8개가 취소 뒤 다음 문장 전에 `reset`을 부르게 고쳤다(세션이 문장마다 하는 일). 앱의 모든 실행 길은 이미 그렇게 한다.
- **6단계**
  - 최종 검토 지적 8개 가운데 5개를 고치고(테스트 2개 더함), 1개는 문서를 고치고, 2개는 까닭을 적고 두었다([6단계 보고서](../working/task_75_stage6.md) 3절 표).
  - 놓은 결과 기다리기를 보는 PostgreSQL 테스트를 prepare 없이 보내는 `COPY` 쓰기로도 돌게 넓혔다. 보내기 직전 확인이 `INSERT` 경우를 함께 막아, `INSERT`만으로는 기다리기를 빼도 잡히지 않았다.

## 3. 테스트와 성능 측정값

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

- 변이 확인: 단계마다 바꾼 코드를 하나씩 되돌려 테스트가 잡는지 봤다. 5단계 17곳과 손으로 본 2곳, 6단계 검토 반영 5곳(넓힌 테스트로 다시 본 2곳 포함)이 모두 잡혔다. 앞 단계의 결과는 각 단계 보고서 3절에 있다.
- 드라이버 통합 테스트(Docker): PostgreSQL 18, MySQL 9.7·8.4, MariaDB 12.3·11.8, SQLite.

**성능**(자식 세션, `main`(`7c2be2e`)과 번갈아, [6단계 보고서](../working/task_75_stage6.md) 3절)

| 지표 | 목표 | main | 브랜치 | 판정 |
|---|---|---|---|---|
| 실행 파일 크기 | (기록) | 57,119,744 B | 57,171,456 B(+51,712 B, +0.09%, 새 의존성 없음) | - |
| 쿼리 취소(다음 프레임 최대, 2묶음 × 5회) | 누르는 즉시 UI에 반영 | 32, 32 ms | 32, 32 ms | 통과. 모든 회가 다음 프레임에 `취소됨`, 서버는 1초 안에 멈추고 연결 유지 |
| 쿼리 취소(서버 멈춤 중앙값) | 1초 안 | 21, 29 ms | 18, 21 ms | 통과 |
| 콜드 스타트 묶음 중앙값(빈 설정 폴더, 4묶음 × 20회) | 1초 미만 | 302.5~672.5 ms | 280.5~553 ms | 통과(첫 묶음은 양쪽 다 느렸고 2~4묶음은 300 ms 안팎) |
| 대기 메모리 Private Bytes 중앙값(연결한 상태, 2묶음) | 150MB 미만 | 100.8, 101.0 MB | 101.1, 101.0 MB | 통과 |

- 측정은 최종 검토 반영 전 코드로 했다. 반영한 것은 시작 경로와 결과 표 그리기를 건드리지 않고, 실행 경로에는 보내기 직전의 원자 값 읽기 하나를 더했다.
- 10만 행 스크롤은 재지 않았다. 결과 표 그리기를 바꾸지 않았다(상태 줄 글 하나와 `Streaming` 상태의 칸 하나).

## 4. 남은 일

- **#76·#77·#78의 드라이버**: `execute`에서 취소 표시를 본다(`CancelHandle::reset` 계약). 끝 인사가 있는 프로토콜이면 `Connection::close`를, 남은 행을 미리 다 받으면 `ResultStream::fully_read`를 구현한다(로드맵 메모).
- **PostgreSQL 보내기 직전 확인의 테스트**: prepare와 실행 사이에 닿은 취소를 결정적으로 만들 방법이 없어 따로 테스트하지 않았다. 지연을 넣는 프록시가 생기면 더한다.
- 후속 이슈는 등록하지 않았다. 위 항목은 해당 드라이버 작업(#76~#78)에서 함께 본다.
