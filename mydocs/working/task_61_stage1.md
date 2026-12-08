# Task #61 1단계 보고서: 작업 공간 형식 2와 폴더 치우기

| 항목 | 값 |
|---|---|
| 이슈 | #61 |
| 브랜치 | `task/61-editor-tabs` |
| 마일스톤 | P2 |
| 수행계획서 | [task_61.md](../plans/task_61.md) |
| 구현계획서 | [task_61_impl.md](../plans/task_61_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`crates/config/src/workspace.rs`**
  - 형식 2(`WORKSPACE_VERSION = 2`): 맨 위 `active`(고른 탭 번호), 탭마다 `number`(`새 SQL {n}`의 n, 파일 탭은 없다). 쓸 때 `active`를 `[[tabs]]` 앞에 둔다(TOML 규칙).
  - 형식 1은 읽는다(`active`, `number` 없음). 형식 1인데 `active`나 `number`가 있으면 `Format` 에러로 읽지 않는다(연결 목록 파일의 "version 2 파일에는 access, tag 칸이 없다"와 같은 규칙). 형식 3 이상은 지금처럼 `NewerVersion`.
  - `load_workspace`는 `LoadedWorkspace { tabs, active }`를 돌려준다.
  - `save_workspace(dir, workspace, texts, remove)`: `texts`의 내용 파일만 쓰고(바뀐 탭만 넘기면 된다) 목록을 쓴 뒤 `remove`의 내용 파일을 지운다. 없는 파일은 넘어간다. 지우기가 목록 뒤라 옛 목록이 가리키는 내용은 목록이 바뀔 때까지 남는다.
  - `clean_workspace_dir(dir, keep)`: `*.tmp`(쓰다가 죽어 남은 임시 파일, 50-15)와 `keep`에 없는 `tab-{번호}.sql`을 지운다. 이름이 정확히 이 앱이 쓰는 모양(`tab-1.sql`, 앞에 0 없음)일 때만 내용 파일로 본다. 잠금 파일, 목록, 다른 파일은 둔다. 폴더가 없으면 할 일이 없다.
  - 문서 주석: `TabId`는 늘기만 한다(3.6 A의 이유).
- **`crates/config/src/lib.rs`**: `LoadedWorkspace`, `clean_workspace_dir`를 내보낸다.
- **app(한 탭 그대로)**: 새 API에 맞췄다. 목록에 `active`와 파일 없는 탭의 `number = 1`을 쓰고, 되살릴 때 잠금을 잡고 목록을 읽은 뒤 `clean_workspace_dir`로 치운다(실패해도 되살린다). 테스트 도우미의 `SavedTab`·`SavedWorkspace` 값과 `save_workspace` 인자를 맞췄다. 여러 탭은 2단계에서 한다.
- **테스트**(config): `workspace_round_trips_many_tabs_and_active`, `version_1_file_has_no_active_or_number`, `version_1_file_with_version_2_fields_is_refused`, `save_writes_only_given_texts_and_removes_after_list`, `clean_removes_temp_and_unlisted_tab_files_only`, `clean_without_folder_is_ok`. 기존 `newer_version_is_refused`는 3으로, `unknown_field_is_refused`는 형식 2로 바꿨다.

## 2. 계획과 달라진 점

- 계획은 1단계를 config만으로 잡았으나, app이 컴파일되어야 단계를 커밋할 수 있어 한 탭 코드를 새 API에 맞췄다. 되살릴 때 폴더를 치우는 호출(계획 2단계)도 이 김에 넣었다. 한 줄이고 잠금을 잡고 목록을 읽은 뒤라는 조건이 지금 코드에서도 맞다.
- clippy `case_sensitive_file_extension_comparisons`로 `.tmp` 비교를 대소문자 무시로 바꿨다.

## 3. 테스트와 확인 결과

구현 전(RED), `cargo test -p dadb-config workspace`:

```
error[E0432]: unresolved import `super::clean_workspace_dir`
error[E0560]: struct `SavedTab` has no field named `number`
error[E0560]: struct `SavedWorkspace` has no field named `active`
error[E0061]: this function takes 3 arguments but 4 arguments were supplied
error[E0609]: no field `active` on type `Vec<LoadedTab>`
```

구현 뒤(GREEN): `cargo test -p dadb-config` → `test result: ok. 94 passed; 0 failed`. 처음 돌렸을 때 `clean_removes_temp_and_unlisted_tab_files_only`가 실패했는데, 기대값 목록의 정렬 순서(`workspace.lock`, `workspace.toml`)를 잘못 쓴 것이라 테스트를 고쳤다.

`cargo test -p dadb-app workspace` → `test result: ok. 22 passed; 0 failed`

전체 확인

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace`(Docker 켬): 테스트 묶음 48개 모두 `ok`. 통과 1196, 실패 0, 제외 18

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 형식 2를 쓰면 `main` 빌드는 작업 공간을 "더 새 버전"으로 보고 보존하지 않는다(수행계획서 4절). 측정 스크립트는 빈 임시 설정 폴더를 쓰므로 영향이 없다.
- 2단계는 탭 목록·고른 탭·이름 번호를 이 형식으로 저장하고, 바뀐 탭만 `texts`로, 닫은 탭은 `remove`로 넘긴다.
