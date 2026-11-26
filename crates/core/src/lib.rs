//! DA-DB의 도메인 타입과 Driver trait.
//!
//! 화면(`dadb-app`)과 DB별 드라이버(`dadb-driver-*`)는 이 크레이트의 타입으로만 주고받는다.

#![warn(missing_docs)]

mod connection;
mod driver;
mod error;
mod export;
mod result;
mod sql_check;
mod value;

pub use connection::{AccessMode, ConnectionConfig, Password, TlsMode};
pub use driver::{
    CancelHandle, ChunkLimit, Connection, Driver, Execution, ResultStream, Transport,
};
pub use error::{
    AuthFailure, BoxError, CancelError, ConnectError, QueryError, ServerError, TlsFailure,
};
pub use export::{CSV_BOM, TextTable, write_field, write_name};
pub use result::{ColumnInfo, ColumnKind, ResultChunk, ResultError, ResultRows, SortDirection};
pub use sql_check::{
    ClientCopy, Risk, RiskKind, SqlDialect, client_copy, find_risks, is_read_only_sql,
    lifts_read_only, split_statements, statements_to_run,
};
pub use value::{
    Array, ArrayDim, Date, FixedOffset, Inet, InetKind, Interval, Range, RangeBound, Time, TimeTz,
    Timestamp, TimestampTz, UtcOffsetSource, Value, compare_values,
};
