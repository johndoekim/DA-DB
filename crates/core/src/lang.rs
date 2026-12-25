//! 화면 글의 언어. 앱이 켜질 때 [`set_language`]로 한 번 정하고, 켜져 있는 동안 바꾸지 않는다.
//!
//! 글은 쓰는 자리에 두 언어를 나란히 적는다([`tr!`](crate::tr), [`tr_format!`](crate::tr_format),
//! [`Text::new`]). 한쪽을 빠뜨리면 컴파일되지 않는다. 이 셋 밖에 남은 한국어는 `tests/translations.rs`가 찾는다.
//! 문구 쓰는 법은 `mydocs/manual/ui_copy.md`에 있다.

use std::fmt;
use std::sync::atomic::{AtomicU8, Ordering};

/// 화면 글의 언어.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// 한국어
    Korean,
    /// 영어
    English,
}

impl Language {
    /// 언어 태그(`ko`, `ko-KR`, `en_US.UTF-8`)의 언어. 한국어가 아니면 모두 영어다.
    #[must_use]
    pub fn from_tag(tag: &str) -> Self {
        let primary = tag.split(['-', '_', '.']).next().unwrap_or_default();
        if primary.eq_ignore_ascii_case("ko") {
            Self::Korean
        } else {
            Self::English
        }
    }

    const fn code(self) -> u8 {
        match self {
            Self::Korean => KOREAN,
            Self::English => ENGLISH,
        }
    }
}

const KOREAN: u8 = 0;
const ENGLISH: u8 = 1;

/// 지금 언어의 [`Language::code`]. 정하기 전에는 한국어다.
static LANGUAGE: AtomicU8 = AtomicU8::new(KOREAN);

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// 테스트가 이 스레드에만 정한 언어. 테스트는 한 프로세스의 여러 스레드에서 함께 돈다.
    static FOR_THREAD: std::cell::Cell<Option<Language>> = const { std::cell::Cell::new(None) };
}

/// 지금 언어.
#[must_use]
pub fn language() -> Language {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(language) = FOR_THREAD.get() {
        return language;
    }
    // 다른 값과 순서를 맞출 것이 없는 값 하나다.
    match LANGUAGE.load(Ordering::Relaxed) {
        ENGLISH => Language::English,
        _ => Language::Korean,
    }
}

/// 앱의 언어를 정한다. 창을 열기 전에 한 번 부른다. 그 뒤에 바꾸면 이미 만든 글은 옛 언어로 남는다.
pub fn set_language(language: Language) {
    LANGUAGE.store(language.code(), Ordering::Relaxed);
}

/// `run`을 도는 동안 이 스레드의 언어를 `language`로 한다.
#[cfg(any(test, feature = "test-support"))]
pub fn with_language<T>(language: Language, run: impl FnOnce() -> T) -> T {
    /// `run`이 패닉해도 되돌린다.
    struct Restore(Option<Language>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FOR_THREAD.set(self.0);
        }
    }
    let _restore = Restore(FOR_THREAD.replace(Some(language)));
    run()
}

/// 상수로 두는 글. 쓰는 자리에서 [`Text::get`]으로 지금 언어의 글을 얻는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Text {
    korean: &'static str,
    english: &'static str,
}

impl Text {
    /// 두 언어의 글.
    #[must_use]
    pub const fn new(korean: &'static str, english: &'static str) -> Self {
        Self { korean, english }
    }

    /// 지금 언어의 글.
    #[must_use]
    pub fn get(self) -> &'static str {
        match language() {
            Language::Korean => self.korean,
            Language::English => self.english,
        }
    }
}

/// 다른 글에 끼울 때(`{LOST}: {reason}`) 지금 언어의 글로 쓴다.
impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.get())
    }
}

/// 영어의 단수와 복수. 1이면 `one`, 아니면 `many`다.
#[must_use]
pub fn plural<N: Copy + PartialEq + From<u8>>(
    count: N,
    one: &'static str,
    many: &'static str,
) -> &'static str {
    if count == N::from(1) { one } else { many }
}

/// 지금 언어의 글(`&'static str`): `tr!("먼저 연결하세요", "Connect first")`.
#[macro_export]
macro_rules! tr {
    ($korean:literal, $english:literal $(,)?) => {
        match $crate::language() {
            $crate::Language::Korean => $korean,
            $crate::Language::English => $english,
        }
    };
}

/// 값을 끼운 지금 언어의 글(`String`): `tr_format!("{n}번째 줄", "Line {n}")`. 글 뒤의 인자는 두 언어가 함께 쓴다.
///
/// 한 언어에서만 쓰는 값은 이름을 `_ko`나 `_en`으로 끝낸다. 그 밖의 이름은 두 언어에 모두 있어야 한다
/// (`tests/translations.rs`가 본다).
#[macro_export]
macro_rules! tr_format {
    ($korean:literal, $english:literal $(,)?) => {
        match $crate::language() {
            $crate::Language::Korean => ::std::format!($korean),
            $crate::Language::English => ::std::format!($english),
        }
    };
    ($korean:literal, $english:literal, $($args:tt)+) => {
        match $crate::language() {
            $crate::Language::Korean => ::std::format!($korean, $($args)+),
            $crate::Language::English => ::std::format!($english, $($args)+),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::{Language, Text, language, plural, with_language};

    #[test]
    fn tag_picks_korean_only_for_korean() {
        for tag in ["ko", "ko-KR", "KO_kr", "ko_KR.UTF-8"] {
            assert_eq!(Language::from_tag(tag), Language::Korean, "{tag}");
        }
        for tag in ["en-US", "ja-JP", "kok-IN", "C", ""] {
            assert_eq!(Language::from_tag(tag), Language::English, "{tag}");
        }
    }

    #[test]
    fn text_follows_language() {
        const LABEL: Text = Text::new("저장", "Save");
        let texts = || {
            let (line, column) = (3, 7);
            [
                crate::tr!("열기", "Open").to_owned(),
                crate::tr_format!("{line}행 {}열", "Line {line}, column {}", column),
                LABEL.get().to_owned(),
                format!("[{LABEL}]"),
            ]
        };

        assert_eq!(
            texts(),
            ["열기", "3행 7열", "저장", "[저장]"],
            "정하지 않으면 한국어다"
        );
        assert_eq!(
            with_language(Language::English, texts),
            ["Open", "Line 3, column 7", "Save", "[Save]"]
        );
        assert_eq!(language(), Language::Korean, "끝나면 되돌린다");
    }

    #[test]
    fn plural_is_singular_only_for_one() {
        let word = |count: u64| plural(count, "row", "rows");
        assert_eq!([word(0), word(1), word(2)], ["rows", "row", "rows"]);
    }
}
