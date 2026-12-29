//! 테마, 글자 크기, 날짜와 숫자의 형식(#189): 설정 창의 `화면`에서 고르고 저장하면 바로 쓴다. 단축키는 포커스가 있는 쪽의 글자
//! 크기만 바꾼다. 형식은 보이는 글에만 쓴다.

use dadb_config::{DisplaySettings, FontSize, ThemeSetting, read_settings};
use dadb_core::{DateStyle, DigitGrouping};
use gpui_kit::component::ThemeMode;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, WindowAppearance};

use super::settings::{form, open_with_settings};
use super::{
    click, clipboard, connected, edit_sql, exists, follow, live_cell, press, run_sql, select_shown,
    settle, theme_modes,
};
use crate::fonts::{FontNames, Zoomed};
use crate::main_view::MainView;
use crate::settings::AppSettings;
use crate::settings_dialog::display::Item;

/// `fake rows`의 열.
const PRICE: usize = 7;
const BIRTH_DATE: usize = 8;

fn open_display(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "settings-open");
    cx.run_until_parked();
    click(cx, handle, "settings-section-display");
    cx.run_until_parked();
}

fn choose(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    item: Item,
    label: &str,
) {
    let form = form(cx, view);
    cx.update_window(handle, |_, window, cx| {
        form.update(cx, |form, cx| form.choose_display(item, label, window, cx));
    })
    .unwrap();
    cx.run_until_parked();
}

fn save(cx: &mut TestAppContext, handle: AnyWindowHandle) {
    click(cx, handle, "settings-save");
    settle(cx, |cx| !exists(cx, handle, "settings-save"));
}

fn display(cx: &mut TestAppContext) -> DisplaySettings {
    cx.update(|cx| AppSettings::display(cx))
}

/// 고른 것은 저장할 때 바로 쓰고 파일에 남는다. 복사한 글은 형식을 바꾸기 전과 같다.
#[gpui_kit::test]
fn chosen_formats_are_shown_and_not_copied(cx: &mut TestAppContext) {
    let (handle, view, _, fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    let date = live_cell(cx, &view, 0, BIRTH_DATE).unwrap();
    let price = live_cell(cx, &view, 0, PRICE).unwrap();
    let [year, month, day] = date.split('-').collect::<Vec<_>>()[..] else {
        panic!("{date}");
    };

    open_display(cx, handle);
    choose(cx, handle, &view, Item::Date, "31/12/2026");
    choose(cx, handle, &view, Item::Digits, "1,234,567.5");
    assert_eq!(
        live_cell(cx, &view, 0, BIRTH_DATE).as_ref(),
        Some(&date),
        "저장하기 전에는 그대로다"
    );
    save(cx, handle);

    assert_eq!(
        live_cell(cx, &view, 0, BIRTH_DATE),
        Some(format!("{day}/{month}/{year}"))
    );
    let grouped = live_cell(cx, &view, 0, PRICE).unwrap();
    assert!(grouped.contains(','), "{grouped}");
    assert_eq!(grouped.replace(',', ""), price);
    for (col, plain) in [(BIRTH_DATE, date), (PRICE, price)] {
        select_shown(cx, handle, &view, |table, cx| {
            table.set_selected_cell(0, col, cx);
        });
        press(cx, handle, "ctrl-c");
        assert_eq!(clipboard(cx), Some(plain));
    }
    let saved = read_settings(fx.dir.path()).settings.display.format;
    assert_eq!(
        (saved.date, saved.digits),
        (DateStyle::DayFirst, DigitGrouping::Comma)
    );
}

/// 고른 테마는 OS가 바뀌어도 그대로다. 취소하면 아무것도 바뀌지 않는다. 시스템 설정 따르기로 되돌리면 OS를 다시 따른다.
#[gpui_kit::test]
fn chosen_theme_wins_over_the_system(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_with_settings(cx, "version = 8\n");
    follow(cx, handle, &view, WindowAppearance::Light);
    open_display(cx, handle);
    choose(cx, handle, &view, Item::Theme, "어둡게");
    click(cx, handle, "settings-cancel");
    cx.run_until_parked();
    assert_eq!(theme_modes(cx).0, ThemeMode::Light);

    open_display(cx, handle);
    choose(cx, handle, &view, Item::Theme, "어둡게");
    save(cx, handle);
    assert_eq!(theme_modes(cx), (ThemeMode::Dark, ThemeMode::Dark));
    assert_eq!(
        read_settings(fx.dir.path()).settings.display.theme,
        ThemeSetting::Dark
    );
    follow(cx, handle, &view, WindowAppearance::Light);
    assert_eq!(theme_modes(cx).0, ThemeMode::Dark);

    open_display(cx, handle);
    choose(cx, handle, &view, Item::Theme, "시스템 설정 따르기");
    save(cx, handle);
    follow(cx, handle, &view, WindowAppearance::Light);
    assert_eq!(theme_modes(cx).0, ThemeMode::Light);
}

/// 단축키는 포커스가 있는 쪽만 바꾸고 설정 파일에 남긴다. 기본 크기로 되돌리면 파일에 크기가 없다.
#[gpui_kit::test]
fn size_keys_change_the_focused_side(cx: &mut TestAppContext) {
    let (handle, view, _, fx) = connected(cx);
    run_sql(cx, handle, &view, "fake rows 10");
    edit_sql(cx, handle, &view, "select 1", 0);

    press(cx, handle, "ctrl-=");
    press(cx, handle, "ctrl-=");
    assert_eq!(display(cx).editor.size, FontSize::new(15));
    assert_eq!(display(cx).results.size, None);

    select_shown(cx, handle, &view, |table, cx| {
        table.set_selected_cell(0, 0, cx);
    });
    press(cx, handle, "ctrl--");
    assert_eq!(display(cx).results.size, FontSize::new(13));
    assert_eq!(display(cx).editor.size, FontSize::new(15));
    settle(cx, |_| {
        read_settings(fx.dir.path()).settings.display.results.size == FontSize::new(13)
    });

    press(cx, handle, "ctrl-0");
    assert_eq!(display(cx).results.size, None);
    settle(cx, |_| {
        let saved = read_settings(fx.dir.path()).settings.display;
        saved.results.size.is_none() && saved.editor.size == FontSize::new(15)
    });
}

/// 크기는 설정 창에서도 고른다. 이 PC에 없는 글꼴이면 알리고, 고른 이름은 지우지 않는다.
#[gpui_kit::test]
fn missing_font_is_told_and_kept(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_with_settings(
        cx,
        "version = 8\n\n[display]\neditor_font = \"없는 글꼴\"\n",
    );
    open_display(cx, handle);
    settle(cx, |cx| cx.update(|cx| FontNames::get(cx).is_some()));
    settle(cx, |cx| exists(cx, handle, "settings-editor-font-missing"));
    assert!(!exists(cx, handle, "settings-results-font-missing"));

    choose(cx, handle, &view, Item::Size(Zoomed::Editor), "20");
    save(cx, handle);
    let saved = read_settings(fx.dir.path()).settings.display.editor;
    assert_eq!(saved.family.as_deref(), Some("없는 글꼴"));
    assert_eq!(saved.size, FontSize::new(20));

    open_display(cx, handle);
    choose(cx, handle, &view, Item::Font(Zoomed::Editor), "기본 글꼴");
    cx.run_until_parked();
    assert!(!exists(cx, handle, "settings-editor-font-missing"));
}
