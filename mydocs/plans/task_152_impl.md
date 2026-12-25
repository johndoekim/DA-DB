# Task #152 구현계획서: 영어 화면과 언어 설정

| 항목 | 값 |
|---|---|
| 이슈 | #152 |
| 브랜치 | `task/152-english-ui` |
| 마일스톤 | P3 |
| 수행계획서 | [task_152.md](task_152.md) |
| 작성일 | 2026-12-25 |
| 승인 | 2026-12-25 작업지시자가 5단계, PR, 머지까지 이어서 진행하라고 승인했다 |

**목표:** 화면의 모든 글을 한국어와 영어로 보이고, 설정에서 언어를 고르게 한다.

## 공통 제약

- 모든 단계는 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과해야 한다.
- 한국어 화면의 글은 바꾸지 않는다. 지금 시험의 기대 문구를 고치지 않고 통과하는 것이 그 확인이다.
- 언어는 앱을 켤 때 한 번 정한다. 켜져 있는 동안 바뀌지 않는다.
- 새 패키지를 들이지 않는다(`sys-locale`은 GPUI Kit이 이미 쓴다).
- 영어 문구는 문장식 대문자로 쓰고, 글 끝에 마침표를 찍지 않는다(한국어와 같다).

## 검토 시 주의할 점

| 상황 | 기대하는 것 | 확인하는 단계 |
|---|---|---|
| 개수가 1일 때 | `1 row`이고 `1 rows`가 아니다 | 4 |
| 설정 파일을 읽지 못하거나 이 빌드보다 새 형식일 때 | 시스템 언어로 뜬다 | 1 |
| 언어를 잘못 골라 화면을 읽지 못할 때 | 언어 항목의 이름과 고르는 값은 두 언어로 적혀 있어 되돌릴 수 있다 | 1 |
| 조각으로 이어 붙이는 상태 줄 | 영어에 한국어 조각이나 조사가 섞이지 않는다 | 2, 4 |
| 긴 영어가 너비가 고정된 자리에 들어갈 때 | 잘리지 않는다 | 5 |

---

## 1단계: 바탕

**파일**
- 생성: `crates/core/src/lang.rs`, `crates/core/tests/translations.rs`
- 수정: `crates/core/src/lib.rs`, `crates/config/src/settings.rs`, `crates/app/src/main.rs`, `kit.rs`, `settings_dialog.rs`, `mydocs/manual/ui_copy.md`

**`dadb_core`가 내놓는 것**

```rust
pub enum Language { Korean, English }
impl Language { pub fn from_tag(tag: &str) -> Self }   // "ko", "ko-KR" → Korean, 그 밖 → English
pub fn language() -> Language;                          // 처음 값은 Korean(시험이 쓴다)
pub fn set_language(language: Language);
pub struct Text;                                        // 상수로 두는 문구. text!("한국어", "English"), .get()
pub fn plural(count: u64, one: &'static str, many: &'static str) -> &'static str;
tr!("한국어", "English") -> &'static str
tr_format!("한국어 {x}", "English {x}", 인자…) -> String
```

- 한 언어에서만 쓰는 끼워 넣는 값은 이름을 `_ko`나 `_en`으로 끝낸다(복수형 등). 그 밖에는 두 언어의 이름이 같아야 한다.
- 시험은 `dadb_core::with_language(Language::English, || …)`로 그 스레드의 언어만 바꾼다(`test-support` 기능).

**단계**
- [ ] 시험: `from_tag`(`ko`, `ko-KR`, `KO_kr`, `en-US`, `ja-JP`, 빈 글자), 두 언어의 `tr!`·`tr_format!`·`text!`, `plural(1)`과 `plural(0)`·`plural(2)`
- [ ] 시험: 설정 형식 4의 `[ui] language`를 쓰고 다시 읽는다. 형식 3 파일은 `System`으로 읽는다. 형식 3에 `[ui]`가 있으면 `Invalid`다.
- [ ] 구현: `config`의 `LanguageSetting { System, Korean, English }`. 파일에는 `system`·`ko`·`en`으로 쓴다.
- [ ] 구현: 시작 스레드가 화면 배치와 함께 언어 설정을 읽는다. 순서는 `DADB_PROBE_LANGUAGE`(확인용), 설정, 시스템이다. 창을 열기 전에 `set_language`와 GPUI Kit의 `set_locale`을 부른다.
- [ ] 구현: 설정 창의 첫 묶음 `일반`과 언어 고르는 상자. 이름은 `언어 (Language)` / `Language (언어)`, 도움말은 다시 켜면 적용된다는 글이다.
- [ ] 시험(`translations.rs`): 소스를 읽어 `tr!` 밖의 한국어 문자열, 영어 쪽의 한국어, 짝이 맞지 않는 끼워 넣는 값을 찾는다. 아직 옮기지 않은 파일은 목록에 적어 두고 단계마다 지운다. 목록에 있는데 다 옮긴 파일도 실패로 알린다.
- [ ] 문서: `ui_copy.md`에 영어 말투와 용어, `tr!` 쓰는 법

## 2단계: 라이브러리 크레이트의 문구

- 파일: `crates/core`, `crates/config`, `crates/ssh`, `crates/drivers/*`의 `src`
- 오류 타입은 `#[error("{}", tr!(…))]`로 쓴다.
- 시험: `translations.rs`의 목록에서 이 크레이트들을 모두 지운다. 오류 타입마다 영어로 만든 글에 한국어가 없는지 본다.

## 3단계: 앱의 문구 ①

- 파일: `connection_panel.rs`, `connection_dialog*`, `connection_store.rs`, `main_view.rs`, `folder_dialog.rs`, `import_dialog.rs`, `confirm_dialog.rs`, `conflict_dialog.rs`, `host_key_dialog.rs`, `settings*.rs`, `tunnel.rs`, `session*`, `update*`
- 시험: 위 파일을 목록에서 지운다. 연결 상태와 저장 실패처럼 조립하는 문장을 영어로 만들어 본다.

## 4단계: 앱의 문구 ②

- 파일: `query_state.rs`, `result_panel*`, `result_filter.rs`, `value_panel.rs`, `cell_edit*`, `export*`, `object_panel.rs`, `history_view.rs`, `sql_*`, `completion_items.rs`, `panel_rows.rs`, `catalog_*`와 남은 파일
- 시험: 목록이 빈다. 상태 줄(실행 중, 완료, 멈춤, 취소, 내보내기)을 영어로 만들어 본다. `1 row`와 `2 rows`를 본다.

## 5단계: 설치 프로그램, 스크립트, 실제 앱 확인, 문서

- `packaging/windows/dadb.iss`: 영어와 한국어. Windows 표시 언어로 고르고 묻지 않는다. 제거 안내도 두 언어로 쓴다.
- `scripts/capture_app.ps1`: `-Language ko|en`(기본 `ko`). `check_ime.ps1`, 측정 스크립트는 한국어로 고정한다.
- 자식 세션: 두 언어로 화면과 대화상자를 찍는다(기본 크기, 너비 900px). 잘린 글을 고친다. `check_ime.ps1`을 돌린다.
- 성능: 콜드 스타트, 대기 메모리, 스크롤을 `main`과 번갈아 잰다. 나빠지면 멈추고 보고한다.
- `gpui_guide.md`, `architecture.md`(앱 설정), `roadmap.md`, `README.md`(설정 설명), 단계 보고서, 최종 보고서
- 배포본을 다시 만들고 `check_package.ps1`로 확인한다.

## 마무리

- [ ] 최종 보고서와 커밋
- [ ] push와 PR(`closes #152`)
- [ ] merge commit으로 머지, 작업 브랜치 삭제
