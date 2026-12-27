//! 에디터 위의 탭 줄과 도구 줄(#30). 결과 표를 스크롤하면 창의 뿌리인 [`MainView`]는 늘 다시 그려진다. 두 줄은 단추가
//! 많은데 스크롤하는 동안 바뀌지 않으므로, 뷰로 따로 두고 지난 프레임을 다시 쓴다.
//!
//! 바뀌었다는 알림(`notify`)에는 기대지 않는다. 두 줄에 보일 것은 작업 공간, 열린 연결, 결과 패널에서 와서 빠뜨리기
//! 쉽다. [`MainView`]가 프레임마다 [`HeaderContent`]를 만들고, 지난 프레임과 다르면 그 프레임에 새로 그린다.

use gpui_kit::component::v_flex;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels,
    Render, Styled as _, WeakEntity, Window, div, px,
};

use super::diagram::DiagramTabView;
use super::{FileBar, MainView};
use crate::sql_workspace::TabView;
use crate::view_reuse::reuse_unchanged;

/// 두 줄의 높이. 다시 쓰는 뷰는 내용으로 높이를 정할 수 없다. 탭 줄 32 px, 도구 줄 40 px다.
pub(super) const HEIGHT: Pixels = px(72.);
/// 탭 줄만 있을 때의 높이.
const TABS_HEIGHT: Pixels = px(32.);

/// 두 줄에 보일 것 모두. 여기 없는 것을 그리면 바뀌어도 화면에 나타나지 않는다(테마는 GPUI가 새로 그린다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HeaderContent {
    pub tabs: Vec<TabView>,
    /// 다이어그램 탭(#173). 열지 않았으면 없다.
    pub diagram: Option<DiagramTabView>,
    /// 에디터의 도구 줄. 다이어그램이 보이면 없다. 다이어그램의 도구 줄은 다이어그램이 그린다.
    pub bar: Option<FileBar>,
}

impl HeaderContent {
    fn height(&self) -> Pixels {
        match self.bar {
            Some(_) => HEIGHT,
            None => TABS_HEIGHT,
        }
    }
}

pub(super) struct WorkHeader {
    main: WeakEntity<MainView>,
    /// 마지막으로 받은 내용. 첫 프레임 전에는 없다.
    content: Option<HeaderContent>,
    /// 시험 도구: `render`를 부른 횟수.
    #[cfg(test)]
    renders: usize,
}

impl WorkHeader {
    pub fn build(cx: &mut Context<MainView>) -> Entity<Self> {
        let main = cx.weak_entity();
        cx.new(|_| Self {
            main,
            content: None,
            #[cfg(test)]
            renders: 0,
        })
    }

    /// `content`를 보이는 두 줄. 지난 프레임과 같으면 다시 쓴다.
    pub fn show(
        header: &Entity<Self>,
        content: HeaderContent,
        window: &Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let height = content.height();
        let same = header.read(cx).content.as_ref() == Some(&content);
        let rows: AnyElement = if same {
            reuse_unchanged(header.clone(), window)
        } else {
            header.update(cx, |header, _| header.content = Some(content));
            header.clone().into_any_element()
        };
        div().flex_none().w_full().h(height).child(rows)
    }

    /// `render`를 부른 횟수.
    #[cfg(test)]
    pub fn renders(&self) -> usize {
        self.renders
    }
}

impl Render for WorkHeader {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        let rows = self
            .content
            .clone()
            .and_then(|HeaderContent { tabs, diagram, bar }| {
                // 단추가 하는 일은 모두 `MainView`의 것이다.
                self.main
                    .update(cx, |_, cx| {
                        let tabs = MainView::render_tab_bar(tabs, diagram, cx).into_any_element();
                        let bar = bar.map(|bar| MainView::render_file_bar(bar, cx));
                        [Some(tabs), bar.map(IntoElement::into_any_element)]
                    })
                    .ok()
            });
        v_flex()
            .size_full()
            .children(rows.into_iter().flatten().flatten())
    }
}
