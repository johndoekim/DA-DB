//! 화면에서 만들고 고친 테이블(#172)의 문장을 실제 DB에서 실행해 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

pub mod read;

use dadb_core::{
    ColumnKey, ColumnShape, CommitMode, Connection, ConstraintKind, Ddl, DdlTarget, DesignFeature,
    DropTarget, EditScope, EditTransaction, Execution, FixedOffset, ForeignDraft, ForeignPair,
    GroupParent, IndexKey, IndexKind, KeyDraft, KeySpec, Nullability, Numbering, ObjectDetail,
    ObjectGroup, ObjectScope, QueryError, ReferentialAction, RelationKind, ShapeValue, SqlDialect,
    TableDesign, TableDraft, Value, alter_table_sql, can_drop, create_table_sql, drop_sql,
    qualified_name, quote_identifier, rename_relation_sql, supports,
};
use read::read;

/// 따옴표로 감싸야 하는 글자가 모두 든 이름.
const ODD: &str = "Order \"한`글]'s";

/// DB마다 다른 타입의 이름.
pub struct Types {
    pub number: &'static str,
    pub text: &'static str,
    pub longer_text: &'static str,
    pub amount: &'static str,
    pub wider_amount: &'static str,
}

/// 시험할 자리: 연결, 방언, 비어 있는 스키마.
pub struct Place<'a> {
    pub conn: &'a mut dyn Connection,
    pub dialect: SqlDialect,
    pub schema: &'a str,
}

impl Place<'_> {
    /// 앱처럼 실행한다. 트랜잭션이 되는 DB는 묶고, 실패하면 되돌린다.
    async fn apply(&mut self, statements: &[String]) -> Result<(), String> {
        let whole = supports(self.dialect, DesignFeature::Transaction);
        if whole {
            let begin = EditTransaction::new(self.dialect, CommitMode::Auto)
                .expect("트랜잭션이 있는 DB다")
                .begin;
            self.command(begin).await.expect("트랜잭션을 연다");
        }
        for sql in statements {
            if let Err(error) = self.command(sql).await {
                if whole {
                    let undone = self.command("ROLLBACK").await;
                    // SQL Server는 어떤 오류에서는 스스로 되돌리고 트랜잭션을 끝낸다.
                    let by_server = self.dialect == SqlDialect::SqlServer;
                    assert!(undone.is_ok() || by_server, "{undone:?}");
                }
                return Err(error);
            }
        }
        if whole {
            self.command("COMMIT").await.expect("저장한다");
        }
        Ok(())
    }

    async fn applied(&mut self, statements: &[String]) {
        if let Err(error) = self.apply(statements).await {
            panic!("실행되어야 한다: {error}\n{}", statements.join(";\n"));
        }
    }

    async fn command(&mut self, sql: &str) -> Result<(), String> {
        match self.conn.execute(sql).await {
            Ok(Execution::Command { .. }) => Ok(()),
            Ok(Execution::Rows(_)) => panic!("열 없는 결과여야 한다: {sql}"),
            Err(QueryError::Server(error)) => Err(error.message.to_string()),
            Err(error) => panic!("서버의 답이어야 한다: {error:?}"),
        }
    }

    async fn design(&mut self, table: &str) -> TableDesign {
        let shape = self
            .conn
            .table_shape(self.schema, table)
            .await
            .expect("구조를 읽는다")
            .unwrap_or_else(|| panic!("테이블이 있어야 한다: {table}"));
        let scope = ObjectScope::Relation {
            schema: self.schema,
            relation: table,
        };
        let mut objects = Vec::new();
        for group in [ObjectGroup::Constraints, ObjectGroup::Indexes] {
            objects.push(
                self.conn
                    .objects(scope, group)
                    .await
                    .expect("객체를 읽는다"),
            );
        }
        let indexes = objects.pop().unwrap_or_default();
        let constraints = objects.pop().unwrap_or_default();
        TableDesign::new((self.schema, table), shape, constraints, indexes)
    }

    /// `table`을 `edit`대로 고친다.
    pub async fn alter(&mut self, table: &str, edit: impl FnOnce(&TableDesign, &mut TableDraft)) {
        let design = self.design(table).await;
        let mut draft = design.draft();
        edit(&design, &mut draft);
        let change = alter_table_sql(&design, &draft, self.dialect).expect("문장을 만든다");
        assert!(!change.statements.is_empty(), "바꾼 것이 있다");
        self.applied(&change.statements).await;
    }

    fn quoted(&self, name: &str) -> String {
        quote_identifier(name, self.dialect).into_owned()
    }

    pub async fn definition(&mut self, table: &str) -> String {
        let target = DdlTarget::Relation {
            schema: self.schema,
            name: table,
            kind: RelationKind::Table,
        };
        match self.conn.ddl(target).await.expect("DDL을 읽는다") {
            Ddl::Text(text) => text,
            other => panic!("DDL이 있어야 한다: {other:?}"),
        }
    }
}

/// 만든 테이블을 읽은 것과, 여러 곳을 한꺼번에 고친 뒤 읽은 것. 서버가 지은 제약의 이름은 뺀다.
pub async fn tables_are_made_and_changed(place: &mut Place<'_>, types: &Types) -> [Vec<String>; 2] {
    make_parent(place, types).await;
    let draft = first_draft(place, types);
    let made = create_table_sql(place.schema, &draft, place.dialect).expect("문장을 만든다");
    place.applied(&made.statements).await;
    let design = place.design(ODD).await;
    let made = described(&design);

    // 서버가 준 글을 그대로 두면 바꿀 것이 없다.
    let same = alter_table_sql(&design, &design.draft(), place.dialect).expect("문장을 만든다");
    assert_eq!(same.statements, [] as [String; 0]);

    let table = qualified_name(place.schema, ODD, place.dialect);
    let (group, odd) = (place.quoted("group"), place.quoted("이름 \"a\""));
    let parent = qualified_name(place.schema, "Parent", place.dialect);
    for sql in [
        format!("INSERT INTO {parent} VALUES (7)"),
        format!("INSERT INTO {table} ({group}, {odd}) VALUES (7, 1)"),
        format!("INSERT INTO {table} ({group}, {odd}) VALUES (7, 2)"),
    ] {
        place.command(&sql).await.expect("넣는다");
    }
    failed_change_leaves_nothing(place, &design).await;

    let whole = supports(place.dialect, DesignFeature::ChangeColumn);
    place
        .alter(ODD, |design, draft| change_it(design, draft, types, whole))
        .await;
    let after = place.design("renamed").await;
    let untouched = |design: &TableDesign| -> ColumnShape {
        let mut columns = design.shape.columns.iter();
        let found = columns.find(|column| &*column.name == "이름 \"a\"");
        found.expect("고치지 않은 열이 있다").clone()
    };
    assert_eq!(untouched(&after), untouched(&design));

    let table = qualified_name(place.schema, "renamed", place.dialect);
    let new_group = place.quoted("Group 2");
    let rows = read(
        place.conn,
        &format!("SELECT {new_group}, state, added FROM {table} ORDER BY id"),
    )
    .await;
    let row: Vec<String> = rows
        .row(1)
        .expect("행이 남아 있다")
        .iter()
        .map(|value| {
            let mut out = String::new();
            Value::write_plain(value, &mut out, &FixedOffset::from_seconds(0));
            out
        })
        .collect();
    assert_eq!(row, ["7", "new", "5"]);
    names_are_swapped(place, types).await;
    [made, described(&after)]
}

async fn make_parent(place: &mut Place<'_>, types: &Types) {
    let mut draft = TableDraft::new("Parent");
    let id = draft.add_column();
    let column = draft.column_mut(id).expect("방금 더한 열");
    (column.name, column.type_text) = ("Id".into(), types.number.into());
    column.key = ColumnKey::Primary;
    let made = create_table_sql(place.schema, &draft, place.dialect).expect("문장을 만든다");
    place.applied(&made.statements).await;
}

fn first_draft(place: &Place<'_>, types: &Types) -> TableDraft {
    let comments = supports(place.dialect, DesignFeature::Comments);
    let comment = |text: &str| {
        if comments {
            text.to_owned()
        } else {
            String::new()
        }
    };
    let mut draft = TableDraft::new(ODD);
    draft.comment = comment("주문 '목록'\\\n둘째 줄");
    let ids = [
        ("id", types.number, "", ""),
        ("group", types.number, "", ""),
        ("이름 \"a\"", types.number, "3", "그대로"),
        ("state", types.text, "'new'", "상태"),
        ("Amount", types.amount, "0", ""),
        ("note", types.text, "'it''s; -- x'", "지울 열"),
    ]
    .map(|(name, type_text, default, text)| {
        let id = draft.add_column();
        let column = draft.column_mut(id).expect("방금 더한 열");
        column.name = name.into();
        column.type_text = type_text.into();
        column.default = default.into();
        column.comment = comment(text);
        id
    });
    let [id, group, odd, state, amount, _] = ids;
    let column = draft.column_mut(id).expect("id");
    (column.key, column.numbering) = (ColumnKey::Primary, Numbering::Auto);
    for id in [group, amount] {
        draft.column_mut(id).expect("열").nullability = Nullability::NotNull;
    }
    let state_name = place.quoted("state");
    draft.keys = [
        ("", KeySpec::Unique(vec![group, odd])),
        (
            "to_parent",
            KeySpec::Foreign(ForeignDraft {
                schema: place.schema.into(),
                relation: "Parent".into(),
                pairs: vec![ForeignPair {
                    from: Some(group),
                    to: "Id".into(),
                }],
                on_delete: ReferentialAction::Cascade,
                on_update: ReferentialAction::NoAction,
            }),
        ),
        ("state check", KeySpec::Check(format!("{state_name} <> ''"))),
        (
            "by amount",
            KeySpec::Index {
                columns: vec![amount, state],
                kind: IndexKind::Plain,
            },
        ),
    ]
    .map(|(name, spec)| KeyDraft {
        name: name.into(),
        spec,
    })
    .into();
    draft
}

/// 한꺼번에 고친다. `whole`이 아니면(SQLite) 되는 것만 고친다.
fn change_it(design: &TableDesign, draft: &mut TableDraft, types: &Types, whole: bool) {
    let id_of = |draft: &TableDraft, name: &str| {
        let mut columns = draft.columns.iter();
        columns.find(|column| column.name == name).expect("열").id
    };
    let [id, group, state, amount, note] =
        ["id", "group", "state", "Amount", "note"].map(|name| id_of(draft, name));
    draft.name = "renamed".into();
    draft.column_mut(group).expect("group").name = "Group 2".into();
    draft.remove_column(note);
    let added = draft.add_column();
    let column = draft.column_mut(added).expect("방금 더한 열");
    (column.name, column.type_text) = ("added".into(), types.number.into());
    (column.default, column.nullability) = ("5".into(), Nullability::NotNull);
    draft.dropped_indexes.extend(0..design.indexes.len());
    draft.keys.push(KeyDraft {
        name: String::new(),
        spec: KeySpec::Index {
            columns: vec![id, added],
            kind: IndexKind::Unique,
        },
    });
    if !whole {
        return;
    }
    draft.column_mut(added).expect("added").comment = "더한 열".into();
    draft.comment = "고친 주석".into();
    let column = draft.column_mut(state).expect("state");
    column.type_text = types.longer_text.into();
    column.default = "'old'".into();
    column.comment = "바꾼 ' 상태".into();
    column.key = ColumnKey::Primary;
    let column = draft.column_mut(amount).expect("Amount");
    column.type_text = types.wider_amount.into();
    column.nullability = Nullability::Nullable;
    let checks = design.constraints.iter().enumerate();
    draft.dropped_constraints.extend(
        checks
            .filter(|(_, constraint)| constraint.name.as_deref() == Some("state check"))
            .map(|(ix, _)| ix),
    );
    draft.keys.push(KeyDraft {
        name: "amount once".into(),
        spec: KeySpec::Unique(vec![amount, id]),
    });
}

/// 겹치는 값에 고유 인덱스를 만들 수 없다. 함께 더한 열도 남지 않는다.
async fn failed_change_leaves_nothing(place: &mut Place<'_>, design: &TableDesign) {
    let mut draft = design.draft();
    let state = draft.columns[3].id;
    let extra = draft.add_column();
    let column = draft.column_mut(extra).expect("방금 더한 열");
    (column.name, column.type_text) = ("extra".into(), "int".into());
    draft.keys.push(KeyDraft {
        name: "state once".into(),
        spec: KeySpec::Index {
            columns: vec![state],
            kind: IndexKind::Unique,
        },
    });
    let change = alter_table_sql(design, &draft, place.dialect).expect("문장을 만든다");
    let failed = place.apply(&change.statements).await;
    assert!(failed.is_err(), "{:?}", change.statements);
    assert_eq!(&place.design(ODD).await, design, "모두 처음 그대로다");
}

/// 두 열의 이름을 맞바꾸면 값은 열을 따라간다.
async fn names_are_swapped(place: &mut Place<'_>, types: &Types) {
    let mut draft = TableDraft::new("swap");
    for name in ["a", "b"] {
        let id = draft.add_column();
        let column = draft.column_mut(id).expect("방금 더한 열");
        (column.name, column.type_text) = (name.into(), types.number.into());
    }
    let made = create_table_sql(place.schema, &draft, place.dialect).expect("문장을 만든다");
    place.applied(&made.statements).await;
    let table = qualified_name(place.schema, "swap", place.dialect);
    let insert = format!("INSERT INTO {table} (a, b) VALUES (1, 2)");
    place.command(&insert).await.expect("넣는다");
    place
        .alter("swap", |_, draft| {
            draft.columns[0].name = "b".into();
            draft.columns[1].name = "a".into();
        })
        .await;
    let rows = read(place.conn, &format!("SELECT a, b FROM {table}")).await;
    assert_eq!(rows.row(0), Some(&[Value::Int(2), Value::Int(1)][..]));
}

/// 읽은 구조를 줄마다 적은 글. 테이블의 주석, 열, 이름순의 제약과 인덱스다.
fn described(design: &TableDesign) -> Vec<String> {
    let columns = design.shape.columns.iter().map(|column| {
        let mut line = format!("{} {}", column.name, column.type_text);
        if column.nullability == Nullability::NotNull {
            line.push_str(" not null");
        }
        if column.key == ColumnKey::Primary {
            line.push_str(" key");
        }
        match &column.value {
            ShapeValue::Given(None) => {}
            ShapeValue::Given(Some(default)) => {
                line.push_str(" = ");
                line.push_str(&default.text);
            }
            ShapeValue::AutoNumber => line.push_str(" auto"),
            ShapeValue::Computed => line.push_str(" computed"),
        }
        if let Some(comment) = &column.comment {
            line.push_str(" # ");
            line.push_str(comment);
        }
        line
    });
    let objects = design.constraints.iter().chain(&design.indexes);
    let mut keys: Vec<String> = objects
        .map(|object| {
            let (kind, columns) = match &object.detail {
                ObjectDetail::Constraint { kind, columns } => match kind {
                    ConstraintKind::PrimaryKey => ("primary".to_owned(), columns),
                    ConstraintKind::Unique => ("unique".to_owned(), columns),
                    ConstraintKind::ForeignKey(target) => (
                        format!("to {}({})", target.relation, target.columns.join(", ")),
                        columns,
                    ),
                    // 검사 제약의 열은 DB에 따라 알려 주지 않는다.
                    ConstraintKind::Check => {
                        return format!("check {}", object.name.as_deref().unwrap_or("-"));
                    }
                    ConstraintKind::Exclusion => ("exclusion".to_owned(), columns),
                },
                ObjectDetail::Index { key, columns } => (
                    if *key == IndexKey::Unique {
                        "unique index".to_owned()
                    } else {
                        "index".to_owned()
                    },
                    columns,
                ),
                other => panic!("제약이나 인덱스여야 한다: {other:?}"),
            };
            // 서버가 지은 이름은 밑줄 둘이나 테이블의 이름, 열의 이름으로 되어 있다.
            let given = ["to_parent", "by amount", "amount once"];
            let name = object.name.as_deref().unwrap_or_default();
            let name = if given.contains(&name) || name.starts_with("idx_") {
                format!(" {name}")
            } else {
                String::new()
            };
            format!("{kind}{name} ({})", columns.join(", "))
        })
        .collect();
    keys.sort();
    design
        .shape
        .comment
        .iter()
        .map(|comment| format!("# {comment}"))
        .chain(columns)
        .chain(keys)
        .collect()
}

/// 열마다 주석과 NULL을 바꿨다가 되돌리면 테이블의 DDL이 처음과 같다. 앱이 모르는 속성을 잃으면 달라진다.
pub async fn changes_keep_other_attributes(place: &mut Place<'_>, table: &str) {
    let before = place.definition(table).await;
    let first = place.design(table).await;
    let mut tried = 0;
    for (ix, column) in first.shape.columns.iter().enumerate() {
        if column.scope == EditScope::NameOnly {
            continue;
        }
        tried += 1;
        let other = match column.nullability {
            Nullability::Nullable => Nullability::NotNull,
            Nullability::NotNull => Nullability::Nullable,
        };
        let comment = column.comment.as_deref().unwrap_or_default();
        for (comment, nullability) in [("잠깐", other), (comment, column.nullability)] {
            place
                .alter(table, |_, draft| {
                    let column = &mut draft.columns[ix];
                    column.comment = comment.into();
                    if column.key == ColumnKey::Plain {
                        column.nullability = nullability;
                    }
                })
                .await;
        }
        assert_eq!(place.definition(table).await, before, "{}", column.name);
    }
    assert!(tried > 0, "바꿔 본 열이 있다");
}

/// `table`과 `view`의 이름을 바꾸고, 그 객체와 스키마의 객체를 모두 지운 뒤, 둘도 지운다. 돌려주는 것은 지운 객체의 종류와 이름이다.
pub async fn objects_are_renamed_and_dropped(
    place: &mut Place<'_>,
    table: &str,
    view: &str,
) -> Vec<String> {
    let mut dropped = Vec::new();
    let schema = place.schema;
    let mut names = Vec::new();
    for (name, kind) in [(view, RelationKind::View), (table, RelationKind::Table)] {
        let new = format!("{name} New]\"`'");
        let old = (schema, name);
        let name = match rename_relation_sql(old, kind, &new, place.dialect) {
            Some(sql) => {
                place.applied(&[sql]).await;
                new
            }
            None => name.to_owned(),
        };
        names.push((name, kind));
    }
    let scopes = names
        .iter()
        .map(|(name, kind)| {
            let scope = ObjectScope::Relation {
                schema,
                relation: name,
            };
            (scope, GroupParent::Relation(*kind))
        })
        .chain([(ObjectScope::Schema(schema), GroupParent::Schema)]);
    for (scope, parent) in scopes {
        for group in place.conn.object_groups(parent) {
            let objects = place.conn.objects(scope, *group).await.expect("읽는다");
            for object in &objects {
                let target = DropTarget::Object { scope, object };
                if !can_drop(target, place.dialect) {
                    continue;
                }
                let sql = drop_sql(target, place.dialect, false).expect("지우는 문장이 있다");
                place.applied(&[sql]).await;
                let name = object.name.as_deref().unwrap_or_default();
                dropped.push(format!("{group:?} {name}"));
            }
            let left = place.conn.objects(scope, *group).await.expect("읽는다");
            let left = left
                .iter()
                .filter(|object| can_drop(DropTarget::Object { scope, object }, place.dialect));
            assert_eq!(left.count(), 0, "{group:?}");
        }
    }
    for (name, kind) in &names {
        let target = DropTarget::Relation {
            schema,
            name,
            kind: *kind,
        };
        let sql = drop_sql(target, place.dialect, false).expect("지우는 문장이 있다");
        place.applied(&[sql]).await;
    }
    let left = place.conn.relations(schema).await.expect("읽는다");
    let is_ours = |name: &str| names.iter().any(|(ours, _)| **ours == *name);
    assert!(!left.iter().any(|relation| is_ours(&relation.name)));
    dropped
}
