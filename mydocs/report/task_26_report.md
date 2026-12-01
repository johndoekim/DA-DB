# Task #26 최종 보고서: CI와 측정 도구 정리

| 항목 | 값 |
|---|---|
| 이슈 | #26 |
| 브랜치 | `task/26-ci` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_26.md](../plans/task_26.md) |
| 구현계획서 | [task_26_impl.md](../plans/task_26_impl.md) |
| 단계 보고서 | [1단계](../working/task_26_stage1.md), [2단계](../working/task_26_stage2.md), [3단계](../working/task_26_stage3.md), [4단계](../working/task_26_stage4.md) |
| 작성일 | 2026-12-02 |
| 승인 | G4 생략: 작업지시자 지시 "승인 후 쭉 진행"(2026-12-01, 작업 절차 1절 예외)에 따라 멈추지 않고 PR까지 진행. G5는 따로 받는다 |

## 1. 결과 요약

**CI를 만들었다(Phase 1-10).**
- push할 때마다 GitHub Actions의 Linux 러너(`ubuntu-24.04`)가 fmt, clippy, 테스트를 돈다.
- 드라이버 통합 테스트도 러너의 Docker로 PostgreSQL을 띄워 모두 돈다.
- 캐시를 쓰면 약 6분, 없으면 약 16분 걸린다.
- 작업 절차는 PR 머리 커밋의 CI가 통과한 뒤 머지 승인(G5)을 요청하도록 바꿨다.

**CI를 붙이면서 드러난 문제를 고쳤다.**
- **Rust 1.100 새 경고 41곳**: 드라이버 3, app 2, 테스트 36이다. CI는 최신 stable(1.100.1)을 쓰는데 이 PC는 1.96이라 보이지 않았다. 고친 코드는 두 버전 모두에서 컴파일되고 경고가 없다.
- **테스트 순서 경합 4건**: 바쁜 러너에서 가끔 실패했다. 모두 테스트가 보장되지 않는 순서나 시간에 기댄 것이었다.
  - 가짜 드라이버에 조회·취소 붙잡기를 더해 순서를 고정했다.
  - 시간 한도는 늘리지 않았고, 앱 동작도 바꾸지 않았다.
- **Linux 때문에 고친 코드는 없다.**

**#6에서 미룬 사소한 항목 4건을 고쳤다.**
- **M-4 창을 열지 못할 때**: 종료 코드 1로 끝낸다. Windows에서는 이유를 메시지 상자로 보인다.
  - 측정 스크립트는 `DADB_NO_ERROR_BOX=1`을 넘겨 상자 없이 바로 끝나게 한다.
  - 상자는 다른 스레드에서 띄운다.
- **M-5 측정 결과 파일**: 콜드 스타트, 쿼리 취소, 스크롤 측정 모두 새 파일로만 만든다. 이미 있는 파일은 덮어쓰거나 덧붙이지 않는다.
- **M-6 측정 스크립트 경계**
  - 인자 범위를 검사한다(`-Runs 0`이 "통과"로 나오던 것).
  - 시간을 넘겨도 앱과 임시 파일을 정리한다.
  - 성능 카운터 조회가 실패해도 판정은 계속한다.
  - 직접 준 상대 경로 `-Exe`는 지금 폴더를 기준으로 푼다.
- **M-9 `startup_probe` 테스트**: epoch 이전 시각, 약속한 문자열 직접 비교, 이미 있는 파일을 시험한다.

**문서**
- 작업 절차와 CLAUDE.md: "쭉 진행" 규칙(4절 참고), G5 전 CI 확인
- PR 템플릿, 성능 측정 안내서, 기술 스택

## 2. 계획 대비 변경 사항

| 단계 | 계획과 달라진 것 | 이유 |
|---|---|---|
| 1 | Rust 1.100 새 경고 41곳을 고쳤다. clippy가 제안한 `map_or_default`는 1.96에서 불안정 기능이라 `map_or_else(String::new, …)`를 썼다 | CI가 최신 stable을 쓴다. 이 PC의 stable이 1.96에 머물러 있어 계획의 "로컬에서도 같은 일이 생긴다"는 가정이 맞지 않았다 |
| 1 | 이 PC에 Rust 1.100.1을 더 설치했다. 기본 툴체인은 바꾸지 않았다. 설치하면서 rustup이 1.29.0에서 1.29.3으로 스스로 업데이트됐다 | CI가 보지 않는 Windows 전용 코드(측정용 빌드)도 새 경고로 확인하려고 |
| 1 | 테스트 순서 경합 4건을 고쳤다. 가짜 드라이버에 `hold_catalog_calls`·`hold_cancels`를 더했다 | CI에서 2회 연속 실패했다. 원인은 1단계 보고서 2절에 있다 |
| 1 | CI에 `cache-on-failure: true`를 더했다 | 실패한 실행이 캐시를 남기지 않아 다시 돌릴 때마다 처음부터 빌드했다 |
| 3 | 메시지 상자는 Enter를 보내는 대신 창을 찾아 캡처(`PrintWindow`)하고 `WM_CLOSE`로 닫아 확인했다 | 다른 창에 키 입력이 가지 않게 하려고 |
| 4 | "쭉 진행" 예외를 G1까지 넓혔다. 구현계획서는 G2까지였다 | #25에서 작업지시자가 "g1,g2 계획도 쭉 진행인 경우엔 너 권고대로 가는거임"이라고 했다. 이 말은 저장소 문서가 아니라 이전 세션의 기록이 출처라 G5에서 확인받는다 |
| 4 | 로드맵의 "CI도 후보로 둔다(#26)"는 고치지 않았다 | 같은 목록의 끝난 항목(#18~#25)도 표시하지 않는다 |
| 마무리 | 최종 검토를 반영했다(아래 표) | – |

**최종 검토**(새 검토자, `main...task/26-ci`): 치명적 문제는 없다. 고칠 것은 아래와 같다.

| 등급 | 내용 | 처리 |
|---|---|---|
| 중요 | 메시지 상자가 앱을 붙잡아 `measure_memory`가 실패한 앱을 재고 "통과"로 판정할 수 있다(연결 안 함). `check_ime`는 상자를 앱 창으로 잡는다 | 고침. 측정 스크립트 다섯이 `DADB_NO_ERROR_BOX=1`을 넘기고, 앱은 그때 상자 없이 바로 종료 코드 1로 끝낸다. 실패 빌드로 확인했다(3절) |
| 중요 | 스크롤 측정은 첫 쓰기(`write_new`)가 실패해도 끝날 때 이미 있는 파일에 덧붙였다 | 고침. `probe_file::create_new`가 돌려준 파일 핸들로만 이어 쓴다 |
| 중요(추정) | `run` 콜백이 App을 빌린 채 `MessageBoxW`의 모달 루프가 메인 스레드의 GPUI 작업을 돌리면 App을 두 번 빌려 패닉할 수 있다 | 고침. GPUI `app.rs` 319~324줄에서 콜백이 App을 빌린 채 돈다는 것을 확인했다. 상자를 다른 스레드에서 띄우고 `join`한다 |
| 사소 | 작업공간 `Cargo.toml`의 `windows` 주석이 낡았다 | 고침 |
| 사소 | CI checkout이 토큰을 git 설정에 남긴다(`persist-credentials` 기본 true). 액션이 태그 고정이다 | `persist-credentials: false`로 고쳤다. SHA 고정은 하지 않았다(4절) |
| 사소 | `main`에서도 앞선 실행을 취소한다. 태그 push에도 돈다 | 고침. `main`은 취소하지 않고, 브랜치 push에만 돈다 |
| 사소 | "쭉 진행"을 G1까지 넓힌 것은 작업지시자 확인이 필요하다 | G5에서 확인받는다 |
| 사소(추정) | 시간에 기대는 테스트가 셋 남았다 | 남은 일(4절) |
| 사소 | 취소 붙잡기를 직접 시험하는 테스트가 없다 | 고침. `held_cancel_counts_then_waits_for_release` |

## 3. 테스트와 성능 측정값

### 3.1 테스트

```
# 이 PC(Windows), 최종 검토 반영 뒤
cargo fmt --all --check                                              → 0
cargo clippy --workspace --all-targets -- -D warnings                → 0 (1.96)
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 0 (1.96)
cargo +1.100.1 clippy --workspace --all-targets -- -D warnings       → 0
cargo +1.100.1 clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 0
cargo test --workspace                                               → 0
  dadb-app 397 passed; 4 ignored / dadb-config 52 / dadb-core 111; 2 ignored / 드라이버 lib 34
  cancel 8, catalog 11, connect 7, query 15, read_only 4, streaming 6(2 ignored), tls 16, types 7 / registry 1
cargo test -p dadb-app --features frame-probe                        → 422 passed; 4 ignored
```

- 새 테스트(이 작업)
  - `probe_file`: `write_new_creates_file_with_contents`, `write_new_keeps_existing_file`
  - `startup_probe`: `ready_stamp_before_epoch_is_zero`, `record_ready_keeps_existing_file`(`record_ready_writes_stamp`는 고쳐 썼다)
  - `main`: `tests::startup_failure_text_shows_causes`, `tests::error_box_is_skipped_only_with_value`(Windows)
  - `fake_driver`: `held_catalog_call_answers_after_release`, `held_cancel_counts_then_waits_for_release`
- 경합을 고친 뒤 Linux 컨테이너에서 앱 테스트 전체를 반복했다. 부하 없이 10회, CPU 부하를 걸고 10회 모두 실패 0이었다(1단계 보고서 3절).

**CI**(커밋마다)

| 커밋 | 실행 | 결과 | 시간 |
|---|---|---|---|
| `d2d24f1` 1단계 | [46666362677](https://github.com/johndoekim/DA-DB/actions/runs/46666362677) | 실패(순서 경합), 다시 돌려도 실패 | 10분 31초, 13분 49초 |
| `fbdba96` 1단계 고침 | [46680620407](https://github.com/johndoekim/DA-DB/actions/runs/46680620407) | 통과, 다시 돌려도 통과 | 15분 59초(캐시 없음), 6분 26초 |
| `4a9250a` 1단계 보고서 | [46685617411](https://github.com/johndoekim/DA-DB/actions/runs/46685617411) | 통과 | 6분 2초 |
| `52fbe5e` 2단계 | [46687170655](https://github.com/johndoekim/DA-DB/actions/runs/46687170655) | 통과 | 5분 41초 |
| `284b2ae` 3단계 | [46691677049](https://github.com/johndoekim/DA-DB/actions/runs/46691677049) | 통과 | 6분 47초 |
| `b990c37` 4단계 | [46694126395](https://github.com/johndoekim/DA-DB/actions/runs/46694126395) | 통과 | 6분 12초 |
| `54b15db` 최종 검토 반영 | [46699020140](https://github.com/johndoekim/DA-DB/actions/runs/46699020140) | 통과 | 5분 45초 |

이 보고서 커밋의 CI 결과는 PR에 적는다.

**시작 실패 확인**: 일부러 실패하게 만든 임시 빌드로 확인했다(커밋하지 않음, 임시 빌드는 지웠다).

| 경우 | 결과 |
|---|---|
| 환경변수 없음 | 메시지 상자: 제목 "DA-DB", 오류 아이콘, "창을 열지 못했습니다: 확인용 실패", 확인 버튼. 닫으면 종료 코드 1. 다른 스레드에서 띄운 뒤에도 같다(캡처 `target/measure/task26-m4-messagebox-thread.png`) |
| `DADB_NO_ERROR_BOX=1` | 상자 없이 154 ms 만에 종료 코드 1 |
| `measure_memory.ps1 -Runs 1` | `앱이 10초 안에 종료됐다(종료 코드 1)`로 실패. 전에는 상자만 띄운 프로세스를 잴 수 있었다 |
| `measure_startup.ps1 -Warmup 0 -Runs 1` | 1초 만에 `결과 파일이 없다(앱이 준비 시각을 쓰지 못함, 종료 코드 1)`로 실패. 앱 프로세스가 남지 않는다 |

### 3.2 성능 (CLAUDE.md 3절)

기기는 #6과 같다(Intel Core i5-1340P, RAM 32 GB, Intel Iris Xe, Windows 11, 배율 100%, AC 전원). 측정 컨테이너는 `dadb-measure`(`postgres:18-alpine`)다. 앱 쪽 변경(3단계)의 전후를 같은 조건으로 쟀다.

| 지표 | 목표 | 3단계 전(2단계 기준값) | 3단계 뒤 | 판정 |
|---|---|---|---|---|
| 콜드 스타트(10회 중앙값 / 최댓값) | 1초 미만 | 180 / 193 ms | 193 / 212 ms | 통과 |
| 대기 메모리, 연결함(Private Bytes 5회 중앙값) | 150 MB 미만 | 145.8 MB | 146.1 MB | 통과 |
| 대기 메모리, 연결 안 함 | – | 144.6 MB | 144.6 MB | 참고 |
| 실행 파일 | – | 45,425,664 B | 45,422,592 B(−3,072) | 기록 |

- 콜드 스타트 중앙값 +13 ms는 회차 사이 편차로 본다.
  - 회별 범위가 겹친다(172~193, 173~212).
  - 성공하는 시작 경로의 코드는 바뀌지 않았다. 실패할 때만 부르는 코드가 늘었고 실행 파일은 줄었다.
- 최종 검토 반영(메시지 상자를 다른 스레드에서, 환경변수 읽기)도 실패할 때만 지나는 길이라 다시 재지 않았다.
- **10만 행 스크롤, 쿼리 취소는 재지 않았다.**
  - 결과 표 셀 글자 코드(`result_panel.rs`의 `render_td`) 한 줄이 Rust 1.100 경고 때문에 바뀌었다. 같은 동작을 다르게 쓴 것이라 비용이 같다(`map(..).unwrap_or_default()` → `map_or_else(String::new, ..)`).
  - 세션, 드라이버, 취소 경로는 바뀌지 않았다. 측정 결과 파일 쓰기 방식만 바뀌었다.
- 대기 메모리(연결함)는 목표까지 3.9 MB 남았다. 이 작업 전부터 여유가 작았다.

## 4. 남은 일

**작업지시자가 정할 것**
- **"쭉 진행" 규칙 확인**(G5): 작업 절차 1절과 CLAUDE.md 4절에 "쭉 진행"을 받으면 그 뒤의 G1·G2·G3·G4에서 멈추지 않는다고 적었다. G1까지인지, G2부터인지 확인받는다(2절).
- **이 PC의 Rust 올리기**(`rustup update stable`, 1.96 → 1.100.1).
  - CI는 그때의 최신 stable을 쓴다. 이 PC가 뒤처지면 CI에서만 새 경고가 나온다.
  - 툴체인은 이 PC의 다른 프로젝트에도 영향을 주므로 바꾸지 않았다.
  - 이번에 더 설치한 1.100.1(`rustup toolchain uninstall 1.100.1`)과 그 빌드 폴더 `target/rust-1.100`은 필요 없으면 지운다.
- **Actions 사용량 확인**: 비공개 저장소라 계정의 무료 한도에서 빠진다. 사용량 API는 지금 권한(`gh`)으로 읽지 못했다. 계정 설정의 Billing에서 확인한다. 어림은 작업 하나에 20~65분이다(1단계 보고서 3절).

**후속으로 할 것**
- **GPUI Kit 업스트림 제안**: `present_completion_items`가 앞선 자동완성 요청(`context_menu_task`)을 취소하지 않는다. 그래서 늦게 돈 처음 응답이 다시 채운 메뉴를 덮어쓸 수 있다. 실제 앱은 메인 스레드가 순서대로 처리해 사실상 일어나지 않고, 테스트는 순서를 고정했다.
- **시간에 기대는 테스트 셋**: 이번 반복과 CI에서는 실패하지 않았다. CI에서 실패하면 이번처럼 붙잡기로 고친다.
  - `closing_during_read_cancels_and_closes`: 300 ms 취소 지연
  - `member_menu_opens_when_names_arrive_in_time`: 250 ms 대 1초 한도
  - `closed_menu_does_not_open_late`: 1500 ms
- **CI 액션 SHA 고정**: 공급망 위험을 줄이는 방법이다. 이번에는 주 버전 태그(`actions/checkout@v7`, `Swatinem/rust-cache@v2`)로 두었다. 혼자 쓰는 비공개 저장소이고, 고정하면 올릴 때마다 해시를 바꿔야 한다. 공개할 때 다시 본다.
- **Windows CI**: 다른 사람이 기여하거나 Windows 전용 코드가 늘면 다시 본다. 그전까지 Windows 전용 코드는 단계마다 이 PC에서 확인한다.
- **스크롤 측정의 결과 파일 변경**: 컴파일과 테스트(측정용 빌드 422개)로만 확인했다. 실제 스크롤 측정(약 30분)은 다음에 스크롤을 잴 때(#30 등) 함께 확인된다.
- **Linux 지원**: CI가 Linux에서 빌드·테스트한다고 Linux를 지원하는 것은 아니다. Linux 키체인, 한글 입력, 성능은 여전히 확인하지 않았다.
- **한글 입력 자동 확인을 VM에서 돌리기**(#18이 넘긴 것): 이번 범위 밖이다.
- **#6 최종 검토의 나머지 사소 항목**(M-1~M-3, M-7, M-8): 이번 이슈 범위가 아니었다. 아직 남았는지는 확인하지 않았다.
- **정리**: 머지한 뒤 Docker 볼륨 `dadb-linux-target`, `dadb-linux-cargo`를 지우고, `main` push의 CI 결과를 확인한다.
