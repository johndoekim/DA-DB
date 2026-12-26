//! SQL의 이름을 스키마 트리에서 찾기(#167).
//!
//! 이름이 가리키는 것은 core의 `name_at`이 읽고, 여기서는 트리에서 그 노드를 찾는다. 틀린 객체를 여는 것은 찾지 못한 것보다
//! 나쁘므로, 앞 스키마의 목록을 다 보지 못했으면 뒤 스키마에서 찾지 않는다.

use std::rc::Rc;

use dadb_core::{
    ExpectedObject, NameTarget, ObjectDetail, ObjectGroup, ObjectName, SqlDialect, same_name,
};
use gpui_kit::component::input::{DefinitionProvider, Rope, RopeExt as _};
use gpui_kit::{App, Task, Window};
use lsp_types::{LocationLink, Range, Uri};

use crate::catalog_tree::{CatalogTree, LoadState, NodeId, NodeKind, Parent};
use crate::completion::SqlCompletion;

/// 트리에서 이름을 찾은 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Definition {
    /// 찾았다. 함수는 같은 이름이 여럿일 수 있다.
    Found(Vec<NodeId>),
    /// 이 자리들을 불러와야 안다.
    Waiting(Vec<Parent>),
    /// 없다.
    Missing,
    /// 목록을 읽지 못한 자리가 있어 있는지 모른다.
    Unknown,
    /// 스키마를 쓰지 않았는데 찾을 스키마를 모른다. `search_path`가 비었거나 읽지 못했다(MySQL은 고른 DB가 없다).
    NoSchema,
}

/// 자식 목록을 볼 수 있는지.
enum Listing {
    /// 다 있다.
    Complete,
    /// 있는 자식은 맞지만 새로 읽는 중이거나 읽어야 한다.
    Outdated,
    /// 아직 없다.
    Absent,
    Failed,
}

/// 트리에서 `object`를 찾는다. 테이블은 `search_path`에서 처음 찾은 것이고, 함수는 모든 `search_path` 스키마에서
/// 모은다(서버가 인자로 골라 부른다). 먼저 찾을 종류가 없으면 다른 종류도 찾는다.
///
/// `asked`는 이번에 이미 불러와 달라고 한 자리다. 전에 실패한 자리는 한 번 다시 불러와 본다.
pub fn find_definition(
    tree: &CatalogTree,
    object: &ObjectName,
    dialect: SqlDialect,
    asked: &[Parent],
) -> Definition {
    let search = Search {
        tree,
        dialect,
        asked,
    };
    let schemas = match search.schemas(object.schema.as_deref()) {
        Ok(schemas) => schemas,
        Err(outcome) => return outcome,
    };
    let relation = || search.relation(&schemas, &object.name);
    let routines = || search.routines(&schemas, &object.name);
    let first = match object.expected {
        ExpectedObject::Relation => relation(),
        ExpectedObject::Routine => routines(),
    };
    if first != Definition::Missing {
        return first;
    }
    match object.expected {
        ExpectedObject::Relation => routines(),
        ExpectedObject::Routine => relation(),
    }
}

struct Search<'a> {
    tree: &'a CatalogTree,
    dialect: SqlDialect,
    asked: &'a [Parent],
}

impl Search<'_> {
    fn listing(&self, parent: Parent) -> Listing {
        match self.tree.state(parent) {
            LoadState::Loaded => Listing::Complete,
            LoadState::Refreshing(_) | LoadState::Stale => Listing::Outdated,
            LoadState::Failed(_) if self.asked.contains(&parent) => Listing::Failed,
            LoadState::NotLoaded | LoadState::Loading(_) | LoadState::Failed(_) => Listing::Absent,
        }
    }

    /// 볼 스키마. 쓴 스키마가 없으면 `search_path`다.
    fn schemas(&self, written: Option<&str>) -> Result<Vec<NodeId>, Definition> {
        let listing = self.listing(Parent::Root);
        match listing {
            Listing::Complete | Listing::Outdated => {}
            Listing::Absent => return Err(Definition::Waiting(vec![Parent::Root])),
            Listing::Failed => return Err(Definition::Unknown),
        }
        let schemas: Vec<NodeId> = match written {
            Some(written) => self
                .tree
                .schemas()
                .find(|id| same_name(written, &self.tree.node(*id).name, self.dialect))
                .into_iter()
                .collect(),
            None if self.tree.search_path().is_empty() => return Err(Definition::NoSchema),
            None => self
                .tree
                .search_path()
                .iter()
                .filter_map(|schema| self.tree.find_schema(schema))
                .collect(),
        };
        match listing {
            Listing::Outdated if schemas.is_empty() => Err(Definition::Waiting(vec![Parent::Root])),
            _ => Ok(schemas),
        }
    }

    fn relation(&self, schemas: &[NodeId], name: &str) -> Definition {
        for schema in schemas {
            let parent = Parent::Node(*schema);
            let listing = self.listing(parent);
            match listing {
                Listing::Complete | Listing::Outdated => {}
                Listing::Absent => return Definition::Waiting(vec![parent]),
                Listing::Failed => return Definition::Unknown,
            }
            let found = self.tree.children(parent).iter().copied().find(|id| {
                let node = self.tree.node(*id);
                matches!(node.kind, NodeKind::Relation(_))
                    && same_name(name, &node.name, self.dialect)
            });
            match (found, listing) {
                (Some(id), _) => return Definition::Found(vec![id]),
                (None, Listing::Outdated) => return Definition::Waiting(vec![parent]),
                (None, _) => {}
            }
        }
        Definition::Missing
    }

    fn routines(&self, schemas: &[NodeId], name: &str) -> Definition {
        let (mut found, mut waiting, mut failed) = (Vec::new(), Vec::new(), false);
        for schema in schemas {
            let parent = Parent::Node(*schema);
            // 함수 폴더는 스키마의 자식과 함께 온다.
            match self.listing(parent) {
                Listing::Complete | Listing::Outdated => {}
                Listing::Absent => {
                    waiting.push(parent);
                    continue;
                }
                Listing::Failed => {
                    failed = true;
                    continue;
                }
            }
            for folder in self.routine_folders(parent) {
                match self.listing(folder) {
                    Listing::Complete => {}
                    Listing::Outdated | Listing::Absent => waiting.push(folder),
                    Listing::Failed => failed = true,
                }
                found.extend(self.tree.children(folder).iter().copied().filter(|id| {
                    let node = self.tree.node(*id);
                    let routine = matches!(
                        &node.kind,
                        NodeKind::Object { detail, .. }
                            if matches!(&**detail, ObjectDetail::Routine { .. })
                    );
                    routine && same_name(name, &node.name, self.dialect)
                }));
            }
        }
        if !waiting.is_empty() {
            // 겹쳐 정의한 것을 다 보이려면 모두 불러와야 한다.
            Definition::Waiting(waiting)
        } else if !found.is_empty() {
            Definition::Found(found)
        } else if failed {
            Definition::Unknown
        } else {
            Definition::Missing
        }
    }

    /// 스키마의 함수·프로시저 폴더. 폴더는 관계 앞에 온다.
    fn routine_folders(&self, schema: Parent) -> impl Iterator<Item = Parent> {
        self.tree
            .children(schema)
            .iter()
            .copied()
            .map_while(|id| match self.tree.node(id).kind {
                NodeKind::Group(group) => Some((id, group)),
                _ => None,
            })
            .filter(|(_, group)| matches!(group, ObjectGroup::Functions | ObjectGroup::Procedures))
            .map(|(id, _)| Parent::Node(id))
    }
}

/// Ctrl을 누르고 가리킨 이름에 밑줄을 긋게 한다. 트리에 있거나 아직 불러오지 않아 모르는 이름만이다. 불러오지는 않는다.
pub struct DefinitionLinks {
    completion: Rc<SqlCompletion>,
}

impl DefinitionLinks {
    pub fn new(completion: Rc<SqlCompletion>) -> Self {
        Self { completion }
    }

    fn link(&self, text: &Rope, offset: usize, cx: &App) -> Option<LocationLink> {
        let site = self.completion.name_at(text, offset, cx)?;
        let NameTarget::Object(object) = &site.target else {
            return None;
        };
        let catalog = self.completion.catalog()?;
        let model = catalog.read(cx);
        match find_definition(model.tree(), object, model.dialect(), &[]) {
            Definition::Found(_) | Definition::Waiting(_) => {}
            Definition::Missing | Definition::Unknown | Definition::NoSchema => return None,
        }
        let name = Range {
            start: text.offset_to_position(site.span.start),
            end: text.offset_to_position(site.span.end),
        };
        Some(LocationLink {
            origin_selection_range: Some(name),
            // 정의는 글이 아니라 객체 패널에 있다. 에디터는 이름의 자리를 그대로 돌려받는다(`show_document`).
            target_uri: "dadb:definition".parse::<Uri>().ok()?,
            target_range: name,
            target_selection_range: name,
        })
    }
}

impl DefinitionProvider for DefinitionLinks {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<LocationLink>>> {
        Task::ready(Ok(self.link(text, offset, cx).into_iter().collect()))
    }
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        ExpectedObject, GroupParent, ObjectDetail, ObjectGroup, ObjectInfo, ObjectName, QueryError,
        RelationInfo, RelationKind, RoutineKind, SchemaInfo, ServerError, SqlDialect,
    };

    use super::{Definition, find_definition};
    use crate::catalog_session::{CatalogEvent, LoadId, Loaded};
    use crate::catalog_tree::{CatalogTree, GroupTable, NodeId, Parent};

    fn ok(id: LoadId, loaded: Loaded) -> CatalogEvent {
        CatalogEvent {
            id,
            result: Ok(loaded),
        }
    }

    fn schemas(names: &[&str]) -> Vec<SchemaInfo> {
        names
            .iter()
            .map(|name| SchemaInfo {
                name: (*name).into(),
            })
            .collect()
    }

    /// 스키마 `app`, `public`과 `search_path`를 불러 둔 트리. 스키마마다 함수 폴더가 있다.
    fn tree(search_path: &[&str]) -> CatalogTree {
        let mut tree = CatalogTree::new();
        tree.set_groups(GroupTable::read(|parent| match parent {
            GroupParent::Schema => &[ObjectGroup::Functions],
            GroupParent::Relation(_) => &[],
        }));
        let (id, _) = tree.request_search_path().unwrap();
        tree.apply(ok(id, Loaded::SearchPath(schemas(search_path))));
        let (id, _) = tree.request(Parent::Root).unwrap();
        tree.apply(ok(id, Loaded::Schemas(schemas(&["app", "public"]))));
        tree
    }

    fn schema(tree: &CatalogTree, name: &str) -> Parent {
        Parent::Node(tree.find_schema(name).unwrap())
    }

    fn put_relations(tree: &mut CatalogTree, schema: Parent, names: &[&str]) {
        let (id, _) = tree.request(schema).unwrap();
        let relations = names
            .iter()
            .map(|name| RelationInfo {
                name: (*name).into(),
                kind: RelationKind::Table,
            })
            .collect();
        tree.apply(ok(id, Loaded::Relations(relations)));
    }

    /// `schema`의 함수 폴더. 스키마의 자식 가운데 첫째다.
    fn functions(tree: &CatalogTree, schema: Parent) -> Parent {
        Parent::Node(tree.children(schema)[0])
    }

    fn put_functions(tree: &mut CatalogTree, folder: Parent, names: &[&str]) {
        let (id, _) = tree.request(folder).unwrap();
        let functions = names
            .iter()
            .map(|name| ObjectInfo {
                name: Some((*name).into()),
                detail: ObjectDetail::Routine {
                    kind: RoutineKind::Function,
                    arguments: "".into(),
                },
            })
            .collect();
        tree.apply(ok(id, Loaded::Objects(functions)));
    }

    fn child(tree: &CatalogTree, parent: Parent, name: &str) -> NodeId {
        *tree
            .children(parent)
            .iter()
            .find(|id| &*tree.node(**id).name == name)
            .unwrap()
    }

    fn named(schema: Option<&str>, name: &str, expected: ExpectedObject) -> ObjectName {
        ObjectName {
            database: None,
            schema: schema.map(Into::into),
            name: name.into(),
            expected,
        }
    }

    fn table(name: &str) -> ObjectName {
        named(None, name, ExpectedObject::Relation)
    }

    fn find(tree: &CatalogTree, object: &ObjectName) -> Definition {
        find_definition(tree, object, SqlDialect::Postgres, &[])
    }

    #[test]
    fn earlier_schema_is_read_before_a_later_one_answers() {
        let mut tree = tree(&["app", "public"]);
        let (app, public) = (schema(&tree, "app"), schema(&tree, "public"));
        put_relations(&mut tree, public, &["orders"]);

        assert_eq!(
            find(&tree, &table("orders")),
            Definition::Waiting(vec![app]),
            "app에도 orders가 있을 수 있다"
        );

        put_relations(&mut tree, app, &["orders"]);
        let orders = child(&tree, app, "orders");
        assert_eq!(
            find(&tree, &table("orders")),
            Definition::Found(vec![orders])
        );
    }

    #[test]
    fn failed_list_is_read_once_more() {
        let mut tree = tree(&["app", "public"]);
        let app = schema(&tree, "app");
        let (id, _) = tree.request(app).unwrap();
        tree.apply(CatalogEvent {
            id,
            result: Err(QueryError::Server(ServerError {
                sqlstate: "42501".into(),
                message: "permission denied".into(),
                detail: None,
                hint: None,
                position: None,
                native_code: None,
            })),
        });

        assert_eq!(
            find(&tree, &table("orders")),
            Definition::Waiting(vec![app])
        );
        assert_eq!(
            find_definition(&tree, &table("orders"), SqlDialect::Postgres, &[app]),
            Definition::Unknown
        );
    }

    /// 새로고침하는 동안에는 전에 본 목록으로 답하고, 거기 없으면 새 목록을 기다린다.
    #[test]
    fn list_being_refreshed_answers_only_what_it_has() {
        let mut tree = tree(&["public"]);
        let public = schema(&tree, "public");
        put_relations(&mut tree, public, &["orders"]);
        let orders = child(&tree, public, "orders");
        let _ = tree.refresh(public, |_| false);

        assert_eq!(
            find(&tree, &table("orders")),
            Definition::Found(vec![orders])
        );
        assert_eq!(
            find(&tree, &table("created_now")),
            Definition::Waiting(vec![public])
        );
    }

    /// 괄호를 붙여 불렀어도 함수가 없으면 테이블을, 테이블 자리에 썼어도 테이블이 없으면 함수를 찾는다.
    #[test]
    fn other_kind_is_found_when_the_expected_one_is_missing() {
        let mut tree = tree(&["public"]);
        let public = schema(&tree, "public");
        put_relations(&mut tree, public, &["orders", "both"]);
        let folder = functions(&tree, public);
        let called = |name| named(None, name, ExpectedObject::Routine);

        assert_eq!(
            find(&tree, &called("orders")),
            Definition::Waiting(vec![folder])
        );
        put_functions(&mut tree, folder, &["series", "both"]);

        for (object, parent) in [
            (called("orders"), public),
            (called("both"), folder),
            (table("both"), public),
            (table("series"), folder),
        ] {
            let found = child(&tree, parent, &object.name);
            assert_eq!(find(&tree, &object), Definition::Found(vec![found]));
        }
        assert_eq!(find(&tree, &table("nothing")), Definition::Missing);
    }

    /// `PostgreSQL`은 core가 이름을 서버처럼 바꿔 주므로 글자가 같아야 한다. `MySQL`은 대소문자를 가리지 않는다.
    #[test]
    fn letter_case_follows_the_dialect() {
        let mut tree = tree(&["public"]);
        let public = schema(&tree, "public");
        put_relations(&mut tree, public, &["Orders"]);
        let folder = functions(&tree, public);
        put_functions(&mut tree, folder, &[]);
        let orders = child(&tree, public, "Orders");
        let object = named(Some("public"), "orders", ExpectedObject::Relation);

        assert_eq!(find(&tree, &object), Definition::Missing);
        assert_eq!(
            find_definition(&tree, &object, SqlDialect::MySql, &[]),
            Definition::Found(vec![orders])
        );
    }

    #[test]
    fn schema_is_needed_without_a_search_path() {
        let mut tree = tree(&[]);
        let public = schema(&tree, "public");
        put_relations(&mut tree, public, &["orders"]);
        let orders = child(&tree, public, "orders");

        assert_eq!(find(&tree, &table("orders")), Definition::NoSchema);
        assert_eq!(
            find(
                &tree,
                &named(Some("public"), "orders", ExpectedObject::Relation)
            ),
            Definition::Found(vec![orders])
        );
        assert_eq!(
            find(
                &tree,
                &named(Some("gone"), "orders", ExpectedObject::Relation)
            ),
            Definition::Missing
        );
    }
}
