# Task #74 3단계 보고서: 측정, 화면, 문서, 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #74 |
| 브랜치 | `task/74-dbeaver-import` |
| 마일스톤 | P2 |
| 수행계획서 | [task_74.md](../plans/task_74.md) |
| 구현계획서 | [task_74_impl.md](../plans/task_74_impl.md) |
| 작성일 | 2026-12-14 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 측정과 화면 캡처 준비

- `scripts/capture_app.ps1`
  - `-Dbeaver <폴더>`: 앱에 `DADB_DBEAVER_DIR`로 넘긴다. 주지 않아도 결과 폴더 안의 빈 `dbeaver` 폴더를 넘긴다. 캡처는 같은 사용자의 자식 세션에서 돌아, 넘기지 않으면 앱이 사용자의 실제 DBeaver 폴더를 읽기 때문이다.
  - `click:<이름>` 단계: 마우스 왼쪽 단추로 한 번 누른다. 단추를 UI Automation Invoke가 아니라 사람이 마우스로 누를 때처럼 볼 때 쓴다.
  - 마우스로 누르는 모든 단계는 커서를 옮긴 뒤 200ms 기다렸다 누른다(아래 "마우스 누름이 먹히지 않던 것").
- `scripts/fixtures/dbeaver_workspace/`: 캡처용 가짜 DBeaver 작업 공간. 연결 7개이고 호스트는 모두 예시 이름이다.
  - 포함한 경우: 폴더 `운영/서울`, 읽기 전용, 사용자 연결 유형(실행 확인), 드라이버 속성, SSH 키 파일, SSH 에이전트(막힘), SQL Server(막힘), SQLite.
  - `credentials-config.json`은 DBeaver 앱과 같은 방식으로 암호화했다. 사용자 이름만 있고 비밀번호는 없으며, 모든 연결이 `save-password: false`다. 캡처가 실제 Windows 키체인에 쓰지 않게 하려는 것이다.
  - `README.md`에 이 내용을 적었다.
- `scripts/fixtures/dbeaver_seed/connections.toml`: 이름이 겹치는 경우를 보려고 `분석` 연결 하나를 둔 목록.

### 문서

- `architecture.md`
  - 크레이트 나무와 나누는 곳 표에 `dbeaver/`와 `import_dialog`를 넣었다.
  - "연결 저장"에 "DBeaver 가져오기" 문단을 넣었다. 다루는 것: 읽는 파일, 비밀번호 파일, 바꾸기, 더하기, 화면.
- `roadmap.md`: #74 메모. #76(SQL Server)·#78(Oracle)에서 대응 표 `DATABASES`에도 더한다는 것을 적었다.
- `tech_stack.md`: `aes` 0.9, `cbc` 0.2 행.

### 최종 검토와 고침

새 검토자(서브에이전트)에게 브랜치 차이와 아직 커밋하지 않은 문서·스크립트를 맡겼다. 검토자는 DBeaver 소스(`SSHUtils`, `DataSourceUtils`, `DataSourceSerializerModern`, `DataSourceParser`)로 파일 형식을 대조했다. 커밋한 캡처용 비밀번호 파일은 값을 가린 채 풀어 사용자 이름만 있음을 확인했다. 비밀번호가 화면 글이나 오류 글로 새는 곳은 없었다.

지적 8건과 처리:

| # | 지적 | 처리 |
|---|---|---|
| 1 | `jumpServer.count`가 없을 때 점프 서버를 놓친다. DBeaver 앱은 수가 없으면 최대 5개까지 켜진 `jumpServer{i}`를 읽는다. 점프 서버를 건너뛴 직접 터널로 옮겨질 수 있었다 | 고침. 수가 없으면 `jumpServer0`~`4`의 `.enabled`가 하나라도 켜졌을 때 막는다. 수가 0보다 크면 지금처럼 막는다 |
| 2 | 기본 연결 유형(`dev`, `test`, `prod`)에 대해 파일의 정의를 무시했다. DBeaver 앱은 기본 유형도 사용자가 바꾼 값 그대로 `connection-types`에 적는다(`isPredefined` 거르기가 주석 처리됨). `test`에 실행 확인을 켠 운영 DB가 표시 없이 옮겨질 수 있었다 | 고침. 기본 유형도 파일의 정의를 먼저 따르고, 정의가 없을 때만 DBeaver의 처음 값을 쓴다. 판단이 처음 값과 다를 때만 유형 알림을 붙인다. 자동 커밋도 파일 값을 따른다 |
| 3 | 켜진 TLS 처리기를 모두 `필수`로 옮겨, 인증서를 검증하던 연결이 검증 없이 옮겨졌다 | 고침. PostgreSQL `sslMode`를 그대로 옮긴다. `verify-ca`·`verify-full`은 CA 파일 없이 `인증서 검증(전체)`(OS 인증서 저장소)로 둔다. MySQL은 `ssl.verify.server`(없으면 켜짐)이면 같은 검증, 아니면 `필수`다. 검증 쪽으로 옮기면 CA를 따로 쓰던 서버에는 붙지 못할 수 있다. 그때는 알림대로 편집에서 CA 파일을 고른다(검증을 끄는 쪽보다 안전) |
| 4 | 시작 스레드가 DBeaver 폴더도 찾아, `DADB_CONFIG_DIR`만 주는 측정에서도 늘 스레드를 띄웠다 | 고침. 시작할 때는 찾지 않는다. `DbeaverDir::Os`면 대화상자를 열 때 `dadb-io` 스레드에서 찾는다. `main.rs`의 시작 경로는 `main`과 같아졌다(환경변수 하나를 읽을 뿐) |
| 5 | DBeaver 안에서 이름이 같은 연결, 다른 저장소에 같은 id로 있는 연결(백업 사본 등)을 알리지 않았다 | 고침. 이름이 겹치는 가져올 수 있는 행에 알림을 붙인다(골라 둔 채, 함께 고르면 번호). 같은 id는 처음 읽은 것만 남기고 알린다. DBeaver 앱도 연결을 id로 하나만 둔다 |
| 6 | 푼 비밀번호 JSON(`serde_json::Value`)의 `String`이 덮이지 않고 버려진다. `Handler`는 SSH 키 글을 담을 수 있는데 `Debug`가 있었다 | 고침. 다 읽은 JSON 값의 글을 0으로 덮는다(`wipe_json`). 대상은 비밀번호 파일, 연결 파일(옛 판의 평문 비밀번호), 처리기 속성(버릴 때)이다. 연결 파일에서 읽은 글은 `Zeroizing`에 둔다. `Handler`의 `Debug`를 뺐다. `serde_json`이 파싱하며 쓰는 내부 버퍼는 덮지 못한다 |
| 7 | 파일 저장이 끝나기 전에 "N개를 가져왔다" 알림이 뜬다. 가져오기에서 저장이 실패하는 경로(키체인 일 여럿을 남김)의 테스트가 없다 | 테스트를 더했다. 알림 순서는 그대로 둔다. 다른 저장(새 연결, 폴더)과 같이 목록은 바로 바뀌고, 저장 실패는 목록 위 오류 줄이 알린다(앱을 닫으면 사라진다는 글 포함). 가져오기만 저장을 기다리게 하면 흐름이 둘이 된다 |
| 8 | 네트워크 프로필을 쓰는 연결은 처리기가 켜짐만 적혀(`referenceOnly`), "SSH 사용자를 입력한다"라는 엉뚱한 까닭으로 막힌다 | 고침. 연결의 `config-profile`이 있고 켜진 처리기가 있으면 `DBeaver 네트워크 프로필('{이름}')의 설정은 옮기지 못한다`로 막는다 |

고친 파일: `config/src/dbeaver.rs`, `dbeaver/source.rs`, `dbeaver/credentials.rs`, `dbeaver/plan.rs`, `app/src/connection_store.rs`(`DbeaverDir`, OS 폴더 찾기), `app/src/import_dialog.rs`, `app/src/main_view.rs`, `app/src/main.rs`. `architecture.md`와 `roadmap.md`도 고친 동작대로 바꿨다.

### 마우스 누름이 먹히지 않던 것(캡처 스크립트의 문제)

처음 캡처에서 `가져오기 (4)`를 마우스로 눌러도 대화상자가 닫히지 않았다. Enter로는 가져오기가 됐다. 비교해 본 결과:

| 대화상자를 연 방법 | 안의 첫 마우스 누름 |
|---|---|
| UI Automation Invoke(`+ 새 연결`, 빈 목록 버튼) | 됨 |
| 마우스(`⋯` 메뉴, `click:+ 새 연결`, `click:DBeaver에서 가져오기`) | 먹히지 않음. 두 번째부터 됨 |
| 마우스로 열고, 커서를 옮긴 뒤 200ms 기다렸다 누름 | 됨 |

가져오기 대화상자만의 문제가 아니라, 마우스로 대화상자를 연 직후 커서를 옮기자마자 누르면 첫 누름을 놓친다. 사람은 커서를 옮기는 데 시간이 걸리므로 이 경우가 생기지 않는다. 캡처 스크립트가 마우스 누름 전에 200ms 기다리게 고쳤다. 앱 코드는 바꾸지 않았다.

## 2. 계획과 달라진 점

- **측정을 두 번 했다**: 처음 측정(아래 표 1)은 검토 지적 4를 고치기 전 빌드다. 그 빌드는 시작 스레드에서 DBeaver 폴더도 찾았다. 고친 최종 빌드로 다시 쟀다(표 2).
- **DBeaver 기본 폴더 찾기**: 2단계에서는 시작 스레드에서 찾았다(2단계 보고서 2절). 검토 지적 4로 구현계획서의 처음 생각대로 작업 스레드에서 찾게 되돌렸다. 찾는 때는 대화상자를 열 때다.
- **캡처 스크립트**: 계획에 없던 `click:` 단계와 마우스 누름 전 기다림을 더했다(1절).

## 3. 테스트와 확인 결과

### 측정(자식 세션, `main`과 번갈아)

`main`은 `origin/main`(e3dbc53)의 작업 트리(`target/wt-main`)에서 따로 빌드했다. 각자 자기 저장소의 측정 스크립트로 쟀다. 대기 메모리는 측정용 PostgreSQL 컨테이너(`dadb-measure`)에 연결한 상태다.

표 1. 검토 고침 전 빌드

| 항목 | main | 브랜치 |
|---|---|---|
| 실행 파일 크기 | 56,385,024 B | 56,691,712 B(+306,688 B, +0.54%) |
| 콜드 스타트 중앙값(20회씩, 묶음 1·2는 main 먼저, 3·4는 브랜치 먼저) | 307, 306.5, 301, 303 ms | 292.5, 301, 306, 302 ms |
| 대기 메모리 Private Bytes 중앙값(5회씩, 묶음 1은 main 먼저, 2는 브랜치 먼저) | 100.5, 100.5 MB | 100.6, 100.6 MB |

표 2. 최종 빌드(검토 고침 뒤)

| 항목 | main | 브랜치 |
|---|---|---|
| 실행 파일 크기 | 56,385,024 B | 56,690,176 B(+305,152 B, +0.54%) |
| 콜드 스타트 중앙값, 묶음 1~4(20회씩, 1·2는 main 먼저, 3·4는 브랜치 먼저) | 305, 302.5, 309, 306.5 ms | 303.5, 304.5, 305.5, 318 ms |
| 콜드 스타트 중앙값, 묶음 5·6(20회씩, 5는 브랜치 먼저, 6은 main 먼저) | 306.5, 303.5 ms | 312.5, 305.5 ms |
| 콜드 스타트 중앙값, 묶음 7~9(30회씩, 7·9는 main 먼저, 8은 브랜치 먼저) | 312, 302.5, 308.5 ms | 304, 304.5, 301.5 ms |
| 묶음 중앙값들의 중앙값 | 306.5 ms | 304.5 ms |
| 1초를 넘은 회 | 0 / 210회 | 2 / 210회(묶음 3의 1,450 ms, 묶음 5의 1,372 ms) |
| 대기 메모리 Private Bytes 중앙값(5회씩, 묶음 1은 main 먼저, 2는 브랜치 먼저) | 100.5, 100.4 MB | 100.4, 100.7 MB |

- 묶음 4의 브랜치(318 ms)는 여러 회가 330~342 ms로 높았다. 그래서 묶음 5·6을 더 쟀다.
- 브랜치에서 한 회씩 1초를 넘은 것이 두 번 있었다(앞뒤 회는 300 ms 안팎). 이것이 다시 나오는지 보려고 묶음 7~9(30회씩)를 더 쟀다. 브랜치 90회에서 400 ms를 넘은 회가 없었다. 시작 경로는 `main`과 같으므로(검토 지적 4) 자식 세션의 흔들림으로 본다. 브랜치가 시작할 때 더 하는 일은 환경변수 하나를 읽는 것뿐이다.

판정: 콜드 스타트 1초 미만(중앙값 기준), 대기 메모리 150MB 미만 모두 통과. `main`과의 차이는 묶음 사이 흔들림 안이다.

### 화면 캡처(자식 세션, `target/screen/`)

캡처용 작업 공간(`-Dbeaver scripts/fixtures/dbeaver_workspace`)과 목록(`-Seed scripts/fixtures/dbeaver_seed`)으로 찍었다. 실제 사용자 폴더는 읽지 않았다. 아래 다섯 장은 검토 고침을 넣은 최종 빌드로 다시 찍은 것이다.

| 이름 | 단계 | 본 것 |
|---|---|---|
| `20261214-015553/empty-list` | 빈 목록 | `저장된 연결이 없다` 아래 `DBeaver에서 가져오기` 버튼 |
| `20261214-015559/more-menu` | `⋯` | 메뉴 항목 `DBeaver에서 가져오기…` |
| `20261214-015605/import-dialog` | `⋯` → 메뉴 | 읽은 곳. 행: ERP(막힘, 빨간 까닭), 로컬 파일, 분석(겹치는 이름이라 꺼짐), 개발 MySQL(`MySQL · 개발`), 에이전트 터널(막힘), 정산 DB(`운영`·`읽기 전용`, 유형 알림), 그 아래는 스크롤. `가져오기 (4)` |
| `20261214-015614/import-done` | `⋯` → 메뉴 → `가져오기 (4)`(마우스) | 알림 `DBeaver에서 연결 4개를 가져왔다`. 폴더 `개발`, `운영` ⊃ `서울`이 펼쳐짐. 주문 DB·정산 DB에 `운영` 표시, 정산 DB에 `읽기 전용` |
| `20261214-015623/import-missing` | 빈 DBeaver 폴더 | 까닭 `{경로}에서 DBeaver 연결 파일(data-sources.json)을 찾지 못했다`, 꺼진 `가져오기 (0)`, `다른 폴더…` |

마우스 누름을 확인한 것(고침 전 빌드, 기다림을 넣은 캡처 스크립트): `20261214-011753/probe-click-import`. 빈 목록 버튼을 마우스로 눌러 열고 `모두 고르기`를 마우스로 누르면 첫 누름이 먹힌다(`가져오기 (0)`).

`가져오기` 단추는 다른 대화상자처럼 줄 너비를 채운다(GPUI Kit `DialogAction`).

### 테스트

```text
$ cargo test -p dadb-config dbeaver
test result: ok. 38 passed; 0 failed; 1 ignored; 0 measured; 156 filtered out
$ cargo test -p dadb-app main_view::tests::import
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 1083 filtered out
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
$ cargo fmt --all -- --check
(출력 없음)
$ cargo test --workspace --no-fail-fast -- --test-threads=4   (묶음별 "test result" 합계)
58 suites, 2117 passed, 0 failed, 22 ignored   (2단계 끝의 2110 + 새 테스트 7)
```

검토 고침의 테스트:
- `dbeaver/plan/tests.rs`
  - `tls_handler_keeps_verification`(`tls_handler_sets_require_and_notes`를 바꿈): `sslMode` 다섯 값과 없음, MySQL 처리기 기본값·켬·끔, 처리기 없음
  - `network_profile_handlers_are_blocked`: 프로필과 켜진 처리기면 막힘, 처리기가 꺼졌으면 가져옴
  - `builtin_types_follow_file_definition`: 실행 확인을 켠 `test`는 운영과 알림, 자동 커밋을 켠 `prod`는 자동 커밋, 자동 커밋을 끈 `dev`는 수동이고 알림 없음
  - `jump_servers_without_count_are_blocked`: 수 없이 켜진 `jumpServer0`(참)·`jumpServer1`(글 `"true"`)은 막힘, 꺼졌으면 가져옴
  - `same_names_in_workspace_are_noted`: 이름이 겹치는 두 행에 알림, 처음에 골라져 있음, 막힌 행은 세지 않음
- `dbeaver/tests.rs`
  - `same_id_in_later_storage_is_skipped`: `data-sources - copy.json`의 같은 id는 건너뛰고 알림
  - `wipe_json_clears_every_text`: 모든 글이 비고 다른 값은 그대로
  - `reads_extra_storages_with_their_credentials`는 추가 저장소가 다른 id를 쓰게 바꿨다(같은 id는 이제 건너뛴다)
- `main_view/tests/import.rs`
  - `failed_save_keeps_imported_passwords_for_next_save`: 목록 파일을 쓰지 못하면 오류 줄을 보이고 키체인에 쓰지 않는다. 파일을 되살려 다음 저장이 되면 가져온 비밀번호를 쓴다

**변이 확인**(하나씩 망가뜨리고 해당 테스트를 돌린 뒤 되돌렸다. 되돌린 파일은 `cmp`로 원본과 같음을 확인했다):

| 변이 | 바꾼 곳 | 잡은 테스트 |
|---|---|---|
| S3-M1 | 수가 없을 때 점프 서버를 보지 않음 | `jump_servers_without_count_are_blocked` |
| S3-M2 | 기본 유형이면 파일 정의를 무시 | `builtin_types_follow_file_definition` |
| S3-M3 | `verify-ca`·`verify-full`을 `필수`로 | `tls_handler_keeps_verification` |
| S3-M4 | MySQL 처리기의 검증 기본값을 끔 | `tls_handler_keeps_verification` |
| S3-M5 | 네트워크 프로필을 보지 않음 | `network_profile_handlers_are_blocked` |
| S3-M6 | 이름 겹침 기준을 3개 이상으로 | `same_names_in_workspace_are_noted` |
| S3-M7 | 같은 id를 건너뛰지 않음 | `same_id_in_later_storage_is_skipped` |
| S3-M8 | JSON 글을 덮지 않음 | `wipe_json_clears_every_text` |
| S3-M9 | 파일 저장이 실패하면 키체인 일을 버림 | `failed_save_keeps_imported_passwords_for_next_save` |

시험으로 보지 못하는 것: 비밀번호 파일과 처리기 속성의 글을 덮는 호출(`wipe_json` 자체는 S3-M8로 본다), OS 폴더 찾기(`DbeaverDir::Os`, 테스트가 사용자 폴더를 읽지 않게 늘 임시 폴더를 준다).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서에 측정(표 2)과 검토 고침을 옮긴다.
- 측정용 컨테이너 `dadb-measure`와 `main` 작업 트리 `target/wt-main`을 정리한다.
- #76(SQL Server)·#78(Oracle)에서 대응 표 `DATABASES`에 더한다(`roadmap.md` 메모).
