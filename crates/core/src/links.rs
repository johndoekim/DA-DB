//! 외래 키로 이어진 행 찾기(#158). 결과의 셀 하나에서 그 행이 가리키는 행과 그 행을 참조하는 행을 여는 문장을 만든다.
//!
//! 차례는 이렇다.
//!
//! 1. [`linked_relation`]: 고른 셀의 열이 온 테이블과, 결과 열마다 그 테이블의 어느 열인지.
//! 2. [`relation_links`]: 그 테이블의 외래 키(제약 목록)와 그 테이블을 참조하는 외래 키
//!    ([`Connection::referencing_keys`](crate::Connection::referencing_keys))를 하나의 목록으로.
//! 3. [`Link::values`]: 한 행의 값으로 조건을 채운다. 채울 수 없으면 그 까닭([`LinkGap`]).
//! 4. [`Link::select_sql`]: 여는 문장.

use crate::catalog::{ConstraintKind, ObjectDetail, ObjectInfo};
use crate::complete::same_name;
use crate::edit::{EditRelation, KeyMatch, shows_type_only, write_key};
use crate::ident::{qualified_name, quote_identifier};
use crate::result::OriginName;
use crate::sql_check::SqlDialect;
use crate::tr_format;
use crate::value::{UtcOffsetSource, Value};

/// 어떤 관계를 참조하는 외래 키 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferencingKey {
    /// 외래 키를 가진 관계의 스키마.
    pub schema: Box<str>,
    /// 외래 키를 가진 관계.
    pub relation: Box<str>,
    /// 외래 키의 열.
    pub columns: Box<[Box<str>]>,
    /// 참조되는 열. `columns`와 같은 순서다.
    pub targets: Box<[Box<str>]>,
}

/// 외래 키의 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkDirection {
    /// 이 행이 저쪽 행을 가리킨다.
    Target,
    /// 저쪽 행이 이 행을 참조한다.
    Referencing,
}

/// 외래 키로 이어진 관계 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// 방향.
    pub direction: LinkDirection,
    /// 저쪽 관계.
    pub relation: EditRelation,
    /// 짝을 이루는 열들.
    pub columns: Box<[LinkColumn]>,
}

/// 이어진 열의 짝.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkColumn {
    /// 결과의 테이블에 있는 열.
    pub here: Box<str>,
    /// 저쪽 관계의 열.
    pub there: Box<str>,
}

/// 이 행으로는 이어진 행을 열 수 없는 까닭.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkGap {
    /// 외래 키의 열이 결과에 없다.
    #[error("{}", tr_format!(
        "{column} 열이 결과에 없습니다",
        "Column {column} is not in the result"
    ))]
    NotInResult {
        /// 없는 열.
        column: Box<str>,
    },
    /// 같은 테이블 열이 결과에 여러 번 있고 값이 다르다(자기 조인).
    #[error("{}", tr_format!(
        "{column} 열이 결과에 여러 번 있고 값이 다릅니다",
        "Column {column} appears more than once with different values"
    ))]
    Ambiguous {
        /// 여러 번 있는 열.
        column: Box<str>,
    },
    /// 값이 NULL이다. NULL이 든 외래 키는 아무 행도 가리키지 않는다.
    #[error("{}", tr_format!("{column} 값이 NULL입니다", "{column} is NULL"))]
    Null {
        /// NULL인 열.
        column: Box<str>,
    },
    /// 값 대신 타입 이름만 받았거나, 저장하지 않은 새 행의 기본값이다.
    #[error("{}", tr_format!(
        "{column} 값을 알 수 없습니다",
        "The value of {column} is not known"
    ))]
    Unknown {
        /// 값을 모르는 열.
        column: Box<str>,
    },
}

/// 결과의 셀이 온 테이블.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedRelation {
    /// 테이블.
    pub relation: EditRelation,
    /// 결과 열마다 이 테이블의 어느 열인지. 다른 테이블의 열이나 식이면 `None`이다.
    pub columns: Box<[Option<Box<str>>]>,
}

/// 결과의 `col`열이 온 테이블. 테이블에서 온 열이 아니면 `None`.
#[must_use]
pub fn linked_relation(origins: &[Option<OriginName>], col: usize) -> Option<LinkedRelation> {
    let origin = origins.get(col)?.as_ref()?;
    let relation = EditRelation {
        database: origin.database.clone(),
        schema: origin.schema.clone(),
        relation: origin.relation.clone(),
    };
    let columns = origins
        .iter()
        .map(|origin| {
            origin
                .as_ref()
                .filter(|origin| relation.holds(origin))
                .map(|origin| origin.column.clone())
        })
        .collect();
    Some(LinkedRelation { relation, columns })
}

/// `table`과 외래 키로 이어진 관계들. `constraints`는 `table`의 제약, `referencing`은 `table`을 참조하는 외래 키다.
///
/// `cell`열이 든 외래 키가 먼저이고, 그 안에서는 가리키는 것이 먼저다. 대상 열을 모르는 제약은 뺀다(부르는 쪽이 대상의 기본
/// 키로 채워 넘긴다).
#[must_use]
pub fn relation_links(
    table: &LinkedRelation,
    cell: usize,
    constraints: &[ObjectInfo],
    referencing: &[ReferencingKey],
    dialect: SqlDialect,
) -> Vec<Link> {
    let there = |schema: &str, relation: &str| EditRelation {
        database: table.relation.database.clone(),
        schema: schema.into(),
        relation: relation.into(),
    };
    let targets = constraints.iter().filter_map(|object| {
        let ObjectDetail::Constraint {
            kind: ConstraintKind::ForeignKey(target),
            columns,
        } = &object.detail
        else {
            return None;
        };
        Some(Link {
            direction: LinkDirection::Target,
            relation: there(&target.schema, &target.relation),
            columns: pairs(columns, &target.columns)?,
        })
    });
    let sources = referencing.iter().filter_map(|key| {
        Some(Link {
            direction: LinkDirection::Referencing,
            relation: there(&key.schema, &key.relation),
            columns: pairs(&key.targets, &key.columns)?,
        })
    });
    let mut links: Vec<Link> = targets.chain(sources).collect();
    let cell = table.columns.get(cell).and_then(Option::as_deref);
    // 안정 정렬이라 같은 묶음 안의 차례는 그대로다.
    links.sort_by_key(|link| {
        !cell.is_some_and(|cell| {
            link.columns
                .iter()
                .any(|column| same_name(&column.here, cell, dialect))
        })
    });
    links
}

fn pairs(here: &[Box<str>], there: &[Box<str>]) -> Option<Box<[LinkColumn]>> {
    (!here.is_empty() && here.len() == there.len()).then(|| {
        here.iter()
            .zip(there)
            .map(|(here, there)| LinkColumn {
                here: here.clone(),
                there: there.clone(),
            })
            .collect()
    })
}

impl Link {
    /// 짝을 이루는 열마다 이 행의 값. `columns`는 [`LinkedRelation::columns`], `cell`은 고른 결과 열, `value`는 결과 열의
    /// 값이다(모르면 `None`).
    ///
    /// 같은 테이블 열이 결과에 여러 번 있으면 고른 셀을 쓰고, 고른 셀이 아니면 값이 모두 같을 때만 쓴다.
    ///
    /// # Errors
    ///
    /// 채울 수 없으면 첫 까닭([`LinkGap`]).
    pub fn values<'a>(
        &self,
        columns: &[Option<Box<str>>],
        cell: usize,
        dialect: SqlDialect,
        value: impl Fn(usize) -> Option<&'a Value>,
    ) -> Result<Vec<&'a Value>, LinkGap> {
        self.columns
            .iter()
            .map(|LinkColumn { here, .. }| {
                let column = || here.clone();
                let is_here = |name: &Option<Box<str>>| {
                    name.as_deref()
                        .is_some_and(|name| same_name(here, name, dialect))
                };
                let found = if columns.get(cell).is_some_and(is_here) {
                    value(cell)
                } else {
                    let mut values = columns
                        .iter()
                        .enumerate()
                        .filter(|(_, name)| is_here(name))
                        .map(|(col, _)| value(col));
                    let first = values
                        .next()
                        .ok_or_else(|| LinkGap::NotInResult { column: column() })?;
                    if values.any(|other| other != first) {
                        return Err(LinkGap::Ambiguous { column: column() });
                    }
                    first
                };
                match found {
                    None => Err(LinkGap::Unknown { column: column() }),
                    Some(Value::Null) => Err(LinkGap::Null { column: column() }),
                    Some(value) if shows_type_only(value) => {
                        Err(LinkGap::Unknown { column: column() })
                    }
                    Some(value) => Ok(value),
                }
            })
            .collect()
    }

    /// 이어진 행을 읽는 문장(`SELECT * FROM … WHERE …;`). `values`는 [`Link::values`]의 값이다.
    #[must_use]
    pub fn select_sql(
        &self,
        values: &[&Value],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> String {
        let EditRelation {
            database,
            schema,
            relation,
        } = &self.relation;
        let mut out = "SELECT * FROM ".to_owned();
        if let Some(database) = database {
            out.push_str(&quote_identifier(database, dialect));
            out.push('.');
        }
        out.push_str(&qualified_name(schema, relation, dialect));
        self.write_where(&mut out, values, dialect, zone);
        out.push(';');
        out
    }

    /// 여는 문장의 조건만(`열 = 값 AND …`). 목록에 보일 때 쓴다.
    #[must_use]
    pub fn condition(
        &self,
        values: &[&Value],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> String {
        let mut out = String::new();
        self.write_where(&mut out, values, dialect, zone);
        out.split_off(" WHERE ".len())
    }

    fn write_where(
        &self,
        out: &mut String,
        values: &[&Value],
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) {
        let pairs: Vec<(&str, &Value)> = self
            .columns
            .iter()
            .zip(values)
            .map(|(column, &value)| (&*column.there, value))
            .collect();
        write_key(out, &pairs, dialect, zone, KeyMatch::Column);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Link, LinkColumn, LinkDirection, LinkGap, LinkedRelation, ReferencingKey, linked_relation,
        relation_links,
    };
    use crate::catalog::{ConstraintKind, ForeignTarget, ObjectDetail, ObjectInfo};
    use crate::edit::EditRelation;
    use crate::result::OriginName;
    use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer, Sqlite};
    use crate::value::{FixedOffset, Value};

    fn names(names: &[&str]) -> Box<[Box<str>]> {
        names.iter().map(|&name| name.into()).collect()
    }

    fn origins(columns: &[(&str, &str)]) -> Vec<Option<OriginName>> {
        columns
            .iter()
            .map(|&(relation, column)| {
                (!relation.is_empty()).then(|| OriginName::new("app", relation, column))
            })
            .collect()
    }

    fn table(columns: &[&str]) -> LinkedRelation {
        let columns: Vec<_> = columns.iter().map(|&column| ("orders", column)).collect();
        linked_relation(&origins(&columns), 0).expect("테이블 열이다")
    }

    fn foreign_key(columns: &[&str], relation: &str, targets: &[&str]) -> ObjectInfo {
        ObjectInfo {
            name: Some("fk".into()),
            detail: ObjectDetail::Constraint {
                kind: ConstraintKind::ForeignKey(ForeignTarget {
                    schema: "app".into(),
                    relation: relation.into(),
                    columns: names(targets),
                }),
                columns: names(columns),
            },
        }
    }

    fn referencing(relation: &str, columns: &[&str], targets: &[&str]) -> ReferencingKey {
        ReferencingKey {
            schema: "app".into(),
            relation: relation.into(),
            columns: names(columns),
            targets: names(targets),
        }
    }

    fn link(columns: &[(&str, &str)]) -> Link {
        Link {
            direction: LinkDirection::Target,
            relation: EditRelation {
                database: None,
                schema: "app".into(),
                relation: "t".into(),
            },
            columns: columns
                .iter()
                .map(|&(here, there)| LinkColumn {
                    here: here.into(),
                    there: there.into(),
                })
                .collect(),
        }
    }

    /// 고른 셀의 테이블만 본다. 조인한 다른 테이블의 열과 식은 빠진다.
    #[test]
    fn relation_comes_from_the_cell() {
        let origins = origins(&[
            ("orders", "id"),
            ("people", "id"),
            ("", ""),
            ("orders", "by"),
        ]);
        let found = linked_relation(&origins, 3).expect("테이블 열이다");
        assert_eq!(&*found.relation.relation, "orders");
        assert_eq!(
            *found.columns,
            [Some("id".into()), None, None, Some("by".into())]
        );
        assert_eq!(linked_relation(&origins, 2), None);
        assert_eq!(linked_relation(&origins, 9), None);
    }

    /// 고른 셀의 열이 든 외래 키가 먼저이고, 같은 묶음에서는 가리키는 것이 먼저다.
    #[test]
    fn links_of_the_cell_come_first() {
        let constraints = [
            foreign_key(&["shop"], "shops", &["id"]),
            foreign_key(&["buyer"], "people", &["id"]),
            foreign_key(&["odd"], "unknown", &[]),
        ];
        let keys = [
            referencing("lines", &["order_id"], &["id"]),
            referencing("notes", &["about"], &["buyer"]),
        ];
        let table = table(&["id", "shop", "buyer"]);
        let order = |cell| {
            relation_links(&table, cell, &constraints, &keys, Postgres)
                .iter()
                .map(|link| (link.direction, link.relation.relation.to_string()))
                .collect::<Vec<_>>()
        };
        let (to, from) = (LinkDirection::Target, LinkDirection::Referencing);
        assert_eq!(
            order(2),
            [
                (to, "people".to_owned()),
                (from, "notes".to_owned()),
                (to, "shops".to_owned()),
                (from, "lines".to_owned()),
            ]
        );
        assert_eq!(order(0)[0], (from, "lines".to_owned()));
    }

    #[test]
    fn values_need_every_column_once() {
        let read = |columns: &[&str], values: [Option<Value>; 2], dialect| {
            link(&[("a", "x"), ("b", "y")])
                .values(&table(columns).columns, 0, dialect, |col| {
                    values.get(col)?.as_ref()
                })
                .map(|values| values.into_iter().cloned().collect::<Vec<_>>())
        };
        let column = || Box::<str>::from("b");
        let (one, two) = (|| Some(Value::Int(1)), || Some(Value::Int(2)));
        let both = Ok(vec![Value::Int(1), Value::Int(2)]);
        assert_eq!(read(&["a", "b"], [one(), two()], Postgres), both);
        assert_eq!(
            read(&["a", "c"], [one(), two()], Postgres),
            Err(LinkGap::NotInResult { column: column() })
        );
        assert_eq!(
            read(&["a", "b"], [one(), Some(Value::Null)], Postgres),
            Err(LinkGap::Null { column: column() })
        );
        assert_eq!(
            read(&["a", "b"], [one(), None], Postgres),
            Err(LinkGap::Unknown { column: column() })
        );
        // 값 대신 타입 이름만 받은 칸이다.
        let hidden = Some(Value::Other("(tsquery)".into()));
        assert_eq!(
            read(&["a", "b"], [one(), hidden], Postgres),
            Err(LinkGap::Unknown { column: column() })
        );
        // PostgreSQL은 이름의 대소문자를 가리고 MySQL은 열 이름에서 가리지 않는다.
        assert!(read(&["a", "B"], [one(), two()], Postgres).is_err());
        assert_eq!(read(&["a", "B"], [one(), two()], MySql), both);
    }

    /// 자기 조인처럼 같은 열이 여러 번 있으면 고른 셀을 쓰고, 다른 열은 값이 같을 때만 쓴다.
    #[test]
    fn repeated_columns_must_agree() {
        let (one, two) = (Value::Int(1), Value::Int(2));
        let table = table(&["a", "b", "a", "b"]);
        let same = [&one, &one, &two, &one];
        let other = [&one, &one, &two, &two];

        assert_eq!(
            link(&[("a", "x")]).values(&table.columns, 2, Postgres, |col| same.get(col).copied()),
            Ok(vec![&two])
        );
        let both = link(&[("a", "x"), ("b", "y")]);
        assert_eq!(
            both.values(&table.columns, 2, Postgres, |col| same.get(col).copied()),
            Ok(vec![&two, &one])
        );
        assert_eq!(
            both.values(&table.columns, 2, Postgres, |col| other.get(col).copied()),
            Err(LinkGap::Ambiguous { column: "b".into() })
        );
    }

    #[test]
    fn select_quotes_names_and_values() {
        let zone = FixedOffset::UTC;
        let mut link = link(&[("a", "Order No"), ("b", "code")]);
        let (number, text) = (Value::Int(7), Value::Text("O'Neil".into()));
        let sql =
            |link: &Link, dialect: SqlDialect| link.select_sql(&[&number, &text], dialect, &zone);
        assert_eq!(
            sql(&link, Postgres),
            "SELECT * FROM app.t WHERE \"Order No\" = 7 AND code = 'O''Neil';"
        );
        assert_eq!(
            sql(&link, MySql),
            "SELECT * FROM app.t WHERE `Order No` = 7 AND code = 'O''Neil';"
        );
        // 외래 키는 열의 정렬로 견준다. 셀 편집의 키 조건과 달리 `COLLATE BINARY`를 붙이지 않는다.
        assert_eq!(
            sql(&link, Sqlite),
            "SELECT * FROM app.t WHERE \"Order No\" = 7 AND code = 'O''Neil';"
        );
        // 단정밀도 열은 `= 0.1`에 맞지 않는다. 따옴표로 쓰면 열의 타입으로 바뀐다.
        assert_eq!(
            link.select_sql(&[&Value::Float(0.1), &text], Postgres, &zone),
            "SELECT * FROM app.t WHERE \"Order No\" = '0.1' AND code = 'O''Neil';"
        );
        link.relation.database = Some("shop db".into());
        assert_eq!(
            sql(&link, SqlServer),
            "SELECT * FROM [shop db].app.t WHERE [Order No] = 7 AND code = 'O''Neil';"
        );
    }
}
