//! SQL의 이름에서 정의 열기(#167). 에디터가 넘긴 자리의 이름을 트리에서 찾아 객체 패널에 연다. 아직 불러오지 않은 목록은
//! 불러온 뒤 다시 찾는다. 찾지 못하면 이유를 알린다.

use std::rc::Rc;

use dadb_core::{
    NameTarget, ObjectName, SqlDialect, Text, builtin_functions, same_name, tr_format,
};
#[cfg(test)]
use gpui_kit::WeakEntity;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::{AppContext as _, Context, Entity, SharedString, Subscription, Window, px};

use super::MainView;
use crate::catalog_model::{CatalogModel, CatalogStatus};
use crate::catalog_tree::{NodeId, Parent};
use crate::completion::{request, withdraw};
use crate::definition::{Definition, find_definition};
use crate::live::LiveKey;
use crate::note::note;
use crate::object_panel::InspectRequest;
use crate::pick_list::{CellStyle, CellWidth, OnPick, PickCell, PickList, PickRow, open_pick_list};
use crate::sql_tab::TabKey;

/// 커서가 닿은 이름이 없다.
pub const NO_NAME_TEXT: Text = Text::new(
    "테이블이나 함수 이름에 커서를 두고 다시 누르세요",
    "Put the cursor on a table or function name and try again",
);
/// 연결이 없는 탭이다.
pub const NOT_CONNECTED_TEXT: Text = Text::new(
    "연결되어 있지 않아 정의를 열 수 없습니다",
    "Not connected, so the definition cannot be opened",
);
/// 함수 고르기 창의 제목.
const PICK_TITLE: Text = Text::new("함수 고르기", "Choose a function");

/// 정의를 여는 일의 상태.
#[derive(Default)]
pub(super) struct Definitions {
    /// 목록을 기다리는 이름. 하나만 든다. 새로 찾으면 앞의 것을 거둔다.
    lookup: Option<Lookup>,
    /// 마지막으로 연 목록. 화면 테스트가 줄을 읽는다.
    #[cfg(test)]
    pub(super) picks: Option<WeakEntity<PickList<InspectRequest>>>,
}

impl Definitions {
    /// 기다리는 이름이 없는지.
    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.lookup.is_none()
    }
}

/// 찾는 이름 하나.
struct Lookup {
    /// 누른 때의 탭. 그새 다른 탭으로 갔으면 열지 않는다.
    tab: TabKey,
    live: LiveKey,
    model: Entity<CatalogModel>,
    object: ObjectName,
    /// 불러와 달라고 한 자리. 끝나면 거둔다.
    asked: Vec<Parent>,
    _watch: Subscription,
}

/// 정의에 관한 알림을 하나만 띄우는 이름표.
struct DefinitionNote;

impl MainView {
    /// `tab` 에디터의 `offset`(바이트)에 있는 이름의 정의를 연다.
    pub(super) fn open_definition(
        &mut self,
        tab: TabKey,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_definition(cx);
        let live = self
            .workspace
            .read(cx)
            .connection_of(tab)
            .and_then(|key| self.live(key))
            .filter(|live| live.is_open());
        let Some((live, model, now, shown)) = live.and_then(|live| {
            let model = live.catalog.clone()?;
            Some((
                live.key,
                model,
                live.database(),
                live.catalog_database.clone(),
            ))
        }) else {
            return tell(NOT_CONNECTED_TEXT.get(), window, cx);
        };
        let site = self
            .workspace
            .read(cx)
            .editor_of(tab)
            .and_then(|editor| editor.read(cx).name_at(offset, cx));
        let object = match site.map(|site| site.target) {
            Some(NameTarget::Object(object)) => object,
            Some(NameTarget::Derived { name, .. }) => {
                let text = tr_format!(
                    "{name} 이름은 이 SQL 안에서 만든 것이라 열 정의가 없습니다",
                    "{name} is made in this SQL, so there is no definition to open"
                );
                return tell(text, window, cx);
            }
            None => return tell(NO_NAME_TEXT.get(), window, cx),
        };
        let dialect = model.read(cx).dialect();
        // SQL에 DB를 쓰지 않았으면 에디터가 지금 쓰는 DB의 이름이다. `USE` 뒤에는 트리의 DB와 다르다.
        let database = object.database.as_deref().or(now.as_deref());
        if let (Some(database), Some(shown)) = (database, shown.as_deref())
            // 서버가 알려 주지 않았으면 빈 글이다. 그때는 이 연결에서 찾는다.
            && !database.is_empty()
            && !shown.is_empty()
            && !same_name(database, shown, dialect)
        {
            let text = tr_format!(
                "{database} 데이터베이스에 있는 이름입니다. 연결 트리에서 그 데이터베이스를 연 뒤 찾으세요",
                "This name is in the {database} database. Open that database from the connection \
                 tree to find it"
            );
            return tell(text, window, cx);
        }
        let watch = cx.observe_in(&model, window, |this, _, window, cx| {
            this.seek_definition(window, cx);
        });
        self.definition.lookup = Some(Lookup {
            tab,
            live,
            model,
            object,
            asked: Vec::new(),
            _watch: watch,
        });
        self.seek_definition(window, cx);
    }

    /// 기다리던 이름을 버리고 불러오기의 관심을 거둔다.
    fn drop_definition(&mut self, cx: &mut Context<Self>) {
        if let Some(lookup) = self.definition.lookup.take() {
            withdraw(&lookup.model, &lookup.asked, cx);
        }
    }

    /// 트리에서 찾는다. 모르는 자리가 있으면 불러와 달라고 하고, 트리가 바뀌면 다시 온다.
    fn seek_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lookup) = &mut self.definition.lookup else {
            return;
        };
        let (outcome, dialect) = {
            let model = lookup.model.read(cx);
            if let CatalogStatus::Unavailable(message) | CatalogStatus::Lost(message) =
                model.status()
            {
                let text = tr_format!(
                    "정의를 열지 못했습니다: {message}",
                    "Could not open the definition: {message}"
                );
                self.drop_definition(cx);
                return tell(text, window, cx);
            }
            let dialect = model.dialect();
            (
                find_definition(model.tree(), &lookup.object, dialect, &lookup.asked),
                dialect,
            )
        };
        if let Definition::Waiting(parents) = outcome {
            let fresh: Vec<Parent> = parents
                .into_iter()
                .filter(|parent| !lookup.asked.contains(parent))
                .collect();
            if !fresh.is_empty() {
                lookup.asked.extend(&fresh);
                request(&lookup.model.clone(), &fresh, cx);
            }
            return;
        }
        let (tab, live, object) = (lookup.tab, lookup.live, lookup.object.clone());
        self.drop_definition(cx);
        if self.workspace.read(cx).active_key() != tab {
            return;
        }
        match outcome {
            Definition::Found(nodes) => self.open_found(live, &nodes, &object, window, cx),
            Definition::Missing | Definition::NoSchema if is_builtin(&object, dialect) => {
                let name = &object.name;
                let text = tr_format!(
                    "{name} 함수는 DB의 내장 함수라 열 정의가 없습니다",
                    "{name} is a built-in function, so there is no definition to open"
                );
                tell(text, window, cx);
            }
            Definition::Missing => {
                let name = written_name(&object);
                let text = tr_format!(
                    "{name} 이름의 테이블이나 함수를 찾지 못했습니다. 방금 만들었으면 연결 트리를 새로고침하세요",
                    "No table or function named {name} was found. If you just created it, refresh \
                     the connection tree"
                );
                tell(text, window, cx);
            }
            Definition::NoSchema => {
                let name = &object.name;
                let text = tr_format!(
                    "{name} 이름을 어느 스키마에서 찾을지 모릅니다. 이름 앞에 스키마를 쓰고 다시 누르세요",
                    "The schema of {name} is not known. Write the schema before the name and try \
                     again"
                );
                tell(text, window, cx);
            }
            Definition::Unknown | Definition::Waiting(_) => {
                let name = written_name(&object);
                let text = tr_format!(
                    "목록을 읽지 못한 스키마가 있어 {name} 이름을 찾지 못했습니다. 연결 트리에서 다시 시도하세요",
                    "Could not look up {name} because a schema could not be read. Try again from \
                     the connection tree"
                );
                tell(text, window, cx);
            }
        }
    }

    /// 찾은 것을 객체 패널에 연다. 같은 이름의 함수가 여럿이면 고르게 한다.
    fn open_found(
        &mut self,
        live: LiveKey,
        nodes: &[NodeId],
        object: &ObjectName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.panel.read(cx);
        let mut requests: Vec<InspectRequest> = nodes
            .iter()
            .filter_map(|id| panel.inspect_request(live, *id, cx))
            .collect();
        if requests.len() < 2 {
            if let Some(request) = requests.pop() {
                self.inspect(request, window, cx);
            }
            return;
        }
        // 기다리는 동안 다른 창을 열었으면 가로막지 않는다.
        if window.has_active_dialog(cx) {
            return;
        }
        let name = object.name.to_string();
        let count = requests.len();
        let rows = requests.into_iter().map(function_row).collect();
        let main = cx.entity().downgrade();
        let on_pick: OnPick<InspectRequest> = Rc::new(move |request, window, cx| {
            main.update(cx, |main, cx| main.inspect(request.clone(), window, cx))
                .ok();
        });
        let view = cx.new(|cx| PickList::new(rows, on_pick, cx));
        #[cfg(test)]
        {
            self.definition.picks = Some(view.downgrade());
        }
        let note = tr_format!(
            "{name} 함수가 {count}개 있습니다. 정의를 볼 함수를 고르세요",
            "There are {count} functions named {name}. Choose the one to open"
        );
        open_pick_list(PICK_TITLE.get(), note.into(), &view, window, cx);
    }
}

/// 목록의 한 줄: 종류와 인자를 붙인 이름, 스키마.
fn function_row(request: InspectRequest) -> PickRow<InspectRequest> {
    let cells = vec![
        PickCell {
            text: SharedString::from(request.title.clone()),
            width: CellWidth::Fill,
            style: CellStyle::Main,
        },
        PickCell {
            text: SharedString::from(request.subtitle.clone().unwrap_or_default()),
            width: CellWidth::Fixed(px(160.)),
            style: CellStyle::Note,
        },
    ];
    PickRow {
        cells,
        value: Some(request),
    }
}

/// SQL에 쓴 이름. 스키마를 썼으면 붙인다.
fn written_name(object: &ObjectName) -> String {
    match &object.schema {
        Some(schema) => format!("{schema}.{}", object.name),
        None => object.name.to_string(),
    }
}

/// 스키마 없이 쓴 이름이 DB의 내장 함수인지.
fn is_builtin(object: &ObjectName, dialect: SqlDialect) -> bool {
    object.schema.is_none()
        && builtin_functions(dialect)
            .iter()
            .any(|function| function.name.eq_ignore_ascii_case(&object.name))
}

fn tell(text: impl Into<SharedString>, window: &mut Window, cx: &mut Context<MainView>) {
    let note = note(NotificationType::Info, "definition-note", text.into());
    window.push_notification(note.id::<DefinitionNote>(), cx);
}
