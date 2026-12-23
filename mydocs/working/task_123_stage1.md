# Task #123 1단계 보고서: 파일 형식

| 항목 | 값 |
|---|---|
| 이슈 | #123 |
| 브랜치 | `task/123-remember-ui-state` |
| 마일스톤 | P3 |
| 수행계획서 | [task_123.md](../plans/task_123.md) |
| 구현계획서 | [task_123_impl.md](../plans/task_123_impl.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 1. 한 일

남길 값을 담을 칸을 세 파일에 더했다. 앱은 아직 새 칸을 쓰지 않는다.

| 파일 | 형식 | 더한 것 |
|---|---|---|
| `workspace.toml` | 3 → 4 | 탭마다 쓰던 연결의 id |
| `layout.toml` | 1 → 2 | 값 패널의 너비와 열린 탭, 객체 패널의 너비, 접은 폴더의 id |
| `settings.toml` | 1 → 2 | 내보내기의 형식, 구분자, 인코딩(`[export]`) |

옛 형식은 읽고, 새 칸은 처음 값이 된다. 옛 버전 번호의 파일에 새 칸이 있으면 읽지 않는다(지금까지의 규칙과 같다).

## 2. 계획과 달라진 점

- **내보내기 형식과 인코딩 타입을 `app`에서 `core`로 옮겼다**(`ExportFormat`, `CsvEncoding`). `config`는 `app`을 의존할 수 없다. 구분자(`CsvSeparator`)와 키워드 대소문자 설정이 이미 `core`에 있다.
- 테스트의 "더 새 버전" 파일은 이제 버전 상수에서 만든다. 숫자를 직접 적어 두어 형식을 올릴 때마다 깨졌다.

## 3. 테스트와 확인 결과

```
cargo test -p dadb-config
test result: ok. 212 passed; 0 failed; 1 ignored
cargo test -p dadb-core
test result: ok. 415 passed; 0 failed; 4 ignored
cargo test -p dadb-app -- layout settings sql_workspace export workspace
test result: ok. 167 passed; 0 failed; 0 ignored
```

fmt와 clippy(`core`, `config`, `app`)를 통과했다. 전체 테스트는 5단계에서 돌린다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 새 형식으로 쓴 뒤에는 옛 빌드가 "더 새 버전"으로 보고 처음 값으로 동작한다. 파일은 덮지 않는다.
