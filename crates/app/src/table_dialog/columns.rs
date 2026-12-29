//! 테이블 창의 열 화면: 열 목록과, 고른 열의 칸.

use std::ops::Range;

use dadb_core::{
    ColumnDraft, ColumnId, ColumnKey, DesignFeature, DraftProblem, FragmentPlace, MoveStep,
    Nullability, Numbering, SqlDialect, TableDraft, Text, common_types, supports, tr, tr_format,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, IntoElement, ParentElement as _, SharedString, Styled as _,
    Subscription, Window, div, px, uniform_list,
};

use super::{ROW_HEIGHT, SHOWN_ROWS, TableForm, half, pair_row, typed_input};
use crate::dialog_style::footer_gap;
use crate::single_line::single_line_input;

/// 자주 쓰는 타입의 메뉴 높이. 넘으면 스크롤한다.
const MENU_HEIGHT: gpui_kit::Pixels = px(320.);

/// 열의 글 칸.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    Type,
    Default,
    Comment,
    Conversion,
}

impl Field {
    const ALL: [Self; 5] = [
        Self::Name,
        Self::Type,
        Self::Default,
        Self::Comment,
        Self::Conversion,
    ];

    fn slot(self, column: &mut ColumnDraft) -> &mut String {
        match self {
            Self::Name => &mut column.name,
            Self::Type => &mut column.type_text,
            Self::Default => &mut column.default,
            Self::Comment => &mut column.comment,
            Self::Conversion => &mut column.conversion,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => tr!("열 이름", "Column name"),
            Self::Type => tr!("타입", "Type"),
            Self::Default => tr!("기본값", "Default"),
            Self::Comment => tr!("주석", "Comment"),
            Self::Conversion => tr!("변환식", "Conversion"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Name => "design-column-name",
            Self::Type => "design-column-type",
            Self::Default => "design-column-default",
            Self::Comment => "design-column-comment",
            Self::Conversion => "design-column-conversion",
        }
    }
}

/// 고른 열과 그 칸들.
pub(super) struct ColumnEditor {
    pub selected: Option<ColumnId>,
    /// [`Field::ALL`]의 차례다.
    inputs: Vec<Entity<InputState>>,
}

impl ColumnEditor {
    pub fn new(window: &mut Window, cx: &mut Context<TableForm>) -> (Self, Vec<Subscription>) {
        let (inputs, subscriptions) = Field::ALL
            .into_iter()
            .map(|field| {
                let write = move |form: &mut TableForm, text| {
                    let selected = form.columns.selected;
                    if let Some(column) = selected.and_then(|id| form.draft.column_mut(id)) {
                        *field.slot(column) = text;
                    }
                };
                typed_input(write, window, cx)
            })
            .unzip();
        let editor = Self {
            selected: None,
            inputs,
        };
        (editor, subscriptions)
    }

    fn input(&self, field: Field) -> &Entity<InputState> {
        &self.inputs[field as usize]
    }
}

/// 이 열에서 바꿀 수 없는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    /// 타입, NULL, 기본값.
    Definition,
    Comment,
    Key,
    Numbering,
}

impl TableForm {
    /// 열을 고르고 그 값으로 칸을 채운다.
    pub(super) fn select_column(
        &mut self,
        id: Option<ColumnId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.columns.selected = id;
        for field in Field::ALL {
            let column = id.and_then(|id| self.draft.column_mut(id));
            let text = column.map(|column| field.slot(column).clone());
            self.columns.input(field).update(cx, |input, cx| {
                input.set_value(text.unwrap_or_default(), window, cx);
            });
        }
        cx.notify();
    }

    fn selected_column(&self) -> Option<&ColumnDraft> {
        self.draft.column(self.columns.selected?)
    }

    /// 고른 열을 고친다.
    fn change_column(&mut self, change: impl FnOnce(&mut ColumnDraft), cx: &mut Context<Self>) {
        let selected = self.columns.selected;
        if let Some(column) = selected.and_then(|id| self.draft.column_mut(id)) {
            change(column);
        }
        self.edited(cx);
    }

    fn choose_type(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.change_column(|column| name.clone_into(&mut column.type_text), cx);
        self.columns
            .input(Field::Type)
            .update(cx, |input, cx| input.set_value(name, window, cx));
    }

    fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.draft.add_column();
        self.select_column(Some(id), window, cx);
        self.columns
            .input(Field::Name)
            .update(cx, |input, cx| input.focus(window, cx));
        self.edited(cx);
    }

    fn remove_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.columns.selected else {
            return;
        };
        let at = self.draft.columns.iter().position(|column| column.id == id);
        self.draft.remove_column(id);
        // 같은 자리의 열을, 끝이었으면 새 끝을 고른다.
        let next = at.and_then(|at| {
            let columns = &self.draft.columns;
            columns.get(at).or(columns.last()).map(|column| column.id)
        });
        self.select_column(next, window, cx);
        self.edited(cx);
    }

    fn restore_column(&mut self, origin: usize, window: &mut Window, cx: &mut Context<Self>) {
        let restored = self
            .design()
            .cloned()
            .and_then(|design| self.draft.restore_column(&design, origin));
        self.select_column(restored, window, cx);
        self.edited(cx);
    }

    fn move_column(&mut self, step: MoveStep, cx: &mut Context<Self>) {
        if let Some(id) = self.columns.selected {
            self.draft.move_column(id, step);
            self.edited(cx);
        }
    }

    /// 지울 열의 처음 자리.
    fn removed(&self) -> Vec<usize> {
        let count = self.design().map_or(0, |design| design.shape.columns.len());
        let mut kept = vec![false; count];
        for origin in self.draft.columns.iter().filter_map(|column| column.origin) {
            kept[origin] = true;
        }
        (0..count).filter(|origin| !kept[*origin]).collect()
    }

    fn locks(&self, column: &ColumnDraft) -> Vec<Lock> {
        let dialect = self.dialect();
        let shape = self
            .design()
            .zip(column.origin)
            .and_then(|(design, origin)| design.shape.columns.get(origin));
        let locked = [
            (
                Lock::Definition,
                shape.is_some_and(|shape| !shape.can_redefine(dialect)),
            ),
            (
                Lock::Comment,
                shape.is_some_and(|shape| !shape.can_comment(dialect)),
            ),
            (Lock::Key, self.constraints_locked()),
            // 이미 있는 열의 자동 번호는 바꿀 수 없다. SQLite의 자동 번호는 기본 키라야 한다.
            (
                Lock::Numbering,
                shape.is_some()
                    || self.constraints_locked()
                    || !supports(dialect, DesignFeature::AutoNumber),
            ),
        ];
        let locked = locked.into_iter().filter(|(_, locked)| *locked);
        locked.map(|(lock, _)| lock).collect()
    }

    pub(super) fn render_columns(&self, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let removed = self.removed();
        let count = self.draft.columns.len() + removed.len();
        let list = uniform_list(
            "design-columns",
            count,
            cx.processor(move |form: &mut Self, range: Range<usize>, _, cx| {
                range
                    .filter_map(|ix| {
                        let kept = form.draft.columns.len();
                        if ix < kept {
                            form.render_column(ix, cx)
                        } else {
                            form.render_removed(*removed.get(ix - kept)?, cx)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .h(px(ROW_HEIGHT * f32::from(SHOWN_ROWS)));
        v_flex()
            .gap_2()
            .child(self.render_column_tools(cx))
            .child(
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_sm()
                    .child(list),
            )
            .children(self.render_column_form(cx))
            .into_any_element()
    }

    fn render_column_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = self
            .columns
            .selected
            .and_then(|id| self.draft.columns.iter().position(|column| column.id == id));
        let last = self.draft.columns.len().saturating_sub(1);
        let step = |id, label, step, enabled: bool, cx: &mut Context<Self>| {
            Button::new(id)
                .small()
                .label(label)
                .disabled(!enabled)
                .on_click(cx.listener(move |form, _, _, cx| form.move_column(step, cx)))
        };
        h_flex()
            .gap_2()
            .child(
                Button::new("design-add-column")
                    .small()
                    .label(tr!("열 추가", "Add column"))
                    .on_click(cx.listener(|form, _, window, cx| form.add_column(window, cx))),
            )
            // 이미 있는 테이블에서는 열의 순서를 바꾸지 않는다. 새 열은 끝에 붙는다.
            .when(self.is_new(), |row| {
                let up = selected.is_some_and(|at| at > 0);
                let down = selected.is_some_and(|at| at < last);
                row.child(step(
                    "design-column-up",
                    tr!("위로", "Up"),
                    MoveStep::Up,
                    up,
                    cx,
                ))
                .child(step(
                    "design-column-down",
                    tr!("아래로", "Down"),
                    MoveStep::Down,
                    down,
                    cx,
                ))
            })
            .child(footer_gap())
            .child(
                Button::new("design-remove-column")
                    .small()
                    .label(tr!("열 삭제", "Delete column"))
                    .disabled(selected.is_none())
                    .on_click(cx.listener(|form, _, window, cx| form.remove_column(window, cx))),
            )
    }

    fn render_column(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let column = self.draft.columns.get(ix)?;
        let id = column.id;
        let name = match column.name.trim() {
            "" => SharedString::from(tr!("(이름 없음)", "(no name)")),
            name => SharedString::from(name.to_owned()),
        };
        let mark = match column.origin {
            _ if self.is_new() => None,
            None => Some(tr!("새 열", "New")),
            Some(origin) => (self.original.columns.get(origin) != Some(column))
                .then_some(tr!("변경됨", "Changed")),
        };
        let about = summary(column);
        let label = format!("{name} {} {about}", column.type_text);
        Some(
            Button::new(("design-column", ix))
                .ghost()
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_3()
                .selected(self.columns.selected == Some(id))
                .accessibility_label(label)
                .child(row_text(
                    ("design-column-row", ix),
                    [
                        name,
                        column.type_text.clone().into(),
                        about.into(),
                        mark.unwrap_or_default().into(),
                    ],
                    cx,
                ))
                .on_click(cx.listener(move |form, _, window, cx| {
                    form.select_column(Some(id), window, cx);
                }))
                .into_any_element(),
        )
    }

    /// 지울 열. 되살릴 수 있다.
    fn render_removed(&self, origin: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let shape = self.design()?.shape.columns.get(origin)?;
        let name = &shape.name;
        Some(
            h_flex()
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_3()
                .gap_2()
                .items_center()
                .child(
                    Label::new(tr_format!("{name} · 삭제할 열", "{name} · to be deleted"))
                        .id(("design-removed-column", origin))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.danger),
                )
                .child(
                    Button::new(("design-restore-column", origin))
                        .xsmall()
                        .label(tr!("삭제 취소", "Keep"))
                        .accessibility_label(tr_format!(
                            "열 삭제 취소: {name}",
                            "Keep column: {name}"
                        ))
                        .on_click(cx.listener(move |form, _, window, cx| {
                            form.restore_column(origin, window, cx);
                        })),
                )
                .into_any_element(),
        )
    }

    fn field(&self, field: Field, disabled: bool) -> impl IntoElement + use<> {
        half(
            field.label(),
            single_line_input(self.columns.input(field))
                .id(field.id())
                .aria_label(field.label())
                .disabled(disabled),
        )
    }

    /// 고른 열의 칸들.
    fn render_column_form(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let column = self.selected_column()?;
        let locks = self.locks(column);
        let comments = self.supports(DesignFeature::Comments);
        let was = column
            .origin
            .and_then(|origin| self.original.columns.get(origin));
        // 값을 옮길 식은 이미 있는 열의 타입을 바꿀 때만 쓴다.
        let converts = self.supports(DesignFeature::Conversion)
            && was.is_some_and(|was| was.type_text.trim() != column.type_text.trim());
        let fixed = locks.contains(&Lock::Definition);
        let notes = lock_notes(&locks, column, self.dialect());
        let muted = cx.theme().muted_foreground;
        Some(
            v_flex()
                .gap_2()
                .child(
                    pair_row()
                        .child(self.field(Field::Name, false))
                        .child(self.field_with_types(fixed, cx)),
                )
                .child(Self::render_flags(column, &locks, cx))
                .child(
                    pair_row()
                        .child(
                            self.field(
                                Field::Default,
                                fixed || column.numbering == Numbering::Auto,
                            ),
                        )
                        .when(comments, |row| {
                            row.child(self.field(Field::Comment, locks.contains(&Lock::Comment)))
                        }),
                )
                .when(converts, |form| {
                    let help = tr!(
                        "예: 열::integer. 비우면 서버가 값을 변환합니다",
                        "Example: column::integer. If empty, the server converts the values"
                    );
                    form.child(
                        pair_row()
                            .child(self.field(Field::Conversion, false))
                            .child(Label::new(help).flex_1().text_xs().text_color(muted)),
                    )
                })
                .children(notes.into_iter().enumerate().map(|(ix, note)| {
                    Label::new(note)
                        .id(("design-column-note", ix))
                        .text_xs()
                        .text_color(muted)
                })),
        )
    }

    /// 타입 칸과 자주 쓰는 타입의 메뉴.
    fn field_with_types(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let form = cx.entity().downgrade();
        let types = common_types(self.dialect());
        let menu = Button::new("design-types")
            .dropdown_caret(true)
            .accessibility_label(tr!("자주 쓰는 타입", "Common types"))
            .tooltip(tr!("자주 쓰는 타입", "Common types"))
            .disabled(disabled)
            .dropdown_menu(move |menu, _, _| {
                types
                    .iter()
                    .fold(menu.scrollable(true).max_h(MENU_HEIGHT), |menu, name| {
                        let form = form.clone();
                        menu.item(PopupMenuItem::new(*name).on_click(move |_, window, cx| {
                            form.update(cx, |form, cx| form.choose_type(name, window, cx))
                                .ok();
                        }))
                    })
            });
        let input = single_line_input(self.columns.input(Field::Type))
            .id(Field::Type.id())
            .aria_label(Field::Type.label())
            .disabled(disabled);
        half(
            Field::Type.label(),
            h_flex()
                .gap_1()
                .child(div().flex_1().min_w_0().child(input))
                .child(menu),
        )
    }

    fn render_flags(
        column: &ColumnDraft,
        locks: &[Lock],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let primary = column.key == ColumnKey::Primary;
        let auto = column.numbering == Numbering::Auto;
        h_flex()
            .gap_4()
            .child(
                Checkbox::new("design-primary")
                    .label(tr!("기본 키", "Primary key"))
                    .checked(primary)
                    .disabled(locks.contains(&Lock::Key))
                    .on_click(cx.listener(|form, checked: &bool, _, cx| {
                        let key = if *checked {
                            ColumnKey::Primary
                        } else {
                            ColumnKey::Plain
                        };
                        form.change_column(|column| column.key = key, cx);
                    })),
            )
            .child(
                Checkbox::new("design-nullable")
                    .label(tr!("NULL 허용", "Allow NULL"))
                    .checked(!primary && column.nullability == Nullability::Nullable)
                    // 기본 키는 늘 NULL을 받지 않는다.
                    .disabled(locks.contains(&Lock::Definition) || primary)
                    .on_click(cx.listener(|form, checked: &bool, _, cx| {
                        let nullability = if *checked {
                            Nullability::Nullable
                        } else {
                            Nullability::NotNull
                        };
                        form.change_column(|column| column.nullability = nullability, cx);
                    })),
            )
            .child(
                Checkbox::new("design-auto")
                    .label(tr!("자동 번호", "Auto-number"))
                    .checked(auto)
                    .disabled(locks.contains(&Lock::Numbering))
                    .on_click(cx.listener(|form, checked: &bool, _, cx| {
                        let numbering = if *checked {
                            Numbering::Auto
                        } else {
                            Numbering::None
                        };
                        form.change_column(|column| column.numbering = numbering, cx);
                    })),
            )
    }
}

/// 목록 한 줄의 글들: 이름, 타입, 속성, 표시.
fn row_text(
    (id, ix): (&'static str, usize),
    texts: [SharedString; 4],
    cx: &App,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let [name, kind, about, mark] = texts;
    h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .child(
            Label::new(name)
                .id((id, ix * 4))
                .w(px(220.))
                .flex_none()
                .truncate(),
        )
        .child(
            Label::new(kind)
                .id((id, ix * 4 + 1))
                .w(px(180.))
                .flex_none()
                .truncate()
                .text_color(muted),
        )
        .child(
            Label::new(about)
                .id((id, ix * 4 + 2))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(muted),
        )
        .child(
            Label::new(mark)
                .id((id, ix * 4 + 3))
                .flex_none()
                .text_xs()
                .text_color(cx.theme().warning),
        )
}

/// 열의 속성 한 줄.
fn summary(column: &ColumnDraft) -> String {
    let primary = column.key == ColumnKey::Primary;
    let default = column.default.trim();
    [
        primary.then(|| tr!("기본 키", "Primary key").to_owned()),
        (!primary && column.nullability == Nullability::NotNull).then(|| "NOT NULL".to_owned()),
        (column.numbering == Numbering::Auto).then(|| tr!("자동 번호", "Auto-number").to_owned()),
        (!default.is_empty()).then(|| tr_format!("기본값 {default}", "Default {default}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

const FIXED_DEFINITION_TEXT: Text = Text::new(
    "이 데이터베이스에서는 이미 있는 열의 타입, NULL, 기본값을 바꿀 수 없습니다",
    "This database cannot change the type, NULL or default of an existing column",
);
const SPECIAL_COLUMN_TEXT: Text = Text::new(
    "계산 열이거나 앱이 다시 쓸 수 없는 속성이 있어 이름만 바꿀 수 있습니다",
    "Only the name can be changed because the column is computed or has attributes the app cannot \
     write again",
);
const FIXED_KEY_TEXT: Text = Text::new(
    "이 데이터베이스에서는 이미 있는 테이블의 기본 키를 바꿀 수 없습니다",
    "This database cannot change the primary key of an existing table",
);
const LITE_NUMBERING_TEXT: Text = Text::new(
    "자동 번호는 타입이 INTEGER이고 혼자 기본 키인 열에만 쓸 수 있습니다",
    "Auto-numbering needs an INTEGER column that is the only primary key column",
);
const NO_NUMBERING_TEXT: Text = Text::new(
    "이 데이터베이스에는 자동 번호가 없습니다",
    "This database has no auto-numbering",
);
const FIXED_NUMBERING_TEXT: Text = Text::new(
    "이미 있는 열의 자동 번호는 바꿀 수 없습니다",
    "Auto-numbering of an existing column cannot be changed",
);

/// 끈 칸의 이유와 쓰는 조건.
fn lock_notes(locks: &[Lock], column: &ColumnDraft, dialect: SqlDialect) -> Vec<&'static str> {
    let lite = dialect == SqlDialect::Sqlite;
    let mut notes = Vec::new();
    if locks.contains(&Lock::Definition) {
        notes.push(if lite {
            FIXED_DEFINITION_TEXT
        } else {
            SPECIAL_COLUMN_TEXT
        });
    }
    if locks.contains(&Lock::Key) {
        notes.push(FIXED_KEY_TEXT);
    } else if !supports(dialect, DesignFeature::AutoNumber) {
        notes.push(NO_NUMBERING_TEXT);
    } else if column.origin.is_some() {
        notes.push(FIXED_NUMBERING_TEXT);
    } else if lite && column.numbering == Numbering::Auto {
        notes.push(LITE_NUMBERING_TEXT);
    }
    notes.into_iter().map(Text::get).collect()
}

/// 문제가 있는 열. 이름으로 알린 문제면 그 이름의 마지막 열이다(이름이 겹치면 나중 것을 고치게 한다).
pub(super) fn troubled(draft: &TableDraft, problem: &DraftProblem) -> Option<ColumnId> {
    let name = match problem {
        DraftProblem::NoColumnName(at) => {
            return Some(draft.columns.get(at.checked_sub(1)?)?.id);
        }
        DraftProblem::DuplicateColumn(name)
        | DraftProblem::NoType(name)
        | DraftProblem::AutoNumberKey(name)
        | DraftProblem::AutoNumberDefault(name)
        | DraftProblem::Fragment {
            place:
                FragmentPlace::Type(name)
                | FragmentPlace::Default(name)
                | FragmentPlace::Conversion(name),
            ..
        } => name,
        _ => return None,
    };
    let same = |column: &&ColumnDraft| column.name.trim() == name;
    draft
        .columns
        .iter()
        .rev()
        .find(same)
        .map(|column| column.id)
}
