//! 서버에서 읽은 이름(스키마, 테이블) 가운데 하나를 고르는 상자. 읽는 중과 읽지 못한 까닭도 보인다. 다른 연결로 복사(#170)와
//! 테이블 만들기(#172)의 창, 구조 비교(#174)가 쓴다.

use std::sync::Arc;

use dadb_core::{RelationKind, tr};
use gpui_kit::component::label::Label;
use gpui_kit::component::select::{SearchableVec, Select};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, Div, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
};

use crate::choice::{LABEL_WIDTH, NameSelect, Named, fill_names};
use crate::transfer::Asked;

/// 고르는 상자 하나: 고를 이름들과 고른 것.
pub struct Names {
    pub list: Asked<Vec<Arc<str>>>,
    pub chosen: Option<usize>,
    pub select: Entity<NameSelect>,
}

impl Names {
    pub fn new(select: Entity<NameSelect>) -> Self {
        Self {
            list: Asked::Idle,
            chosen: None,
            select,
        }
    }

    pub fn chosen(&self) -> Option<&Arc<str>> {
        self.list.ready()?.get(self.chosen?)
    }

    /// 비운다. 기다리던 조회는 거둔다.
    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.list.withdraw(cx);
        self.chosen = None;
        fill_names(&self.select, [], None, window, cx);
    }

    pub fn fill(
        &mut self,
        names: Vec<Arc<str>>,
        chosen: Option<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let shown = names.iter().map(|name| SharedString::from(&**name));
        fill_names(&self.select, shown, chosen, window, cx);
        self.chosen = chosen;
        self.list = Asked::Ready(names);
    }
}

/// 행을 담는 관계인지. 뷰는 넣을 수 있는 것과 없는 것이 섞여 있어 뺀다.
pub fn holds_rows(kind: RelationKind) -> bool {
    matches!(
        kind,
        RelationKind::Table | RelationKind::PartitionedTable | RelationKind::ForeignTable
    )
}

/// 이름이 `name`인 것. 똑같은 이름이 없으면 대소문자만 다른 것을 찾고, 그런 것이 여럿이면 고르지 않는다.
pub fn same_name(names: &[Arc<str>], name: &str) -> Option<usize> {
    let same = |other: &Arc<str>| other.to_lowercase() == name.to_lowercase();
    names.iter().position(|other| **other == *name).or_else(|| {
        let mut found = names.iter().enumerate().filter(|(_, other)| same(other));
        let (index, _) = found.next()?;
        found.next().is_none().then_some(index)
    })
}

/// 이름표가 앞에 있는 한 줄.
pub fn labeled_row(label: &'static str) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().w(LABEL_WIDTH).flex_none().child(label))
}

/// 이름을 찾아 고르는 상자.
pub fn name_box(
    id: &'static str,
    label: &'static str,
    select: &Entity<NameSelect>,
    loading: bool,
) -> Select<SearchableVec<Named>> {
    let placeholder = if loading {
        tr!("읽는 중…", "Loading…")
    } else {
        tr!("고르세요", "Choose one")
    };
    Select::new(select)
        .id(id)
        .accessibility_label(label)
        .placeholder(placeholder)
        .search_placeholder(tr!("이름으로 찾기", "Find by name"))
}

/// 서버에서 읽은 이름을 고르는 한 줄. 읽지 못했으면 까닭을 아래에 보인다.
pub fn names_row(
    (id, label): (&'static str, &'static str),
    names: &Names,
    cx: &App,
) -> impl IntoElement + use<> {
    let loading = matches!(names.list, Asked::Loading(_));
    let select = name_box(id, label, &names.select, loading).disabled(names.list.ready().is_none());
    let failed = match &names.list {
        Asked::Failed(reason) => Some(
            Label::new(reason.clone())
                .id((id, 1_usize))
                .text_color(cx.theme().danger),
        ),
        _ => None,
    };
    v_flex()
        .child(labeled_row(label).child(div().flex_1().min_w_0().child(select)))
        .children(failed)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::same_name;

    #[test]
    fn same_name_prefers_exact_and_never_guesses() {
        let tables = ["items", "Items", "orders", "USERS", "Users"].map(Arc::from);
        for (name, expected) in [
            ("Items", Some(1)),
            ("ORDERS", Some(2)),
            // 대소문자만 다른 것이 둘이면 어느 것인지 알 수 없다.
            ("users", None),
            ("item", None),
        ] {
            assert_eq!(same_name(&tables, name), expected, "{name}");
        }
    }
}
