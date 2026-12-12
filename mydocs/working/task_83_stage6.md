# Task #83 6단계 보고서: 문서와 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #83 |
| 브랜치 | `task/83-export-formats` |
| 마일스톤 | P2 |
| 수행계획서 | [task_83.md](../plans/task_83.md) |
| 구현계획서 | [task_83_impl.md](../plans/task_83_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

### 문서

- `mydocs/tech/architecture.md`
  - "결과 표"의 "CSV 내보내기"를 "내보내기"로 넓혔다. 창, 형식 넷, 알림, 범위 `지금 결과`, 범위 `다시 실행해 모든 행`을 다룬다.
    - 창: 기억하는 것과 기억하지 않는 것, Enter.
    - 형식: CSV(구분자, 인코딩, CP949 `?`), JSON, SQL `INSERT`(방언, MySQL `sql_mode`, SQLite NUL·실수, 테이블 이름 처음 값), XLSX(직접 쓰는 ZIP, `inlineStr`, 엑셀 값, 한도, 크기).
    - 다시 실행: 실행 길, 열 이름 확인, 실패·0행, 메모리.
  - 실행 상태 표: `Exporting`·`ExportFinishing`·`Exported`·`ExportFailed`의 필드를 지금 코드에 맞췄다. "CSV로 이어 받는"은 "파일로 이어 받는"으로 바꿨다.
  - "위험한 SQL 판별"에 `source_relation`을 더했다.
  - "표시 문자열"에 JSON·SQL·XLSX가 `write_plain` 글자를 쓰는 범위를 적었다.
- `mydocs/tech/roadmap.md`: #83 메모(한 일, 실행 파일 크기, #85와 이어지는 점)와 `csv_export::start` → `export::start`.
- `mydocs/tech/dbeaver_gap.md`: 3.7절 내보내기 줄과 6절 17번에 #83에서 한 것을 적었다. 시점 기록 문서라 기준 시점 뒤의 일임을 밝혔다.
- `mydocs/manual/child_session.md`: `save:`·`until:` 단계와 `export_seed`.
- `mydocs/manual/ime_checklist.md`: 대상에 내보내기 창의 `테이블 이름`.

### 최종 검토와 고친 것

서브에이전트가 결론을 받지 않고 바뀐 것 전체(`git diff main...HEAD`와 이 단계의 문서)를 읽었다. 높은 심각도의 결함은 없었다. 지적을 하나씩 코드로 확인하고 다음처럼 했다.

| 검토 | 확인 | 한 것 |
|---|---|---|
| SQLite SQL `INSERT`: 글자에 NUL이 있으면 `'a<NUL>b'`를 쓰는데, SQLite는 따옴표 글자 안의 NUL에서 문장을 끊어 읽어 넣지 못한다 | 맞다. 고치기 전 코드로 돌린 왕복 테스트에서 그 `INSERT`가 실행되지 않았다(`command`의 "실행되어야 한다" 패닉) | `write_text_literal`: SQLite에는 NUL을 `' \|\| char(0) \|\| '`로 잇는다. 단위 테스트와 SQLite 왕복 테스트(4행)를 더했다 |
| SQLite: 소수점 없는 실수(`2.0` → `2`)를 타입 없는 열에 넣으면 정수가 된다 | 맞다. 고치기 전 코드로 돌린 왕복 테스트가 `Float(2.0)` 대신 `Int(2)`로 실패했다 | SQLite에는 `.`·`e`가 없는 실수 글자에 `.0`을 붙인다(`2.0`, `-0.0`). PostgreSQL·MySQL은 그대로다 |
| `ExportFile::create`가 앞부분(BOM, XLSX 고정 부분)을 쓰다 실패하면 `.part`가 남는다. 주석은 지운다고 한다 | 맞다. 지금은 앞부분이 버퍼(8 KiB)에 들어가 실패할 일이 없지만 주석과 코드가 다르다 | 실패하면 `.part`를 지우고 에러를 돌려준다. 실패를 일으킬 방법이 없어 테스트는 없다 |
| XLSX 자른 칸 수: 머리글의 잘린 칸을 시트마다 다시 센다. 크기 한도로 다음 시트에 다시 쓰는 행도 두 번 센다 | 맞다 | 행의 잘린 칸은 그 행을 쓴 뒤에 더하고, 머리글은 첫 시트에서만 센다. 테스트 `xlsx_counts_cut_header_once`(시트 3개, 잘린 머리글 1개) |
| XLSX: 9999-12-31 23:59:59.999999는 엑셀이 초로 반올림해 10000년이 되어 `####`로 보인다 | 맞다 | 마지막 날의 23:59:59.5부터는 글자로 쓴다. 단위 테스트에 23:59:59(일련번호)와 23:59:59.999999(글자)를 더했다 |
| (테스트 공백) 다시 실행한 결과의 열이 다른 경로는 문구만 테스트했다 | 맞다. 가짜 드라이버가 같은 문장의 열을 바꿀 수 없었다 | `FakeState.rename_columns`(켜면 `fake rows`의 첫 열이 `renamed_id`)를 두고 `rerun_export_with_changed_columns_fills_table`을 더했다. 알림, 표에 받은 행, 파일·`.part` 없음을 본다. 열 비교를 늘 같다로 바꾸면 이 테스트가 실패한다 |
| (테스트 공백) ZIP 테스트가 중앙 디렉터리로만 읽어, 로컬 머리나 데이터 서술자가 틀려도 통과한다 | 맞다. 엑셀은 열었지만(5단계) 단위 테스트가 없었다 | `local_headers_and_descriptors_walk_in_order`: 앞에서부터 로컬 머리(서명, 3번 비트, deflate, 0인 CRC·크기, 이름)와 데이터 서술자(서명, CRC, 크기)를 중앙 디렉터리 값과 견주며 차례로 걷는다 |
| 문서: 상태 표의 `Exporting`·`ExportFinishing`에 `format`이 없다. `RerunFile` 주석은 "창을 연 때"의 열이라 하지만 저장 위치를 고른 뒤에 담는다 | 맞다 | 상태 표 필드와 주석 셋("저장 위치를 고른 때")을 고쳤다 |

고치지 않은 것:

- **XLSX가 4 GiB를 넘을 때 늦게 실패한다.** 전체 크기는 다음 항목을 열 때나 끝낼 때 본다. 문서대로 실패하고 `.part`를 지우므로 동작은 맞다. 일찍 멈추게 하려면 행마다 전체 위치를 봐야 하는데, 엑셀이 실제로 여는 크기가 아니라 쓰임이 확인되면 한다(최종 보고서 남은 일).
- **칸마다의 작은 할당**(XLSX 정수 글자, 날짜·uuid 등의 `write_plain` 글자). 백그라운드 쓰는 작업에서 칸 하나 길이의 짧은 글자다. 5단계에서 10만 행 내보내기의 메모리는 묶음 하나보다 늘지 않았다. XLSX 정수를 할당 없이 쓰려면 15자리 판정(`is_exact_in_excel`)을 정수용으로 따로 둬야 해 그대로 두었다.
- 검토가 문제없다고 본 것: CSV 구분자마다 감싸기와 CP949 셈(CP949 둘째 바이트가 구분자·`"`와 겹치지 않음), JSON 이스케이프와 수 문법, 방언별 SQL 따옴표·바이트열·NaN·무한대, XLSX 이스케이프·`_xHHHH_`·UTF-16 자르기·일련번호 범위, ZIP 필드와 `Compress::reset`, 다시 실행의 대기 상태(열이 묶음보다 먼저 와서 행을 잃거나 두 번 쓰지 않음, 취소·실패·명령 결과·연결 바꾸기·새 실행이 대기를 지움, 보내는 문장이 `can_rerun`이 본 문장), 창이 떠 있는 동안 결과가 바뀐 경우, 규칙(`unwrap`, 드라이버 직접 의존, UI 스레드 I/O, 취소).

## 2. 계획과 달라진 점

- **최종 검토에서 코드와 테스트를 고쳤다.** 계획은 "맞는 지적은 고친다"였고, 그 결과 SQLite 리터럴 둘, XLSX 셈·날짜, `.part` 정리, 테스트 셋(열이 바뀐 다시 실행, ZIP 로컬 머리, 잘린 머리글)과 가짜 드라이버 스위치 하나를 더했다.
- **`dbeaver_gap.md`는 줄을 바꾸지 않고 덧붙였다.** 이 문서는 #49 기준 시점의 기록(`kind: snapshot`)이고 #63·#66·#67·#82도 고치지 않았다. 계획대로 내보내기 줄을 고치되 기준 시점 뒤의 일임을 적었다.
- **`CLAUDE.md`는 고치지 않았다.** 새 명령이 없고, `capture_app.ps1`의 새 단계는 `child_session.md`에 적었다.

## 3. 테스트와 확인 결과

전체 테스트(Docker, 문서만 바꾼 이 단계의 첫 트리 = 5단계 커밋의 코드):

```
$ cargo test --workspace -- --test-threads=4
test result: ok. 908 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 189.71s   (dadb-app)
테스트 묶음 55개, 1,792개 통과, 실패 0, 무시 21
```

검토를 반영한 뒤 바뀐 크레이트를 다시 돌렸다:

```
$ cargo test -p dadb-core
test result: ok. 302 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 1.69s

$ cargo test -p dadb-app -- --test-threads=4
test result: ok. 911 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out; finished in 201.52s

$ cargo test -p dadb-driver-sqlite
테스트 묶음 13개, 92개 통과, 실패 0, 무시 3(query 18 통과 포함)

$ cargo test -p dadb-driver-postgres --test query insert_export
test insert_export_round_trips ... ok

$ cargo fmt --all --check
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 17.61s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.82s
```

고친 것을 되돌려 테스트가 잡는지 보았다(되돌린 뒤 원래대로 했다):

```
# SQLite 리터럴 고치기 전(1단계 코드)으로
$ cargo test -p dadb-driver-sqlite --test query insert_export
test insert_export_round_trips ... FAILED
thread 'insert_export_round_trips' panicked at crates\drivers\sqlite\tests\common\mod.rs:126:21:

# `.0` 붙이기만 뺐을 때
test insert_export_round_trips ... FAILED
  left: [..., [Int(4), Text("a\0b"), Null, Float(2.0), Null, Null, Int(2)]]
 right: [..., [Int(4), Text("a\0b"), Null, Float(2.0), Null, Null, Float(2.0)]]

# 다시 실행한 결과의 열 비교를 늘 같다로
$ cargo test -p dadb-app -- rerun_export_with_changed
test main_view::tests::export::rerun_export_with_changed_columns_fills_table ... FAILED
```

PostgreSQL·MySQL 리터럴은 SQLite 분기만 바뀌어 동작이 같다. PostgreSQL 왕복 테스트를 다시 돌렸고, MySQL·MariaDB(서버 넷)는 이 단계 첫 전체 테스트의 결과(통과)로 갈음했다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 최종 보고서의 남은 일: XLSX 4 GiB 넘는 크기를 일찍 알기, 칸마다 할당 줄이기(쓰임·측정에 따라), 2단계에서 적은 드라이버가 해석하지 않는 타입(`macaddr` 등)의 SQL `INSERT`.
- PR 전에 측정 컨테이너(`dadb-measure`)와 `main` 작업 트리(`target/wt-main`)를 치운다.
