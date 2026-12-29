//! DA-DB에 들어가는 드라이버 목록.
//!
//! 드라이버는 Cargo 기능으로 켜고 끈다. 화면(`dadb-app`)은 이 크레이트와 `dadb-core`만 의존하므로,
//! DB를 더할 때는 이 크레이트의 기능과 목록만 고치고 화면은 고치지 않는다.

use dadb_core::Driver;

/// 켜진 드라이버들. 순서는 화면에 보여 줄 순서다.
#[must_use]
#[allow(
    unused_mut,
    clippy::vec_init_then_push,
    reason = "드라이버마다 cfg로 켜고 끄므로 한 줄씩 넣는다. 켠 기능에 따라 걸리기도 하고 안 \
        걸리기도 해서 expect를 쓸 수 없다"
)]
pub fn drivers() -> Vec<Box<dyn Driver>> {
    let mut drivers: Vec<Box<dyn Driver>> = Vec::new();
    #[cfg(feature = "postgres")]
    drivers.push(Box::new(dadb_driver_postgres::PostgresDriver));
    #[cfg(feature = "mysql")]
    drivers.push(Box::new(dadb_driver_mysql::MySqlDriver));
    #[cfg(feature = "sqlite")]
    drivers.push(Box::new(dadb_driver_sqlite::SqliteDriver));
    #[cfg(feature = "sqlserver")]
    drivers.push(Box::new(dadb_driver_sqlserver::SqlServerDriver));
    #[cfg(feature = "clickhouse")]
    drivers.push(Box::new(dadb_driver_clickhouse::ClickHouseDriver));
    #[cfg(feature = "duckdb")]
    drivers.push(Box::new(dadb_driver_duckdb::DuckDbDriver));
    drivers
}

#[cfg(all(
    test,
    feature = "postgres",
    feature = "mysql",
    feature = "sqlite",
    feature = "sqlserver",
    feature = "clickhouse",
    feature = "duckdb"
))]
mod tests {
    use super::drivers;

    #[test]
    fn drivers_are_registered_in_order() {
        let ids: Vec<_> = drivers().iter().map(|driver| driver.id()).collect();
        let names: Vec<_> = drivers().iter().map(|driver| driver.name()).collect();

        assert_eq!(
            ids,
            [
                "postgres",
                "mysql",
                "sqlite",
                "sqlserver",
                "clickhouse",
                "duckdb"
            ]
        );
        assert_eq!(
            names,
            [
                "PostgreSQL",
                "MySQL/MariaDB",
                "SQLite",
                "SQL Server",
                "ClickHouse",
                "DuckDB"
            ]
        );
    }
}
