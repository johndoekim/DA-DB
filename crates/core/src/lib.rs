//! DA-DB의 도메인 타입과 Driver trait.
//!
//! 화면(`dadb-app`)과 DB별 드라이버(`dadb-driver-*`)는 이 크레이트의 타입으로만 주고받는다.

#![warn(missing_docs)]

mod connection;
mod driver;
mod error;
mod result;
mod value;

pub use connection::{ConnectionConfig, Password, TlsMode};
pub use driver::{CancelHandle, Connection, Driver, Execution, ResultStream, Transport};
pub use error::{BoxError, CancelError, ConnectError, QueryError, ServerError, TlsFailure};
pub use result::{ColumnInfo, ColumnKind, ResultChunk, ResultError, ResultRows};
pub use value::{Date, Time, Timestamp, TimestampTz, Value};
