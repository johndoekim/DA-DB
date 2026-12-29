//! 결과 열이 온 테이블 열(#70). 셀을 고칠 테이블과 열을 정하는 데 쓴다.
//!
//! 엔진은 결과 열의 출처를 알려 주지 않는다. 그래서 테이블 하나만 읽는 문장([`source_relation`])이면 실행하기 전에 문장의 구문 나무를
//! 엔진에 물어(`json_serialize_sql`) 고른 것이 열 그대로이거나 `*`인지 보고, 그 이름이 가리키는 테이블을 카탈로그에서 찾는다.
//!
//! 틀린 테이블을 고치는 것보다 고치지 못하는 쪽이 낫다. 확실하지 않으면(임시 테이블이나 붙인 DB와 이름이 겹침, `USE`로 DB를 바꿈, 결과의
//! 열 수가 다름) 출처를 주지 않는다.

use dadb_core::{ColumnOrigin, OriginName, SqlDialect, Value, source_relation};
use serde_json::Value as Json;

use crate::catalog::{SEARCHED, ask};
use crate::engine::{Fault, Session};

/// 고른 것 하나.
#[derive(Debug, PartialEq, Eq)]
enum Picked {
    /// 테이블의 열 하나.
    Column(String),
    /// 테이블의 모든 열.
    All,
    /// 식 등 열 그대로가 아닌 것.
    Other,
}

/// 테이블 하나를 읽는 문장에서 읽은 것.
#[derive(Debug, PartialEq, Eq)]
struct Reads {
    schema: Option<String>,
    table: String,
    picked: Vec<Picked>,
}

/// 문장을 실행하기 전에 알아낸 것. 결과의 열을 받은 뒤 [`Sources::origins`]로 열마다 나눈다.
#[derive(Default)]
pub(crate) struct Sources(Vec<Option<OriginName>>);

impl Sources {
    /// 결과 열마다 출처. 결과의 열 수가 다르면 짝을 알 수 없어 모두 `None`이다.
    pub(crate) fn origins(self, width: usize) -> Vec<Option<ColumnOrigin>> {
        if self.0.len() == width {
            self.0
                .into_iter()
                .map(|name| name.map(ColumnOrigin::Named))
                .collect()
        } else {
            vec![None; width]
        }
    }
}

/// `sql`의 결과 열이 온 곳. `home`은 연 파일의 DB 이름이다. 알 수 없으면 비어 있다.
pub(crate) fn sources(session: &Session, sql: &str, home: &str) -> Result<Sources, Fault> {
    let none = Sources::default();
    if source_relation(sql, SqlDialect::DuckDb).is_none() {
        return Ok(none);
    }
    let tree = session.rows("SELECT json_serialize_sql($1)", &[sql])?;
    let Some(reads) = first_text(&tree).and_then(reads) else {
        return Ok(none);
    };
    let Some((schema, table, columns)) = table(session, &reads, home)? else {
        return Ok(none);
    };
    let origin = |column: &str| Some(OriginName::new(&*schema, &*table, column));
    Ok(Sources(
        reads
            .picked
            .iter()
            .flat_map(|picked| match picked {
                Picked::All => columns.iter().map(|column| origin(column)).collect(),
                // 표에 없는 이름은 `rowid` 같은 숨은 열이거나 구조체의 칸이다.
                Picked::Column(name) => vec![
                    columns
                        .iter()
                        .find(|column| same(column, name))
                        .and_then(|column| origin(column)),
                ],
                Picked::Other => vec![None],
            })
            .collect(),
    ))
}

fn first_text(rows: &[Vec<Value>]) -> Option<&str> {
    match rows.first()?.first()? {
        Value::Text(text) | Value::Json(text) => Some(text),
        _ => None,
    }
}

/// 엔진은 이름의 ASCII 대소문자를 가리지 않는다.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// 구문 나무(`json_serialize_sql`의 결과)에서 읽는 테이블과 고른 것을 꺼낸다. 테이블 하나를 그대로 읽는 `SELECT`가 아니면 `None`이다.
fn reads(tree: &str) -> Option<Reads> {
    let tree: Json = serde_json::from_str(tree).ok()?;
    let [statement] = &tree.get("statements")?.as_array()?[..] else {
        return None;
    };
    let node = statement.get("node")?;
    let from = node.get("from_table")?;
    let is_plain = node.get("type")? == "SELECT_NODE"
        && is_empty(node.pointer("/cte_map/map"))
        && is_empty(node.get("group_expressions"))
        && from.get("type")? == "BASE_TABLE"
        && is_empty(from.get("column_name_alias"))
        && from.get("at_clause")?.is_null();
    if !is_plain {
        return None;
    }
    let names = |at: &Json| -> Option<Vec<String>> {
        at.as_array()?
            .iter()
            .map(|name| name.as_str().map(str::to_owned))
            .collect()
    };
    let mut path = names(from.pointer("/qualified_name/path")?)?;
    let table = path.pop()?;
    let schema = path.pop();
    if !path.is_empty() {
        return None;
    }
    let alias = from.get("alias")?.as_str()?;
    // 열 앞에 적은 이름이 이 테이블인지. 아니면 구조체 열의 칸(`주소.우편번호`)이다.
    let is_table = |before: &[String]| match before {
        [] => true,
        [one] if alias.is_empty() => same(one, &table),
        [one] => same(one, alias),
        [first, second] if alias.is_empty() => {
            same(second, &table) && schema.as_deref().is_none_or(|schema| same(first, schema))
        }
        _ => false,
    };
    let picked = node
        .get("select_list")?
        .as_array()?
        .iter()
        .map(|item| match item.get("class")?.as_str()? {
            "COLUMN_REF" => {
                let mut names = names(item.get("column_names")?)?;
                let column = names.pop()?;
                Some(if is_table(&names) {
                    Picked::Column(column)
                } else {
                    Picked::Other
                })
            }
            "STAR" => {
                let is_whole = item.get("columns")? == false
                    && item.get("expr")?.is_null()
                    && [
                        "exclude_list",
                        "replace_list",
                        "rename_list",
                        "qualified_exclude_list",
                    ]
                    .into_iter()
                    .all(|list| is_empty(item.get(list)));
                // 열 몇 개를 뺀 `*`는 나머지의 자리를 알 수 없어 문장 전체를 포기한다.
                is_whole.then_some(Picked::All)
            }
            _ => Some(Picked::Other),
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Reads {
        schema,
        table,
        picked,
    })
}

/// 없거나 빈 목록이거나 빈 맵이다.
fn is_empty(list: Option<&Json>) -> bool {
    match list {
        None | Some(Json::Null) => true,
        Some(Json::Array(items)) => items.is_empty(),
        Some(Json::Object(items)) => items.is_empty(),
        Some(_) => false,
    }
}

/// 스키마, 테이블(뷰), 그 열. 이름은 카탈로그에 있는 그대로다.
type Found = (Box<str>, Box<str>, Vec<Box<str>>);

/// 문장에 적은 이름이 가리키는 테이블. 연 파일의 것이 확실하지 않으면 `None`이다.
fn table(session: &Session, reads: &Reads, home: &str) -> Result<Option<Found>, Fault> {
    const DATABASES: &str =
        "SELECT 1 FROM duckdb_databases() WHERE lower(database_name) = lower($1)";
    // 칸: 연 파일의 것인지, 스키마, 테이블, 열, 찾는 경로에서 스키마의 자리(없으면 NULL).
    let sql = format!(
        "SELECT database_name = $2, schema_name, table_name, column_name, \
           list_position({SEARCHED}, schema_name) \
         FROM duckdb_columns() \
         WHERE lower(table_name) = lower($1) AND database_name IN ($2, 'temp') \
           AND current_database() = $2 \
         ORDER BY database_name, schema_name, column_index"
    );
    // 스키마로 적은 이름이 붙인 DB의 이름이기도 하면 엔진이 어느 쪽으로 읽는지 여기서 정하지 않는다.
    if let Some(schema) = &reads.schema
        && !ask(session, DATABASES, &[schema])?.is_empty()
    {
        return Ok(None);
    }
    let mut found: Vec<(Option<i64>, Found)> = Vec::new();
    for mut row in ask(session, &sql, &[&reads.table, home])? {
        // 같은 이름의 임시 테이블이 있으면 엔진이 그것을 먼저 읽는다.
        if !row.is(0) {
            return Ok(None);
        }
        let (schema, table, column) = (row.name(1), row.name(2), row.name(3));
        match found.last_mut() {
            Some((_, last)) if last.0 == schema && last.1 == table => last.2.push(column),
            _ => found.push((row.int(4), (schema, table, vec![column]))),
        }
    }
    Ok(match &reads.schema {
        Some(wanted) => found
            .into_iter()
            .find(|(_, (schema, ..))| same(schema, wanted)),
        None => found
            .into_iter()
            .filter(|(place, _)| place.is_some_and(|place| place > 0))
            .min_by_key(|(place, _)| *place),
    }
    .map(|(_, found)| found))
}

#[cfg(test)]
mod tests {
    use super::{Picked, Reads, reads};

    fn tree(select_list: &str, from: &str) -> String {
        format!(
            r#"{{"error":false,"statements":[{{"node":{{"type":"SELECT_NODE","modifiers":[],
            "cte_map":{{"map":[]}},"select_list":[{select_list}],"from_table":{from},
            "group_expressions":[]}},"named_param_map":[]}}]}}"#
        )
    }

    fn from(alias: &str, path: &str) -> String {
        format!(
            r#"{{"type":"BASE_TABLE","alias":"{alias}","column_name_alias":[],"at_clause":null,
            "qualified_name":{{"path":[{path}]}}}}"#
        )
    }

    fn column(names: &str) -> String {
        format!(r#"{{"class":"COLUMN_REF","column_names":[{names}]}}"#)
    }

    const STAR: &str = r#"{"class":"STAR","exclude_list":[],"replace_list":[],"columns":false,
        "expr":null,"qualified_exclude_list":[],"rename_list":[]}"#;

    #[test]
    fn plain_columns_and_stars_are_read() {
        let list = format!(
            r#"{},{STAR},{{"class":"FUNCTION"}},{}"#,
            column(r#""a""#),
            column(r#""T","b""#)
        );
        assert_eq!(
            reads(&tree(&list, &from("", r#""s","t""#))),
            Some(Reads {
                schema: Some("s".into()),
                table: "t".into(),
                picked: vec![
                    Picked::Column("a".into()),
                    Picked::All,
                    Picked::Other,
                    Picked::Column("b".into()),
                ],
            })
        );
    }

    /// `주소.번호`는 테이블 이름을 붙인 열일 수도, 구조체 열의 칸일 수도 있다. 별칭이 있으면 별칭만 테이블이다.
    #[test]
    fn a_struct_field_is_not_a_column() {
        let picked = |names: &str, alias: &str| {
            reads(&tree(&column(names), &from(alias, r#""t""#))).map(|found| found.picked)
        };
        assert_eq!(picked(r#""address","zip""#, ""), Some(vec![Picked::Other]));
        assert_eq!(picked(r#""t","zip""#, "x"), Some(vec![Picked::Other]));
        assert_eq!(
            picked(r#""x","zip""#, "x"),
            Some(vec![Picked::Column("zip".into())])
        );
    }

    #[test]
    fn unclear_statements_have_no_sources() {
        let excluded = STAR.replace(r#""exclude_list":[]"#, r#""exclude_list":["a"]"#);
        assert_eq!(reads(&tree(&excluded, &from("", r#""t""#))), None);
        let renamed = from("t", r#""t""#)
            .replace(r#""column_name_alias":[]"#, r#""column_name_alias":["a"]"#);
        assert_eq!(reads(&tree(STAR, &renamed)), None);
        assert_eq!(reads(&tree(STAR, &from("", r#""d","s","t""#))), None);
        assert_eq!(reads(&tree(STAR, r#"{"type":"JOIN"}"#)), None);
        assert_eq!(reads(r#"{"error":true}"#), None);
        assert_eq!(reads("not json"), None);
    }
}
