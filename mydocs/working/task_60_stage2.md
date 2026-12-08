# Task #60 2단계 보고서: 운영 표시 글자색

| 항목 | 값 |
|---|---|
| 이슈 | #60 |
| 브랜치 | `task/60-theme-follow-os` |
| 마일스톤 | P2 |
| 수행계획서 | [task_60.md](../plans/task_60.md) |
| 구현계획서 | [task_60_impl.md](../plans/task_60_impl.md) |
| 작성일 | 2026-12-08 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`theme.rs`**
  - `MIN_TEXT_CONTRAST`(4.5, WCAG 2 AA 보통 글자)
  - `contrast_ratio(a, b)`: WCAG 2 상대 휘도로 잰 대비(1~21). 알파는 보지 않는다.
  - `readable_text(fill, preferred, fallbacks)`: 선호한 색의 대비가 기준 이상이면 그대로, 아니면 선호한 색과 후보 가운데 대비가 가장 큰 색.
  - `danger_text(theme)`: `danger` 바탕 위 글자색. 선호 `danger_foreground`, 후보 `background`·`foreground`.
- **세 곳에 썼다**: 운영 띠(`main_view.rs`), 연결 패널의 운영 태그(`connection_panel.rs`), 위험 SQL 확인 창의 운영 태그(`confirm_dialog.rs`). 지역 변수 이름은 `danger_foreground`에서 `on_danger`로 바꿨다(테마 값 그대로가 아니어서).
- **테스트**: `contrast_ratio_matches_wcag`(흰·검 21:1, 순서 무관, 같은 색 1:1, 알파 무시, 어두운 테마의 red-400 위 red-600이 1.7~1.8), `readable_text_keeps_preferred_when_enough`, `readable_text_falls_back_to_best_contrast`(후보 순서와 무관, 후보가 모두 나쁘면 선호한 색), `danger_text_is_readable_in_both_themes`(GPUI Kit 실제 두 테마에서 4.5 이상)

**실제 테마 값**(GPUI Kit 0.10.0 기본 테마, 테스트에서 잠깐 출력해 확인했다. 그 출력 코드는 남기지 않았다)

| 테마 | `danger` | `danger_foreground`(대비) | `background`(대비) | `foreground`(대비) | 고른 글자색 |
|---|---|---|---|---|---|
| 밝게 | `#ef4444` | `#fafafa`(3.60) | `#ffffff`(3.76) | `#0a0a0a`(5.26) | `#0a0a0a` |
| 어둡게 | `#f87171` | `#dc2626`(1.75) | `#0a0a0a`(7.16) | `#fafafa`(2.65) | `#0a0a0a` |

두 테마 모두 거의 검은 글자가 된다. 밝게에서는 흰 글자(3.60)가 검은 글자(5.26)로 바뀐다(수행계획서 3.3 B의 대가).

## 2. 계획과 달라진 점

- 값을 확인하려고 넣었던 임시 출력 테스트를 지울 때 바로 뒤의 `parse_probe_theme_reads_light_and_dark`까지 지워졌다. 1단계 커밋과 비교해(`git diff`) 찾아 되살렸다. 커밋에는 영향이 없다.

## 3. 테스트와 확인 결과

구현 전(RED), `cargo test -p dadb-app theme`:

```
error[E0432]: unresolved imports `super::MIN_TEXT_CONTRAST`, `super::contrast_ratio`, `super::danger_text`, `super::readable_text`
error: could not compile `dadb-app` (bin "dadb-app" test) due to 1 previous error
```

구현 뒤(GREEN), `cargo test -p dadb-app theme`:

```
test theme::tests::contrast_ratio_matches_wcag ... ok
test theme::tests::appearance_decides_without_fixed ... ok
test theme::tests::fixed_theme_wins_over_appearance ... ok
test theme::tests::parse_probe_theme_reads_light_and_dark ... ok
test theme::tests::readable_text_falls_back_to_best_contrast ... ok
test theme::tests::readable_text_keeps_preferred_when_enough ... ok
test theme::tests::danger_text_is_readable_in_both_themes ... ok
test main_view::tests::fixed_dark_theme_applies_before_first_frame ... ok
test main_view::tests::fixed_theme_ignores_appearance_change ... ok
test main_view::tests::theme_follows_appearance_change ... ok
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 530 filtered out; finished in 0.34s
```

전체 확인

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace`(Docker 켬): 테스트 묶음 48개 모두 `ok`. 통과 1189, 실패 0, 제외 18. app `535 passed; 0 failed; 5 ignored`

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 화면 확인에서 두 테마의 운영 띠·태그 글자를 픽셀 색으로 다시 잰다.
- GPUI Kit의 위험 버튼(`Button::danger()`)은 같은 `danger_foreground`를 쓸 수 있다. 3단계 화면에서 본다(수행계획서 2절 범위 밖 규칙).
