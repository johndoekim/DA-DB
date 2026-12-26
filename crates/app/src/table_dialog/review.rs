//! 테이블 창의 확인 화면: 실행할 SQL과, 실행하면 잃는 것.

use dadb_core::{TableChange, tr, tr_format};
use gpui_kit::component::input::Editor;
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};

use super::{Review, TableForm};
use crate::alter_dialog::{rename_warning, run_notes};
use crate::dialog_style::dialog_body;
use crate::transfer::{Tone, render_notes};

impl TableForm {
    pub(super) fn render_review(&self, review: &Review, cx: &mut Context<Self>) -> AnyElement {
        dialog_body()
            .child(
                div().h(px(280.)).child(
                    Editor::new(&review.editor)
                        .readonly(true)
                        .h_full()
                        .aria_label(tr!("실행할 SQL", "SQL to run")),
                ),
            )
            .child(render_notes(self.review_notes(&review.change), cx))
            .into_any_element()
    }

    fn review_notes(&self, change: &TableChange) -> Vec<(Tone, String)> {
        let mut notes = Vec::new();
        if !change.dropped_columns.is_empty() {
            let names = change.dropped_columns.join(", ");
            notes.push(tr_format!(
                "삭제하는 열: {names}. 그 열의 값도 모두 사라집니다",
                "Columns to delete: {names}. All values in them are lost"
            ));
        }
        if !change.dropped_keys.is_empty() {
            let names = change.dropped_keys.join(", ");
            notes.push(tr_format!(
                "삭제하는 제약과 인덱스: {names}",
                "Constraints and indexes to delete: {names}"
            ));
        }
        if !change.retyped.is_empty() {
            let names = change.retyped.join(", ");
            notes.push(tr_format!(
                "타입을 바꾸는 열: {names}. 변환할 수 없는 값이 있으면 실패합니다. 행이 많으면 오래 걸리고, 그동안 테이블이 잠길 수 있습니다",
                "Columns that change type: {names}. This fails if a value cannot be converted. \
                 With many rows it can take a while, and the table may be locked meanwhile"
            ));
        }
        let renamed = if self.renames() {
            rename_warning(self.dialect())
        } else {
            None
        };
        notes
            .into_iter()
            .chain(renamed.map(str::to_owned))
            .map(|text| (Tone::Warning, text))
            .chain(run_notes(&self.place, change.statements.len()))
            .collect()
    }

    /// 테이블이나 열의 이름을 바꾸는지.
    fn renames(&self) -> bool {
        self.design().is_some_and(|design| {
            let renamed = self.draft.columns.iter().any(|column| {
                let was = column.origin.and_then(|at| design.shape.columns.get(at));
                was.is_some_and(|was| *was.name != *column.name.trim())
            });
            renamed || self.draft.name.trim() != &*design.name
        })
    }
}
