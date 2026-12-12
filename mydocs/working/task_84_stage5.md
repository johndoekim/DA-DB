# Task #84 5단계 보고서: 실제 앱 확인과 측정

| 항목 | 값 |
|---|---|
| 이슈 | #84 |
| 브랜치 | `task/84-completion-extras` |
| 마일스톤 | P2 |
| 수행계획서 | [task_84.md](../plans/task_84.md) |
| 구현계획서 | [task_84_impl.md](../plans/task_84_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- 실제 앱 화면을 자식 세션에서 찍어 확인했다(2절). 확인하면서 세 가지를 고쳤다.
  - 설정 창의 오른쪽 칸이 줄어들지 않아(`flex_1`에 `min_w_0`이 없음) 마지막 항목의 설명이 창 오른쪽 밖으로 나갔다. 칸이 줄어들게 하고, 그 설명을 "식에는 내장·사용자 함수를, ::와 CAST(… AS 뒤와 열 정의에는 타입을 낸다. 끄면 키워드와 이름만 낸다"로 고쳤다.
  - 창 너비를 640에서 680 px로 넓혔다. 긴 설명이 낱말 중간에서 접히지 않는다.
  - 창의 [취소]·[저장]에 읽는 이름 `설정 취소`·`설정 저장`을 달았다. 에디터 위 줄의 파일 `저장` 단추와 이름이 같아, 화면 읽기 프로그램과 자동 확인이 둘을 가르지 못했다. 보이는 글은 그대로다.
- `scripts/fixtures/completion_seed`(새): 자동완성 자리를 줄마다 둔 작업 공간 SQL. `child_session.md`에 쓰는 법을 적었다.
- PostgreSQL 13에서 내장 함수·타입 목록을 한 번 확인했다(3절).
- 실행 파일 크기, 콜드 스타트, 대기 메모리를 `main`과 번갈아 쟀다(4절).

빌드: 브랜치는 4단계 커밋(745193f)에 위 화면 수정을 더한 release다. `main`은 a59b1c6(`target/wt-main`, `--target-dir target/wt-main-target`)의 release다.

## 2. 화면 확인(`capture_app.ps1`, 창 1600×1000, `-Seed scripts/fixtures/completion_seed`)

PostgreSQL 18(`dadb-measure`)에 `orders` 테이블과 `add_one(integer)` 함수를 만들고 연결했다.

| 캡처 | 테마 | 한 일 | 본 것 |
|---|---|---|---|
| `settings_light`, `settings_dark` | 밝게, 어둡게 | `설정` 단추 | 왼쪽 묶음 `자동완성`(고름), 오른쪽 체크 상자 다섯과 `키워드 대소문자`(자동), 항목마다 설명, [취소]·[저장]. 두 테마 모두 읽힌다. 고치기 전에는 마지막 설명이 창 밖으로 나갔다(1절) |
| `fn_builtin` | 밝게 | `SELECT co`에 `u` | 메뉴 `COUNT · 집계 함수`. 앞 키워드(`SELECT`)가 대문자라 대문자다 |
| `types_colon` | 밝게 | `SELECT 1::tim`에서 Ctrl+Space | `TIME`, `TIME WITH TIME ZONE`, `TIMESTAMP`, `TIMESTAMP WITH TIME ZONE`, `TIMESTAMPTZ`, `TIMETZ` · 타입. 여러 낱말 타입도 한 후보다 |
| `types_cast` | 밝게 | `CAST('1' AS nu`에 `m` | `NUMERIC`, `NUMRANGE` · 타입 |
| `types_column` | 밝게 | `CREATE TABLE t84 (id bi`에 `g` | `BIGINT`, `BIGSERIAL` · 타입 |
| `fn_user` | 밝게 | `SELECT add_o`에 `n` | 함수 폴더를 펼치지 않았는데 `add_one (i integer)`가 뜬다 |
| `settings_no_popup` | 밝게 | 설정 창에서 저절로 띄우기·별칭을 끄고 소문자를 골라 `설정 저장`, `FROM ord`에 `e` | 메뉴가 뜨지 않는다 |
| `settings_applied` | 밝게 | 이어서 Ctrl+Space, 다음 줄 `SELECT CO`에 `U`를 치고 Ctrl+Space | `FROM orders;`(별칭 없음, `;` 앞이라 공백도 없음), 메뉴 `count · 집계 함수`(소문자) |

- `::time`처럼 친 단어가 후보와 똑같아지면 글자로는 메뉴가 뜨지 않는다(#25부터의 규칙). 처음 캡처는 이 때문에 메뉴가 없었고, Ctrl+Space로 다시 찍었다.
- `settings_applied`의 `SELECT COU`는 후보가 하나(`count`)인데 바로 넣지 않고 메뉴를 띄웠다. 식 자리는 2단계부터 사용자 함수를 찾으려고 `search_path` 스키마의 함수 폴더를 원하고, 아직 불러오지 않은 자리가 있으면 하나뿐인 후보도 바로 넣지 않는 기존 규칙(#65) 때문이다. 폴더를 한 번 불러오면(트리에 남는다) 그 뒤로는 바로 넣는다. 의도한 동작이라 고치지 않았다.
- 처음 `settings_*` 캡처는 `저장`이 에디터 위 줄의 파일 `저장`을 눌러 설정이 바뀌지 않았다. 읽는 이름을 가른 뒤(1절) 다시 찍었다.
- 캡처는 `target/screen/20261213-0651xx`~`0657xx`에 있다(저장소에 넣지 않음).

## 3. PostgreSQL 13

`crates/drivers/postgres/tests/common/mod.rs`의 `POSTGRES_TAG`를 잠깐 `13-alpine`으로 바꿔 `builtin_functions_and_types_exist`를 돌리고 되돌렸다(`git status`로 확인).

```
$ cargo test -p dadb-driver-postgres --test catalog builtin_functions_and_types_exist
test builtin_functions_and_types_exist ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 4.70s
```

함수 198개(종류까지)와 타입 52개가 PostgreSQL 13에도 모두 있다.

## 4. 측정(자식 세션, `main`과 번갈아)

측정 전 원래 세션의 전체 CPU는 약 6%였다(16 논리 프로세서, 5초 동안 프로세스 CPU 시간 합). 자식 세션 값은 원래 세션 기준값과 견주지 않는다.

### 실행 파일 크기

| `main` | 브랜치 | 차이 |
|---|---|---|
| 55,369,216 B | 55,538,176 B | +168,960 B(+0.31%) |

내장 함수·타입 목록(정적 글자), 설정 파일, 설정 창이 늘린 크기다.

### 콜드 스타트(`measure_startup.ps1 -Runs 20`, 중앙값 ms)

| 묶음 | `main` | 브랜치 |
|---|---|---|
| 1 | 306.5 | 302.5 |
| 2 | 316 | 312 |

같다. 설정 파일은 작업 공간 되살리기 뒤에 같은 `dadb-io` 스레드로 읽어 시작 끝점을 늦추지 않는다. 설정 창은 처음 열 때 만든다.

### 대기 메모리(`measure_memory.ps1 -Runs 5 -Connect`, 중앙값)

| 묶음 | `main` Private Bytes | 브랜치 Private Bytes |
|---|---|---|
| 1 | 100.4 MB | 100.4 MB |
| 2 | 100.5 MB | 100.6 MB |

같다. 목록은 정적 글자이고 설정 값은 몇 바이트다.

## 5. 한글 입력(`check_ime.ps1 -Targets 'SQL 에디터' -Connect …`)

자동완성 띄우기 판단(`is_completion_trigger`)을 바꿔서 에디터를 다시 확인했다.

```
SQL 에디터 C1: 통과 '한글 '
SQL 에디터 C2: 통과 '한글 입력 '
SQL 에디터 C3: 통과 '한글\n'
SQL 에디터 C4: 통과 '한글,'
SQL 에디터 C5: 통과 '한글;'
SQL 에디터 C6: 통과 '한글''
SQL 에디터 C7: 통과 'SELECT '한글 입력 테스트', 이름 FROM 사용자;'
SQL 에디터 C8: 통과 '韓'
서버가 실행한 SQL: 'SELECT 1 AS 한글'
SQL 에디터 C9: 통과 'SELECT 1 AS 한글'
SQL 에디터 C10: 통과 'sel한글\n'
판정(값 비교 케이스): 모두 통과
```

- 조합 표시(C1 캡처 `한그`, 밑줄), 한자 후보창 위치(C8 캡처, 글자 바로 아래), C10 캡처의 `select · 키워드` 메뉴를 눈으로 보았다.
- 결과: `target/measure/ime-20261213-071016/`

## 6. 계획과 달라진 점

- 계획에 없던 화면 수정 셋(1절)과 한글 입력 확인(5절)을 더했다.
- 저절로 띄우기를 끈 동작은 설정 창을 거쳐(`설정 저장`) 확인했다. 계획의 "설정을 바꾼 뒤의 동작"을 실제 저장 흐름으로 본 것이다.

## 7. 테스트와 확인 결과

```
$ cargo fmt --all -- --check
(출력 없음)
$ cargo test -p dadb-app main_view::tests::settings
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 932 filtered out; finished in 1.19s
$ cargo clippy --workspace --all-targets -- -D warnings
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
(경고 없음)
```

## 8. 피드백과 반영

없음

## 9. 다음 단계에 미치는 영향

- 6단계 문서: `child_session.md`에는 이 단계에서 `completion_seed`를 적었다.
- PR 전에 측정 컨테이너(`dadb-measure`)와 `main` 작업 트리(`target/wt-main`)를 치운다.
