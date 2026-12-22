# Task #118 구현계획서: 바깥에서 바뀐 파일 덮어쓰기 막기

| 항목 | 값 |
|---|---|
| 이슈 | #118 |
| 브랜치 | `task/118-external-overwrite` |
| 마일스톤 | P3 |
| 수행계획서 | [task_118.md](task_118.md) |
| 작성일 | 2026-12-23 |
| 승인 | 2026-12-22 작업지시자가 Phase 3 이슈를 머지까지 이어서 진행하라고 지시했다 |

**목표:** 앱이 마지막으로 읽거나 쓴 뒤 바깥에서 바뀐 파일에는 묻지 않고 쓰지 않는다.

## 공통 제약

- 파일 확인과 쓰기는 `dadb-files` 스레드의 한 작업 안에서 한다.
- 작업 공간 형식 3. 형식 1·2 파일에 새 칸이 있으면 읽지 않는다(지금 규칙과 같다).
- 묻는 창에서 Enter로는 아무 일도 하지 않는다. Esc와 `취소`는 그대로 둔다(#129의 확인 창 규칙).

## 검토 시 주의할 점

1. 인코딩을 모르는 CP949 탭(되살리고 아직 고르지 않음)을 저장해도 UTF-8로 바뀌지 않는다 → 1단계 테스트(기존)
2. 창 닫기에서 탭 둘이 모두 바깥에서 바뀌었다. 하나씩 묻고, 취소하면 창이 남는다 → 1단계 테스트
3. 파일이 읽기 전용 공유에 있거나 정보를 읽을 권한이 없다. 확인하지 못했으면 지금처럼 쓰기를 시도하고 그 에러를 보인다 → 1단계 테스트
4. 우리가 저장한 바로 뒤 다시 저장해도 묻지 않는다 → 1단계 테스트
5. 수정 시각이 1970년 앞이거나 2262년 뒤인 파일 → 1단계 테스트(값을 남기지 않고 크기만 견준다)

---

## 1단계: SQL 파일

**파일**
- 수정: `crates/config/src/workspace.rs`, `crates/app/src/sql_file.rs`, `sql_tab.rs`, `sql_workspace.rs`, `sql_workspace/external.rs`, `confirm_dialog.rs`, `main_view.rs`
- 테스트: 위 파일의 테스트 모듈, `main_view/tests/file.rs`

- [ ] **1. 형식 3**: `SavedTab`에 `file_time: Option<i64>`, `file_len: Option<u64>`. 테스트: 왕복, 형식 1·2에 새 칸이 있으면 거절, 형식 2를 읽으면 두 칸이 `None`
- [ ] **2. 값 바꾸기**: `FileStamp::saved(self) -> (Option<i64>, u64)`, `FileStamp::from_saved(time: Option<i64>, len: u64) -> Self`. 테스트: 실제 파일의 값이 왕복한다. 범위를 넘는 시각은 `None`
- [ ] **3. 형식을 모르는 탭 가르기**: `TabFile::format`을 `Option<FileFormat>`으로 바꾼다. `None`이면 쓰기 전에 그 파일에서 얻는다(지금 `stamp.is_none()`이 하던 일)
- [ ] **4. 알린 값**: `ExternalChange::Waiting(Option<FileStamp>)`. `verdict`는 알린 값과 같으면 `Same`이다. `stamp`는 읽거나 쓸 때만 바꾼다
- [ ] **5. 저장 전 확인**: `write_file(key, path, expected: Expected, cx)`. `Expected::{Known, Seen(FileStamp), Any}`(기억한 값과 견준다 / 묻는 창이 본 값과 견준다 / OS 저장 창이 물었다). 다르면 `SaveOutcome::ChangedOnDisk(FileStamp)`를 돌려주고 쓰지 않는다. `overwrite(key, seen, cx)`를 더한다
- [ ] **6. 묻는 창**: `open_overwrite_confirm(window, cx, name, actions)`. `MainView::save_then`과 `save_sql`이 `ChangedOnDisk`를 받으면 띄운다. `덮어쓰기`와 `다른 이름으로`는 저장했으면 하던 일(탭 닫기, 창 닫기)을 잇고, `다시 읽기`는 그 탭을 고르고 다시 읽은 뒤 멈춘다
- [ ] **7. 되살리기**: `reopen_tab`이 남긴 값과 읽은 값을 견준다. 고친 탭이 다르고 글도 다르면 남긴 값을 지키고 `Waiting`으로 알린다. 파일을 읽지 못했으면 남긴 값을 지킨다
- [ ] **8. 전체 확인, 단계 보고서, 커밋**: `Task #118: 1단계 - SQL 파일`

## 2단계: 설정 파일과 확인

**파일**
- 수정: `crates/app/src/settings.rs`, `mydocs/tech/architecture.md`, `mydocs/tech/roadmap.md`

- [ ] **1. 규칙**: 전역의 파일 상태가 `SettingsFile::Kept`면 `save_settings`는 파일을 보지 않고 `Saved::Kept`를 돌려준다. 테스트: 시작할 때 깨진 파일을 실행 중에 고친 뒤 [저장]해도 파일이 그대로다
- [ ] **2. 실제 앱 확인**: 자식 세션에서 고친 탭의 파일을 바깥에서 바꾸고 Ctrl+S → 묻는 창의 네 단추. 밝게·어둡게 찍는다
- [ ] **3. 측정**: `compare_perf.ps1 -Metrics startup`
- [ ] **4. 문서, 단계 보고서, 커밋**: `Task #118: 2단계 - 설정 파일과 확인`

## 마무리: 최종 보고서와 PR

- [ ] 최종 검토 → 최종 보고서 → push와 PR(`closes #118`) → CI(막혀 있으면 로컬 Linux) → 머지
