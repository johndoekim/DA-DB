use std::collections::HashSet;

use gpui_kit::{App, KeyBinding, TestAppContext};

use super::{
    Chosen, Command, Overlap, Place, Refusal, SPECS, bindings, install, is_default, overlaps,
    refusal, shown, stroke, stroke_label, strokes_of, with_key,
};
use crate::settings::AppSettings;

fn ready(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install(cx);
    });
}

fn chosen(entries: &[(&str, &[&str])]) -> Chosen {
    entries
        .iter()
        .map(|(id, keys)| {
            let keys = keys.iter().map(|key| (*key).to_owned()).collect();
            ((*id).to_owned(), keys)
        })
        .collect()
}

fn choose(entries: &[(&str, &[&str])], cx: &mut App) {
    let mut settings = AppSettings::get(cx).settings;
    settings.shortcuts = chosen(entries);
    AppSettings::set(settings, cx);
}

fn refused(command: Command, key: &str, cx: &App) -> Option<Refusal> {
    let stroke = stroke(key, cx).unwrap_or_else(|| panic!("{key}를 읽지 못했다"));
    refusal(command, &stroke, None, cx)
}

/// 명령마다 표에 한 줄이고, 파일에 적는 이름이 겹치지 않고, 기본 키를 모두 읽는다.
#[gpui_kit::test]
fn table_is_complete(cx: &mut TestAppContext) {
    ready(cx);
    let commands: HashSet<_> = SPECS.iter().map(|spec| spec.command).collect();
    let ids: HashSet<_> = SPECS.iter().map(|spec| spec.id).collect();
    assert_eq!(commands.len(), SPECS.len());
    assert_eq!(ids.len(), SPECS.len());
    cx.update(|cx| {
        for spec in &SPECS {
            assert_eq!(spec.command.spec().id, spec.id);
            for key in spec.defaults {
                assert!(stroke(key, cx).is_some(), "{}: {key}", spec.id);
            }
        }
    });
}

/// 기본 키는 같은 자리에서 서로 겹치지 않는다.
#[gpui_kit::test]
fn defaults_do_not_collide(cx: &mut TestAppContext) {
    ready(cx);
    cx.update(|cx| {
        let none = Chosen::new();
        for spec in &SPECS {
            for key in strokes_of(spec.command, &none, cx) {
                let taken: Vec<_> = overlaps(spec.command, &key, &none, cx)
                    .into_iter()
                    .filter(|overlap| matches!(overlap, Overlap::Taken(_)))
                    .collect();
                assert_eq!(taken, [], "{} {}", spec.id, stroke_label(&key));
                assert_eq!(refusal(spec.command, &key, None, cx), None, "{}", spec.id);
            }
        }
    });
}

#[gpui_kit::test]
fn keys_that_do_other_work_are_refused(cx: &mut TestAppContext) {
    ready(cx);
    cx.update(|cx| {
        let cases = [
            ("a", Refusal::Typing),
            ("shift-a", Refusal::Typing),
            ("enter", Refusal::Typing),
            ("shift-space", Refusal::Ime),
            ("alt-f4", Refusal::System),
            ("ctrl-escape", Refusal::System),
            ("win-r", Refusal::System),
            ("ctrl-z", Refusal::Fixed),
            ("ctrl-v", Refusal::Fixed),
        ];
        for (key, expected) in cases {
            assert_eq!(refused(Command::RunAll, key, cx), Some(expected), "{key}");
        }
        for key in ["ctrl-r", "alt-r", "f9", "shift-f9", "ctrl-alt-r"] {
            assert_eq!(refused(Command::RunAll, key, cx), None, "{key}");
        }
        // 결과 표에서만 듣는 명령은 결과 표의 고정한 키를 피한다.
        assert_eq!(refused(Command::EditCell, "ctrl-z", cx), None);
        assert_eq!(
            refused(Command::EditCell, "ctrl-c", cx),
            None,
            "이 시험에는 결과 표의 고정한 키를 묶지 않았다"
        );
        // AltGr로 글자를 넣는 자판에서는 글자가 먼저다.
        let euro = stroke("ctrl-alt-e", cx).unwrap();
        assert_eq!(
            refusal(Command::RunAll, &euro, Some("€"), cx),
            Some(Refusal::Typing)
        );
    });
}

#[gpui_kit::test]
fn overlaps_depend_on_where_the_key_is_heard(cx: &mut TestAppContext) {
    ready(cx);
    cx.update(|cx| {
        let none = Chosen::new();
        let on = |command, key| overlaps(command, &stroke(key, cx).unwrap(), &none, cx);
        assert_eq!(
            on(Command::RunAll, "ctrl-o"),
            [Overlap::Taken(Command::OpenFile)]
        );
        // F4는 에디터와 결과 표가 저마다 쓴다. 둘은 만나지 않는다.
        assert_eq!(
            on(Command::EditCell, "f4"),
            [Overlap::Taken(Command::LinkedRows)]
        );
        // 창 전체의 명령과 안쪽 자리의 명령은 함께 쓸 수 있고 안쪽이 먼저다.
        assert_eq!(
            on(Command::RunAll, "f2"),
            [Overlap::Nested {
                first: Command::EditCell,
                inner: Place::Results
            }]
        );
        assert_eq!(
            on(Command::EditCell, "ctrl-o"),
            [Overlap::Nested {
                first: Command::EditCell,
                inner: Place::Results
            }]
        );
    });
}

/// 바꾼 명령만 새 키를 쓴다. 모르는 이름과 읽을 수 없는 키는 쓰지 않고, 빈 목록은 키를 지운 것이다.
#[gpui_kit::test]
fn chosen_keys_replace_defaults(cx: &mut TestAppContext) {
    ready(cx);
    cx.update(|cx| {
        assert_eq!(shown(Command::RunAll, cx).as_deref(), Some("Alt+X"));
        choose(
            &[
                ("sql.run_all", &["ctrl-shift-x"]),
                ("tab.close", &[]),
                ("window.history", &["hyper-x"]),
                ("later.thing", &["ctrl-l"]),
            ],
            cx,
        );
        assert_eq!(shown(Command::RunAll, cx).as_deref(), Some("Ctrl+Shift+X"));
        assert_eq!(shown(Command::CloseTab, cx), None);
        assert_eq!(with_key("탭 닫기", Command::CloseTab, cx), "탭 닫기");
        assert_eq!(
            with_key("실행 기록", Command::History, cx),
            "실행 기록(Ctrl+Shift+H)"
        );
        assert!(is_default(
            Command::RunAll,
            &stroke("alt-x", cx).unwrap(),
            cx
        ));
    });
}

/// 다시 묶어도 키맵이 불어나지 않고, 고정한 키는 남는다.
#[gpui_kit::test]
fn rebinding_replaces_only_our_keys(cx: &mut TestAppContext) {
    ready(cx);
    cx.update(|cx| {
        let count = |cx: &App| cx.key_bindings().borrow().bindings().len();
        let (all, ours) = (count(cx), bindings(&Chosen::new(), cx).len());
        cx.bind_keys([KeyBinding::new("ctrl-f12", super::view::NewSql, None)]);
        for key in ["ctrl-1", "ctrl-2", "ctrl-3"] {
            choose(&[("sql.run_all", &[key])], cx);
        }
        cx.defer(|_| {});
        assert!(ours > SPECS.len());
        assert!(count(cx) >= all);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let map = cx.key_bindings();
        let map = map.borrow();
        let heard = |key: &str| {
            let key = stroke(key, cx).unwrap();
            map.bindings()
                .filter(|binding| binding.keystrokes()[0].inner() == key.inner())
                .count()
        };
        assert_eq!((heard("ctrl-1"), heard("ctrl-3")), (0, 1));
        assert_eq!(heard("alt-x"), 0);
        assert_eq!(heard("ctrl-f12"), 1);
    });
}
