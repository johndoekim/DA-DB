# Task #26 1단계 보고서: CI와 Linux 빌드

| 항목 | 값 |
|---|---|
| 이슈 | #26 |
| 브랜치 | `task/26-ci` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_26.md](../plans/task_26.md) |
| 구현계획서 | [task_26_impl.md](../plans/task_26_impl.md) |
| 작성일 | 2026-12-01 |
| 승인 | G3 생략: 작업지시자 지시 "승인 후 쭉 진행"(2026-12-01, 작업 절차 1절 예외)에 따라 멈추지 않고 진행 |

## 1. 한 일

- **CI 워크플로**(`.github/workflows/ci.yml`): 구현계획서의 값을 그대로 썼다.
  - 러너: `ubuntu-24.04`
  - 도는 때: 모든 브랜치의 push와 `workflow_dispatch`. 같은 ref에서 앞선 실행은 취소한다.
  - 권한: `contents: read`
  - 환경변수: `CARGO_PROFILE_DEV_DEBUG=line-tables-only`, `CARGO_INCREMENTAL=0`
  - 단계: `actions/checkout@v7`, 시스템 패키지 설치, Rust stable 설치, `Swatinem/rust-cache@v2`, 그리고 fmt·clippy·test(`--locked`)
- **시스템 패키지**: `pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libfontconfig-dev libfreetype-dev`
  - 구현계획서에서 처음 넣어 볼 목록이 그대로 통과했다.
  - 최소 목록인지는 확인하지 못했다. 컨테이너 이미지(`rust:1`, Debian 13)에는 개발 패키지가 이미 많이 깔려 있어, 하나씩 빼 보는 시험이 GitHub 러너와 같은 결과를 주지 않는다. GitHub 러너에서 통과하는 것으로 확인했다(3절).
- **Rust 1.100에서 새로 나오는 경고를 고쳤다.** 컨테이너와 CI는 그때의 최신 stable(1.100.1)을 쓴다. 이 PC의 stable은 1.96이라 아래 경고가 보이지 않았다. Linux와는 상관없다.

  | 경고 | 곳 | 고친 방법 |
  |---|---|---|
  | `unreachable_code`(rustc) | 드라이버 `lib.rs`(연결), `cancel.rs`(취소) | TLS 연결기 만들기(`make_tls_connect`)의 에러 타입이 `Infallible`이다. `let Ok(tls) = …;`로 받는다. 라이브러리가 실제 에러 타입으로 바꾸면 컴파일 오류로 알 수 있다 |
  | `clippy::chunks_exact_to_as_chunks` | 드라이버 `decode.rs`(numeric 자리 검증) | `as_chunks::<2>()`(1.88부터 stable) |
  | `clippy::map_unwrap_or` | app `connection_panel.rs`(트리 상태 줄), `result_panel.rs`(셀 글자) | `map_or_else(String::new, …)`. clippy가 제안한 `map_or_default`는 1.96에서 불안정 기능이라 이 PC에서 컴파일되지 않는다 |
  | `clippy::assert_is_empty` | 테스트 36곳(core 5, 드라이버 1, app 30) | `assert_eq!(x, [] as [T; 0])` 또는 `assert_ne!`. 실패하면 값이 보인다 |

  - 36곳 가운데 35곳은 Linux clippy에서 나왔다. 측정용 빌드(`frame-probe`)에서만 컴파일되는 `scroll_probe.rs`의 1곳은 이 PC에서 1.100.1로 돌려 찾았다. CI는 측정용 빌드를 보지 않는다.
  - 테스트 수정은 `cargo +1.100.1 clippy --fix`가 낸 것을 썼다. 자동 수정이 테스트 모듈에서 보이지 않는 경로(`sql_check::Risk`, `catalog_tree::Parent`)를 써서 컴파일되지 않은 두 곳만 손으로 고쳤다. 가져온 이름이 있는 곳은 짧은 이름(`String`, `CompletionItem`, `ConnectionProfile`)으로 줄였다.
- **이 PC에 Rust 1.100.1을 더 설치했다**(`rustup toolchain install 1.100.1 --profile minimal`).
  - 기본 툴체인은 바꾸지 않았다. 다른 프로젝트에도 영향을 주기 때문이다.
  - 설치하면서 rustup이 스스로 1.29.0에서 1.29.3으로 업데이트됐다.
  - 빌드 결과는 `target/rust-1.100`에 따로 두었다.

## 2. 계획과 달라진 점

- **Linux 때문에 고친 코드는 없다.** 컨테이너에서 실패한 테스트 4건은 모두 컨테이너 환경 때문이었다.

  | 테스트 | 원인 | 확인 |
  |---|---|---|
  | `csv_export::tests::check_target_refuses_files_that_could_not_be_replaced`, `main_view::tests::export_to_unwritable_file_keeps_result_open` | 컨테이너가 root로 돈다. root는 읽기 전용 권한을 무시하고 파일을 연다 | 컨테이너에 일반 사용자 `tester`를 만들어 두 테스트를 돌리면 통과한다. GitHub 러너는 일반 사용자 `runner`로 돈다 |
  | 드라이버 `tls::verify_full_with_ca_file_connects`, `tls::verify_full_accepts_ip_address_in_certificate` | 컨테이너 안의 testcontainers가 DB 주소를 `172.17.0.1`로 잡는다. 인증서 이름(`localhost`, `127.0.0.1`)과 맞지 않거나 `127.0.0.1`이 컨테이너 자신을 가리킨다 | GitHub 러너는 DB 컨테이너를 같은 호스트에서 띄운다. 3절의 CI 결과로 확인했다 |

- **CI에서 앱 테스트가 실패해 원인을 찾아 고쳤다(테스트 코드만).**
  - CI 첫 실행과 다시 돌린 실행에서 모두 `main_view::tests::completion_offers_columns_after_connect`가 5초 기다림을 넘겼다. Linux 컨테이너에서 앱 테스트 전체를 반복하자 같은 종류의 실패가 넷 나왔다.

    | 테스트 | 고치기 전 반복 결과 |
    |---|---|
    | `reconnect_switches_catalog` | 8회 중 4회, 다시 8회 중 3회 |
    | `completion_offers_columns_after_connect` | 8회 중 1회, 다시 8회 중 1회, CPU 부하 4회 중 1회 |
    | `session::tests::open_connects_editor_and_catalog` | 8회 중 1회 |
    | `cancel_can_be_pressed_again` | CPU 부하 6회 중 2회, 다시 부하 6회 중 0회와 10회 중 1회 |

  - 그 테스트 하나만 30회 돌리면 실패하지 않았다. 앱 테스트 390개를 함께 돌려 바쁠 때만 나온다. 이 PC에서는 보지 못했다.
  - 원인은 임시 출력(커밋하지 않음)으로 확인했다. 넷 모두 테스트가 보장되지 않는 순서나 시간에 기댔다.
    - **자동완성 둘**: 글자를 치면 GPUI Kit은 공급자의 처음 후보를 따로 띄운 작업에서 메뉴에 넣는다. 그 작업은 끝날 때 메뉴를 무조건 덮어쓴다(`gpui-base` `completions.rs` 391~416줄). 반면 이름이 온 뒤 다시 채우는 `present_completion_items`는 그 작업을 취소하지 않는다. 기록을 보면 다시 채우기가 19~55ms에 먼저 돌았고(`open=false`), 늦게 돈 GPUI Kit 작업이 처음 후보(키워드만, 또는 0개)로 덮어썼다. 가짜 드라이버는 바로 답하고 GPUI 테스트 실행기는 실행할 작업의 순서를 섞기 때문에 순서가 뒤집힌다. 실제 앱은 메인 스레드가 들어온 순서대로 처리하고, GPUI Kit 작업은 키를 누를 때 줄을 서며 DB 응답은 나중에 와서 이 순서가 지켜진다.
    - **취소 두 번**: 두 클릭 사이의 `render_frame`이 부하에서 542ms 걸렸다. 테스트는 첫 취소가 닿는 300ms 안에 두 번째를 누른다고 가정했는데, 첫 취소가 닿아 실행이 끝난 뒤라 두 번째 취소가 나가지 않았다.
    - **세션 열기**: `open`은 트리 연결을 맺기 시작한 뒤 돌아오는데, 테스트는 돌아오자마자 연결 수가 2이기를 바랐다.
  - 고친 방법(시간 한도는 늘리지 않았다)
    - 가짜 드라이버에 붙잡기 둘을 더했다. `hold_catalog_calls`와 `release_catalog_calls`(메타데이터 조회), `hold_cancels`와 `release_cancels`(취소 요청)다. 붙잡은 동안에도 부른 것은 남기고 센다.
    - 자동완성 테스트 둘은 `type_keys_then_names`로 친다. 조회를 붙잡은 채 키를 치고, 키 처리가 끝난 뒤 푼다. 실제 앱의 순서를 고정한 것이다.
    - 취소 테스트는 취소를 붙잡은 채 두 번 누르고, 두 번 간 것을 본 뒤 푼다.
    - 세션 테스트는 트리 연결이 열린 뒤에 연결 수를 센다.
    - 붙잡기 자체를 시험하는 `fake_driver::tests::held_catalog_call_answers_after_release`를 더했다.
  - GPUI Kit 쪽 근본 원인(`present_completion_items`가 앞선 요청을 취소하지 않음)은 업스트림에 제안할 일로 최종 보고서에 남긴다.
  - `closing_during_read_cancels_and_closes`도 300ms 취소 지연에 기댄다(창을 닫는 동안의 문구를 읽는다). 이번 반복에서는 실패하지 않아 고치지 않았다. CI에서 나오면 같은 방식으로 고친다.
- **CI 설정 추가**: 테스트가 실패해도 빌드 캐시를 남기게 했다(`cache-on-failure: true`). 첫 실행이 실패하자 캐시가 저장되지 않아 다시 돌린 실행도 처음부터 빌드했다.
- **Rust 1.100 경고를 고치는 일이 생겼다.** 수행계획서 4절의 "Rust stable이 오르면 새 clippy 경고로 CI가 깨질 수 있다"가 처음부터 일어났다. 계획은 "이 PC도 stable을 쓰므로 같은 일이 로컬에서도 생긴다"고 봤지만, 이 PC의 stable은 1.96에 머물러 있었다.
  - 고친 코드는 1.96과 1.100.1 모두에서 컴파일되고 경고가 없다.
  - 이 PC의 stable을 올리는 일(`rustup update stable`)은 작업지시자에게 권한다(5절).
- **결과 표 셀 글자 코드(`result_panel.rs`의 `render_td`)가 한 줄 바뀌었다.** 같은 동작을 다르게 쓴 것이라(`Option`이 `None`이면 빈 `String`) 비용이 같다. 그래서 10만 행 스크롤은 재지 않는다([측정 규칙](../manual/perf_measurement.md) 1절의 "결과 표를 그리는 경로가 바뀜"에 형식상 걸리므로 이유를 적는다).
- **1단계 보고서를 따로 커밋한다**: 구현계획서 공통 제약대로다.

## 3. 테스트와 확인 결과

**Linux 컨테이너**(`rust:1`, Debian 13, rustc 1.100.1, 저장소는 읽기 전용으로 붙임)

```
$ docker exec dadb-linux-ci cargo fmt --all --check
fmt=0
$ docker exec dadb-linux-ci cargo clippy --workspace --all-targets --locked -- -D warnings
clippy=0      (고치기 전: 1차 3건, 2차 --keep-going으로 37건)
$ docker exec dadb-linux-ci cargo test --workspace --locked --no-fail-fast
dadb-app:      test result: FAILED. 387 passed; 2 failed; 4 ignored   (root 때문, 2절)
dadb-config:   test result: ok. 51 passed
dadb-core:     test result: ok. 111 passed; 2 ignored
드라이버 lib:  test result: ok. 34 passed
cancel 8, catalog 11, connect 7, query 15, read_only 4, streaming 6(2 ignored), types 7: 모두 ok
tls:           test result: FAILED. 14 passed; 2 failed   (컨테이너 주소 때문, 2절)

# 일반 사용자(tester)로 root 때문에 실패한 두 테스트
test csv_export::tests::check_target_refuses_files_that_could_not_be_replaced ... ok
test main_view::tests::export_to_unwritable_file_keeps_result_open ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 391 filtered out
```

**순서 경합을 고친 뒤 반복**(앱 테스트 전체, root 때문인 두 테스트 말고 실패한 것을 셈. `load`는 바쁜 루프 16개로 CPU 부하)

```
run 1 (finished in 21.14s): ok   … run 10 (finished in 24.20s): ok
runs=10 load=none other_failures=0
run 1 (finished in 49.81s): ok   … run 10 (finished in 53.45s): ok
runs=10 load=load other_failures=0
```

부하를 건 앱 테스트 시간(47~55초)은 부하 없을 때(21~33초)의 두 배쯤이다. CI 러너(64~122초)보다는 아직 빠르다. 그래서 CI에서 통과한 것(3절)도 함께 판단 근거로 삼는다.

**이 PC(Windows)**

```
$ cargo fmt --all --check                                                    → fmt=0
$ cargo clippy --workspace --all-targets -- -D warnings                      → clippy=0 (1.96)
$ cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → clippy-probe=0 (1.96)
$ cargo +1.100.1 clippy --workspace --all-targets -- -D warnings             → 0
$ cargo +1.100.1 clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 0
$ cargo test --workspace                                                     → test=0 (1.96, 경합을 고친 뒤)
dadb-app 390 passed; 4 ignored / dadb-config 52 passed / dadb-core 111 passed; 2 ignored /
드라이버 lib 34, cancel 8, catalog 11, connect 7, query 15, read_only 4, streaming 6(2 ignored),
tls 16, types 7 / dadb-drivers 1 — 실패 0
```

Linux와 이 PC의 `dadb-config` 수가 다른 것(51, 52)은 Windows에서만 도는 `windows_keychain_round_trip` 때문이다.

**GitHub Actions**(러너 `ubuntu-24.04`, Rust stable 1.100.1)

| 실행 | 커밋 | 결과 | 전체 시간 |
|---|---|---|---|
| [46666362677](https://github.com/johndoekim/DA-DB/actions/runs/46666362677) 1회 | `d2d24f1` | 실패: `completion_offers_columns_after_connect`(5초 기다림 넘김). fmt·clippy 통과 | 10분 31초(캐시 없음) |
| 같은 실행 2회(실패 잡 다시) | `d2d24f1` | 같은 테스트 실패. 1회가 실패해 캐시가 저장되지 않아 처음부터 빌드 | 13분 49초 |
| [46680620407](https://github.com/johndoekim/DA-DB/actions/runs/46680620407) 1회 | `fbdba96` | **통과** | 15분 59초(캐시 없음) |
| 같은 실행 2회(다시 돌림) | `fbdba96` | **통과**(캐시 적중) | 6분 26초 |

단계별 시간(통과한 두 회)

| 단계 | 캐시 없음 | 캐시 사용 |
|---|---|---|
| 시스템 패키지 | 17초 | 43초 |
| Rust stable 설치 | 11초 | 18초 |
| 캐시 복원 | 0초 | 31초 |
| fmt | 1초 | 2초 |
| clippy | 4분 24초 | 11초 |
| test | 10분 27초(앱 테스트 117.6초) | 4분 37초(앱 테스트 118.1초) |
| 캐시 저장 | 36초 | 1초 |

```
# 46680620407 1회 테스트 결과(드라이버 통합 테스트가 러너의 Docker로 모두 돌았다)
dadb-app 390 passed; 4 ignored / dadb-config 51 / dadb-core 111; 2 ignored / 드라이버 lib 34
cancel 8, catalog 11, catalog_timing 0(1 ignored), connect 7, query 15, read_only 4,
streaming 6(2 ignored), tls 16, types 7 / dadb-drivers 1 — 실패 0
```

- 컨테이너에서 root와 주소 때문에 실패한 테스트 4건(읽기 전용 파일 둘, TLS 둘)이 러너에서는 통과했다. 2절의 판단이 맞았다.
- **한 달 사용 시간 어림**
  - 캐시를 쓴 실행 한 번이 약 6.5분이다. 새 작업 브랜치의 첫 실행은 `main`의 캐시를 쓴다. GitHub 캐시는 기본 브랜치의 것을 모든 브랜치가 읽는다.
  - 작업 하나에 3~10번 push하면 20~65분이다. 한 달에 작업 10개면 200~650분이다.
  - 무료 한도는 계정 요금제마다 다르다. 이번 권한으로는 사용량 API를 읽지 못했다. 계정 설정의 Billing에서 확인한다.
  - `Cargo.lock`이나 Rust 버전이 바뀌면 캐시 키가 바뀌어 첫 실행이 다시 16분쯤 걸린다.

## 4. 피드백과 반영

- 구현계획서를 쓴 뒤 G2 승인을 요청하자, 작업지시자가 "내가 쭉 진행이라고 했으면 pr 전까지 가야지"라고 했다. 이것을 G2 승인으로 받고 진행했다.
- 작업 절차 1절과 CLAUDE.md 4절의 "G1·G2는 매번 따로 승인받는다" 문구는 4단계에서 고친다(구현계획서 4단계 1·2번). #25에서도 같은 정정을 받았다.

## 5. 다음 단계에 미치는 영향

- **이 PC의 Rust를 올리는 것을 권한다**(`rustup update stable`, 1.96 → 1.100.1).
  - CI는 그때의 최신 stable을 쓰므로, 이 PC가 뒤처지면 이번처럼 CI에서만 경고가 나온다.
  - 이번에는 1.100.1을 따로 설치해 확인했다. 툴체인을 올리는 일은 이 PC의 다른 프로젝트에도 영향을 주므로 작업지시자가 정한다. 최종 보고서 남은 일에 적는다.
- **2단계 이후 로컬 확인**: 공통 제약의 명령(1.96)에 더해, 바꾼 Rust 코드가 있으면 `cargo +1.100.1 clippy`도 돌린다.
- **Docker**: 컨테이너 `dadb-linux-ci`는 지웠다. 볼륨 `dadb-linux-target`, `dadb-linux-cargo`는 작업이 끝날 때 지운다.
- **최종 보고서 남은 일에 적을 것**
  - GPUI Kit 업스트림 제안: `present_completion_items`가 앞선 자동완성 요청(`context_menu_task`)을 취소하지 않아, 늦게 돈 처음 응답이 다시 채운 메뉴를 덮어쓸 수 있다.
  - `closing_during_read_cancels_and_closes`의 300ms 취소 지연 의존. CI에서 실패하면 취소 붙잡기로 고친다.
- **이 보고서 커밋의 CI 결과**는 2단계 보고서에 적는다.
