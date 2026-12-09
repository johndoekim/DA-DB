# Task #64 2단계 보고서: 기록 파일과 설정

| 항목 | 값 |
|---|---|
| 이슈 | #64 |
| 브랜치 | `task/64-run-history` |
| 마일스톤 | P2 |
| 수행계획서 | [task_64.md](../plans/task_64.md) |
| 구현계획서 | [task_64_impl.md](../plans/task_64_impl.md) |
| 작성일 | 2026-12-09 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

`dadb-config`에 실행 기록 파일과 기록 설정을 더했다(`history.rs`).

- **기록 파일** `history/history.jsonl`: 문장마다 JSON 한 줄을 덧붙인다.
  - 칸: `v`(형식 1), `at`(유닉스 밀리초), `connection`, `id`(저장된 연결, 10진 문자열), `sql`, `truncated`, `result`(`command`·`rows`·`failed`·`cancelled`), `rows`, `more`, `error`, `ms`
  - 기본값인 칸(`truncated` 거짓, 없는 값)은 쓰지 않는다.
  - 타입: `HistoryEntry`, `HistoryResult { Command { rows }, Rows { rows, more }, Failed { message }, Cancelled { rows } }`
- **읽기**: `read_history(dir)`는 파일 순서(오래된 것부터)로 읽는다. 파일이 없으면 비었다. 다음 줄은 그 줄만 건너뛴다(3.1).
  - 깨진 줄, UTF-8이 아닌 줄
  - 이 빌드보다 높은 `v`, 모르는 칸
  - 결과 종류와 칸이 맞지 않는 줄
- **덧붙이기**: `HistoryLog::append(entries)`
  - 처음 덧붙일 때 줄 수를 한 번 세고 그 뒤로는 더한다.
  - 줄들은 한 번에 써서 다른 앱의 줄과 줄 가운데에서 섞이지 않게 한다.
  - 1만 개나 10 MiB를 넘으면 최근 8천 개로 줄여 다시 쓴다(임시 파일에 쓰고 이름 바꾸기). 큰 글이 많아 개수로 줄여도 크기를 넘으면, 8 MiB 아래가 될 때까지 오래된 것을 더 뺀다.
- **지우기**: `HistoryLog::clear()`
- **자르기**: `HistoryEntry::clip_sql`(64 KiB, 글자 경계)과 `clip_error`(500자)
- **기록 설정** `history/settings.toml`(`version = 1`, `enabled`): `read_history_settings`, `write_history_settings`
  - 없으면 켜짐이다.
  - 더 높은 버전이나 읽지 못한 파일은 켜짐으로 보고, 고쳐 쓰지 않는다(`writable` 거짓).
- **의존성**: `serde_json`을 워크스페이스 의존성에 적고 `dadb-config`가 쓴다. GPUI가 이미 실행 파일에 넣고 있어 새 패키지는 없다(Cargo.lock은 `dadb-config`의 의존성 줄만 바뀐다).

## 2. 계획과 달라진 점

- 덧붙이기를 함수(`append_history`) 대신 줄 수를 기억하는 `HistoryLog`로 했다. 덧붙일 때마다 파일을 세지 않으려는 것이다. 앱의 `dadb-io` 스레드가 하나 든다(3단계).
- 실패 문구 자르기(500자)를 여기 뒀다.

## 3. 테스트와 확인 결과

- `history::tests` 9개
  - 덧붙이고 읽기: 순서, 모든 결과 종류, 칸
  - 파일 없음
  - 건너뛰는 줄: 깨진 줄, 높은 버전, 모르는 칸, 맞지 않는 칸
  - 줄이기: 개수, 크기
  - 자르기
  - 지우기
  - 설정: 기본값, 왕복, 높은 버전과 깨진 파일
- `cargo test -p dadb-config`: 107 통과
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace --no-fail-fast`(Docker 켬): 통과 1348, 실패 0, 제외 18

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계: 앱이 `HistoryLog`를 `dadb-io` 스레드에 두고 덧붙인다. 켜짐 여부는 첫 덧붙이기 때 `read_history_settings`로 정한다.
