# Task #60 1단계 보고서: 테마 따르기

| 항목 | 값 |
|---|---|
| 이슈 | #60 |
| 브랜치 | `task/60-theme-follow-os` |
| 마일스톤 | P2 |
| 수행계획서 | [task_60.md](../plans/task_60.md) |
| 구현계획서 | [task_60_impl.md](../plans/task_60_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`crates/app/src/theme.rs`(새 파일)**
  - `PROBE_THEME_ENV`(`DADB_PROBE_THEME`)와 `parse_probe_theme`: `light`·`dark`만 받는다. 그 밖의 값(대문자, 앞뒤 공백 포함)과 빈 값은 고정하지 않는다.
  - `theme_mode(fixed, appearance)`: 고정한 테마가 있으면 그것, 없으면 창의 모양(`WindowAppearance` → GPUI Kit `ThemeMode`. `VibrantDark`도 어둡게)을 따른다.
- **`main.rs`**: `DADB_PROBE_THEME`을 읽어 `Probes::theme`에 넣는다. 측정용 환경 변수처럼 여기서만 읽는다.
- **`main_view.rs`**
  - `Probes::theme`, `MainView::fixed_theme`을 더했다.
  - `MainView::start_theme`: `new`의 처음에 `Theme::change(theme_mode(고정, window.appearance()))`를 부르고, `observe_window_appearance` 구독을 돌려준다. 첫 프레임 전이다. 창의 모양은 GPUI가 창을 만들 때 OS에서 읽어 둔 값이라 OS를 다시 읽지 않는다.
  - `MainView::follow_appearance(appearance)`: 구독이 부른다. 고정이면 그대로 둔다. `Theme::change`가 모든 창을 다시 그리고, 앱의 색은 그릴 때마다 테마에서 읽으므로 따로 알릴 것이 없다.
  - `new`가 100줄을 넘어(clippy `too_many_lines`) 테마 시작을 `start_theme`으로 뺐다.
- **테스트**
  - 단위: `parse_probe_theme_reads_light_and_dark`, `fixed_theme_wins_over_appearance`, `appearance_decides_without_fixed`
  - 헤드리스: `fixed_dark_theme_applies_before_first_frame`(고정 어둡게로 창을 열기만 하면 테마와 에디터 강조 테마가 어둡다), `theme_follows_appearance_change`(밝게로 연 뒤 `Dark` → 어둡게, 다시 그림, `VibrantLight` → 밝게), `fixed_theme_ignores_appearance_change`(고정 밝게 + `Dark` → 밝게)

## 2. 계획과 달라진 점

- 테마를 정하고 구독하는 코드를 `new` 안에 두려 했으나 `new`가 100줄을 넘어 `start_theme`으로 뺐다. 동작은 같다.
- 헤드리스 테스트는 OS 모양 바뀜을 흉내 내지 못해(GPUI의 `TestWindow::simulate_appearance_change`에 닿는 공개 API가 없다) 구독이 부르는 `follow_appearance`를 직접 부른다. 계획대로다. 구독 한 줄은 테스트로 덮이지 않는다(수행계획서 4절).

## 3. 테스트와 확인 결과

구현 전(RED), `cargo test -p dadb-app theme`:

```
error[E0432]: unresolved imports `super::parse_probe_theme`, `super::theme_mode`
error[E0599]: no method named `follow_appearance` found for mutable reference `&mut MainView` in the current scope
error[E0560]: struct `Probes` has no field named `theme`
error[E0560]: struct `Probes` has no field named `theme`
error: could not compile `dadb-app` (bin "dadb-app" test) due to 4 previous errors
```

구현 뒤(GREEN), `cargo test -p dadb-app theme`:

```
test theme::tests::fixed_theme_wins_over_appearance ... ok
test theme::tests::appearance_decides_without_fixed ... ok
test theme::tests::parse_probe_theme_reads_light_and_dark ... ok
test main_view::tests::fixed_dark_theme_applies_before_first_frame ... ok
test main_view::tests::fixed_theme_ignores_appearance_change ... ok
test main_view::tests::theme_follows_appearance_change ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 530 filtered out; finished in 0.09s
```

전체 확인

- `cargo fmt --all`: 바뀐 것 없음
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace`(Docker 켬): 테스트 묶음 48개 모두 `ok`. 통과 1185, 실패 0, 제외 18(측정용 `#[ignore]`). app 단위·화면 테스트 `531 passed; 0 failed; 5 ignored`
  - 처음 돌린 것은 출력을 `head`로 잘라 뒤쪽 묶음이 다 돌았는지 알 수 없어 파일로 받아 다시 돌렸다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 앱은 이제 작업지시자의 OS 설정(어둡게)대로 어둡게 뜬다. 어둡게에서 운영 표시 글자(`danger` 바탕의 `danger_foreground`)를 읽기 어려운 문제가 바로 드러나므로 2단계에서 고친다.
- 3단계 화면 확인은 `DADB_PROBE_THEME`으로 두 테마를 띄운다.
