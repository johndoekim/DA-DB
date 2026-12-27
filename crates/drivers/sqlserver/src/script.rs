//! 테이블과 그 부속의 T-SQL 글을 짓는다. 서버에는 테이블의 DDL을 주는 기능이 없다. I/O가 없는 순수 함수다.

use std::fmt::Write as _;

use dadb_core::{SqlDialect, qualified_name, quote_identifier, tr_format};

use crate::catalog::text_literal;

const DIALECT: SqlDialect = SqlDialect::SqlServer;

pub(crate) fn ident(name: &str) -> String {
    quote_identifier(name, DIALECT).into_owned()
}

pub(crate) fn qualified(schema: &str, name: &str) -> String {
    qualified_name(schema, name, DIALECT)
}

/// 열의 값이 정해지는 방식.
pub(crate) enum ColumnValue {
    Plain,
    Identity {
        seed: Box<str>,
        increment: Box<str>,
        /// 복제가 넣는 행에는 번호를 매기지 않는다(`NOT FOR REPLICATION`).
        skips_replication: bool,
    },
    Computed {
        expression: Box<str>,
        persisted: bool,
    },
}

/// 기본값 제약.
pub(crate) struct DefaultValue {
    /// 사용자가 지은 이름. 서버가 지은 이름은 `None`이다. 그 이름을 글에 쓰면 다시 만들 때 굳어 버린다.
    pub name: Option<Box<str>>,
    pub definition: Box<str>,
}

pub(crate) struct Column {
    pub name: Box<str>,
    pub type_text: String,
    /// DB의 기본과 다른 정렬 규칙.
    pub collation: Option<Box<str>>,
    pub value: ColumnValue,
    pub sparse: bool,
    pub row_guid: bool,
    pub nullable: bool,
    /// 가림 함수(`MASKED WITH`).
    pub mask: Option<Box<str>>,
    pub default: Option<DefaultValue>,
}

impl Column {
    fn line(&self) -> String {
        let name = ident(&self.name);
        if let ColumnValue::Computed {
            expression,
            persisted,
        } = &self.value
        {
            let stored = match (persisted, self.nullable) {
                (false, _) => "",
                (true, true) => " PERSISTED",
                (true, false) => " PERSISTED NOT NULL",
            };
            return format!("{name} AS {expression}{stored}");
        }
        let mut line = format!("{name} {}", self.type_text);
        if let Some(collation) = &self.collation {
            let _ = write!(line, " COLLATE {collation}");
        }
        if self.sparse {
            line.push_str(" SPARSE");
        }
        if let Some(function) = &self.mask {
            let _ = write!(line, " MASKED WITH (FUNCTION = {})", text_literal(function));
        }
        if let ColumnValue::Identity {
            seed,
            increment,
            skips_replication,
        } = &self.value
        {
            let _ = write!(line, " IDENTITY({seed},{increment})");
            if *skips_replication {
                line.push_str(" NOT FOR REPLICATION");
            }
        }
        if self.row_guid {
            line.push_str(" ROWGUIDCOL");
        }
        line.push_str(if self.nullable { " NULL" } else { " NOT NULL" });
        if let Some(default) = &self.default {
            if let Some(name) = &default.name {
                let _ = write!(line, " CONSTRAINT {}", ident(name));
            }
            let _ = write!(line, " DEFAULT {}", default.definition);
        }
        line
    }
}

/// 정의 뒤에 붙이는, 꺼 두었다는 표시.
const DISABLED: &str = " DISABLED";

/// 인덱스의 열 하나.
pub(crate) struct KeyColumn {
    pub name: Box<str>,
    pub descending: bool,
}

/// 인덱스가 무엇을 지키는지.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Uniqueness {
    PrimaryKey,
    UniqueConstraint,
    UniqueIndex,
    Plain,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexShape {
    Rows,
    Columnstore,
}

pub(crate) struct Index {
    pub name: Box<str>,
    /// 서버가 지은 이름인지(기본 키와 고유 제약).
    pub server_named: bool,
    pub uniqueness: Uniqueness,
    pub shape: IndexShape,
    pub clustered: bool,
    pub disabled: bool,
    pub keys: Vec<KeyColumn>,
    pub included: Vec<Box<str>>,
    pub filter: Option<Box<str>>,
    /// 기본과 다른 설정(`FILLFACTOR = 80` 등).
    pub options: Vec<String>,
}

impl Index {
    pub(crate) fn is_constraint(&self) -> bool {
        matches!(
            self.uniqueness,
            Uniqueness::PrimaryKey | Uniqueness::UniqueConstraint
        )
    }

    /// 따로 만드는 문장. 기본 키와 고유 제약은 제약으로, 나머지는 인덱스로 만든다.
    pub(crate) fn statement(&self, table: &str) -> String {
        if self.is_constraint() {
            return format!(
                "ALTER TABLE {table} ADD CONSTRAINT {} {}",
                ident(&self.name),
                self.constraint_body()
            );
        }
        let unique = self.unique();
        let name = ident(&self.name);
        let text = match self.shape {
            IndexShape::Rows => format!(
                "CREATE {unique}{} INDEX {name} ON {table} ({})",
                self.placement(),
                self.key_list()
            ),
            IndexShape::Columnstore if self.clustered => {
                format!("CREATE CLUSTERED COLUMNSTORE INDEX {name} ON {table}")
            }
            IndexShape::Columnstore => format!(
                "CREATE NONCLUSTERED COLUMNSTORE INDEX {name} ON {table} ({})",
                self.key_list()
            ),
        };
        text + &self.tail("\n")
    }

    /// 이름과 테이블을 뺀 정의(#174). 꺼 두었으면 뒤에 `DISABLED`를 붙인다.
    pub(crate) fn definition(&self) -> String {
        let mut text = match self.shape {
            _ if self.is_constraint() => self.constraint_body(),
            IndexShape::Rows => format!(
                "{}{} INDEX ({}){}",
                self.unique(),
                self.placement(),
                self.key_list(),
                self.tail(" ")
            ),
            IndexShape::Columnstore if self.clustered => {
                format!("CLUSTERED COLUMNSTORE INDEX{}", self.tail(" "))
            }
            IndexShape::Columnstore => format!(
                "NONCLUSTERED COLUMNSTORE INDEX ({}){}",
                self.key_list(),
                self.tail(" ")
            ),
        };
        if self.disabled {
            text.push_str(DISABLED);
        }
        text
    }

    fn unique(&self) -> &'static str {
        if self.uniqueness == Uniqueness::UniqueIndex {
            "UNIQUE "
        } else {
            ""
        }
    }

    /// 열 목록 뒤의 것: 포함 열, 조건, 설정. 저마다 앞에 `before`를 둔다.
    fn tail(&self, before: &str) -> String {
        let mut text = String::new();
        if !self.included.is_empty() {
            let _ = write!(text, "{before}INCLUDE ({})", names(&self.included));
        }
        if let Some(filter) = &self.filter {
            let _ = write!(text, "{before}WHERE {filter}");
        }
        text + &with_options(&self.options, before)
    }

    /// 따로 만드는 문장과, 꺼 둔 것이면 끄는 문장.
    pub(crate) fn statements(&self, table: &str) -> Vec<String> {
        std::iter::once(self.statement(table))
            .chain(self.disable(table))
            .collect()
    }

    fn disable(&self, table: &str) -> Option<String> {
        self.disabled
            .then(|| format!("ALTER INDEX {} ON {table} DISABLE", ident(&self.name)))
    }

    /// 테이블을 만드는 글 안의 제약 줄. 서버가 지은 이름은 쓰지 않는다. 다만 꺼 둔 것은 뒤에서 이름으로 끄므로 쓴다.
    fn line(&self) -> String {
        if self.server_named && !self.disabled {
            self.constraint_body()
        } else {
            format!(
                "CONSTRAINT {} {}",
                ident(&self.name),
                self.constraint_body()
            )
        }
    }

    fn constraint_body(&self) -> String {
        let word = if self.uniqueness == Uniqueness::PrimaryKey {
            "PRIMARY KEY"
        } else {
            "UNIQUE"
        };
        format!(
            "{word} {} ({}){}",
            self.placement(),
            self.key_list(),
            with_options(&self.options, " ")
        )
    }

    fn placement(&self) -> &'static str {
        if self.clustered {
            "CLUSTERED"
        } else {
            "NONCLUSTERED"
        }
    }

    pub(crate) fn key_list(&self) -> String {
        let keys: Vec<String> = self
            .keys
            .iter()
            .map(|key| {
                let order = if key.descending { " DESC" } else { "" };
                format!("{}{order}", ident(&key.name))
            })
            .collect();
        keys.join(", ")
    }
}

fn with_options(options: &[String], before: &str) -> String {
    if options.is_empty() {
        String::new()
    } else {
        format!("{before}WITH ({})", options.join(", "))
    }
}

fn names(list: &[Box<str>]) -> String {
    let quoted: Vec<String> = list.iter().map(|name| ident(name)).collect();
    quoted.join(", ")
}

/// 검사 제약이나 외래 키.
pub(crate) struct Constraint {
    pub name: Box<str>,
    pub server_named: bool,
    pub disabled: bool,
    pub rule: Rule,
    pub skips_replication: bool,
}

pub(crate) enum Rule {
    Check {
        definition: Box<str>,
    },
    ForeignKey {
        columns: Vec<Box<str>>,
        /// 대상 테이블(`스키마.이름`).
        target: String,
        target_columns: Vec<Box<str>>,
        /// `ON DELETE` 뒤의 글. 기본(`NO ACTION`)이면 `None`이다.
        on_delete: Option<String>,
        on_update: Option<String>,
    },
}

impl Constraint {
    /// 테이블을 만드는 글 안의 줄. 서버가 지은 이름은 쓰지 않는다. 다만 꺼 둔 제약은 뒤에서 이름으로 끄므로 쓴다.
    fn line(&self) -> String {
        if self.server_named && !self.disabled {
            self.body()
        } else {
            format!("CONSTRAINT {} {}", ident(&self.name), self.body())
        }
    }

    /// 따로 더하는 문장과, 꺼 둔 제약이면 끄는 문장.
    pub(crate) fn statements(&self, table: &str) -> Vec<String> {
        let add = format!(
            "ALTER TABLE {table} ADD CONSTRAINT {} {}",
            ident(&self.name),
            self.body()
        );
        std::iter::once(add).chain(self.disable(table)).collect()
    }

    fn disable(&self, table: &str) -> Option<String> {
        self.disabled.then(|| {
            format!(
                "ALTER TABLE {table} NOCHECK CONSTRAINT {}",
                ident(&self.name)
            )
        })
    }

    /// 이름과 테이블을 뺀 정의(#174). 꺼 두었으면 뒤에 `DISABLED`를 붙인다.
    pub(crate) fn definition(&self) -> String {
        self.body() + if self.disabled { DISABLED } else { "" }
    }

    fn body(&self) -> String {
        let replication = if self.skips_replication {
            " NOT FOR REPLICATION"
        } else {
            ""
        };
        match &self.rule {
            Rule::Check { definition } => format!("CHECK{replication} {definition}"),
            Rule::ForeignKey {
                columns,
                target,
                target_columns,
                on_delete,
                on_update,
            } => {
                let mut text = format!(
                    "FOREIGN KEY ({}) REFERENCES {target} ({})",
                    names(columns),
                    names(target_columns)
                );
                for (event, action) in [("DELETE", on_delete), ("UPDATE", on_update)] {
                    if let Some(action) = action {
                        let _ = write!(text, " ON {event} {action}");
                    }
                }
                text + replication
            }
        }
    }
}

pub(crate) struct Table {
    /// `스키마.이름`
    pub name: String,
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub constraints: Vec<Constraint>,
    /// 테이블의 설정(`DATA_COMPRESSION = PAGE`).
    pub options: Vec<String>,
    /// 이 글이 다루지 않는 것. 있으면 앞에 주석으로 적는다.
    pub left_out: Vec<String>,
}

impl Table {
    /// 테이블, 제약이 아닌 인덱스, 인덱스가 있어야 하는 외래 키를 만들고 꺼 둔 제약과 인덱스를 끄는 문장들. 차례는 서버가 받는 순서다.
    pub(crate) fn statements(&self) -> Vec<String> {
        let (late, early): (Vec<&Constraint>, Vec<&Constraint>) = self
            .constraints
            .iter()
            .partition(|constraint| self.needs_index(constraint));
        let disable = |constraint: &&Constraint| constraint.disable(&self.name);
        let mut statements = vec![self.create(&early)];
        statements.extend(early.iter().filter_map(disable));
        statements.extend(index_statements(&self.indexes, &self.name));
        statements.extend(
            late.iter()
                .map(|constraint| format!("ALTER TABLE {} ADD {}", self.name, constraint.line())),
        );
        statements.extend(late.iter().filter_map(disable));
        statements
    }

    /// 이 테이블의 키가 아니라 고유 인덱스를 가리키는 외래 키인지. 테이블을 만들 때는 그 인덱스가 아직 없다.
    fn needs_index(&self, constraint: &Constraint) -> bool {
        let Rule::ForeignKey {
            target,
            target_columns,
            ..
        } = &constraint.rule
        else {
            return false;
        };
        let is_target = |index: &Index| {
            index.is_constraint()
                && index.keys.len() == target_columns.len()
                && index
                    .keys
                    .iter()
                    .all(|key| target_columns.contains(&key.name))
        };
        *target == self.name && !self.indexes.iter().any(is_target)
    }

    fn create(&self, constraints: &[&Constraint]) -> String {
        // 외래 키가 같은 테이블의 키를 가리킬 수 있어 키가 먼저다.
        let keys = self
            .indexes
            .iter()
            .filter(|index| index.is_constraint())
            .map(Index::line);
        let lines: Vec<String> = self
            .columns
            .iter()
            .map(Column::line)
            .chain(keys)
            .chain(constraints.iter().map(|constraint| constraint.line()))
            .collect();
        format!(
            "{}CREATE TABLE {} (\n    {}\n){}",
            left_out_note(&self.left_out),
            self.name,
            lines.join(",\n    "),
            with_options(&self.options, "\n")
        )
    }
}

/// 제약이 아닌 인덱스를 만드는 문장들과 꺼 둔 인덱스를 끄는 문장들. 클러스터 인덱스가 먼저다. 나중에 만들면 서버가 앞의 인덱스를
/// 모두 다시 만든다.
pub(crate) fn index_statements(indexes: &[Index], table: &str) -> Vec<String> {
    let (clustered, others): (Vec<&Index>, Vec<&Index>) = indexes
        .iter()
        .filter(|index| !index.is_constraint())
        .partition(|index| index.clustered);
    let disabled = indexes.iter().filter_map(|index| index.disable(table));
    clustered
        .into_iter()
        .chain(others)
        .map(|index| index.statement(table))
        .chain(disabled)
        .collect()
}

/// 글에 없는 것을 알리는 주석 줄. 다 있으면 빈 글이다.
pub(crate) fn left_out_note(left_out: &[String]) -> String {
    if left_out.is_empty() {
        return String::new();
    }
    // 이름에 줄바꿈이 있으면 주석이 거기서 끝난다.
    let list = left_out.join(", ").replace(['\r', '\n'], " ");
    tr_format!(
        "-- 이 DDL에 없는 것: {list}\n",
        "-- Not included in this DDL: {list}\n"
    )
}

/// 주석(`MS_Description`)을 다는 문장. `path`는 종류와 이름의 쌍이다(`SCHEMA`, `TABLE`, `COLUMN`).
pub(crate) fn describe(text: &str, path: &[(&str, &str)]) -> String {
    /// 서버는 주석을 7500바이트까지 받는다. `nvarchar`로는 이만큼이다. 더 긴 글은 `varchar`로 단 것이라 `N` 없이 적는다.
    const WIDE_LIMIT: usize = 3750;
    let value = text_literal(text);
    let value = if text.encode_utf16().count() > WIDE_LIMIT {
        value.trim_start_matches('N')
    } else {
        &value
    };
    let mut statement = format!("EXEC sys.sp_addextendedproperty N'MS_Description', {value}");
    for (kind, name) in path {
        let _ = write!(statement, ", N'{kind}', {}", text_literal(name));
    }
    statement
}

pub(crate) struct Sequence {
    pub type_text: String,
    pub start: Box<str>,
    pub increment: Box<str>,
    pub minimum: Box<str>,
    pub maximum: Box<str>,
    pub cycles: bool,
    pub cache: Cache,
}

pub(crate) enum Cache {
    Off,
    /// 크기는 서버가 정한다.
    ServerSize,
    Size(Box<str>),
}

impl Sequence {
    pub(crate) fn statement(&self, name: &str) -> String {
        let cycle = if self.cycles { "CYCLE" } else { "NO CYCLE" };
        let cache = match &self.cache {
            Cache::Off => "NO CACHE".to_owned(),
            Cache::ServerSize => "CACHE".to_owned(),
            Cache::Size(size) => format!("CACHE {size}"),
        };
        format!(
            "CREATE SEQUENCE {name} AS {}\n    START WITH {}\n    INCREMENT BY {}\n    \
             MINVALUE {}\n    MAXVALUE {}\n    {cycle}\n    {cache}",
            self.type_text, self.start, self.increment, self.minimum, self.maximum
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Column, ColumnValue, Constraint, DefaultValue, Index, IndexShape, KeyColumn, Rule, Table,
        Uniqueness, describe, left_out_note,
    };

    fn column(name: &str, type_text: &str, nullable: bool) -> Column {
        Column {
            name: name.into(),
            type_text: type_text.into(),
            collation: None,
            value: ColumnValue::Plain,
            sparse: false,
            row_guid: false,
            nullable,
            mask: None,
            default: None,
        }
    }

    fn index(name: &str, uniqueness: Uniqueness, clustered: bool, key: &str) -> Index {
        Index {
            name: name.into(),
            server_named: false,
            uniqueness,
            shape: IndexShape::Rows,
            clustered,
            disabled: false,
            keys: vec![KeyColumn {
                name: key.into(),
                descending: false,
            }],
            included: Vec::new(),
            filter: None,
            options: Vec::new(),
        }
    }

    fn check(name: &str) -> Constraint {
        Constraint {
            name: name.into(),
            server_named: false,
            disabled: false,
            rule: Rule::Check {
                definition: "([a]>(0))".into(),
            },
            skips_replication: false,
        }
    }

    fn table(
        columns: Vec<Column>,
        indexes: Vec<Index>,
        constraints: Vec<Constraint>,
    ) -> Vec<String> {
        Table {
            name: "app.t".into(),
            columns,
            indexes,
            constraints,
            options: Vec::new(),
            left_out: Vec::new(),
        }
        .statements()
    }

    /// 서버가 지은 이름(`DF__t__a__1A2B3C4D`)은 쓰지 않는다. 사용자가 지은 이름은 남긴다.
    #[test]
    fn only_user_names_are_written() {
        let with_default = |name: Option<&str>| Column {
            default: Some(DefaultValue {
                name: name.map(Into::into),
                definition: "((0))".into(),
            }),
            ..column("a", "int", false)
        };
        let key = |server_named| Index {
            server_named,
            ..index("PK__t__1", Uniqueness::PrimaryKey, true, "a")
        };
        assert_eq!(
            table(
                vec![with_default(None)],
                vec![key(true)],
                vec![Constraint {
                    server_named: true,
                    ..check("CK__t__2")
                }]
            ),
            [
                "CREATE TABLE app.t (\n    a int NOT NULL DEFAULT ((0)),\n    \
              PRIMARY KEY CLUSTERED (a),\n    CHECK ([a]>(0))\n)"
            ]
        );
        assert_eq!(
            table(
                vec![with_default(Some("df a"))],
                vec![key(false)],
                vec![check("ck")]
            ),
            [
                "CREATE TABLE app.t (\n    a int NOT NULL CONSTRAINT [df a] DEFAULT ((0)),\n    \
              CONSTRAINT PK__t__1 PRIMARY KEY CLUSTERED (a),\n    \
              CONSTRAINT ck CHECK ([a]>(0))\n)"
            ]
        );
    }

    /// 꺼 둔 제약은 만든 뒤 이름으로 끈다. 그 이름은 서버가 지었어도 글에 있어야 한다.
    #[test]
    fn disabled_constraint_is_named_then_turned_off() {
        let statements = table(
            vec![column("a", "int", true)],
            Vec::new(),
            vec![Constraint {
                server_named: true,
                disabled: true,
                ..check("CK__t__2")
            }],
        );
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].contains("CONSTRAINT CK__t__2 CHECK"));
        assert_eq!(
            statements[1],
            "ALTER TABLE app.t NOCHECK CONSTRAINT CK__t__2"
        );
    }

    #[test]
    fn clustered_index_comes_first_and_disabled_last() {
        let statements = table(
            vec![column("a", "int", true)],
            vec![
                Index {
                    disabled: true,
                    ..index("i1", Uniqueness::Plain, false, "a")
                },
                index("i2", Uniqueness::UniqueIndex, true, "a"),
            ],
            Vec::new(),
        );
        assert_eq!(
            statements[1..],
            [
                "CREATE UNIQUE CLUSTERED INDEX i2 ON app.t (a)",
                "CREATE NONCLUSTERED INDEX i1 ON app.t (a)",
                "ALTER INDEX i1 ON app.t DISABLE",
            ]
        );
    }

    #[test]
    fn note_stays_on_its_comment_line() {
        assert_eq!(left_out_note(&[]), "");
        assert_eq!(
            left_out_note(&["XML 인덱스 a\nDROP TABLE t".into(), "파티션".into()]),
            "-- 이 DDL에 없는 것: XML 인덱스 a DROP TABLE t, 파티션\n"
        );
    }

    #[test]
    fn description_quotes_text_and_names() {
        assert_eq!(
            describe("It's", &[("SCHEMA", "a'b"), ("TABLE", "t")]),
            "EXEC sys.sp_addextendedproperty N'MS_Description', N'It''s', N'SCHEMA', N'a''b', N'TABLE', N't'"
        );
    }
}
