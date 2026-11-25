# Task #20 3단계 보고서: 연결 파일 형식 3

| 항목 | 값 |
|---|---|
| 이슈 | #20 |
| 브랜치 | `task/20-safety-guards` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_20.md](../plans/task_20.md) |
| 구현계획서 | [task_20_impl.md](../plans/task_20_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "쭉 진행" 지시(2026-11-25)로 멈추지 않고 진행 |

## 1. 한 일

- **`dadb-config` `profile.rs`**
  - `ConnectionTag { Untagged, Production }`. 파일 값은 `none`, `production`이다. 개발·테스트 표시는 갈래를 더해 넓힌다고 문서 주석에 적었다.
  - `ConnectionProfile`에 `access: AccessMode`, `tag: ConnectionTag`
  - `ProfileInput`에 같은 두 칸. `build_profile`은 그대로 옮긴다.
  - `config()`는 2단계의 임시 `ReadWrite` 대신 프로필의 `access`를 넘긴다.
- **`dadb-config` `file.rs`**
  - `FORMAT_VERSION = 3`
  - `ProfileRecord`에 `access`, `tag` 칸
    - `access`는 파일 전용 enum `AccessValue`(`read-write`, `read-only`)로 읽고 쓴다. core에는 serde를 넣지 않았다.
  - `upgrade_v2`: 형식 2 파일은 연결마다 `access = "read-write"`, `tag = "none"`을 넣어 읽는다. 지금 동작 그대로다. 형식 2에 두 칸 가운데 하나라도 이미 있으면 손으로 잘못 고친 파일로 보고 읽지 않는다.
  - 형식 1 파일은 `upgrade_v1` 다음 `upgrade_v2`를 거친다. 다음 저장 때 형식 3으로 쓴다.
  - 형식 3에서 두 칸은 반드시 있어야 한다. 빠지거나 모르는 값이면 읽지 못한 파일로 보고 덮어쓰지 않는다.
- **측정용 예시 파일** `scripts/fixtures/measure_connections.toml`: 형식 3. 연결 10개 모두 `access = "read-write"`, `tag = "none"`
- **app** `connection_dialog.rs`: 편집 폼이 편집할 연결의 `access`·`tag`를 들고 있다가 저장할 때 그대로 넘긴다. 새 연결은 `ReadWrite`·`Untagged`다. 고르는 화면은 4단계에서 만든다. 그래서 이 커밋에서 편집해도 저장된 값이 바뀌지 않는다.
- **app 테스트**: 테스트가 직접 만드는 `ConnectionProfile` 두 곳에 두 칸을 채웠다.

## 2. 계획과 달라진 점

- **테스트 이름**
  - 계획의 `missing_access_or_tag_is_refused`와 `unknown_access_value_is_refused`를 `missing_or_unknown_access_or_tag_is_refused` 하나로 합쳤다. 표 하나에 네 경우가 있다: `access` 빠짐, `tag` 빠짐, 모르는 `access`, 모르는 `tag`.
  - 형식 3 파일을 손으로 쓴 경우를 확인하는 `version_3_file_is_read`를 더했다.
- **측정용 예시 파일 테스트**: `measurement_fixture_is_readable`에 단언 하나를 더했다. 모든 연결이 읽기·쓰기이고 표시가 없어야 한다. 10만 행 스크롤을 다시 재지 않은 근거(수행계획서 7절)가 이 값에 기대기 때문이다.

## 3. 테스트와 확인 결과

**실패 확인** (구현 전)

```
$ cargo test -p dadb-config
error[E0432]: unresolved import `crate::profile::ConnectionTag`
error[E0432]: unresolved import `super::ConnectionTag`
error[E0560]: struct `ConnectionProfile` has no field named `access`   (2곳)
error[E0560]: struct `ConnectionProfile` has no field named `tag`   (2곳)
error[E0560]: struct `ProfileInput` has no field named `access`
error[E0609]: no field `access` on type `ConnectionProfile`   (4곳)
error: could not compile `dadb-config` (lib test) due to 20 previous errors
```

**통과**

```
$ cargo test -p dadb-config
test result: ok. 52 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.06s
```

- 새 테스트 7개
  - `profile.rs`: `build_profile_keeps_access_and_tag`
  - `file.rs`: `round_trip_keeps_access_and_tag`, `version_2_file_becomes_read_write_untagged`, `version_1_file_becomes_version_3`, `version_3_file_is_read`, `missing_or_unknown_access_or_tag_is_refused`, `version_2_with_access_field_is_refused`
- 고친 기존 테스트
  - `version_1_file_becomes_disable`, `rendered_file_starts_with_notice_and_version`: `version = 3`
  - `newer_version_is_refused`: `version = 4`
  - `measurement_fixture_is_readable`: 2절의 단언을 더했다.
- `read_only = true`를 모르는 칸으로 거절하는 `unknown_field_is_refused`는 그대로 통과한다.

**변이 확인**

| 바꾼 것 | 실패한 테스트 |
|---|---|
| 형식 2 → 3 이전을 뺌 | `version_2_file_becomes_read_write_untagged`, `version_1_file_becomes_version_3`, `version_1_file_becomes_disable`, `version_2_file_is_read`, `hand_written_file_is_read`, `duplicate_ids_are_refused`(6개) |
| 형식 2에 이미 있는 칸을 거르는 검사를 뺌 | `version_2_with_access_field_is_refused`(이전 코드가 그 값을 덮어써 파일이 읽힌다) |

**전체 확인**
- `cargo fmt --all`
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 통과
- `cargo test --workspace`(Docker): 모두 통과, 실패 0
  - app 111, config 52, core 35(+1 무시), 드라이버 단위 17, 드라이버 목록 1
  - 통합 테스트: 취소 6, 연결 5, 쿼리 9, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 2

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계: `ConnectionForm.access`·`tag`를 체크 상자 두 개로 바꿀 수 있게 한다. 지금은 열 때 값을 들고만 있다.
- 형식 3을 모르는 빌드(#19 이하)는 이 파일을 읽지 않고 덮어쓰지도 않는다. 이 브랜치 빌드로 한 번 저장하면 `main` 빌드에서는 연결 목록이 "더 새 버전의 앱이 쓴 파일"로 보인다.
