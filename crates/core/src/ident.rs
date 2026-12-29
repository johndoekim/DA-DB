//! 트리에서 고른 이름을 SQL에 넣을 글자로 바꾼다. I/O가 없는 순수 함수다.
//!
//! 이름은 DB가 준 원래 이름(따옴표 없음)으로 받는다. 따옴표가 필요한 이름에만 따옴표를 붙여, 넣은 SQL이 그
//! 이름을 그대로 가리키게 한다.

mod keywords;

use std::borrow::Cow;

use crate::catalog::NameScope;
use crate::sql_check::SqlDialect;
use keywords::{
    CLICKHOUSE_RESERVED, DUCKDB_RESERVED, MYSQL_RESERVED, QUOTED_KEYWORDS, SQLITE_RESERVED,
    SQLSERVER_RESERVED,
};

/// `SELECT` 미리 보기가 가져오는 행 수.
pub const PREVIEW_ROWS: u32 = 200;

/// 이름을 SQL에 쓸 식별자로 바꾼다. 따옴표 없이 같은 이름으로 읽히면 그대로 둔다.
///
/// PostgreSQL 규칙은 서버의 `quote_ident()`와 같다. 소문자나 `_`로 시작하고 소문자·숫자·`_`로만 되어
/// 있으며 비예약어가 아닌 키워드가 아니면 그대로 쓴다. 아니면 `"`로 감싸고 안의 `"`는 `""`로 쓴다.
/// 빈 이름은 `""`다.
///
/// MySQL 규칙: 영문자나 `_`로 시작하고 영문자·숫자·`_`·`$`로만 되어 있으며 예약어가 아니면 그대로 쓴다.
/// MySQL 서버는 따옴표 없는 이름을 소문자로 바꾸지 않으므로 대문자도 그대로다. 아니면 백틱으로 감싸고 안의 백틱은
/// 둘로 쓴다. 빈 이름은 ``` `` ```다.
///
/// SQLite 규칙: 그대로 쓰는 글자는 MySQL 규칙과 같고, 아니면 `"`로 감싼다.
///
/// SQL Server 규칙: 그대로 쓰는 글자는 MySQL 규칙과 같고, 아니면 `[ ]`로 감싸고 안의 `]`는 `]]`로 쓴다. `"`와 달리
/// `QUOTED_IDENTIFIER` 설정과 상관없다.
///
/// ClickHouse 규칙: 그대로 쓰는 글자는 MySQL 규칙과 같고, 아니면 백틱으로 감싸고 안의 `\`와 백틱 앞에 `\`를 붙인다.
///
/// `DuckDB` 규칙: `SQLite`와 같다. 엔진은 이름의 대소문자를 가리지 않고 처음 쓴 꼴을 그대로 둔다.
#[must_use]
pub fn quote_identifier(name: &str, dialect: SqlDialect) -> Cow<'_, str> {
    match dialect {
        SqlDialect::Postgres => {
            if is_bare_postgres(name) {
                Cow::Borrowed(name)
            } else {
                Cow::Owned(double_quoted(name))
            }
        }
        SqlDialect::Sqlite => {
            if is_bare_any_case(name, SQLITE_RESERVED) {
                Cow::Borrowed(name)
            } else {
                Cow::Owned(double_quoted(name))
            }
        }
        SqlDialect::DuckDb => {
            if is_bare_any_case(name, DUCKDB_RESERVED) {
                Cow::Borrowed(name)
            } else {
                Cow::Owned(double_quoted(name))
            }
        }
        SqlDialect::MySql => {
            if is_bare_any_case(name, MYSQL_RESERVED) {
                Cow::Borrowed(name)
            } else {
                Cow::Owned(format!("`{}`", name.replace('`', "``")))
            }
        }
        SqlDialect::SqlServer => {
            if is_bare_any_case(name, SQLSERVER_RESERVED) {
                Cow::Borrowed(name)
            } else {
                Cow::Owned(format!("[{}]", name.replace(']', "]]")))
            }
        }
        SqlDialect::ClickHouse => {
            if is_bare_any_case(name, CLICKHOUSE_RESERVED) {
                Cow::Borrowed(name)
            } else {
                let escaped = name.replace('\\', "\\\\").replace('`', "\\`");
                Cow::Owned(format!("`{escaped}`"))
            }
        }
    }
}

fn double_quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `스키마.이름`. 둘 다 [`quote_identifier`]를 거친다.
#[must_use]
pub fn qualified_name(schema: &str, relation: &str, dialect: SqlDialect) -> String {
    format!(
        "{}.{}",
        quote_identifier(schema, dialect),
        quote_identifier(relation, dialect)
    )
}

/// 객체 이름을 SQL에 넣을 글자. 스키마 안의 이름([`NameScope::Schema`])은 `스키마.이름`, 관계 안의 이름과 서버 전체의
/// 이름은 이름만이다. 둘 다 [`quote_identifier`]를 거친다.
#[must_use]
pub fn scoped_name(scope: NameScope, schema: &str, name: &str, dialect: SqlDialect) -> String {
    match scope {
        NameScope::Schema => qualified_name(schema, name, dialect),
        NameScope::Relation | NameScope::Server => quote_identifier(name, dialect).into_owned(),
    }
}

/// 관계의 처음 [`PREVIEW_ROWS`]행을 보는 문장. 끝에 `;`를 붙인다.
#[must_use]
pub fn preview_select(schema: &str, relation: &str, dialect: SqlDialect) -> String {
    match dialect {
        SqlDialect::Postgres
        | SqlDialect::MySql
        | SqlDialect::Sqlite
        | SqlDialect::ClickHouse
        | SqlDialect::DuckDb => format!(
            "SELECT * FROM {} LIMIT {PREVIEW_ROWS};",
            qualified_name(schema, relation, dialect)
        ),
        SqlDialect::SqlServer => format!(
            "SELECT TOP ({PREVIEW_ROWS}) * FROM {};",
            qualified_name(schema, relation, dialect)
        ),
    }
}

/// 관계의 모든 행을 읽는 문장(#154 데이터 보기). 끝에 `;`를 붙인다. 행 수를 자르지 않는다. 앱은 결과를 묶음
/// 단위로 받고, 더 받지 않는 결과는 닫는다.
#[must_use]
pub fn table_select(schema: &str, relation: &str, dialect: SqlDialect) -> String {
    format!(
        "SELECT * FROM {};",
        qualified_name(schema, relation, dialect)
    )
}

/// 따옴표 없이 써도 같은 이름으로 읽히는지(PostgreSQL).
fn is_bare_postgres(name: &str) -> bool {
    let mut bytes = name.bytes();
    let starts_well = bytes
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first == b'_');
    starts_well
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && QUOTED_KEYWORDS.binary_search(&name).is_err()
}

/// 따옴표 없이 써도 같은 이름으로 읽히는지(따옴표 없는 이름의 대소문자를 바꾸지 않는 DB). `reserved`는 소문자이고
/// 정렬되어 있다.
fn is_bare_any_case(name: &str, reserved: &[&str]) -> bool {
    let mut bytes = name.bytes();
    let starts_well = bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_');
    starts_well
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
        && reserved
            .binary_search(&name.to_ascii_lowercase().as_str())
            .is_err()
}

/// 따옴표 없이 쓰면 식별자로 읽히지 않는 키워드인지. `word`는 소문자로 넘긴다. 자동완성이 별칭을
/// 고르거나 문장에서 별칭을 가릴 때 쓴다.
pub(crate) fn is_quoted_keyword(word: &str, dialect: SqlDialect) -> bool {
    match dialect {
        SqlDialect::Postgres => QUOTED_KEYWORDS.binary_search(&word).is_ok(),
        SqlDialect::MySql => MYSQL_RESERVED.binary_search(&word).is_ok(),
        SqlDialect::Sqlite => SQLITE_RESERVED.binary_search(&word).is_ok(),
        SqlDialect::SqlServer => SQLSERVER_RESERVED.binary_search(&word).is_ok(),
        SqlDialect::ClickHouse => CLICKHOUSE_RESERVED.binary_search(&word).is_ok(),
        SqlDialect::DuckDb => DUCKDB_RESERVED.binary_search(&word).is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::keywords::QUOTED_KEYWORDS;
    use super::{preview_select, qualified_name, quote_identifier, scoped_name, table_select};
    use crate::catalog::NameScope;
    use crate::sql_check::SqlDialect;

    const PG: SqlDialect = SqlDialect::Postgres;

    #[test]
    fn plain_lowercase_names_stay_bare() {
        for name in ["users", "_x", "x1", "abc_"] {
            let quoted = quote_identifier(name, PG);
            assert!(matches!(quoted, Cow::Borrowed(_)), "{name}");
            assert_eq!(quoted, name);
        }
    }

    #[test]
    fn names_needing_quotes_are_quoted() {
        let cases = [
            ("Users", "\"Users\""),
            ("my table", "\"my table\""),
            ("a\"b", "\"a\"\"b\""),
            ("한글", "\"한글\""),
            ("1x", "\"1x\""),
            ("a$b", "\"a$b\""),
            ("", "\"\""),
        ];
        for (name, expected) in cases {
            assert_eq!(quote_identifier(name, PG), expected, "{name}");
        }
    }

    #[test]
    fn keywords_are_quoted_except_unreserved() {
        let cases = [
            ("select", "\"select\""),
            ("user", "\"user\""),
            ("table", "\"table\""),
            ("int", "\"int\""),
            ("name", "name"),
            ("abort", "abort"),
        ];
        for (name, expected) in cases {
            assert_eq!(quote_identifier(name, PG), expected, "{name}");
        }
    }

    #[test]
    fn keyword_list_is_sorted_lowercase() {
        assert!(
            QUOTED_KEYWORDS.windows(2).all(|pair| pair[0] < pair[1]),
            "정렬되어 있고 겹치지 않아야 한다"
        );
        assert!(
            QUOTED_KEYWORDS
                .iter()
                .all(|word| word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')),
            "소문자와 _만 있어야 한다"
        );
    }

    #[test]
    fn qualified_and_preview() {
        assert_eq!(qualified_name("public", "Users", PG), "public.\"Users\"");
        assert_eq!(
            preview_select("public", "orders", PG),
            "SELECT * FROM public.orders LIMIT 200;"
        );
    }

    /// 데이터 보기의 문장은 행 수를 자르지 않고, 이름은 방언의 따옴표 규칙을 따른다(#154).
    #[test]
    fn table_select_reads_every_row() {
        const MS: SqlDialect = SqlDialect::SqlServer;
        for (dialect, schema, name, expected) in [
            (PG, "public", "Users", "SELECT * FROM public.\"Users\";"),
            (MY, "shop", "order", "SELECT * FROM shop.`order`;"),
            (LITE, "main", "order", "SELECT * FROM main.\"order\";"),
            (MS, "dbo", "Order", "SELECT * FROM dbo.[Order];"),
        ] {
            assert_eq!(table_select(schema, name, dialect), expected);
        }
    }

    /// 스키마 안의 이름은 `스키마.이름`, 관계 안의 이름은 이름만이다. 둘 다 방언의 따옴표 규칙을 따른다.
    #[test]
    fn scoped_name_follows_name_scope() {
        assert_eq!(
            scoped_name(NameScope::Schema, "app", "Orders_idx", PG),
            "app.\"Orders_idx\""
        );
        assert_eq!(
            scoped_name(NameScope::Relation, "app", "orders_pkey", PG),
            "orders_pkey"
        );
        assert_eq!(
            scoped_name(NameScope::Schema, "my db", "trg", SqlDialect::MySql),
            "`my db`.trg"
        );
        assert_eq!(
            scoped_name(NameScope::Relation, "main", "a\"b", SqlDialect::Sqlite),
            "\"a\"\"b\""
        );
    }

    const MY: SqlDialect = SqlDialect::MySql;

    #[test]
    fn mysql_quote_identifier() {
        let cases = [
            ("users", "users"),
            ("Users", "Users"),
            ("_tmp$1", "_tmp$1"),
            ("select", "`select`"),
            ("SELECT", "`SELECT`"),
            ("a`b", "`a``b`"),
            ("1abc", "`1abc`"),
            ("a b", "`a b`"),
            ("한글", "`한글`"),
            ("", "``"),
        ];
        for (name, expected) in cases {
            assert_eq!(quote_identifier(name, MY), expected, "{name}");
        }
        assert!(matches!(quote_identifier("orders", MY), Cow::Borrowed(_)));
    }

    #[test]
    fn sqlserver_quote_identifier() {
        const MS: SqlDialect = SqlDialect::SqlServer;
        for (name, quoted) in [
            ("Orders", "Orders"),
            ("_x$1", "_x$1"),
            ("user", "[user]"),
            ("RowCount", "[RowCount]"),
            ("my table", "[my table]"),
            ("a]b", "[a]]b]"),
            ("1a", "[1a]"),
            ("주문", "[주문]"),
            ("", "[]"),
        ] {
            assert_eq!(quote_identifier(name, MS), quoted);
        }
        assert_eq!(
            preview_select("dbo", "Order", MS),
            "SELECT TOP (200) * FROM dbo.[Order];"
        );
        let reserved = super::keywords::SQLSERVER_RESERVED;
        assert!(reserved.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(
            reserved
                .iter()
                .all(|word| word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        );
        // 이름으로 쓸 수 없는 단어는 키워드 후보에도 있다.
        let keywords = crate::completion_keywords(MS);
        for word in reserved {
            let upper = word.to_ascii_uppercase();
            assert!(keywords.binary_search(&upper.as_str()).is_ok(), "{word}");
        }
    }

    #[test]
    fn mysql_preview_select() {
        assert_eq!(
            preview_select("shop", "order", MY),
            "SELECT * FROM shop.`order` LIMIT 200;"
        );
        assert_eq!(qualified_name("Shop", "Orders", MY), "Shop.Orders");
    }

    #[test]
    fn mysql_reserved_list_is_sorted_lowercase() {
        use super::keywords::MYSQL_RESERVED;

        assert!(
            MYSQL_RESERVED.windows(2).all(|pair| pair[0] < pair[1]),
            "정렬되어 있고 겹치지 않아야 한다"
        );
        assert!(
            MYSQL_RESERVED.iter().all(|word| word
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')),
            "소문자, 숫자, _만 있어야 한다"
        );
        for word in ["select", "order", "key", "interval"] {
            assert!(MYSQL_RESERVED.binary_search(&word).is_ok(), "{word}");
        }
        for word in ["users", "name", "status"] {
            assert!(MYSQL_RESERVED.binary_search(&word).is_err(), "{word}");
        }
    }

    const LITE: SqlDialect = SqlDialect::Sqlite;

    #[test]
    fn sqlite_quote_identifier() {
        let cases = [
            ("users", "users"),
            ("Users", "Users"),
            ("a$1", "a$1"),
            ("key", "key"),
            ("order", "\"order\""),
            ("Left", "\"Left\""),
            ("a\"b", "\"a\"\"b\""),
            ("a]b", "\"a]b\""),
            ("한글", "\"한글\""),
            ("1a", "\"1a\""),
            ("", "\"\""),
        ];
        for (name, expected) in cases {
            assert_eq!(quote_identifier(name, LITE), expected, "{name}");
        }
        assert!(matches!(quote_identifier("users", LITE), Cow::Borrowed(_)));
    }

    #[test]
    fn sqlite_preview_select() {
        assert_eq!(
            preview_select("main", "order", LITE),
            "SELECT * FROM main.\"order\" LIMIT 200;"
        );
    }

    #[test]
    fn sqlite_reserved_list_is_sorted_lowercase() {
        use super::keywords::SQLITE_RESERVED;

        assert!(
            SQLITE_RESERVED.windows(2).all(|pair| pair[0] < pair[1]),
            "정렬되어 있고 겹치지 않아야 한다"
        );
        assert!(
            SQLITE_RESERVED
                .iter()
                .all(|word| word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')),
            "소문자와 _만 있어야 한다"
        );
    }

    #[test]
    fn clickhouse_names() {
        const CH: SqlDialect = SqlDialect::ClickHouse;
        let cases = [
            ("events", "events"),
            ("eventTime", "eventTime"),
            ("Events", "Events"),
            ("user", "user"),
            ("select", "`select`"),
            ("FROM", "`FROM`"),
            // 열이 있어도 수로 읽는다.
            ("nan", "`nan`"),
            ("1st", "`1st`"),
            ("a.b", "`a.b`"),
            ("가격", "`가격`"),
            ("a`b", "`a\\`b`"),
            ("a\\b", "`a\\\\b`"),
            ("a\"b", "`a\"b`"),
            ("", "``"),
        ];
        for (name, expected) in cases {
            assert_eq!(quote_identifier(name, CH), expected, "{name}");
        }
        assert_eq!(
            preview_select("default", "my events", CH),
            "SELECT * FROM default.`my events` LIMIT 200;"
        );
    }

    #[test]
    fn clickhouse_reserved_list_is_sorted_lowercase() {
        use super::keywords::CLICKHOUSE_RESERVED;

        assert!(
            CLICKHOUSE_RESERVED.windows(2).all(|pair| pair[0] < pair[1]),
            "정렬되어 있고 겹치지 않아야 한다"
        );
        assert!(
            CLICKHOUSE_RESERVED
                .iter()
                .all(|word| word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')),
            "소문자와 _만 있어야 한다"
        );
    }

    /// 이름은 대소문자를 가리지 않고 처음 쓴 꼴을 보존한다. 예약어가 아닌 단어는 따옴표가 필요 없다.
    #[test]
    fn duckdb_names() {
        const DUCK: SqlDialect = SqlDialect::DuckDb;
        let cases = [
            ("orders", "orders"),
            ("a$b", "a$b"),
            ("date", "date"),
            ("select", "\"select\""),
            ("Qualify", "\"Qualify\""),
            ("1st", "\"1st\""),
            ("a b", "\"a b\""),
            ("a\"b", "\"a\"\"b\""),
            ("a`b", "\"a`b\""),
            ("", "\"\""),
        ];
        for (name, expected) in cases {
            assert_eq!(quote_identifier(name, DUCK), expected, "{name}");
        }
        assert_eq!(
            preview_select("main", "my t", DUCK),
            "SELECT * FROM main.\"my t\" LIMIT 200;"
        );
    }

    #[test]
    fn duckdb_reserved_list_is_sorted_lowercase() {
        use super::keywords::DUCKDB_RESERVED;

        assert!(DUCKDB_RESERVED.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(
            DUCKDB_RESERVED
                .iter()
                .all(|word| word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        );
    }
}
