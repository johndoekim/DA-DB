# Task #29 2단계 보고서: core의 길과 드라이버

| 항목 | 값 |
|---|---|
| 이슈 | #29 |
| 브랜치 | `task/29-ssh-tunnel` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_29.md](../plans/task_29.md) |
| 구현계획서 | [task_29_impl.md](../plans/task_29_impl.md) |
| 작성일 | 2026-12-03 |
| 승인 | 작업지시자 지시 "승인 후 추천대로 쭉 진행"(2026-12-03)에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

- **core**: `NetworkTarget`에 `route: Route`(`Direct`, `Tunnel(Arc<dyn Tunnel>)`)를 더했다. `ConnectError::Ssh(SshFailure)`를 더했다. 설정을 만드는 곳(app, config, 드라이버 시험)은 모두 `Route::Direct`다.
- **`dadb-driver-net`의 `dial.rs`**: `dial(target)`이 길에 따라 TCP나 터널로 연결하고 `NetStream`과 `CancelRoute`를 준다. `CancelRoute::open`이 같은 길로 취소 연결을 연다. 바로 갈 때는 지금처럼 본 연결이 붙은 주소로 간다. `connect_tcp`와 `open_tcp`는 크레이트 안으로 옮겼다.
- **PostgreSQL**: 본 연결과 `CancelRequest`가 `dial`과 `CancelRoute`를 쓴다. 호스트가 `/`로 시작해도 터널을 쓰는 연결은 이 PC의 Unix 소켓으로 가지 않는다.
- **MySQL**: 본 연결과 `KILL QUERY`가 같은 길을 쓴다. `establish`가 연결과 `CancelRoute`를 함께 준다.
- **통합 시험**: 실제 OpenSSH 컨테이너 뒤의 PostgreSQL(10개와 측정용 1개)과 MySQL(3개).

## 2. 계획과 달라진 점

- 측정은 `--ignored` 시험 하나(`hundred_thousand_rows_time`)로 했다. 취소 시간은 일반 시험이 기준(1초)을 확인하며 함께 찍는다.
- app은 `ConnectError::Ssh`의 문구를 임시로 에러의 표시 문구로 보인다. 갈래별 안내는 4단계에서 쓴다.

## 3. 테스트와 확인 결과

구현 전 `cargo test -p dadb-driver-net`: `unresolved imports dial::CancelRoute, dial::NetStream, dial::dial`로 컴파일 실패.

**터널 시험에서 잰 시간**(로컬 컨테이너, debug 빌드)

| 항목 | PostgreSQL | MySQL |
|---|---|---|
| 200만 행(약 2 GB)·10만 행(약 900 MB) 결과를 열어 둔 채 트리 조회 | 7.5 ms | 19.6 ms |
| 같은 상태에서 취소 요청이 끝나기까지 | 52.2 ms | 94.4 ms |
| `pg_sleep` 중 취소 → 서버가 멈춤(5번) | 5.8~8.8 ms | – |
| 다시 실행할 때 취소 요청 대기(20번) | 중앙값 8.2 ms, 최대 14.5 ms | – |

**10만 행(release, 열 4개)**

| 길 | 연결 | 받기 |
|---|---|---|
| 바로 | 2,079 ms, 2,046 ms | 113.3 ms, 112.4 ms |
| 터널 | 6.5 ms, 5.5 ms | 144.3 ms, 117.2 ms |

바로 연결할 때의 2초는 `localhost`의 `::1`에 먼저 붙다 실패하는 Windows의 알려진 시간이다(`tcp.rs` 설명). 터널의 연결 시간에는 SSH 로그인이 들어 있지 않다.

```
cargo fmt --all -- --check        # 종료 코드 0
cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile

cargo test --workspace --no-fail-fast   # 종료 코드 0, Docker 통합 테스트 포함(바로 연결하는 기존 시험 전부)
45 실행 파일 975 passed 0 failed 17 ignored
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- SSH 설정이 있는 프로필의 연결 설정을 만들 때, 터널을 열기 전에는 드라이버가 연결을 거절하는 길을 3단계에서 더한다(`Route::Unopened`). app이 터널을 여는 일을 빠뜨려도 바로 연결하지 않게 하려는 것이다.
