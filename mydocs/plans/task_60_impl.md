# Task #60 구현계획서: 테마(OS의 밝게·어둡게 따르기)

| 항목 | 값 |
|---|---|
| 이슈 | #60 |
| 브랜치 | `task/60-theme-follow-os` |
| 마일스톤 | P2 |
| 수행계획서 | [task_60.md](task_60.md) |
| 작성일 | 2026-12-08 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘") |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이번 작업은 그 예외로 진행한다.

**목표:** 앱이 OS의 밝게·어둡게 설정으로 뜨고 떠 있는 동안의 바뀜도 따르며, 운영 표시 글자가 두 테마에서 모두 읽힌다.

## 공통 제약

- 테마는 GPUI Kit 기본 테마 두 벌(`Default Light`, `Default Dark`)만 쓴다. 앱이 색을 새로 정하지 않는다. 고르는 것은 테마 값 가운데서다.
- 판단(모양 → 테마, 바탕 → 글자색)은 `crates/app/src/theme.rs`의 순수 함수로 두고 GPUI 창 없이 단위 테스트한다.
- 환경 변수는 `main.rs`에서만 읽는다. 이름은 `DADB_PROBE_THEME`, 값은 `light`, `dark`. 그 밖의 값과 빈 값은 없는 것으로 본다(OS를 따른다).
- 대비 기준은 WCAG 2 상대 휘도의 대비 4.5:1이다.

## 검토 시 주의할 점

- **창을 그리기 전에 테마가 정해지는가**: `MainView::new` 안에서 바꾸므로 첫 프레임 전이다. 1단계 헤드리스 테스트(고정 테마로 열면 첫 렌더 전에 어둡게)로 본다.
- **테마를 바꿔도 남는 색**: 앱 코드는 그릴 때마다 테마를 읽는다. GPUI Kit 쪽(에디터 강조, 표)은 1단계 헤드리스 테스트에서 바꾼 뒤 다시 그려 패닉이 없는지, 3단계 화면에서 두 테마의 모양을 본다.
- **고정 테마와 OS 바뀜**: 고정이면 OS가 바뀌어도 따르지 않는다(1단계 테스트).
- **밝게의 운영 표시가 바뀐다**: 흰 글자가 검은 글자 쪽으로 바뀐다(수행계획서 3.3 B의 대가). 3단계 화면으로 확인하고 최종 보고서에 적는다.

---

## 1단계: 테마 따르기

**파일**
- 생성: `crates/app/src/theme.rs`
- 수정: `crates/app/src/main.rs`(모듈, 환경 변수 읽기), `crates/app/src/main_view.rs`(`Probes::theme`, 창을 만들 때 정하기, 구독, 헤드리스 테스트)
- 테스트: `theme.rs` 단위 테스트, `main_view.rs` 헤드리스 테스트

- [ ] **1. 실패하는 테스트 작성**
  - `theme.rs`: `parse_probe_theme_reads_light_and_dark`(`"light"`→`Light`, `"dark"`→`Dark`, `""`·`"Dark"`·`"blue"`·`None`→`None`), `fixed_theme_wins_over_appearance`(고정 `Light` + `Dark` 모양 → `Light`), `appearance_decides_without_fixed`(`None` + `Dark`·`VibrantDark` → `Dark`, `Light`·`VibrantLight` → `Light`)
  - `main_view.rs`: `fixed_dark_theme_applies_before_first_frame`(`Probes { theme: Some(Dark) }`로 열면 `cx.theme().mode`가 `Dark`이고 강조 테마도 어둡다), `theme_follows_appearance_change`(기본으로 열고 `follow_appearance(Dark)` → `Dark`, 다시 그려도 패닉 없음, `Light` → `Light`), `fixed_theme_ignores_appearance_change`(고정 `Light` + `follow_appearance(Dark)` → `Light`)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app theme` — 함수가 없어 컴파일 실패
- [ ] **3. 구현**
  - `theme.rs`: `pub const PROBE_THEME_ENV: &str = "DADB_PROBE_THEME"`, `pub fn parse_probe_theme(text: Option<&str>) -> Option<ThemeMode>`, `pub fn theme_mode(fixed: Option<ThemeMode>, appearance: WindowAppearance) -> ThemeMode`
  - `main.rs`: `Probes { theme: parse_probe_theme(std::env::var(PROBE_THEME_ENV).ok().as_deref()), .. }`
  - `main_view.rs`
    - `Probes`에 `pub theme: Option<ThemeMode>`(문서: 화면 확인용 테마 고정).
    - `MainView`에 `fixed_theme: Option<ThemeMode>`.
    - `new` 처음에 `Theme::change(theme_mode(probes.theme, window.appearance()), Some(window), cx)`.
    - `cx.observe_window_appearance(window, |view, window, cx| view.follow_appearance(window.appearance(), window, cx))`를 구독 목록에 넣는다.
    - `fn follow_appearance(&mut self, appearance: WindowAppearance, window: &mut Window, cx: &mut Context<Self>)`: `Theme::change(theme_mode(self.fixed_theme, appearance), Some(window), cx)`.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app theme`
- [ ] **5. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] **6. 단계 보고서**: `mydocs/working/task_60_stage1.md`
- [ ] **7. 커밋**: `Task #60: 1단계 - OS의 밝게·어둡게 따르기`
- [ ] **8. G3**(이어서 진행 지시로 멈추지 않는다)

---

## 2단계: 운영 표시 글자색

**파일**
- 수정: `crates/app/src/theme.rs`(대비, 글자색 고르기), `crates/app/src/main_view.rs`(운영 띠), `crates/app/src/connection_panel.rs`(운영 태그), `crates/app/src/confirm_dialog.rs`(운영 태그)
- 테스트: `theme.rs` 단위 테스트, 헤드리스 테스트(두 테마의 실제 값)

- [ ] **1. 실패하는 테스트 작성**
  - `contrast_ratio_matches_wcag`: 흰색과 검은색 21:1(오차 0.01), 같은 색 1:1, 순서를 바꿔도 같다, 알파는 보지 않는다.
  - `readable_text_keeps_preferred_when_enough`: 흰 바탕 + 검은 글자(선호) → 검은 글자.
  - `readable_text_falls_back_to_best_contrast`: `#f87171` 바탕 + `#dc2626` 선호 + 후보 `#0a0a0a`, `#fafafa` → `#0a0a0a`.
  - `danger_text_is_readable_in_both_themes`(헤드리스): `Theme::change`로 밝게·어둡게를 바꾸며 `danger_text(cx.theme())`와 `danger`의 대비가 4.5 이상.
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app theme` — 함수가 없어 컴파일 실패
- [ ] **3. 구현**
  - `theme.rs`: `pub const MIN_TEXT_CONTRAST: f32 = 4.5`, `pub fn contrast_ratio(a: Hsla, b: Hsla) -> f32`(WCAG 상대 휘도), `pub fn readable_text(fill: Hsla, preferred: Hsla, fallbacks: &[Hsla]) -> Hsla`, `pub fn danger_text(theme: &Theme) -> Hsla`(`danger` 위, 선호 `danger_foreground`, 후보 `background`·`foreground`)
  - 세 곳의 `danger_foreground`를 `danger_text(theme)`로 바꾼다.
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app theme`, 기존 운영 표시 테스트(`prod-band` 등)
- [ ] **5. 전체 확인**: fmt, clippy, test
- [ ] **6. 단계 보고서**: `mydocs/working/task_60_stage2.md`
- [ ] **7. 커밋**: `Task #60: 2단계 - 운영 표시 글자색을 대비로 고르기`
- [ ] **8. G3**(이어서 진행 지시로 멈추지 않는다)

---

## 3단계: 화면 확인, 측정, 문서

**파일**
- 수정: `scripts/capture_app.ps1`(`-Theme light|dark|os`, `-Seed <폴더>`), `mydocs/manual/gpui_guide.md`, `mydocs/manual/child_session.md`
- 생성: `scripts/fixtures/theme_seed/`(SQLite 운영 연결의 `connections.toml`, 작업 공간 SQL. SQLite 파일 경로는 스크립트가 임시 폴더로 바꿔 넣는다. 형식은 3단계에서 `dadb-config` 코드로 확인한다)

- [ ] **1. `capture_app.ps1`**: `-Theme`(기본 `os`. `light`·`dark`면 `DADB_PROBE_THEME`을 넣는다), `-Seed`(폴더의 파일을 임시 설정 폴더로 복사한다). 측정용 환경 변수를 지우는 목록에 `DADB_PROBE_THEME`을 더한다.
- [ ] **2. 두 테마 화면**(자식 세션, release 빌드): 각 테마에서 다음을 찍는다.
  - 운영 SQLite 연결에 연결하고 SQL(키워드, 문자열, 숫자, 주석)을 실행한 화면: 운영 띠, 연결 패널(운영 태그, 고른 행, 트리), 에디터 문법 강조, 결과 표
  - 새 연결 대화상자
  - 위험 SQL 확인 창(`DROP TABLE` 실행)
  - 판정: 운영 띠와 태그의 글자를 읽을 수 있다(픽셀 색으로 대비를 잰다), 직접 쓴 색이 없어 화면 전체가 테마를 따른다. 읽기 어려운 곳이 있으면 단계 보고서에 적는다(수행계획서 2절 범위 밖 규칙).
- [ ] **3. 콜드 스타트**(자식 세션): `main`과 브랜치를 `measure_startup.ps1 -Exe`로 `main` → 브랜치 → `main` → 브랜치, 각 10회. 판정: 중앙값 1초 미만, `main`과 편차 범위.
- [ ] **4. 문서**: GPUI 안내에 테마 절(따르는 방법, `danger_foreground` 대비, 헤드리스 테스트에서 모양 바뀜을 흉내 낼 수 없음), 자식 세션 안내에 `-Theme`·`-Seed`.
- [ ] **5. 전체 확인**: fmt, clippy, test
- [ ] **6. 단계 보고서**: `mydocs/working/task_60_stage3.md`
- [ ] **7. 커밋**: `Task #60: 3단계 - 두 테마 화면 확인, 콜드 스타트, 문서`
- [ ] **8. G3**(이어서 진행 지시로 멈추지 않는다)

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 보고서**: `mydocs/report/task_60_report.md`(OS 바뀜을 실제 앱에서 확인하는 방법을 작업지시자 확인 항목으로 적는다)
- [ ] **2. 커밋**: `Task #60: 최종 보고서`
- [ ] **3. G4**(이어서 진행 지시에 push와 PR 생성이 포함된다)
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #60`으로 끝낸다.
- [ ] **5. G5**: 작업지시자가 이번 대화에서 "머지까지 진행"을 지시했다. PR 머리 커밋의 CI가 통과하면 머지한다.
- [ ] **6. 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
