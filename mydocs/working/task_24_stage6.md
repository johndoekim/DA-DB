# Task #24 6단계 보고서: 확인, 측정, 문서

| 항목 | 값 |
|---|---|
| 이슈 | #24 |
| 브랜치 | `task/24-schema-tree` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_24.md](../plans/task_24.md) |
| 구현계획서 | [task_24_impl.md](../plans/task_24_impl.md) |
| 작성일 | 2026-11-30 |
| 승인 | G3 생략: 작업지시자 지시 "응 쭉 진행해줘"(2026-11-30, 작업 절차 1절 예외)에 따라 멈추지 않고 진행. 판정 실패 하나(2절)는 멈추고 작업지시자 결정을 받았다 |

## 1. 한 일

- **측정**: 콜드 스타트, 대기 메모리(연결, 큰 스키마 펼침), 10만 행 스크롤(큰 스키마 펼침, 1280×800과 2560×1440), 쿼리 취소, 연결·조회 시간, 실행 파일 크기. 3절.
- **실제 앱 확인**: 화면을 직접 볼 수 없어, 측정 모드 연결로 앱을 띄우고 창을 그림으로 찍어(`PrintWindow`) 보았다. 누르기는 창에 마우스 메시지를 보냈다(`PostMessage`, 포커스를 뺏지 않는다). 스크립트는 저장소 밖 임시 파일이다. 3.2절.
- **판정 실패 하나를 고쳤다**: 서버 연결 한도에서 에디터 연결이 거절될 수 있었다. 작업지시자 결정으로 연결 순서를 바꿨다. 2절.
  - `session.rs`: `open`이 에디터 연결을 맺어 세션을 띄운 뒤 트리 연결을 따로 맺기 시작한다. `Opened::catalog`는 맺는 중인 트리 연결 `CatalogConnect`(기다리면 `CatalogOpen`, 버리면 맺기를 멈춘다)다.
  - `catalog_model.rs`: `CatalogModel::new(CatalogConnect, …)`. 트리 연결을 맺는 동안은 `CatalogStatus::Connecting`이고, 그동안 원한 불러오기(스키마 목록)를 들고 있다가 열리면 보낸다. 맺지 못하면 `Unavailable`이다.
  - `panel_rows.rs`, `connection_panel.rs`: `Connecting`은 `Open`처럼 상태 행이 없다. 루트가 불러오는 중이라 연결 행 아래에 `불러오는 중…`이 보인다.
  - `fake_driver.rs`: 서버 연결 한도(`connection_limit`, 맺는 중인 연결도 센다)와 트리 연결 붙잡기(`hold_catalog_connect`, `connect_release`).
- **기록용 측정 테스트**: PG `tests/catalog_timing.rs`(`#[ignore]`). 연결 하나와 둘(차례로)의 연결 시간, 관계 1만 개 조회 시간.
- **문서**
  - 아키텍처: 새 "스키마 트리" 절(트리 저장소, 패널 행과 선택·키·마우스, 이름 넣기·따옴표, `SELECT` 넣기, 메뉴, 새로고침, 패널 너비). "연결 둘"에 차례로 맺는 까닭.
  - GPUI 작업 시 주의: `list`와 `ListState`(재지 않은 행의 높이, `splice`), GPUI Kit `Tree`의 제약, `h_resizable`, `context_menu`, 화면 테스트의 누르기 위치, 에디터에 글 넣기.
  - 성능 측정 안내: 큰 스키마(`prepare_big_schema.ps1`, `-Expand`), 앱 연결이 둘, `check_cancel.ps1`의 백엔드 거르기.
  - 수행계획서 3.4절: 연결 순서를 바꾼 것을 적었다.

## 2. 계획과 달라진 점

- **연결 순서를 "함께"에서 "에디터 먼저, 트리는 뒤에"로 바꿨다(작업지시자 결정).**
  - 실제 앱 확인(구현계획서 6단계 2번 "트리 연결만 실패시킨다")에서 찾았다. 연결 수 한도 1인 역할(`CREATE ROLE limited LOGIN CONNECTION LIMIT 1`)로 세 번 연결하니, 두 번은 "연결됨"과 트리 자리의 "트리 연결을 열지 못했다: too many connections for role…"였고, 한 번은 연결 전체가 실패했다("연결 실패: too many connections for role "limited" (SQLSTATE 53300)").
  - 원인: `session::open`이 두 연결을 `tokio::join!`으로 동시에 맺었다. 서버는 매번 한 연결만 거절했지만(서버 기록에 `FATAL` 한 줄) 어느 쪽인지는 경쟁이었다. `biased`는 맺기 시작하는 순서만 정하고 서버가 받는 순서는 정하지 못한다. 수행계획서 3.4절 "트리 연결만 실패하면 연결됨이다… 서버 연결 수 한도가 흔한 원인이다"를 어긴다.
  - 고치려면 G1에서 받아들인 "두 연결을 함께 연다"를 바꿔야 해서 멈추고 물었다. 세 안(에디터 먼저·트리는 뒤에, 차례로 맺고 둘 다 끝나면 연결됨, 지금대로 두고 한계로 적기) 가운데 작업지시자가 "에디터 먼저, 트리는 뒤에"를 골랐다.
  - 결과: 연결됨 시점이 #24 전과 같은 연결 하나다(함께 맺을 때는 둘 중 느린 쪽이었다). 트리는 연결 한 번만큼 늦게 뜨고 그동안 `불러오는 중…`이다. 트리 연결이 느리거나 멈춰도 에디터를 막지 않는다.
  - 고친 뒤 같은 역할로 다섯 번 연결해 다섯 번 모두 "연결됨"과 트리 자리의 원인이었다(찍은 그림 5장이 같다). 서버 기록의 `FATAL`도 매번 둘째 연결이다.
- **실제 앱 확인은 측정 모드 연결로 했다.** 측정 모드는 저장된 연결이 아니라서 읽기 전용·운영 표시 연결, 다시 연결 버튼, 오른쪽 클릭 메뉴, 키보드, 패널 너비 조절은 확인하지 못했다. 이것들은 헤드리스 화면 테스트로만 확인했고 작업지시자 확인이 필요하다(3.2절).
- **트리를 스크롤하는 프레임은 재지 않았다**(구현계획서대로). 측정용 빌드에 트리 시나리오가 없다. 헤드리스 release 측정(4단계)과 실제 앱 그림(1만 행 펼침)만 있다.

## 3. 테스트와 확인 결과

### 3.1 측정

release, Windows 11, 로컬 Docker `postgres:18-alpine`(`dadb-measure-t24`, 포트 55442), 큰 스키마는 `prepare_big_schema.ps1` 기본값(스키마 500개, `big`에 테이블 1만 개·열 20개). "변경 전"은 `main`(`6f0978c`)을 따로 빌드해 같은 시간대에 번갈아 쟀다.

| 지표 | 변경 전(`main`) | 변경 후 | 목표 | 판정 |
|---|---|---|---|---|
| 콜드 스타트 중앙값(10회) | 번갈아 3쌍: 756.5 / 435 / 651 ms. 부하가 낮을 때: 215 ms | 번갈아 3쌍: 480 / 305.5 / 616 ms. 부하가 낮을 때(고친 뒤): 215 ms | 1초 미만 | 통과 |
| 대기 메모리(연결함, Private Bytes 중앙값 5회) | 105.5 MB | 107.8 MB(고치기 전 107.5 MB) | 150 MB 미만 | 통과 |
| 대기 메모리(큰 스키마 `big` 펼침) | – | 110.6 MB(고치기 전 110.8 MB) | 150 MB 미만 | 통과 |
| 쿼리 취소(5회) | #23: 다음 프레임 최대 17 ms, 서버 최대 35 ms | 다음 프레임 최대 17 ms, 서버 최대 32 ms(중앙값 19 ms), 연결 유지 | 다음 프레임, 서버 1초 안 | 통과 |
| 10만 행 스크롤 1280×800(`big` 펼침) | #23: S1 0/35,735, S2 0/3,022 | 유효 3회(시도 11회): S1 1/21,441(0.005%), S2 0/1,813. 작업 중앙값 S1 4.41 ms, S2 4.09 ms | S1 0.5%, S2 0.1% 이하 | **유효 5회를 채우지 못함**. 유효한 3회는 기준 안 |
| 10만 행 스크롤 2560×1440(`big` 펼침) | #23: 유효 5회 S1 0.265%, S2 0.033% | 유효 0회(시도 10회) | 같음 | **판정 불가** |
| 연결 시간 중앙값 20회(기록) | 하나 8.87 ms | 고치기 전 둘(함께) 9.02 ms. 고친 뒤 둘(차례로) 23.79 ms, 같은 실행의 하나 11.43 ms | 기록 | – |
| `relations("big")` 1만 개 중앙값(기록) | – | 10.95 ms(고친 뒤 실행 13.71 ms) | 기록 | – |
| 실행 파일 | 44,732,928 B | 45,258,240 B(+525,312 B, +1.2%) | 기록 | – |

- **콜드 스타트**: 이번에 처음 잰 값(370.5 ms, 522 ms)이 #23의 190.5 ms보다 커서 `main`을 따로 빌드해 같은 시간대에 번갈아 쟀다. `main`도 같은 폭으로 흔들려(435~756.5 ms) 이 작업 때문이 아니라 기기 부하다. 부하가 낮아진 때 한 쌍은 둘 다 215 ms였다. 시작할 때 하는 일은 바꾸지 않았다(트리는 연결한 뒤에 만든다).
- **대기 메모리**: 트리 연결과 트리 작업으로 +2.3 MB, 큰 스키마를 펼치면(관계 1만 개 노드와 행 목록) +2.8 MB 더 든다.
- **스크롤**: 측정 스크립트는 창이 비활성이거나 다른 프로세스 CPU가 150%를 넘은 회를 무효로 친다. 이번 세션 동안 작업지시자의 다른 프로젝트(Next.js 개발 서버, Playwright 테스트)가 CPU를 크게 썼고(측정 중 다른 프로세스 CPU 155~663%) 창도 자주 비활성이었다. 1280×800은 부하가 낮았던 한 번에 유효 3회를 얻었고 기준보다 훨씬 낮다(작업 중앙값도 #23 2560×1440의 절반 아래). 2560×1440은 유효한 회가 없어 판정하지 못했다. 최종 보고 전에 다시 재고, 그래도 못 재면 작업지시자 환경에서 재 달라고 남긴다.
- **연결 시간**: 고친 뒤에는 에디터가 첫 연결 뒤 쓸 수 있고(하나와 같다) 트리는 둘째 연결 뒤에 뜬다. 고친 뒤 실행은 기기 부하가 커서 하나도 11.43 ms였다.
- 트리 1만 행을 스크롤하는 프레임은 재지 않았다(2절). 4단계 헤드리스 release 측정: 행 목록 만들기 0.12 ms, 휠 프레임 중앙값 4.6~4.9 ms.

명령과 출력(요약 줄)

```
pwsh scripts/measure_startup.ps1 [-Exe ../DA-DB-base24/target/release/dadb-app.exe]
  == base 1 중앙값: 756.5 ms / == new 1 중앙값: 480 ms
  == base 2 중앙값: 435 ms   / == new 2 중앙값: 305.5 ms
  == base 3 중앙값: 651 ms   / == new 3 중앙값: 616 ms
  (고친 뒤) == base 중앙값: 215 ms / == new 중앙값: 215 ms

pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55442/postgres -Password … -Container dadb-measure-t24 [-Expand big]
  main(같은 컨테이너, main의 스크립트):  Private Bytes: 105.5
  고친 뒤:                              Private Bytes: 107.8   판정(목표 150 MB 미만, Private Bytes 중앙값 기준): 통과
  고친 뒤 -Expand big:                  Private Bytes: 110.6   판정(목표 150 MB 미만, Private Bytes 중앙값 기준): 통과

pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55442/postgres -Password … -Container dadb-measure-t24
  다음 프레임: 최대 17 ms
  서버 멈춤: 최대 32 ms, 중앙값 19 ms (20ms 간격 확인이라 실제보다 길게 나온다)
  판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): 통과

pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55442/postgres -Password … -Expand big
  종합 (유효 3/5회, 시도 8회)
    S1(판정): 프레임 21441, 작업 중앙값 4.41 / 99% 7.10 / 최대 17.54 ms, 16.7ms 초과 1, 놓친 갱신 1 (0.005%) (기준 0.5%)
    S2(판정): 프레임 1813, 작업 중앙값 4.09 / 99% 6.71 / 최대 9.15 ms, 16.7ms 초과 0, 놓친 갱신 0 (0.000%) (기준 0.1%)
  판정(...): 판정 불가(유효한 회가 3회뿐이다)
  (-Runs 2 두 번 더: 유효 0/2, 0/1. 무효 이유 창 비활성, 다른 프로세스 CPU 233~663%)

pwsh scripts/measure_scroll.ps1 ... -Expand big -Window 2560x1440   (두 번)
  종합 (유효 0/5회, 시도 6회), (유효 0회, 시도 4회). 무효 이유: 창 비활성, 다른 프로세스 CPU 313~629%

cargo test --release -p dadb-driver-postgres --test catalog_timing -- --ignored --nocapture
  (고치기 전) 연결 시간 중앙값: 하나 8.8697ms, 둘(함께) 9.0186ms. relations(big, 10000개) 중앙값 10.949ms
  (고친 뒤)   연결 시간 중앙값: 하나 11.4316ms, 둘(차례로) 23.7937ms. relations(big, 10000개) 중앙값 13.7055ms
```

### 3.2 실제 앱 확인

release 앱을 측정 모드 연결(`DADB_PROBE_CONNECT`, `DADB_PROBE_EXPAND=big`)과 예시 연결 10개가 든 임시 설정 폴더로 띄웠다. 창을 `PrintWindow`로 찍어 보고, 누르기는 `PostMessage`로 마우스 메시지를 보냈다. 고친 뒤의 빌드로 다시 했다.

| 확인 | 한 일 | 결과 |
|---|---|---|
| 큰 스키마 펼침 | `big`(테이블 1만 개)을 펼친 채 띄움 | 연결 행 아래 `big`, 그 아래 `t00001 테이블`…이 보인다. 서버의 앱 연결 2개 |
| 이름 넣기 | `t00001`을 두 번 누름 | 에디터에 `big.t00001`. 그 행이 골라진 채 |
| 열 펼치기 | `t00002`의 화살표를 누름 | `c01 integer` … `c20 integer` |
| 트리 연결 끊김 | 관찰용 psql에서 트리 백엔드(`query LIKE '%pg_namespace%'`)를 `pg_terminate_backend`로 끝낸 뒤 `t00001`의 화살표를 누름 | 트리 맨 위에 "트리 연결이 끊겼다: connection closed · 다시 연결하면 다시 연다", `t00001` 아래 "불러오지 못했다: 연결이 끊겼습니다. 다시 연결한다 · 누르면 다시 불러온다". 펼쳐 둔 `t00002`의 열은 그대로다. 상태 줄은 연결됨, 서버의 앱 연결 1개(에디터) |
| 끊김을 알리는 때 | 백엔드를 끝내기만 하고 기다림 | 화면이 바뀌지 않는다. 다음 불러오기가 `ConnectionLost`를 받을 때 알린다. 에디터 연결도 다음 실행에서 알게 되는 것과 같다(수행계획서 3.4절 "트리 연결이 끊기면(`ConnectionLost`…)") |
| 창 닫기 | `WM_CLOSE` | 5초 안에 프로세스가 끝나고 서버의 앱 연결 0개 |
| 트리 연결만 실패 | 연결 한도 1인 역할 `limited`로 연결 | 고치기 전 3회 중 1회 연결 전체 실패(2절). 고친 뒤 5회 모두 상태 줄 "연결됨: limited@127.0.0.1:55442/postgres · 암호화 안 됨"과 트리 자리 "트리 연결을 열지 못했다: too many connections for role "limited" (SQLSTATE 53300) · 다시 연결하면 다시 시도한다" |

**IME**: `pwsh scripts/check_ime.ps1`(연결하지 않은 상태)

```
SQL 에디터 C1: 통과 '한글 '
SQL 에디터 C2: 통과 '한글 입력 '
SQL 에디터 C3: 통과 '한글\n'
SQL 에디터 C4: 통과 '한글,'
SQL 에디터 C5: 통과 '한글;'
SQL 에디터 C6: 통과 '한글''
SQL 에디터 C7: 통과 'SELECT '한글 입력 테스트', 이름 FROM 사용자;'
SQL 에디터 C8: 통과 '韓'
SQL 에디터 C9: 통과 '한글'
(연결 이름, 호스트, 사용자, DB, CA 파일 C1~C8 모두 통과)
판정(값 비교 케이스): 모두 통과
```

- 캡처(`SQL 에디터-C1-gksr.png`): 조합 중인 `ㄱ`에 밑줄이 있다(체크리스트 1번). `SQL 에디터-C8-hanja.png`: 한자 후보창이 조합 글자 바로 아래에 뜬다(5번).
- 트리에서 이름을 넣은 뒤 한글을 입력하는 경우는 헤드리스 테스트(`insert_text_keeps_composed_syllable`, 5단계)로만 확인했다.

**확인하지 못한 것(작업지시자 확인 필요)**: 저장된 연결로만 할 수 있는 동작이다. 읽기 전용·운영 표시 연결에서 트리 보이기, 다시 연결 버튼, 오른쪽 클릭 메뉴(이름 복사 뒤 다른 프로그램에 붙여 넣기, `SELECT` 넣기 뒤 Ctrl+Enter, 새로고침), 키보드 이동, 패널 너비 끌기.

### 3.3 연결 순서 고치기(TDD)

**RED**(fake 드라이버에 연결 한도와 트리 연결 붙잡기를 더한 뒤, 고치기 전 코드로)

```
test session::tests::open_at_connection_limit_keeps_editor ... FAILED
test main_view::tests::connection_limit_keeps_editor ... FAILED
test session::tests::open_does_not_wait_for_catalog_connect ... FAILED
test main_view::tests::editor_ready_before_tree_connects ... FAILED

한도가 1이면 에디터 연결은 맺어지고 트리 연결만 거절되어야 한다: Rejected(ServerError { sqlstate: "53300", message: "too many connections for role \"postgres\"", detail: None, hint: None, position: None })
Failed { message: "too many connections for role \"postgres\" (SQLSTATE 53300)" }
에디터 연결은 트리 연결을 기다리지 않아야 한다: Elapsed(())
5s 안에 조건이 맞아야 한다
```

- 앞의 둘은 실제 서버에서 본 것(에디터 연결이 한도 경쟁에서 짐)을 그대로 되풀이한다. fake 한도는 PostgreSQL처럼 맺는 중인 연결도 센다.
- 뒤의 둘은 에디터가 트리 연결을 기다리는 것을 보인다(트리 연결을 붙잡으면 연결됨이 오지 않는다).

**GREEN**

```
test session::tests::open_fails_when_editor_refused ... ok
test session::tests::open_keeps_editor_when_catalog_refused ... ok
test session::tests::open_applies_access_to_both_connections ... ok
test session::tests::open_at_connection_limit_keeps_editor ... ok
test session::tests::open_does_not_wait_for_catalog_connect ... ok
test session::tests::open_connects_editor_and_catalog ... ok
test main_view::tests::connecting_loads_schema_list ... ok
test main_view::tests::connection_limit_keeps_editor ... ok
test main_view::tests::catalog_refused_keeps_editor ... ok
test main_view::tests::editor_ready_before_tree_connects ... ok
```

- `editor_ready_before_tree_connects`: 트리 연결을 붙잡은 채 연결됨이고, 연결 행 아래에 `불러오는 중…`(`tree-loading`)이 있고, `fake rows 1`을 실행해 1행을 받는다. 놓아 주면 스키마 목록을 불러온다.
- 고친 기존 테스트: 트리 연결이 연결됨 뒤에 맺어지므로, `catalog_refused_keeps_editor`는 트리 상태가 올 때까지 기다리고, "연결 한 번에 연결 둘"을 보는 6개는 연결 수가 2가 될 때까지 기다린다. 세션 테스트는 `Opened::catalog`를 기다린다.

### 3.4 전체 확인

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과. 처음에는 `doc_markdown` 하나(fake 문서의 `PostgreSQL이`)가 걸려 고쳤다.
- `cargo test --workspace --no-fail-fast`: 모두 통과.

```
test result: ok. 329 passed; 0 failed; 3 ignored; …   (dadb-app)
test result: ok. 52 passed; 0 failed; 0 ignored; …    (dadb-config)
test result: ok. 93 passed; 0 failed; 2 ignored; …    (dadb-core)
test result: ok. 34 passed; 0 failed; 0 ignored; …    (dadb-driver-postgres 단위)
cancel 8, catalog 8, connect 7, query 15, read_only 4, streaming 6(2 ignored), tls 16, types 7 통과, catalog_timing 1 ignored
```

- **불안정한 테스트 하나**: `main_view::tests::cancel_can_be_pressed_again`이 전체 실행 7회 가운데 2회 실패했다(`취소가 두 번 가야 한다`: 5초 안에 취소 요청이 두 번 가지 않음). 실패한 두 회는 전체 실행이 58~60초로, 통과한 회(31~53초)보다 길었다. 그때 다른 프로젝트의 프로세스(Next.js 개발 서버, Playwright)가 CPU를 크게 썼다. 같은 테스트 바이너리로 단독 10회와 전체 5회는 통과했다. 이 단계는 취소 경로를 바꾸지 않았다(fake 연결에 양보 한 번과 연결 수 세기를 더했을 뿐이다). 부하 때 시간 예산을 넘는 것으로 보고 남은 일에 적는다.
- 문서 확인 C1~C4: 틀 파일(`templates/*.md`)의 자리표시 링크 5개만 나온다(전과 같다). C2~C4는 출력 없음.

## 4. 피드백과 반영

- 판정 실패(2절)에 대한 작업지시자 결정: "에디터 먼저, 트리는 뒤에 (Recommended)". 그대로 반영했다.

## 5. 다음 단계에 미치는 영향

- 최종 보고서와 PR에 3.1절 측정값과 연결 순서 변경을 적는다.
- 스크롤(1280×800 유효 5회, 2560×1440)은 최종 보고 전에 다시 잰다. 그래도 기기 부하로 못 재면 최종 보고서와 PR에 "판정 불가"로 적고 작업지시자 환경에서 재 달라고 남긴다.
- 작업지시자 확인이 필요한 실제 앱 동작(3.2절 끝)과 불안정한 테스트(`cancel_can_be_pressed_again`, 3.4절)를 최종 보고서 남은 일에 적는다.
