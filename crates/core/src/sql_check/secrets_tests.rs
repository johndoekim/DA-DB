//! 비밀값 가리기(#64) 방언별 표.

use super::SqlDialect;
use super::secrets::mask_secrets;

fn masked(sql: &str, dialect: SqlDialect) -> String {
    mask_secrets(sql, dialect).into_owned()
}

#[test]
fn postgres_password_statements_mask_every_value() {
    let pg = |sql| masked(sql, SqlDialect::Postgres);
    assert_eq!(
        pg("CREATE USER u PASSWORD 's3cr3t'"),
        "CREATE USER u PASSWORD '***'"
    );
    assert_eq!(
        pg("ALTER ROLE r WITH ENCRYPTED PASSWORD 'x' VALID UNTIL '2030-01-01'"),
        "ALTER ROLE r WITH ENCRYPTED PASSWORD '***' VALID UNTIL '***'"
    );
    assert_eq!(
        pg("CREATE USER MAPPING FOR app SERVER s OPTIONS (user 'a', password 'x')"),
        "CREATE USER MAPPING FOR app SERVER s OPTIONS (user '***', password '***')"
    );
    // 달러 따옴표도 문자열 값이다.
    assert_eq!(
        pg("ALTER USER u PASSWORD $p$x$p$"),
        "ALTER USER u PASSWORD '***'"
    );
}

#[test]
fn postgres_connection_strings_mask_that_value_only() {
    let pg = |sql| masked(sql, SqlDialect::Postgres);
    assert_eq!(
        pg("SELECT dblink_connect('c', 'host=db password=x dbname=app'), 'keep'"),
        "SELECT dblink_connect('c', '***'), 'keep'"
    );
    assert_eq!(
        pg("SELECT dblink('dbname=app user=a PWD = x', 'SELECT 1')"),
        "SELECT dblink('***', 'SELECT 1')"
    );
    assert_eq!(
        pg("SELECT 'postgresql://app:s3cr3t@db/app', 'https://example.com/a@b'"),
        "SELECT '***', 'https://example.com/a@b'"
    );
}

/// 달러 따옴표 본문(DO 블록, 함수 본문)은 본문을 같은 규칙으로 가리고, 문자열 안의 SQL이 비밀번호 값을 넘기면 그
/// 값을 통째로 가린다(최종 검토).
#[test]
fn nested_sql_passing_passwords_is_masked() {
    let pg = |sql| masked(sql, SqlDialect::Postgres);
    assert_eq!(
        pg("DO $$ BEGIN CREATE ROLE app LOGIN PASSWORD 's3cr3t'; \
            EXCEPTION WHEN duplicate_object THEN NULL; END $$"),
        "DO $$ BEGIN CREATE ROLE app LOGIN PASSWORD '***'; \
            EXCEPTION WHEN duplicate_object THEN NULL; END $$"
    );
    assert_eq!(
        pg(
            "CREATE FUNCTION f() RETURNS void AS $body$ ALTER ROLE r PASSWORD 'x' $body$ LANGUAGE sql"
        ),
        "CREATE FUNCTION f() RETURNS void AS $body$ ALTER ROLE r PASSWORD '***' $body$ LANGUAGE sql"
    );
    assert_eq!(
        pg("SELECT dblink_exec('c', 'ALTER ROLE r PASSWORD ''x''')"),
        "SELECT dblink_exec('c', '***')"
    );
    assert_eq!(
        masked(
            "SELECT 'CREATE USER u IDENTIFIED BY \"x\"'",
            SqlDialect::MySql
        ),
        "SELECT '***'"
    );
    // 본문에 비밀이 없으면 그대로다.
    let plain = "DO $$ BEGIN RAISE NOTICE 'password'; END $$";
    assert_eq!(pg(plain), plain);
}

#[test]
fn values_without_secret_words_stay() {
    let pg = |sql: &'static str| {
        assert_eq!(masked(sql, SqlDialect::Postgres), sql, "{sql}");
    };
    pg("SELECT 'password'");
    pg("SELECT 1 -- password 'x'");
    pg("UPDATE t SET name = 'kim' WHERE id = 1");
    pg("SELECT \"password\" FROM t WHERE name = 'kim'");
    pg("");
}

#[test]
fn only_secret_statements_are_masked() {
    assert_eq!(
        masked(
            "SELECT 'a'; CREATE ROLE r PASSWORD 'x'; SELECT 'b'",
            SqlDialect::Postgres
        ),
        "SELECT 'a'; CREATE ROLE r PASSWORD '***'; SELECT 'b'"
    );
}

#[test]
fn mysql_secret_forms() {
    let my = |sql| masked(sql, SqlDialect::MySql);
    assert_eq!(
        my("CREATE USER 'u'@'%' IDENTIFIED BY 'x'"),
        "CREATE USER '***'@'***' IDENTIFIED BY '***'"
    );
    assert_eq!(
        my("ALTER USER u IDENTIFIED WITH caching_sha2_password BY \"x\""),
        "ALTER USER u IDENTIFIED WITH caching_sha2_password BY '***'"
    );
    assert_eq!(my("SET PASSWORD FOR u = 'x'"), "SET PASSWORD FOR u = '***'");
    assert_eq!(
        my("CHANGE REPLICATION SOURCE TO SOURCE_HOST = 'h', SOURCE_PASSWORD = 'x'"),
        "CHANGE REPLICATION SOURCE TO SOURCE_HOST = '***', SOURCE_PASSWORD = '***'"
    );
    assert_eq!(my("SELECT 'IDENTIFIED BY x'"), "SELECT 'IDENTIFIED BY x'");
}

#[test]
fn sqlite_key_forms() {
    let lite = |sql| masked(sql, SqlDialect::Sqlite);
    assert_eq!(lite("PRAGMA key = 'x'"), "PRAGMA key = '***'");
    assert_eq!(lite("pragma rekey='x'"), "pragma rekey='***'");
    assert_eq!(
        lite("ATTACH DATABASE 'f.db' AS a KEY 'x'"),
        "ATTACH DATABASE '***' AS a KEY '***'"
    );
    assert_eq!(lite("PRAGMA table_info('t')"), "PRAGMA table_info('t')");
    // SQLCipher 원시 키는 큰따옴표로 쓴다.
    assert_eq!(
        lite("PRAGMA key = \"x'2DD29CA851E7B56E'\""),
        "PRAGMA key = '***'"
    );
    // `key`는 SQLite에서 흔한 열 이름이라 PRAGMA·ATTACH 밖에서는 보지 않는다.
    assert_eq!(
        lite("SELECT value FROM settings WHERE key = 'x'"),
        "SELECT value FROM settings WHERE key = 'x'"
    );
}

#[test]
fn unchanged_sql_is_borrowed() {
    let sql = "SELECT 1";
    assert!(matches!(
        mask_secrets(sql, SqlDialect::Postgres),
        std::borrow::Cow::Borrowed(_)
    ));
}

#[test]
fn sqlserver_secret_forms() {
    let ms = |sql| masked(sql, SqlDialect::SqlServer);
    for (sql, expected) in [
        (
            "CREATE LOGIN u WITH PASSWORD = N'x', DEFAULT_DATABASE = d",
            "CREATE LOGIN u WITH PASSWORD = '***', DEFAULT_DATABASE = d",
        ),
        (
            "ALTER LOGIN u WITH PASSWORD = 0x0200AB HASHED",
            "ALTER LOGIN u WITH PASSWORD = '***' HASHED",
        ),
        (
            "CREATE DATABASE SCOPED CREDENTIAL c WITH IDENTITY = 'i', SECRET = 's'",
            "CREATE DATABASE SCOPED CREDENTIAL c WITH IDENTITY = '***', SECRET = '***'",
        ),
        ("EXEC sp_addlogin 'u', 'x'", "EXEC sp_addlogin '***', '***'"),
        (
            "EXEC sp_addlinkedsrvlogin 's', 'false', NULL, 'u', 'x'",
            "EXEC sp_addlinkedsrvlogin '***', '***', NULL, '***', '***'",
        ),
        (
            "SELECT EncryptByPassPhrase('x', a) FROM t",
            "SELECT EncryptByPassPhrase('***', a) FROM t",
        ),
        (
            "SELECT * FROM OPENROWSET('MSOLEDBSQL', 'Server=h;Uid=u;Pwd=x;', 'SELECT 1')",
            "SELECT * FROM OPENROWSET('MSOLEDBSQL', '***', 'SELECT 1')",
        ),
        (
            "EXEC ('CREATE LOGIN u WITH PASSWORD = ''x''')",
            "EXEC ('***')",
        ),
        // 매개변수와 변수는 이름으로만 안다.
        (
            "EXEC dbo.CreateUser @name = 'kim', @password = N'x'",
            "EXEC dbo.CreateUser @name = '***', @password = '***'",
        ),
        (
            "DECLARE @UserPwd nvarchar(50) = N'x'",
            "DECLARE @UserPwd nvarchar(50) = '***'",
        ),
        (
            "UPDATE users SET [password] = 'x' WHERE id = 1",
            "UPDATE users SET [password] = '***' WHERE id = 1",
        ),
        (
            "EXEC [sp_addlogin] 'u', 'x'",
            "EXEC [sp_addlogin] '***', '***'",
        ),
        ("SELECT PWDENCRYPT('x')", "SELECT PWDENCRYPT('***')"),
        (
            "ALTER LOGIN u WITH PASSWORD = 0X0200AB HASHED",
            "ALTER LOGIN u WITH PASSWORD = '***' HASHED",
        ),
        (
            "EXEC dbo.CreateUser @name = 'kim'",
            "EXEC dbo.CreateUser @name = 'kim'",
        ),
        // `GO`로 나눈 배치는 따로 본다.
        (
            "ALTER LOGIN u WITH PASSWORD = 'x'\nGO\nSELECT 'a', 0x01",
            "ALTER LOGIN u WITH PASSWORD = '***'\nGO\nSELECT 'a', 0x01",
        ),
        (
            "SELECT * FROM sys.sql_logins WHERE name = 'u'",
            "SELECT * FROM sys.sql_logins WHERE name = 'u'",
        ),
    ] {
        assert_eq!(ms(sql), expected);
    }
}
