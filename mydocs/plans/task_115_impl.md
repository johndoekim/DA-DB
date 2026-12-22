# Task #115 구현계획서: 로그와 크래시 기록

| 항목 | 값 |
|---|---|
| 이슈 | #115 |
| 브랜치 | `task/115-crash-log` |
| 수행계획서 | [task_115.md](task_115.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

**목표**: 앱이 패닉으로 죽으면 값이 섞이지 않은 기록이 파일로 남고, 다음에 열 때 알린다.

**구조**: `app`의 `diagnostics` 모듈 하나에 모은다. 사건(`Event`)과 가리기는 순수 함수, 파일은 로그 스레드와 패닉 처리기가 다룬다. 드라이버와 `core`는 로그를 모른다. `app`이 받은 에러 타입에서 종류와 코드만 꺼낸다.

## 지킬 것

- `Event`의 칸은 숫자, 시간, 고정 글(`&'static str`), 종류(enum), 에러 코드뿐이다. `String`은 에러 코드(`ErrorCode`)에만 있고, 영문자·숫자 10자를 넘으면 버린다.
- 패닉 처리기는 기다리지 않고(`try_lock`) 스스로 패닉하지 않는다.
- 셀 그리기, 스크롤, 묶음 받기에는 로그를 넣지 않는다.
- 설정 폴더를 `DADB_CONFIG_DIR`로 바꿔 띄우면 로그도 그 폴더에만 쓴다.
- 한도: 로그 1 MB × 2개, 크래시 기록 10개, 30일, 크래시 기록에 넣는 로그 50줄.

## 검토 시 주의할 점

1. 한글이 든 글을 잘못 자른 패닉(`byte index 1 is not a char boundary; … of \`…\``)에 그 글자가 남지 않는다 → 1단계 테스트
2. `unwrap()`한 서버 에러의 글이 남지 않는다 → 1단계 테스트
3. 설정 폴더를 쓸 수 없거나 디스크가 가득 차도 앱이 그대로 돈다 → 1단계 테스트
4. 앱 둘이 함께 떠 있을 때 서로의 로그를 지우거나 남의 크래시를 두 번 알리지 않는다 → 2단계 테스트
5. 앱을 죽이지 않은 패닉(드라이버 작업)도 기록하되 "앱은 계속 돌았다"고 구별한다 → 2단계 테스트

---

## 1단계: 사건, 가리기, 로그 파일

**파일**: `crates/app/src/diagnostics.rs`, `diagnostics/event.rs`, `diagnostics/redact.rs`, `diagnostics/log_file.rs`, `crates/app/Cargo.toml`(`log`)

- [ ] **1. 사건**: `Event`와 한 줄 글(`Event::line`). `Started`, `Stopped`, `Connecting`, `Connected`, `ConnectFailed`, `Disconnected`, `RunStarted`, `RunEnded`, `RunFailed`, `SaveFailed`, `Library { target, line, level }`, `Dropped { count }`
- [ ] **2. 가리기**: `panic_text(payload) -> String`. 고정 글은 그대로, 숫자만 드는 표준 메시지는 그대로, 나머지는 첫 `:`·따옴표·백틱 앞까지와 `(값이 섞일 수 있어 뺐다)`. 테스트: 한글 자르기, `unwrap()`, `expect()`, 범위 밖 인덱스, 문자열이 아닌 payload
- [ ] **3. 로그 파일**: 스레드 `dadb-log`, 한도 1천 개의 줄, 넘으면 버리고 센다. 1 MB를 넘으면 `dadb.log` → `dadb.1.log`. 테스트: 돌리기, 버린 수, 쓸 수 없는 폴더
- [ ] **4. 라이브러리 로그**: `log::Log` 구현. 경고와 에러의 모듈과 줄만 `Event::Library`로 바꾼다. 테스트: 글이 남지 않는다
- [ ] **5. 확인, 단계 보고서, 커밋**: `Task #115: 1단계 - 사건과 로그 파일`

## 2단계: 크래시 기록과 알림

**파일**: `diagnostics/crash.rs`, `diagnostics/os_version.rs`, `main.rs`, `main_view.rs`, `main_view/tests/diagnostics.rs`

- [ ] **1. 패닉 처리기**: `main`의 첫 줄에서 건다. 설정 폴더를 아직 찾지 못했으면 그 자리에서 찾는다. 파일 이름은 `crash-{시각}-{프로세스 번호}.new.txt`. 같은 스레드의 둘째 패닉은 남기지 않는다
- [ ] **2. 알림**: 창이 뜬 뒤 `dadb-io`에서 `*.new.txt`를 찾아 이름에서 `.new`를 뗀다. 이름을 바꾼 쪽만 알린다(앱 둘이 떠도 한 번). 알림에 `폴더 열기`가 있다. 포커스를 가져가지 않는다
- [ ] **3. 정리**: 같은 일에서 30일 지난 파일과 10개를 넘는 오래된 기록을 지운다. 이름이 우리 형식인 파일만 지운다
- [ ] **4. 확인, 단계 보고서, 커밋**: `Task #115: 2단계 - 크래시 기록`

## 3단계: 사건 넣기

**파일**: `main.rs`, `main_view.rs`, `settings.rs`, `panel_layout.rs`, `sql_workspace.rs`, `connection_store.rs`, `history_writer.rs`

- [ ] **1. 에러에서 종류와 코드 꺼내기**: `ErrorKind::of_connect(&ConnectError)`, `of_query(&QueryError)`, `of_io(&io::Error)`. 테스트: 비밀값과 서버 글을 넣은 에러를 모두 만들어 한 줄 글에 없는지 본다
- [ ] **2. 사건 자리**: 앱의 시작과 끝, 연결의 시작·성공·실패·끊김, 실행의 시작·끝·실패(문장 수, 행 수, 걸린 시간), 파일 저장 실패
- [ ] **3. 끝까지 보는 테스트**: 가짜 드라이버로 연결하고 실행하고 실패시킨 뒤, 로그 파일에 비밀번호, 호스트, SQL, 결과 값, 서버 글이 없다
- [ ] **4. 확인, 단계 보고서, 커밋**: `Task #115: 3단계 - 사건 넣기`

## 4단계: 확인, 측정, 문서

**파일**: `mydocs/tech/architecture.md`, `mydocs/working/task_115_stage4.md`

- [ ] **1. 전체 확인**: fmt, clippy(측정용 빌드 포함), `cargo test --workspace`
- [ ] **2. 실제 앱**: 환경변수 `DADB_PROBE_PANIC`으로 화면 스레드와 다른 스레드에서 패닉을 내 본다. 죽는지, 기록이 남는지, 다음 실행에 알리는지, 밝은·어두운 화면
- [ ] **3. 측정**: 콜드 스타트, 대기 메모리, 실행 파일 크기를 앞 이슈의 빌드와 견준다. 스크롤은 측정용 빌드로 견준다
- [ ] **4. 문서, 단계 보고서, 커밋**: `Task #115: 4단계 - 확인과 문서`

## 마무리: 최종 보고서와 PR

- [ ] 최종 검토 → 최종 보고서 → push와 PR(`closes #115`) → CI → 머지
