//! 한 줄 입력란. 앱의 `Input`은 모두 여기서 만든다.
//!
//! GPUI Kit은 한 줄 입력란에 붙여 넣는 글의 줄바꿈을 공백으로 바꾼다. 터미널이나 표에서 줄 끝까지 복사한 비밀번호·
//! 호스트·셀 값은 끝에 보이지 않는 공백이 남아, 연결이 실패하거나 공백이 든 값이 저장된다. 끝의 줄바꿈은 버린다(#129).

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{Entity, SharedString};

/// 끝의 줄바꿈을 버리고 붙여 넣는 한 줄 입력란.
pub fn single_line_input(state: &Entity<InputState>) -> Input {
    let target = state.clone();
    Input::new(state).on_paste(move |clipboard, window, cx| {
        let Some(line) = clipboard.text().as_deref().and_then(pasted_line) else {
            return false;
        };
        target.update(cx, |state, cx| {
            state.replace(SharedString::from(line), window, cx);
        });
        true
    })
}

/// 끝에 줄바꿈이 있는 글을 한 줄로 바꾼 것. 끝의 줄바꿈은 버리고 가운데 줄바꿈은 GPUI Kit처럼 공백 하나로 바꾼다.
/// 끝에 줄바꿈이 없으면 `None`이고, 그때는 GPUI Kit이 넣는다.
fn pasted_line(text: &str) -> Option<String> {
    let line = text.trim_end_matches(['\r', '\n']);
    (line.len() < text.len()).then(|| line.replace("\r\n", " ").replace(['\r', '\n'], " "))
}

#[cfg(test)]
mod tests {
    use super::pasted_line;

    #[test]
    fn trailing_line_breaks_are_dropped() {
        assert_eq!(pasted_line("secret\n").as_deref(), Some("secret"));
        assert_eq!(pasted_line("secret\r\n").as_deref(), Some("secret"));
        assert_eq!(pasted_line("secret\r\n\r\n").as_deref(), Some("secret"));
        assert_eq!(pasted_line("\n").as_deref(), Some(""));
    }

    #[test]
    fn spaces_the_text_had_are_kept() {
        assert_eq!(pasted_line(" p w \n").as_deref(), Some(" p w "));
    }

    #[test]
    fn inner_line_breaks_become_one_space() {
        assert_eq!(pasted_line("a\r\nb\nc\n").as_deref(), Some("a b c"));
    }

    #[test]
    fn text_without_trailing_break_is_left_to_the_input() {
        assert_eq!(pasted_line("secret"), None);
        assert_eq!(pasted_line("a\nb"), None);
        assert_eq!(pasted_line(""), None);
    }
}
