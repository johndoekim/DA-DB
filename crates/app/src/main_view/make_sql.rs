//! SQL 만들기(#164). 트리에서 고른 테이블의 열을 트리 연결에 물어 문장의 틀을 에디터에 넣고, 결과 패널이 복사할 행의 키를 물을
//! 곳을 정해 준다. 만든 문장은 실행하지 않는다.

use dadb_core::{SqlDialect, Text, statement_template, tr_format};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{Context, Window};

use super::MainView;
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::connection_panel::TemplateRequest;
use crate::inquiry::{Answer, Inquiry};
use crate::live::LiveConnection;
use crate::note::push_note;
use crate::result_panel::{EditAccess, KEY_NO_CATALOG_TEXT, KEY_NOT_CONNECTED_TEXT};
use crate::sql_tab::TabKey;

/// 열을 묻는 중인 틀 하나.
pub(super) struct Template {
    inquiry: Inquiry,
    /// 누른 때의 탭. 답이 오면 이 탭에 넣는다.
    tab: TabKey,
    request: TemplateRequest,
    dialect: SqlDialect,
}

impl MainView {
    /// 트리에서 고른 테이블의 틀을 지금 탭에 넣는다. 열은 트리에 펼쳐 둔 것을 쓰지 않고 새로 읽는다.
    pub(super) fn insert_template(
        &mut self,
        request: &TemplateRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_diagram(window, cx);
        let tab = self.workspace.read(cx).active_key();
        let model = self
            .live(request.live)
            .and_then(|live| live.catalog.clone());
        let Some(model) = model else {
            template_failed(request, KEY_NO_CATALOG_TEXT.get(), window, cx);
            return;
        };
        let dialect = model.read(cx).dialect();
        let load = LoadTarget::Columns {
            schema: request.schema.clone(),
            relation: request.relation.clone(),
        };
        match Inquiry::send(&model, load, window, cx, Self::template_arrived) {
            Ok(inquiry) => self.templates.push(Template {
                inquiry,
                tab,
                request: request.clone(),
                dialect,
            }),
            Err(error) => {
                let reason = error.text(str::to_owned, KEY_NO_CATALOG_TEXT);
                template_failed(request, &reason, window, cx);
            }
        }
    }

    /// 열이 왔다. 누른 때의 탭에 틀을 넣는다. 그새 탭을 닫았으면 버린다.
    fn template_arrived(
        &mut self,
        id: LoadId,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .templates
            .iter()
            .position(|template| template.inquiry.id() == id)
        else {
            return;
        };
        let Template {
            tab,
            request,
            dialect,
            ..
        } = self.templates.remove(at);
        let columns = match answer {
            Ok(Loaded::Columns(columns)) if !columns.is_empty() => columns,
            // 다른 사람이 지웠거나 이름을 바꿨다.
            Ok(_) => {
                let reason = Text::new(
                    "열을 찾지 못했습니다. 트리를 새로고침하세요",
                    "No columns were found. Refresh the tree",
                );
                return template_failed(&request, reason.get(), window, cx);
            }
            Err(error) => {
                let reason = error.text(str::to_owned, KEY_NO_CATALOG_TEXT);
                return template_failed(&request, &reason, window, cx);
            }
        };
        let sql = statement_template(
            request.kind,
            (&request.schema, &request.relation),
            &columns,
            dialect,
        );
        self.insert_statement_into(tab, &sql, dialect, window, cx);
    }

    /// 결과 패널이 복사할 행의 키를 물어 달라고 했다. 읽기 전용이어도 묻는다. 만든 문장을 실행하지 않는다.
    pub(super) fn copy_key(&mut self, tab: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(results) = self.results_of(tab, cx) else {
            return;
        };
        let live = self
            .workspace
            .read(cx)
            .connection_of(tab)
            .and_then(|key| self.live(key));
        let access = match live {
            Some(LiveConnection {
                session: Some(_),
                catalog,
                ..
            }) => match catalog {
                Some(model) => EditAccess::Catalog(model.clone()),
                None => EditAccess::Refused(KEY_NO_CATALOG_TEXT.get()),
            },
            Some(_) | None => EditAccess::Refused(KEY_NOT_CONNECTED_TEXT.get()),
        };
        results.update(cx, |results, cx| {
            results.copy_key_access(access, window, cx);
        });
    }

    /// 문장을 `tab` 에디터의 커서가 있는 문장 뒤에 넣는다. 탭이 없으면 아무것도 하지 않는다. 지금 보이는 탭이고 떠 있는 창이
    /// 없을 때만 포커스를 옮긴다. 하던 일을 가로막지 않는다.
    pub(super) fn insert_statement_into(
        &mut self,
        tab: TabKey,
        sql: &str,
        tree_dialect: SqlDialect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialect = self
            .tab_session(tab, cx)
            .map_or(tree_dialect, crate::session::Session::dialect);
        let Some(editor) = self.workspace.read(cx).editor_of(tab).cloned() else {
            return;
        };
        let shown = self.workspace.read(cx).active_key() == tab
            && self.shown_diagram(cx).is_none()
            && !window.has_active_dialog(cx);
        editor.update(cx, |editor, cx| {
            editor.insert_statement(sql, dialect, window, cx);
            if shown {
                editor.focus(window, cx);
            }
        });
    }
}

fn template_failed(
    request: &TemplateRequest,
    reason: &str,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let relation = &request.relation;
    let text = tr_format!(
        "{relation}의 SQL을 만들지 못했습니다: {reason}",
        "Could not make SQL for {relation}: {reason}"
    );
    push_note(NotificationType::Error, "template-failed", text, window, cx);
}
