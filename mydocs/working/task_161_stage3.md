# Task #161 3단계 보고서: 트리와 화면

| 항목 | 값 |
|---|---|
| 이슈 | #161 |
| 브랜치 | `task/161-server-databases` |
| 마일스톤 | P4 |
| 수행계획서 | [task_161.md](../plans/task_161.md) |
| 구현계획서 | [task_161_impl.md](../plans/task_161_impl.md) |
| 작성일 | 2026-12-26 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- 저장된 연결의 트리 맨 앞에 접힌 `다른 데이터베이스` 폴더를 두었다. 펼칠 때 목록을 읽고, 새로고침해도 폴더와 이름의 펼침과 선택이 남는다.
- 이름을 두 번 누르거나 Enter를 누르면 그 DB로 연결하고 고른 탭이 쓴다. 오른쪽 클릭 메뉴에는 `연결`, 열려 있으면 `끊기`, `이름 복사`가 있다. 아래의 연결·끊기 단추도 고른 DB에 듣는다.
- 연 DB의 트리에는 폴더를 두지 않는다. 같은 목록이 두 번 나오기 때문이다.
- 스키마만 보던 자리(하나뿐인 스키마 펼치기, 자동완성의 스키마 후보, 스키마 찾기)는 폴더를 건너뛴다(`CatalogTree::schemas`).
- 이름 찾기에 DB 이름이 걸린다.
- 문서: `README.md`, `architecture.md`(드라이버 trait, 연결 여러 개, 작업 공간 형식), `roadmap.md`

## 2. 계획과 달라진 점

- 연결 수에 따른 메모리를 앱을 띄워 재지 못했다. 앱은 자식 세션에서만 띄우는데 로그인이 필요하다. 대신 같은 코드를 시험 프로세스에서 쟀다(3절).

## 3. 테스트와 확인 결과

```text
$ cargo fmt --all --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
Finished `dev` profile [unoptimized + debuginfo] target(s) in 16.58s
$ cargo test -p dadb-app
test result: ok. 1552 passed; 0 failed; 13 ignored; 0 measured; 0 filtered out; finished in 186.96s
$ cargo test -p dadb-config
test result: ok. 219 passed; 0 failed; 1 ignored
$ cargo test -p dadb-core
test result: ok. 481 passed; 0 failed; 4 ignored
test result: ok. 2 passed; 0 failed; 0 ignored    (translations)
```

SQLite 드라이버 시험도 모두 통과했다. 도중에 두 시험이 실패해 고쳤다.

- `buttons_follow_connection_rows_only`: 스키마를 골라도 연결 단추가 켜졌다. 폴더 안의 이름을 고를 때만 켜지게 고치고, 이 시험이 끊기 단추도 보게 했다.
- `every_shown_text_has_both_languages`: 영어 복수형을 담은 변수의 이름이 규칙(`_en`)과 달랐다.

**메모리**(2026-12-26, 디버그 빌드, 프로세스의 전용 메모리. 재고 나서 지운 임시 시험)

| 잰 것 | 1개 | 5개 | 10개 | 하나에 |
|---|---|---|---|---|
| PostgreSQL 드라이버 연결 두 개씩(에디터, 트리) | 3,248 KB | 3,708 KB | 4,168 KB | 약 0.1 MB |
| 앱 시험 창에서 연 DB(가짜 드라이버) | 8,696 KB | 9,080 KB | 9,900 KB | 약 0.1 MB |

둘을 더하면 DB 하나에 약 0.2 MB다. 불러온 테이블과 열 이름은 따로 든다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

없음
