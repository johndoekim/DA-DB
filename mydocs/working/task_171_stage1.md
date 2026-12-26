# Task #171 1단계 보고서: 도구의 명령

| 항목 | 값 |
|---|---|
| 이슈 | #171 |
| 브랜치 | `task/171-backup-restore` |
| 마일스톤 | P4 |
| 수행계획서 | [task_171.md](../plans/task_171.md) |
| 구현계획서 | 수행계획서 5절 |
| 작성일 | 2026-12-27 |
| 승인 | 2026-12-26 작업지시자가 #154부터 순서대로 머지까지 이어서 진행하라고 지시했다 |

## 1. 한 일

- core `backup.rs`: 백업하고 복원할 것(`ToolJob`), 도구를 쓰는 방법(`BackupTools`), 서버에 맞는 도구 고르기(`best_tool`).
- core `driver.rs`: `Driver::backup_tools`와 `Connection::server_version`. 둘 다 기본은 없음이라 SQLite와 SQL Server 드라이버는 고치지 않았다.
- PostgreSQL 드라이버: `pg_dump`, `pg_restore`, `psql`의 인자와 환경 변수, 결과 판정.
- MySQL 드라이버: `mysqldump`·`mariadb-dump`, `mysql`·`mariadb`. 두 제품의 도구를 `--version`으로 가르고 인자를 달리 준다.
- 드라이버 시험 `tests/backup.rs`: 서버 컨테이너 안의 도구로 백업하고, 다른 DB에 복원하고, 다시 백업해 두 파일의 문장을 견준다.

## 2. 계획과 달라진 점

- **`psql`에는 표준 입력으로 주지 않는다.** Windows의 `psql`은 표준 입력의 Ctrl-Z(0x1A) 바이트에서 파일이 끝난 것으로 보고 나머지를 버린 채 성공으로 끝났다. 이름으로 연 파일은 끝까지 읽는다. 주는 길을 드라이버가 정하게 했다(`ToolInput`).
- **이름을 영문으로만 적는다.** Windows의 도구가 한글 이름을 깨진 채로 서버에 보냈다. 2단계에서 앱으로 실제 도구를 돌려 보고 알았다. PostgreSQL은 번호로 적어 해결했고, 길이 없는 MySQL의 `mysqldump`는 시작하기 전에 거절한다(수행계획서 3.7절).
- 새 도구가 옛 서버에 모르는 설정을 보내 복원이 실패한다(18 도구, 16 서버). 같은 버전의 도구를 먼저 고르고, 다르면 창에서 알린다.

## 3. 테스트와 확인 결과

| 확인 | 결과 |
|---|---|
| `cargo test -p dadb-core -p dadb-driver-mysql -p dadb-driver-postgres --lib` | 통과 |
| `cargo test -p dadb-driver-postgres --test backup` | 4 통과, 0 실패 |
| `cargo test -p dadb-driver-mysql --test backup`(MySQL 8.4·9.7, MariaDB 11.8·12.3) | 4 통과, 0 실패 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 |

확인한 것: 두 형식의 파일이 같은 구조와 데이터로 돌아온다. 한글, 대문자, 큰따옴표, 이모지가 든 이름은 고른 것만 담긴다. 실패한 복원은 PostgreSQL에서 하나도 바꾸지 않는다. 루틴, 트리거, 이벤트, 이진 값이 남는다. 비밀번호가 틀리면 실패로 끝나고 메시지에 비밀번호가 없다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 앱은 도구가 글자를 받는 방식(`ToolText`)을 OS에 물어 넘긴다. Windows의 시스템 코드 페이지가 UTF-8이면 제한이 없다.
- 도구 폴더를 고른 뒤에도 거절될 수 있다. 창은 도구가 정해질 때마다 다시 묻는다.
