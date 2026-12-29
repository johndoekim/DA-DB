//! 설정 창의 `화면`(#189). 테마, SQL 에디터와 결과 표의 글꼴과 크기, 날짜와 숫자의 형식을 고른다.
//!
//! 고친 것은 창의 [저장]을 눌러야 쓴다. 이 PC의 글꼴 목록은 이 묶음을 처음 열 때 읽는다([`FontNames::load`]).

use std::iter::once;

use dadb_config::{DisplaySettings, FontSize, ThemeSetting};
use dadb_core::{
    Date, DateStyle, DigitGrouping, DisplayFormat, FixedOffset, Text, Value, tr, tr_format,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};

use crate::fonts::{EDITOR_SIZE, FontNames, RESULTS_SIZE, Zoomed, font_of, font_of_mut};

type Choices = SearchableVec<SharedString>;
type Choice = SelectState<Choices>;

const FONT_WIDTH: Pixels = px(220.);
const SIZE_WIDTH: Pixels = px(130.);

/// 줄 앞에 적는 이름의 너비.
const NAME_WIDTH: Pixels = px(90.);

const FORMAT_HELP: Text = Text::new(
    "결과 표와 값 패널에 보이는 글만 바꿉니다. 복사, 편집, 필터, 내보내기에는 쓰지 않습니다",
    "Changes only what the results and the value panel show. Copying, editing, filtering and exporting are not affected",
);

/// 고르는 항목 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Theme,
    Font(Zoomed),
    Size(Zoomed),
    Date,
    Digits,
}

impl Item {
    /// 화면에 보이는 순서.
    const ALL: [Self; 7] = [
        Self::Theme,
        Self::Font(Zoomed::Editor),
        Self::Size(Zoomed::Editor),
        Self::Font(Zoomed::Results),
        Self::Size(Zoomed::Results),
        Self::Date,
        Self::Digits,
    ];

    const fn id(self) -> &'static str {
        match self {
            Self::Theme => "settings-theme",
            Self::Font(Zoomed::Editor) => "settings-editor-font",
            Self::Size(Zoomed::Editor) => "settings-editor-size",
            Self::Font(Zoomed::Results) => "settings-results-font",
            Self::Size(Zoomed::Results) => "settings-results-size",
            Self::Date => "settings-date",
            Self::Digits => "settings-digits",
        }
    }

    /// 화면을 읽어 주는 이름.
    fn name(self) -> &'static str {
        match self {
            Self::Theme => tr!("테마", "Theme"),
            Self::Font(Zoomed::Editor) => tr!("SQL 에디터 글꼴", "SQL editor font"),
            Self::Size(Zoomed::Editor) => tr!("SQL 에디터 글자 크기", "SQL editor text size"),
            Self::Font(Zoomed::Results) => tr!("결과 표 글꼴", "Results font"),
            Self::Size(Zoomed::Results) => tr!("결과 표 글자 크기", "Results text size"),
            Self::Date => tr!("날짜 형식", "Date format"),
            Self::Digits => tr!("천 단위 구분", "Thousands separator"),
        }
    }

    /// 고를 수 있는 것과, 그것을 골랐을 때의 설정.
    fn options(self, current: &DisplaySettings, cx: &App) -> Vec<(SharedString, DisplaySettings)> {
        let with = |label: SharedString, change: &dyn Fn(&mut DisplaySettings)| {
            let mut settings = current.clone();
            change(&mut settings);
            (label, settings)
        };
        match self {
            Self::Theme => [
                ThemeSetting::System,
                ThemeSetting::Light,
                ThemeSetting::Dark,
            ]
            .into_iter()
            .map(|theme| with(theme_label(theme).into(), &|to| to.theme = theme))
            .collect(),
            Self::Font(target) => families(current, target, cx)
                .into_iter()
                .map(|family| {
                    let label = family
                        .clone()
                        .unwrap_or_else(|| tr!("기본 글꼴", "Default font").into());
                    with(label, &|to| {
                        font_of_mut(to, target).family = family.as_ref().map(ToString::to_string);
                    })
                })
                .collect(),
            Self::Size(target) => once(None)
                .chain((FontSize::MIN.get()..=FontSize::MAX.get()).map(FontSize::new))
                .map(|size| {
                    with(size_label(size, target), &|to| {
                        font_of_mut(to, target).size = size;
                    })
                })
                .collect(),
            Self::Date => DateStyle::ALL
                .into_iter()
                .map(|date| with(date_example(date), &|to| to.format.date = date))
                .collect(),
            Self::Digits => DigitGrouping::ALL
                .into_iter()
                .map(|digits| with(digits_example(digits), &|to| to.format.digits = digits))
                .collect(),
        }
    }
}

fn theme_label(theme: ThemeSetting) -> &'static str {
    match theme {
        ThemeSetting::System => tr!("시스템 설정 따르기", "Use system setting"),
        ThemeSetting::Light => tr!("밝게", "Light"),
        ThemeSetting::Dark => tr!("어둡게", "Dark"),
    }
}

/// 고를 수 있는 글꼴. `None`은 앱의 기본 글꼴이다. 지금 고른 글꼴은 목록에 없어도(아직 읽지 않았거나 이 PC에 없음) 넣는다.
fn families(current: &DisplaySettings, target: Zoomed, cx: &App) -> Vec<Option<SharedString>> {
    let names = FontNames::get(cx).unwrap_or_default();
    let chosen = font_of(current, target)
        .family
        .clone()
        .map(SharedString::from)
        .filter(|chosen| !names.contains(chosen));
    once(None)
        .chain(chosen.map(Some))
        .chain(names.iter().cloned().map(Some))
        .collect()
}

fn size_label(size: Option<FontSize>, target: Zoomed) -> SharedString {
    let Some(size) = size else {
        let default = match target {
            Zoomed::Editor => EDITOR_SIZE,
            Zoomed::Results => RESULTS_SIZE,
        };
        return tr_format!("기본({default})", "Default ({default})").into();
    };
    size.get().to_string().into()
}

/// 형식을 쓴 보기. 결과 표가 보이는 글과 같은 길로 만든다.
fn example(value: &Value, format: DisplayFormat) -> SharedString {
    value
        .display_with(usize::MAX, &FixedOffset::UTC, format)
        .into()
}

fn date_example(date: DateStyle) -> SharedString {
    // 31일이라 어느 쪽이 날인지 보면 안다.
    let day = Date::from_ymd(2026, 12, 31).map_or(Value::Null, Value::Date);
    example(
        &day,
        DisplayFormat {
            date,
            ..DisplayFormat::default()
        },
    )
}

fn digits_example(digits: DigitGrouping) -> SharedString {
    example(
        &Value::Decimal("1234567.5".into()),
        DisplayFormat {
            digits,
            ..DisplayFormat::default()
        },
    )
}

/// 고르는 상자에 넣을 목록과 지금 고른 자리.
fn choices(item: Item, current: &DisplaySettings, cx: &App) -> (Choices, Option<IndexPath>) {
    let options = item.options(current, cx);
    let chosen = options
        .iter()
        .position(|(_, settings)| settings == current)
        .map(IndexPath::new);
    let labels: Vec<SharedString> = options.into_iter().map(|(label, _)| label).collect();
    (SearchableVec::new(labels), chosen)
}

/// `화면`의 내용.
pub struct DisplayForm {
    draft: DisplaySettings,
    selects: Vec<(Item, Entity<Choice>)>,
    _subscriptions: Vec<Subscription>,
}

impl DisplayForm {
    pub fn new(draft: DisplaySettings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::with_capacity(Item::ALL.len() + 1);
        let selects = Item::ALL
            .into_iter()
            .map(|item| {
                let (labels, chosen) = choices(item, &draft, cx);
                let select = cx.new(|cx| {
                    SelectState::new(labels, chosen, window, cx)
                        .searchable(matches!(item, Item::Font(_)))
                });
                subscriptions.push(cx.subscribe(
                    &select,
                    move |form, _, event: &SelectEvent<Choices>, cx| {
                        if let SelectEvent::Confirm(Some(label)) = event {
                            form.pick(item, label, cx);
                        }
                    },
                ));
                (item, select)
            })
            .collect();
        subscriptions.push(
            cx.observe_global_in::<FontNames>(window, |form, window, cx| {
                form.refill(|item| matches!(item, Item::Font(_)), window, cx);
            }),
        );
        Self {
            draft,
            selects,
            _subscriptions: subscriptions,
        }
    }

    /// 다 읽은 설정으로 바꾼다.
    pub fn set(&mut self, draft: DisplaySettings, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = draft;
        self.refill(|_| true, window, cx);
    }

    /// 저장할 설정.
    pub fn settings(&self) -> &DisplaySettings {
        &self.draft
    }

    fn pick(&mut self, item: Item, label: &SharedString, cx: &mut Context<Self>) {
        let options = item.options(&self.draft, cx);
        if let Some((_, settings)) = options.into_iter().find(|(name, _)| name == label) {
            self.draft = settings;
            cx.notify();
        }
    }

    /// `which`인 항목의 목록과 고른 자리를 다시 넣는다.
    fn refill(&self, which: impl Fn(Item) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        for (item, select) in self.selects.iter().filter(|(item, _)| which(*item)) {
            let (labels, chosen) = choices(*item, &self.draft, cx);
            select.update(cx, |select, cx| {
                select.set_items(labels, window, cx);
                select.set_selected_index(chosen, window, cx);
            });
        }
        cx.notify();
    }

    /// 상자에서 `label`을 고른 것처럼 한다. 고를 때처럼 `Confirm`을 보내 실제와 같은 구독으로 받는다.
    #[cfg(test)]
    pub fn choose(&self, item: Item, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        let label = SharedString::from(label.to_owned());
        let (_, select) = self
            .selects
            .iter()
            .find(|(each, _)| *each == item)
            .expect("항목마다 상자가 있다");
        select.update(cx, |select, cx| {
            select.set_selected_value(&label, window, cx);
            assert!(select.selected_value().is_some(), "{label}이 목록에 없다");
            cx.emit(SelectEvent::Confirm(Some(label)));
        });
    }

    fn render_select(&self, item: Item, width: Pixels) -> impl IntoElement + use<> {
        let select = self
            .selects
            .iter()
            .find(|(each, _)| *each == item)
            .map(|(_, select)| {
                Select::new(select)
                    .id(item.id())
                    .accessibility_label(item.name())
                    .search_placeholder(tr!("글꼴 찾기", "Find a font"))
            });
        div().w(width).flex_none().children(select)
    }

    /// 글꼴과 크기를 고르는 줄. 고른 글꼴이 이 PC에 없으면 알린다.
    fn render_font(
        &self,
        name: &'static str,
        target: Zoomed,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let missing = font_of(&self.draft, target)
            .family
            .as_deref()
            .is_some_and(|family| FontNames::installed(family, cx) == Some(false));
        v_flex()
            .gap_0p5()
            .child(
                row(name)
                    .child(self.render_select(Item::Font(target), FONT_WIDTH))
                    .child(self.render_select(Item::Size(target), SIZE_WIDTH)),
            )
            .children(missing.then(|| {
                Label::new(tr!(
                    "이 PC에 없는 글꼴이라 기본 글꼴로 보입니다",
                    "This font is not installed on this PC, so the default font is used"
                ))
                .id(match target {
                    Zoomed::Editor => "settings-editor-font-missing",
                    Zoomed::Results => "settings-results-font-missing",
                })
                .text_xs()
                .text_color(cx.theme().warning)
                .pl(NAME_WIDTH + px(8.))
            }))
    }
}

/// 이름이 앞에 붙은 한 줄.
fn row(name: &'static str) -> gpui_kit::Div {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(NAME_WIDTH).flex_none().child(name))
}

impl Render for DisplayForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_3()
            .child(row(Item::Theme.name()).child(self.render_select(Item::Theme, FONT_WIDTH)))
            .child(self.render_font(tr!("SQL 에디터", "SQL editor"), Zoomed::Editor, cx))
            .child(self.render_font(tr!("결과 표", "Results"), Zoomed::Results, cx))
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        row(tr!("날짜", "Dates")).child(self.render_select(Item::Date, FONT_WIDTH)),
                    )
                    .child(
                        row(tr!("숫자", "Numbers"))
                            .child(self.render_select(Item::Digits, FONT_WIDTH)),
                    )
                    .child(Label::new(FORMAT_HELP.get()).text_xs().text_color(muted)),
            )
    }
}
