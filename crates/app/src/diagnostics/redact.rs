//! 패닉 메시지에서 값이 섞일 수 있는 부분 빼기.
//!
//! 패닉 메시지에는 값이 들어간다. 글자를 잘못 자르면 그 글자가, `unwrap()`이면 에러의 글(서버가 준 행의 값일 수 있다)이
//! 들어간다. 그래서 **아는 메시지만** 남긴다. 코드에 적힌 고정 글은 그대로, 표준 라이브러리와 GPUI의 메시지는 [`KNOWN`]의
//! 틀에 맞는 데까지만 남기고, 모르는 메시지는 통째로 뺀다. 소스의 자리(파일과 줄)는 따로 남으므로 어느 메시지였는지는
//! 코드에서 찾을 수 있다.

use std::any::Any;

/// 뺀 자리에 적는 글.
const HIDDEN: &str = "(값이 섞일 수 있어 뺐다)";

/// 아는 메시지의 틀. `#`은 숫자다. 틀 뒤에 글이 더 있으면 그 글은 뺀다.
const KNOWN: &[&str] = &[
    "index out of bounds: the len is # but the index is #",
    "range start index # out of range for slice of length #",
    "range end index # out of range for slice of length #",
    "slice index starts at # but ends at #",
    "start byte index # is not a char boundary",
    "end byte index # is not a char boundary",
    "start byte index # is out of bounds for string of length #",
    "end byte index # is out of bounds for string of length #",
    "byte range starts at # but ends at #",
    "removal index (is #) should be < len (is #)",
    "insertion index (is #) should be <= len (is #)",
    "swap_remove index (is #) should be < len (is #)",
    "copy_from_slice: source slice length (#) does not match destination slice length (#)",
    "overflow when subtracting durations",
    "overflow when adding duration to instant",
    "overflow when subtracting duration from instant",
    "RefCell already borrowed",
    "RefCell already mutably borrowed",
    "called `Result::unwrap()` on an `Err` value",
    "called `Result::unwrap_err()` on an `Ok` value",
    "assertion `left == right` failed",
    "assertion `left != right` failed",
    "internal error: entered unreachable code",
];

/// 기록에 남길 패닉 메시지.
pub fn panic_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        // 코드에 적힌 글이라 실행 중의 값이 없다.
        return (*text).to_owned();
    }
    payload
        .downcast_ref::<String>()
        .map_or_else(|| HIDDEN.to_owned(), |text| known_text(text))
}

fn known_text(text: &str) -> String {
    if is_double_lease(text) {
        return text.to_owned();
    }
    let kept = KNOWN
        .iter()
        .filter_map(|template| matched_len(template, text))
        .max()
        .unwrap_or_default();
    match text.split_at_checked(kept) {
        Some((known, "")) => known.to_owned(),
        Some((known, _)) if !known.is_empty() => format!("{known} {HIDDEN}"),
        _ => HIDDEN.to_owned(),
    }
}

/// `text`의 앞부분이 `template`에 맞으면 맞은 길이.
fn matched_len(template: &str, text: &str) -> Option<usize> {
    let mut rest = text;
    for (at, literal) in template.split('#').enumerate() {
        if at > 0 {
            let number = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            if number.len() == rest.len() {
                return None;
            }
            rest = number;
        }
        rest = rest.strip_prefix(literal)?;
    }
    Some(text.len() - rest.len())
}

/// 갱신 중인 엔티티를 다시 읽거나 고친 GPUI의 패닉. 가운데에는 타입 이름만 온다. 어느 뷰인지 알려 주므로 남긴다.
fn is_double_lease(text: &str) -> bool {
    ["cannot read ", "cannot update "]
        .iter()
        .find_map(|start| text.strip_prefix(start))
        .and_then(|rest| rest.strip_suffix(" while it is already being updated"))
        .is_some_and(|name| {
            name.contains("::")
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_:<>, &()[]".contains(c))
        })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::hint::black_box;
    use std::panic::{UnwindSafe, catch_unwind, panic_any};

    use super::{HIDDEN, panic_text};

    /// `job`이 낸 패닉의 기록 글. 메시지를 손으로 적지 않고 실제 패닉에서 얻어, 표준 라이브러리의 글이 바뀌면 알게 한다.
    fn text_of(job: impl FnOnce() + UnwindSafe) -> String {
        panic_text(&*catch_unwind(job).unwrap_err())
    }

    /// 숫자만 드는 표준 메시지는 그대로 남는다.
    #[test]
    fn messages_with_only_numbers_are_kept() {
        let five = black_box(5_usize);
        let texts = [
            text_of(move || {
                black_box(vec![1, 2][five]);
            }),
            text_of(move || {
                black_box(&vec![1, 2][five..]);
            }),
            text_of(move || {
                black_box(&vec![1, 2][..five]);
            }),
            text_of(move || {
                vec![1].remove(five);
            }),
            text_of(|| {
                let cell = RefCell::new(1);
                let _first = cell.borrow_mut();
                let _second = cell.borrow_mut();
            }),
        ];
        assert_eq!(
            texts,
            [
                "index out of bounds: the len is 2 but the index is 5",
                "range start index 5 out of range for slice of length 2",
                "range end index 5 out of range for slice of length 2",
                "removal index (is 5) should be < len (is 1)",
                "RefCell already borrowed",
            ]
        );
    }

    /// 글자를 잘못 자른 패닉에는 그 글자가 들어 있다. 앞의 숫자까지만 남긴다.
    #[test]
    fn sliced_text_is_removed() {
        let one = black_box(1_usize);
        let text = text_of(move || {
            black_box(&"비밀번호"[one..]);
        });
        assert_eq!(
            text,
            format!("start byte index 1 is not a char boundary {HIDDEN}")
        );
    }

    /// 에러의 글은 남지 않는다. 서버의 에러에는 행의 값이 들어 있다.
    #[test]
    fn error_text_is_removed() {
        let error = || Err::<(), _>("Key (email)=(kim@example.com) already exists");
        assert_eq!(
            text_of(move || error().unwrap()),
            format!("called `Result::unwrap()` on an `Err` value {HIDDEN}")
        );
        assert_eq!(text_of(move || error().expect("늘 된다")), HIDDEN);
        // 값으로 시작하는 메시지는 어디까지가 값인지 모른다.
        assert_eq!(text_of(move || panic!("{}", error().unwrap_err())), HIDDEN);
        assert_eq!(
            text_of(|| assert_eq!(black_box("secret"), "other")),
            format!("assertion `left == right` failed {HIDDEN}")
        );
    }

    #[test]
    fn fixed_text_is_kept_and_unknown_payload_is_hidden() {
        assert_eq!(text_of(|| panic!("고정한 글: 그대로")), "고정한 글: 그대로");
        assert_eq!(
            text_of(|| {
                black_box(None::<u8>).unwrap();
            }),
            "called `Option::unwrap()` on a `None` value"
        );
        assert_eq!(text_of(|| panic_any(7_u8)), HIDDEN);
    }

    #[test]
    fn double_lease_keeps_only_type_names() {
        let lease = |name: &str| {
            let name = name.to_owned();
            text_of(move || panic!("cannot update {name} while it is already being updated"))
        };
        assert_eq!(
            lease("dadb_app::main_view::MainView"),
            "cannot update dadb_app::main_view::MainView while it is already being updated"
        );
        assert_eq!(lease("user's note"), HIDDEN);
    }
}
