# Task #77 1단계 보고서: core

| 항목 | 값 |
|---|---|
| 이슈 | #77 |
| 브랜치 | `task/77-sqlserver-catalog` |
| 마일스톤 | P2 |
| 수행계획서 | [task_77.md](../plans/task_77.md) |
| 구현계획서 | [task_77_impl.md](../plans/task_77_impl.md) |
| 작성일 | 2026-12-20 |
| 승인 | 2026-12-19 작업지시자의 이어서 진행 지시("Phase2 남은 이슈들을 머지까지 계속 해 가면서 쭉 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

트리, DDL, 셀 편집이 SQL Server에서도 돌도록 `core`의 빈 곳을 채웠다. 다른 DB의 동작은 그대로다.

- **셀 편집을 감싸는 트랜잭션 문장**(`EditTransaction`): 앱에 박혀 있던 `BEGIN`, `SAVEPOINT …`를 `core`로 옮기고 방언과 커밋 방식으로 고른다.
  - SQL Server에는 저장점을 지우는 문장이 없어 보내지 않는다.
  - 저장하기 전에 `NOCOUNT`를 끈다. 켜져 있으면 서버가 바뀐 행 수를 알리지 않아, 문장마다 행 하나가 바뀌었는지 볼 수 없다.
  - 수동 커밋에서는 트랜잭션을 여는 동안만 수동 커밋을 끈다. 그러지 않으면 트랜잭션이 둘 겹쳐, 커밋 단추를 한 번 눌러도 저장되지 않는다.
- **추가한 행 다시 읽기**: 자동 번호 열은 `SCOPE_IDENTITY()`로 찾는다. `OUTPUT INSERTED`는 트리거가 있는 테이블에서 `INSERT`를 실패시켜(에러 334) 쓰지 않는다.
- **DDL 글 잇기**: SQL Server의 문장은 고치지 않고 `GO` 줄로 나눈다. 뒤에 `;`를 붙이면 줄 주석으로 끝나는 뷰에서 주석 안으로 들어간다.
- **볼 수 없는 까닭**에 "암호화해 만든 객체"(`DdlGap::Encrypted`)를 더했다.
- **결과 열의 출처**: SQL Server는 결과에 열의 출처를 싣지 않는다. 어느 문장의 몇 번째 열인지만 들고 있다가 편집할 때 서버에 묻는 모양(`ColumnOrigin::Described`)을 더했다. 문장의 글에는 비밀값이 있을 수 있어 `Debug`로는 나오지 않는다.

## 2. 계획과 달라진 점

- `app`에서 고친 곳은 계획한 둘(트랜잭션 문장 옮기기, 안내 글)에 하나가 더 있다. 새 행을 다시 읽을 때 열 정보를 미리 읽는 조건이 `MySQL 방언이면`이었다. 이를 `core`에 묻게 바꿨다(`EditTarget::needs_column_sources`). 앞으로 DB를 더할 때는 이곳을 고치지 않는다.
- 앱 시험의 가짜 드라이버가 T-SQL의 트랜잭션 문장을 알아듣게 했다.

## 3. 테스트와 확인 결과

```text
$ cargo test -p dadb-core --lib
395 passed; 0 failed; 4 ignored
$ cargo test -p dadb-app
1225 passed; 0 failed; 8 ignored
$ cargo clippy --workspace --all-targets -- -D warnings
(경고 없음)
```

변이 확인: `core` 4곳과 `app` 4곳을 하나씩 일부러 망가뜨렸고, 시험이 모두 잡았다.

실제 서버에서 저장하는 것은 4단계에서 본다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

없음
