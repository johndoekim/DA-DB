//! 누른 키를 받아도 되는지, 다른 명령과 겹치는지 가린다.

use std::rc::Rc;

use gpui_kit::component::kbd::Kbd;
use gpui_kit::{
    App, KeyBindingContextPredicate, KeyContext, KeybindingKeystroke, Keystroke, Modifiers,
};

use super::{CHANGEABLE, Chosen, Command, Place, SPECS, is_default, strokes_of};

/// OS가 쓰는 키. 앱에 오지 않거나, 와도 OS가 다른 일을 한다. Windows 키가 든 것은 따로 거른다.
#[cfg(not(target_os = "macos"))]
const SYSTEM_KEYS: [(Modifiers, &str); 9] = [
    (ALT, "f4"),
    (ALT, "tab"),
    (ALT, "escape"),
    (ALT, "space"),
    (ALT_SHIFT, "tab"),
    (CTRL_ALT, "tab"),
    (CTRL_ALT, "delete"),
    (CTRL, "escape"),
    (CTRL_SHIFT, "escape"),
];
#[cfg(target_os = "macos")]
const SYSTEM_KEYS: [(Modifiers, &str); 6] = [
    (CMD, "q"),
    (CMD, "h"),
    (CMD, "m"),
    (CMD, "tab"),
    (CMD, "space"),
    (CMD, "`"),
];

const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
#[cfg(not(target_os = "macos"))]
const CTRL: Modifiers = Modifiers {
    control: true,
    ..NONE
};
#[cfg(not(target_os = "macos"))]
const ALT: Modifiers = Modifiers { alt: true, ..NONE };
#[cfg(not(target_os = "macos"))]
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..CTRL };
#[cfg(not(target_os = "macos"))]
const ALT_SHIFT: Modifiers = Modifiers { shift: true, ..ALT };
#[cfg(not(target_os = "macos"))]
const CTRL_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..CTRL
};
#[cfg(target_os = "macos")]
const CMD: Modifiers = Modifiers {
    platform: true,
    ..NONE
};

/// 키를 받지 않는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// 글자를 넣거나 커서를 옮기는 키다. Ctrl이나 Alt를 함께 누르거나 기능 키를 써야 한다.
    Typing,
    /// 한글 입력기가 쓰는 키다.
    Ime,
    /// OS가 쓰는 키다.
    System,
    /// 앱이 고정해 쓰는 키다(글자 고치기, 복사와 붙여넣기, 목록 움직이기).
    Fixed,
}

/// 같은 키를 쓰는 다른 명령.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    /// 같은 자리에서 듣는다. 하나만 쓸 수 있다.
    Taken(Command),
    /// 한쪽은 창 전체, 한쪽은 `inner`에서 듣는다. 함께 쓸 수 있고, `inner`에서는 `first`가 먼저다.
    Nested { first: Command, inner: Place },
}

/// 키 문맥의 글을 읽는다.
pub(super) fn predicate(context: &str) -> Rc<KeyBindingContextPredicate> {
    KeyBindingContextPredicate::parse(context)
        .expect("코드에 적은 키 문맥이라 늘 읽힌다")
        .into()
}

/// 화면에 보일 키. 메뉴에 나오는 글과 같다.
pub fn stroke_label(stroke: &KeybindingKeystroke) -> String {
    Kbd::format(&Keystroke {
        modifiers: *stroke.modifiers(),
        key: stroke.key().to_owned(),
        key_char: None,
    })
}

/// `stroke`를 `command`의 키로 받을 수 없으면 그 까닭. `typed`는 그 키를 눌렀을 때 들어가는 글자다(있으면).
///
/// 기본 키는 늘 받는다. 앱의 기본 키에는 글자를 고치는 키를 일부러 덮은 것이 있다.
pub fn refusal(
    command: Command,
    stroke: &KeybindingKeystroke,
    typed: Option<&str>,
    cx: &App,
) -> Option<Refusal> {
    if is_default(command, stroke, cx) {
        return None;
    }
    let (modifiers, key) = (*stroke.modifiers(), stroke.key());
    if key == "space"
        && modifiers
            == (Modifiers {
                shift: true,
                ..NONE
            })
    {
        return Some(Refusal::Ime);
    }
    if is_system(modifiers, key) {
        return Some(Refusal::System);
    }
    let with_command = modifiers.control || modifiers.alt || modifiers.platform;
    // AltGr(Ctrl+Alt)로 글자를 넣는 자판이 있다.
    let writes = modifiers.control && modifiers.alt && typed.is_some();
    if (!with_command && !is_function_key(key)) || writes {
        return Some(Refusal::Typing);
    }
    let fixed = command
        .spec()
        .places()
        .any(|place| is_fixed(place, stroke, cx));
    fixed.then_some(Refusal::Fixed)
}

fn is_system(modifiers: Modifiers, key: &str) -> bool {
    let windows_key = cfg!(not(target_os = "macos")) && modifiers.platform;
    windows_key || SYSTEM_KEYS.contains(&(modifiers, key))
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number))
}

/// `place`에 포커스가 있을 때 앱이나 GPUI Kit이 고정해 쓰는 키인지. 창 전체에서 듣는 명령은 에디터에서도 들어야 한다.
fn is_fixed(place: Place, stroke: &KeybindingKeystroke, cx: &App) -> bool {
    let contexts: Vec<KeyContext> = match place {
        Place::Window | Place::Editor => ["MainView", "Input mode=editor"].as_slice(),
        Place::Results => ["MainView", "ResultPanel", "DataTable"].as_slice(),
    }
    .iter()
    .map(|context| KeyContext::parse(context).expect("코드에 적은 키 문맥이라 늘 읽힌다"))
    .collect();
    cx.key_bindings().borrow().bindings().any(|binding| {
        binding.meta() != Some(CHANGEABLE)
            && matches!(binding.keystrokes(), [only] if only.inner() == stroke.inner())
            && binding
                .predicate()
                .is_none_or(|predicate| predicate.eval(&contexts))
    })
}

/// `chosen`에서 `stroke`를 이미 쓰는 다른 명령들.
pub fn overlaps(
    command: Command,
    stroke: &KeybindingKeystroke,
    chosen: &Chosen,
    cx: &App,
) -> Vec<Overlap> {
    SPECS
        .iter()
        .filter(|spec| spec.command != command)
        .filter(|spec| {
            strokes_of(spec.command, chosen, cx)
                .iter()
                .any(|other| other.inner() == stroke.inner())
        })
        .filter_map(|spec| overlap(command, spec.command))
        .collect()
}

/// 두 명령이 같은 키를 쓸 때의 관계. 듣는 자리가 서로 닿지 않으면(에디터와 결과 표) `None`이다.
pub(super) fn overlap(command: Command, other: Command) -> Option<Overlap> {
    let mine: Vec<Place> = command.spec().places().collect();
    let theirs: Vec<Place> = other.spec().places().collect();
    if mine.iter().any(|place| theirs.contains(place)) {
        return Some(Overlap::Taken(other));
    }
    let inner_of = |places: &[Place], outer: &[Place], first| {
        let inner = *places.iter().find(|place| **place != Place::Window)?;
        outer
            .contains(&Place::Window)
            .then_some(Overlap::Nested { first, inner })
    };
    inner_of(&mine, &theirs, command).or_else(|| inner_of(&theirs, &mine, other))
}
