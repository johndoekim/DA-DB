# Task #63 2단계 보고서: 설정, 세션 명령, 열린 결과 닫기 규칙

| 항목 | 값 |
|---|---|
| 이슈 | #63 |
| 브랜치 | `task/63-manual-commit` |
| 마일스톤 | P2 |
| 수행계획서 | [task_63.md](../plans/task_63.md) |
| 구현계획서 | [task_63_impl.md](../plans/task_63_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 1.1 설정(config)

- 연결 목록 형식 6. 프로필마다 `commit = "auto" | "manual"`. 형식 5 이하 파일은 자동 커밋으로 읽는다(`upgrade_v5`).
- `ConnectionProfile::commit`, `ProfileInput::commit`. `config()`가 연결 설정의 `commit`에 넣는다.
- 측정용 연결 목록(`scripts/fixtures/measure_connections.toml`, `connections100_seed`)을 형식 6으로 바꿨다.

### 1.2 연결 대화상자

- "수동 커밋" 칸(`conn-form-manual-commit`)과 도움말. 새 연결은 꺼져 있다. 운영 표시를 켜면 같이 켜지고, 끌 수 있다.

### 1.3 열린 결과 닫기 규칙(수행계획서 4절)

- `run_guard::close_rule(dialect, access, sql, transaction, read_cancel_keeps_transaction) -> CloseHow`
  - 쓰기는 `Drain`(취소하지 않고 남은 행을 받아서 버린다).
  - 트랜잭션 밖의 읽기는 `Cancel`.
  - 트랜잭션 안(실패 포함)의 읽기는 드라이버가 읽기 취소에도 트랜잭션이 남는다고 하면(MySQL·SQLite) `Cancel`, 아니면(PostgreSQL) `Drain`.
- 세션은 연결할 때 드라이버 능력(`read_cancel_keeps_transaction`)을 받아 둔다(`CloseRule`). 규칙을 쓰는 곳은 다음과 같다.
  - 오래 열린 결과: `IdleClosed { run, how }`(54-2). 상태 줄이 닫은 방법을 알린다.
    - 취소: "5분 동안 더 받지 않아 결과를 취소하고 닫았다(…행만 보인다)"
    - 받아서 버림: "…결과를 닫았다. 쓰기나 트랜잭션을 잃지 않게 취소하지 않고 남은 행을 받아서 버린다(…)"
  - 닫기 명령(54-4).
  - 결과가 열려 있는 동안 온 다시 실행, 커밋 방식 바꾸기, 커밋·롤백.
- 받아서 버리는 동안 온 실행은 취소하지 않는다(22-1). 다 버린 뒤 보내고 `Queued`로 알린다. 화면은 그 탭 알림 줄에 "앞 결과의 남은 행을 받아서 버린 뒤 실행한다(취소하면 쓰기나 트랜잭션을 잃는다)"를 보인다.
- 앱의 결과 패널이 다시 실행할 때, 같은 연결의 다른 탭이 실행할 때, 탭을 닫을 때, 탭이 다른 연결로 옮길 때, 내보내기가 실패할 때, 결과를 다음처럼 끝낸다(`stop_active_run`, `close_open`).
  - 실행 중(첫 응답 대기, 취소 중, CSV로 이어 받는 중)이면 지금처럼 취소하고 닫는다.
  - 더 받을 행이 남은 결과면 닫기만 하고, 취소할지는 세션의 규칙이 정한다.
  - 다른 탭이 닫은 결과는 새 상태 `QueryState::Closed { received }`("결과를 닫았다(…행만 보인다)")로 보인다.
  - 탭이 다른 연결로 옮길 때의 알림은 "이전 연결(…)의 열린 결과를 닫았다"로 바꿨다(실행 중이면 지금처럼 "…실행을 취소했다").
  - 내보내기 실패 문구 끝의 "남은 행은 받아서 버린다"는 "결과를 닫았다"로 바꿨다. 트랜잭션 밖의 읽기는 이제 취소한다.
- 사용자가 누른 취소 버튼과 연결을 버리는 일(다시 연결, 끊기, 창 닫기)은 지금처럼 취소한다.

### 1.4 세션 명령

- `SessionHandle::set_commit_mode(run, mode)` 보내면 `CommitModeSet { run, mode, result }`가 온다.
- `SessionHandle::finish(run, Commit | Rollback)` 보내면 `Finished { run, kind, result }`가 온다.
  - 트랜잭션 밖이면 문장을 보내지 않고 `Ok(Done)`이다.
  - 다른 문장처럼 취소 순서 문(`CancelGate`)을 거친다.
- 화면 연결은 3단계에서 한다. 그때까지 쓰지 않는 항목에는 이유를 붙인 `#[cfg_attr(not(test), expect(dead_code, …))]`를 달았다.

### 1.5 중복 취소 없애기

- 규칙대로 취소하면 화면이 이미 취소한 실행에 세션이 취소를 또 보냈다. 내보내는 중 다시 실행하면 3번이었다.
- `CancelGate::cancel_once`는 이미 취소한 실행이면 보내지 않는다. 세션이 닫기 규칙으로 취소할 때 쓴다.
- 취소로 닫는 중에 새 명령이 와도 다시 보내지 않는다. 결과가 열려 있으면 문장이 이미 시작됐으므로 처음 취소가 서버에 닿는다.

### 1.6 가짜 드라이버

- 드라이버 능력 `FakeState::read_cancel_keeps_transaction`.
- 35-5: 결과를 받다가 실패하거나 취소되면, 트랜잭션 안일 때 PostgreSQL 서버처럼 실패한 트랜잭션이 된다(`next_chunk`).

### 1.7 테스트

- config
  - `round_trip_keeps_commit_mode`
  - `version_5_file_is_auto_commit`
  - 형식 번호 기대값(6, 더 새 형식 7)
- run_guard: 닫기 규칙 표. 드라이버 능력에 따라 트랜잭션 안의 읽기를 취소한다(`read_inside_transaction_is_cancelled_when_driver_keeps_it`).
- 세션
  - 받아서 버리는 쓰기를 새 실행이 취소하지 않는다(`write_being_drained_is_not_cancelled_by_next_execute`).
  - 트랜잭션 안의 읽기를 닫는 방법이 드라이버 능력을 따른다.
  - 커밋·롤백 이벤트. 트랜잭션 밖의 롤백은 보내지 않는다.
  - 커밋 앞의 열린 결과를 취소하지 않는다.
  - 커밋 방식 바꾸기.
  - 오래 열린 결과 취소는 한 번만 보낸다.
- 취소 순서 문: `cancel_once_skips_cancelled_run`
- query_state
  - 닫은 방법별 문구(54-2)
  - 열린 결과를 옮길 때의 알림(`open_result_is_closed_not_cancelled`)
  - 내보내기 실패 문구
- 화면(`main_view/tests/commit.rs`, 새 파일)
  - 수동 커밋으로 저장한 연결은 첫 문장 앞에서 트랜잭션을 연다. 자동은 열지 않는다.
  - 트랜잭션 안의 다시 실행은 열린 결과를 받아서 버리고 까닭을 알린다(취소 0).
  - 트랜잭션 밖이면 취소한다.
  - 트랜잭션 안의 열린 결과가 있는 탭을 닫아도 트랜잭션이 남는다.
- 화면(`main_view.rs`)
  - 운영 표시가 수동 커밋을 켜고 저장한다(`production_turns_on_read_only_in_dialog`에 추가).
  - 내보내기 실패의 닫기 규칙: `write_failure_cancels_read_outside_transaction`, `write_failure_keeps_transaction`.
  - 다른 탭이 닫은 결과는 `Closed`이고 취소 1번이다(`run_closes_result_left_open_in_another_tab`).

## 2. 계획과 달라진 점

- **지금 커밋 방식을 드는 곳.** 구현계획서는 "`Session`이 지금 커밋 방식을 든다"였다. 화면이 연결마다 들도록 바꾼다(`LiveConnection`, 3단계).
  - 처음 값은 연결 설정의 `commit`이다. `CommitModeSet`이 성공하면 바꾼다.
  - 세션은 이벤트만 보내면 되고, 화면은 이미 연결마다 상태를 든다.
- **결과 패널 규칙의 범위.** 다시 실행과 다른 탭 실행 말고도 탭 닫기, 다른 연결로 옮기기, 내보내기 실패가 규칙을 따른다(수행계획서 4절의 쓰이는 곳과 같다).
  - 탭을 옮길 때의 알림 문구와 내보내기 실패 문구를 닫은 방법에 맞게 고쳤다.
- **중복 취소 없애기(1.5).** 계획에 없었다. 규칙을 세션으로 옮기며 생긴 중복을 없앴다.

## 3. 테스트와 확인 결과

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test -p dadb-app`: 619 통과, 제외 5
- `cargo test -p dadb-config`: 97 통과
- `cargo test --workspace`(Docker 켬): 통과 1297, 실패 0. 내보내기 실패 문구와 그 테스트 둘을 더하기 전에 돌렸다. 그 뒤 바뀐 곳은 앱 크레이트뿐이라 `-p dadb-app`을 다시 돌렸다(위 619).
- 처음 돌린 전체 테스트에서 MySQL 취소 테스트 8개가 컨테이너를 띄우다 실패했다(`tests/common/mod.rs:104`). `--test cancel`만 다시 돌리면 10개 모두 통과했고, 전체 테스트도 다시 돌리니 통과했다. 컨테이너를 한꺼번에 많이 띄워 생긴 일로 본다.
- 확인 중에 PC의 메모리 커밋이 한도에 닿아(다른 프로젝트의 개발 서버) 빌드가 `os error 1455`로 멈췄다. 메모리가 풀린 뒤 `-j 1`로 빌드해 돌렸다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계는 다음을 한다.
  - 커밋 방식 단추와 커밋·롤백 버튼, 단축키를 단다. 세션 명령을 화면에 연결하면 `dead_code` 예외를 지운다.
  - `LiveConnection`에 커밋 방식을 둔다.
  - `Finished`와 `CommitModeSet`을 알린다. 롤백 앞에서는 화면이 열린 결과를 먼저 취소한다.
  - 28-1 알림을 띄운다.
  - 잃는 작업에 받아서 버리는 중인 쓰기를 넣는다(22-1).
- 4단계: 취소 경로가 바뀌었으므로 `check_cancel.ps1`을 자식 세션에서 돌린다. 트랜잭션 밖 읽기의 다시 실행은 지금처럼 취소한다.
