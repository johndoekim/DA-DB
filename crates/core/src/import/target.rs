//! 파일을 넣을 테이블(#169): 값을 넣을 수 있는 열과, 실패했을 때 되돌릴 수 있는지.

use crate::catalog::{ColumnFill, ColumnSource, Nullability, RelationDetails};
use crate::ident::qualified_name;
use crate::result::{ColumnInfo, ColumnKind};
use crate::sql_check::SqlDialect;

/// 파일을 넣을 테이블.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTarget {
    /// 값을 넣을 수 있는 열. 정의 순서다.
    pub columns: Vec<TargetColumn>,
    /// 실패하면 넣은 행을 되돌릴 수 있는지.
    pub undo: UndoSupport,
}

/// 값을 넣을 수 있는 열.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetColumn {
    /// 열 이름.
    pub name: Box<str>,
    /// DB가 쓰는 타입 표기.
    pub type_name: Box<str>,
    /// 값 종류.
    pub kind: ColumnKind,
    /// 파일의 칸을 잇지 않으면 무엇이 들어가는지.
    pub otherwise: TargetValue,
}

/// 파일의 칸을 잇지 않은 열에 들어가는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetValue {
    /// 기본값이나 NULL.
    Default,
    /// 서버가 매기는 번호.
    Generated,
    /// 없다. `NOT NULL`인데 기본값이 없어 서버가 거절한다.
    Missing,
}

/// 실패했을 때 넣은 행을 되돌릴 수 있는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoSupport {
    /// 모두 되돌린다.
    Full,
    /// 트랜잭션이 없는 저장 엔진(`MyISAM` 등)이라 넣은 행이 남는다. 엔진 이름이다.
    None(Box<str>),
}

/// 열의 값 종류를 알아내는 문장. 행은 읽지 않는다.
#[must_use]
pub fn import_probe_sql(schema: &str, relation: &str, dialect: SqlDialect) -> String {
    format!(
        "SELECT * FROM {} WHERE 1 = 0",
        qualified_name(schema, relation, dialect)
    )
}

impl ImportTarget {
    /// 관계 정보와 [`import_probe_sql`]의 결과 열로 만든다. 다른 열로 계산하는 열, 행 버전, `SELECT *`에 보이지 않는 열은
    /// 뺀다.
    #[must_use]
    pub fn new(details: &RelationDetails, shown: &[ColumnInfo], dialect: SqlDialect) -> Self {
        let columns = details
            .columns
            .iter()
            .filter_map(|detail| {
                let meta = &detail.meta;
                let kind = shown.iter().find(|shown| *shown.name == *meta.name)?.kind;
                let otherwise = match &detail.source {
                    Some(ColumnSource::Identity(_)) => TargetValue::Generated,
                    Some(ColumnSource::Generated { .. }) => return None,
                    _ if meta.fill == ColumnFill::Server => return None,
                    None if meta.nullability == Nullability::NotNull => TargetValue::Missing,
                    Some(ColumnSource::Default(_)) | None => TargetValue::Default,
                };
                Some(TargetColumn {
                    name: meta.name.clone(),
                    type_name: meta.type_name.clone(),
                    kind,
                    otherwise,
                })
            })
            .collect();
        let undo = match &details.storage {
            Some(engine) if dialect == SqlDialect::MySql && !has_transactions(engine) => {
                UndoSupport::None(engine.clone())
            }
            _ => UndoSupport::Full,
        };
        Self { columns, undo }
    }
}

/// `MySQL`과 `MariaDB`의 저장 엔진이 트랜잭션을 지원하는지. 모르는 엔진은 지원하지 않는다고 본다. 지원하는데 경고하는 쪽이
/// 되돌린다고 잘못 말하는 것보다 낫다.
fn has_transactions(engine: &str) -> bool {
    ["InnoDB", "ndbcluster", "RocksDB", "TokuDB"]
        .iter()
        .any(|known| engine.eq_ignore_ascii_case(known))
}

#[cfg(test)]
mod tests {
    use super::{ImportTarget, TargetValue, UndoSupport, import_probe_sql};
    use crate::catalog::{
        ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, IdentityKind, Nullability,
        RelationDetails,
    };
    use crate::result::{ColumnInfo, ColumnKind};
    use crate::sql_check::SqlDialect;

    fn column(
        name: &str,
        nullability: Nullability,
        source: Option<ColumnSource>,
        fill: ColumnFill,
    ) -> ColumnDetail {
        ColumnDetail {
            meta: ColumnMeta {
                name: name.into(),
                type_name: "int".into(),
                nullability,
                key: ColumnKey::Plain,
                fill,
            },
            source,
            comment: None,
        }
    }

    fn table(storage: Option<&str>, columns: Vec<ColumnDetail>) -> RelationDetails {
        RelationDetails {
            columns,
            estimated_rows: None,
            sizes: None,
            storage: storage.map(Into::into),
            comment: None,
        }
    }

    #[test]
    fn only_columns_that_take_values_are_listed() {
        use ColumnFill::{Client, Server};
        use Nullability::{NotNull, Nullable};
        let identity = ColumnSource::Identity(IdentityKind::Always);
        let generated = ColumnSource::Generated {
            expression: "a + 1".into(),
            stored: true,
        };
        let details = table(
            None,
            vec![
                column("id", NotNull, Some(identity), Server),
                column("needed", NotNull, None, Client),
                column(
                    "filled",
                    NotNull,
                    Some(ColumnSource::Default("0".into())),
                    Client,
                ),
                column("free", Nullable, None, Client),
                column("sum", Nullable, Some(generated), Server),
                column("row_version", NotNull, None, Server),
                column("hidden", Nullable, None, Client),
            ],
        );
        let shown: Vec<ColumnInfo> = ["id", "needed", "filled", "free", "sum", "row_version"]
            .map(|name| ColumnInfo::new(name, "int", ColumnKind::Int))
            .into();
        let target = ImportTarget::new(&details, &shown, SqlDialect::SqlServer);
        let listed: Vec<_> = target
            .columns
            .iter()
            .map(|column| (&*column.name, column.otherwise))
            .collect();
        assert_eq!(
            listed,
            [
                ("id", TargetValue::Generated),
                ("needed", TargetValue::Missing),
                ("filled", TargetValue::Default),
                ("free", TargetValue::Default),
            ]
        );
        assert_eq!(target.undo, UndoSupport::Full);
    }

    #[test]
    fn engines_without_transactions_are_named() {
        let undo = |engine, dialect| {
            ImportTarget::new(&table(Some(engine), Vec::new()), &[], dialect).undo
        };
        assert_eq!(undo("InnoDB", SqlDialect::MySql), UndoSupport::Full);
        assert_eq!(
            undo("MyISAM", SqlDialect::MySql),
            UndoSupport::None("MyISAM".into())
        );
        assert_eq!(undo("heap", SqlDialect::Postgres), UndoSupport::Full);
    }

    #[test]
    fn probe_reads_no_rows() {
        assert_eq!(
            import_probe_sql("app", "Order", SqlDialect::Postgres),
            "SELECT * FROM app.\"Order\" WHERE 1 = 0"
        );
    }
}
