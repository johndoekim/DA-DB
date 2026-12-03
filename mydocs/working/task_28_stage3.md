# Task #28 3단계 보고서: 등록, 확인, 측정, 문서

| 항목 | 값 |
|---|---|
| 이슈 | #28 |
| 브랜치 | `task/28-sqlite-driver` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_28.md](../plans/task_28.md) |
| 구현계획서 | [task_28_impl.md](../plans/task_28_impl.md) |
| 작성일 | 2026-12-03 |
| 승인 | 작업지시자 지시 "추천대로 쭉 진행"(2026-12-03)에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

- 레지스트리 `dadb-drivers`에 `sqlite` 기능(기본으로 켬)과 목록 한 줄을 더했다. 순서는 PostgreSQL, MySQL/MariaDB, SQLite다.
- **app을 고치지 않고 붙는지**: `git diff main --stat -- crates/app crates/config`가 비어 있다. DB 칸에 SQLite가 나오고, 고르면 경로 칸과 찾아보기가 나온다.
- 실제 앱 확인(3.1절), 한글 입력 확인(3.2절), 측정(3.3절)
- `scripts/check_ime.ps1`에 `파일` 대상을 더했다. DB 선택 상자에서 SQLite를 고른 뒤 맨 마지막에 확인한다. #27 8단계 보고서가 #28로 넘긴 일이다.
- 문서: [아키텍처](../tech/architecture.md)(크레이트 구조, 취소, 에러, 정렬, SQLite 방언, 읽기 전용, 새 절 둘), [기술 스택](../tech/tech_stack.md)(SQLite 줄, 테스트 줄), [IME 체크리스트](../manual/ime_checklist.md), [성능 측정](../manual/perf_measurement.md), [문서 지도](../README.md)

## 2. 계획과 달라진 점

- **`check_ime.ps1`을 고쳤다.** 계획은 "경로 칸에 한글 경로를 넣어 본다"였다. 다음에도 같은 확인을 하도록 대상으로 넣었다.
- **기준 빌드의 `target` 공유가 빌드 캐시를 섞었다.** 작업용 worktree의 `main`을 같은 `target`에 빌드한 뒤 브랜치를 빌드하니 `SqlDialect::Sqlite`가 없다는 에러가 났다. 두 트리의 같은 이름 크레이트가 캐시를 덮어쓴 것이다(Cargo가 파일 시각으로 새것인지 본다). 워크스페이스 크레이트의 캐시를 지우고 다시 빌드했다. 비교에 쓴 두 실행 파일은 크기와 SQLite 문자열의 유무로 맞는 빌드임을 확인했다.

## 3. 테스트와 확인 결과

### 3.1 실제 앱 확인

릴리스 빌드, 자식 세션, 1600×1000 창. 한글과 공백이 든 경로의 DB 파일에 `customers`(한글·이모지·NULL·BLOB), `order`(예약어 이름, `DECIMAL` 열), `주문 내역`, `big`(10만 행), `huge`(6만 행, 약 60 MB), 뷰, FTS5 테이블을 만들었다.

| 확인 | 결과 |
|---|---|
| 새 연결 대화상자 | DB 칸에서 SQLite를 고르면 연결 이름, 파일, 찾아보기, 운영 DB, 읽기 전용만 남는다. 경로 없이 저장하면 `파일 경로를 입력한다` |
| 찾아보기 | OS 파일 창에서 고른 경로가 파일 칸에 들어간다 |
| 연결 행, 상태 줄 | `SQLite · C:\…\가게 자료.db`, `연결됨: 가게 파일`(암호화 표시 없음). 비밀번호를 묻지 않는다 |
| 스키마 트리 | `main` 하나라 바로 펼친다. 테이블·뷰·FTS5 테이블이 보이고 내부·그림자 테이블은 없다. 열은 `id INTEGER · PK`, `이름 TEXT · NOT NULL` |
| 값 | 한글, `Emoji 😀`, `NULL`, BLOB `\x00ff10`, `DATETIME` 글자 |
| 정수·실수가 섞인 열 정렬 | `DECIMAL` 열 10, 10.5, 9, 11 → 오름차순 9, 10, 10.5, 11 |
| 자동완성 | `SELECT * FROM main.ord` + Enter → `main."order" o`, 실행하면 4행 |
| 트리거가 든 여러 문장 | `CREATE TABLE …; CREATE TRIGGER … BEGIN … CASE … END); END; INSERT …; SELECT …` → `문장 4개 실행 · 2행 × 1열` |
| 에러 | `no such table: nope (에러 1)`, `near "FROM": syntax error (에러 1) (14번째 글자)`, `FOREIGN KEY constraint failed (에러 787)` |
| 위험 SQL 확인 | `DELETE FROM customers` → `WHERE 없는 DELETE라 모든 행을 지운다: customers`, 취소하면 그대로 |
| **미리 읽기와 다른 프로그램** | `SELECT * FROM big`이 `1,000행 받음(더 있음, …)`인 채로 다른 프로그램의 쓰기가 된다. 한도를 넘는 `huge`는 `database is locked`이고 취소를 누르면 바로 된다 |
| 취소 | 끝나지 않는 조회: `실행 중… 2초` → `취소됨(0행 받음)`, 연결 유지. 다른 프로그램이 잠근 동안의 `INSERT`도 기다리다 바로 취소된다 |
| 없는 파일, DB가 아닌 파일 | `연결 실패: unable to open database file: …\없는 파일.db (에러 14)`(파일이 생기지 않음), `연결 실패: file is not a database (에러 26)` |
| 운영 표시 + 읽기 전용 | 빨간 띠와 `읽기 전용`. `INSERT`·`DELETE`는 `attempt to write a readonly database (에러 8)` |
| 편집 대화상자 | 경로가 채워져 있다 |
| 연결을 바꾼 뒤 | 파일이 바로 풀려 이름을 바꿀 수 있다(연결된 동안에는 Windows가 막는다) |

확인하면서 본 것(고치지 않음)
- 긴 경로는 연결 행에서 끝이 잘려 파일 이름이 보이지 않는다. 연결 행의 지금 동작이고 app을 고쳐야 한다. 후속으로 제안한다.
- 드라이버가 끝까지 미리 읽은 결과도 상태 줄은 `더 있음, 5분 동안 더 받지 않으면 닫는다`다. 화면이 아직 가져가지 않은 행이 있다는 뜻으로는 맞다.

### 3.2 한글 입력

`run_in_child.ps1 scripts/check_ime.ps1`(Windows Microsoft IME, 연결 없이): SQL 에디터, 연결 이름, 호스트, 사용자, DB 이름, CA 파일, **파일** × C1~C8, 에디터 C9·C10 **모두 통과**. `파일` 칸의 캡처로 조합 표시(`한ㄱ` 조합 중 밑줄)와 후보창 위치(입력란 커서 아래)를 보았다. macOS·Linux는 확인하지 않았다.

### 3.3 측정

기기: Intel Core i5-1340P, RAM 32 GB, Intel Iris Xe, Windows 11, AC 전원. 원래 세션에서 기준(`main` `ec733a4`)과 이 브랜치를 번갈아 쟀다.

| 지표 | 목표 | 기준 | 이 브랜치 | 판정 |
|---|---|---|---|---|
| 콜드 스타트(10회 중앙값, 두 번) | 1초 미만 | 212.5, 229.5 ms | 215.5, 221.5 ms | 통과 |
| 대기 메모리, PostgreSQL 연결함(Private Bytes 5회 중앙값) | 150 MB 미만 | 112.2 MB | 112.2 MB | 통과 |
| 대기 메모리, 연결 안 함 | – | 105.2 MB | 105.3 MB | 참고 |
| 쿼리 취소(PostgreSQL, 자식 세션 5회) | 다음 프레임, 서버 1초 안, 연결 유지 | – | 다음 프레임 최대 32 ms, 서버 최대 31 ms, 연결 유지 | 통과 |
| 실행 파일 | 기록 | 46,144,000 B | 48,045,056 B(+1,901,056 B, +4.1%) | 기록 |

- 구현 방식을 정할 때 알린 "1.8 MB 아래" 어림은 조금 낮았다(실제 1.9 MB). 미리 잰 값은 SQLite만 든 작은 실행 파일이었고, 드라이버 코드와 core 방언·키워드 표가 빠져 있었다.
- **10만 행 스크롤은 재지 않았다.** 결과 표를 그리는 경로와 app이 그대로라 [성능 측정](../manual/perf_measurement.md) 1절의 "꼭 재는 때"가 아니다.

**SQLite 연결 상태의 메모리**(자식 세션, 3회, 참고. 기준값과 비교하지 않는다)

| 상태 | Private Bytes |
|---|---|
| 연결 안 함 | 103.2~103.3 MB |
| SQLite 연결 | 104.4~104.6 MB |
| 10만 행 결과를 연 동안(1,000행만 화면에, 나머지는 미리 읽음) | 126.0~126.6 MB |
| 다른 문장을 실행해 그 결과를 닫은 뒤 | 109.8~111.9 MB |

드라이버의 시간(2단계): 정수 열 하나 10만 행 17.1 ms, 취소 중앙값 0.10 ms, 1만 테이블 관계 목록 31.2 ms.

### 3.4 전체 확인

```
cargo fmt --all -- --check                                # 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings      # 경고 없음
cargo test --workspace --no-fail-fast                      # 종료 코드 0. 40개 실행 파일, 888 passed, 0 failed, 15 ignored
cargo check -p dadb-drivers --no-default-features --features sqlite   # 드라이버 하나만 켜도 빌드된다
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

- 최종 검토와 최종 보고서.
