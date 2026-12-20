# Task #66 1단계 보고서: 값 보기 함수

| 항목 | 값 |
|---|---|
| 이슈 | #66 |
| 브랜치 | `task/66-value-panel` |
| 마일스톤 | P2 |
| 수행계획서 | [task_66.md](../plans/task_66.md) |
| 구현계획서 | [task_66_impl.md](../plans/task_66_impl.md) |
| 작성일 | 2026-12-10 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08)로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- `crates/core/src/value/view.rs`(새 파일): 값 패널에 보일 값 글자를 만드는 순수 함수
  - `ValueView::of(value, db_type, zone, limits)`: `Null`, `Empty(크기)`, `Shown(ShownValue)`로 나눈다.
    - `ShownValue`: 원문(`raw`), 정리한 글(`pretty`), 형식(`ViewFormat::Text|Json|Xml|Hex`), 전체 크기(`ValueSize::Chars|Bytes`), 잘랐는지(`truncated`)
    - JSON 값이거나 글자가 `{`·`[`로 시작하면 JSON 정리를 해 본다. 열 타입이 `xml`이거나 글자가 `<`로 시작하면 XML 정리를 해 본다. 읽히지 않으면 원문만 둔다.
    - 바이트열은 16진 덤프다. 그 밖의 값(수, 날짜, 배열 등)은 `write_plain` 글자다.
    - 한도(`VIEW_LIMITS`: 글자 1 MiB, 바이트 64 KiB)를 넘으면 앞부분만(글자 경계, `floor_char_boundary`) 만들고 정리하지 않는다.
  - `pretty_json`: 글자를 한 번 훑으며 괄호·쉼표 뒤에 줄을 바꾸고 두 칸씩 들여 쓴다. 키 순서, 수 표기, 문자열은 그대로다. 괄호 짝, 닫히지 않은 문자열, 최상위 값 뒤의 글자를 보면 `None`.
  - `pretty_xml`: 태그(따옴표 안의 `>`는 건너뜀), 주석, CDATA, 처리 지시, 선언으로 나눠 들여 쓴다. 글자만 든 요소와 바로 닫는 요소는 한 줄이다. 닫는 태그가 맞지 않거나 닫히지 않으면 `None`.
  - `hex_dump`: `hexdump -C` 꼴(주소, 16바이트, 글자 칸)
- `crates/core/src/value.rs`, `crates/core/src/lib.rs`: 모듈과 내보내기

## 2. 계획과 달라진 점

- **빈 값을 `Empty(ValueSize)`로 했다.** 계획은 빈 문자열만 `Empty`였다. 빈 바이트열도 NULL과 가려야 해서 크기 종류(글자·바이트)를 함께 든다. 화면은 "빈 문자열", "빈 바이트열"로 알린다.
- **`Value::Other`(PostgreSQL `xml` 등)도 글자 값처럼 다룬다.** XML 열이 `Other`로 오기 때문이다.

## 3. 테스트와 확인 결과

TDD 순서: 테스트만 넣은 뒤 `cargo test -p dadb-core view` → 컴파일 오류 59개(`pretty_json`, `ValueView` 등이 없다). 구현한 뒤:

```
test value::view::tests::bytes_are_shown_as_hex ... ok
test value::view::tests::broken_json_is_refused ... ok
test value::view::tests::broken_xml_is_refused ... ok
test value::view::tests::hex_dump_has_offset_bytes_and_text ... ok
test value::view::tests::json_keeps_order_numbers_and_strings ... ok
test value::view::tests::json_object_and_array_are_indented ... ok
test value::view::tests::json_scalar_is_kept ... ok
test value::view::tests::json_value_and_json_text_are_pretty ... ok
test value::view::tests::json_whitespace_is_rewritten ... ok
test value::view::tests::large_values_are_cut ... ok
test value::view::tests::null_and_empty_are_told_apart ... ok
test value::view::tests::other_values_use_plain_text ... ok
test value::view::tests::text_keeps_line_breaks ... ok
test value::view::tests::xml_elements_are_indented ... ok
test value::view::tests::xml_mixed_content_gets_own_lines ... ok
test value::view::tests::xml_quotes_and_cdata_are_kept ... ok
test value::view::tests::xml_type_and_xml_text_are_pretty ... ok
test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 220 filtered out
```

(위 목록은 `view`가 이름에 든 테스트 20개 가운데 이 모듈의 17개다.)

전체 확인:

```
cargo fmt --all                                         → 바뀐 것 없음
cargo clippy --workspace --all-targets -- -D warnings   → 경고 없음
cargo test --workspace                                  → 테스트 바이너리 50개, 1476 통과, 0 실패, 19 무시(측정용)
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계 패널은 `ValueView::of`를 백그라운드에서 부르고, `pretty`가 있으면 정리한 글을 먼저 보인다(`원문`으로 바꿀 수 있다).
- 한도(1 MiB, 64 KiB)는 2단계에서 패널을 여는 시간을 재서 바꿀 수 있다. 바꾸면 `VIEW_LIMITS`만 고친다.
