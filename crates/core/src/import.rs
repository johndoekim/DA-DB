//! 테이블에 행 넣기. CSV 가져오기(#169)는 파일의 글을 줄로 끊고([`CsvReader`]) 칸을 열의 값으로 읽는다. DB 간 복사(#170)는
//! 읽은 값을 받는 열의 종류로 바꾼다([`copy_value`]). 둘 다 [`ImportWriter`]가 `INSERT` 묶음으로 만든다. 모두 순수하다.
//! 파일과 DB를 읽고 서버에 보내는 일은 app이 한다.

mod batch;
mod convert;
mod copy;
mod csv;
mod guess;
mod limit;
mod target;
mod value;

pub use batch::{
    EmptyFields, FileEncoding, FirstLine, IdentityValues, ImportBatch, ImportColumn, ImportPlan,
    ImportWriter, RowError, RowProblem, TextInBinary,
};
pub use convert::{CopyBlock, CopyFit, CopyValueError, copy_value, kind_fit};
pub use copy::{CopyColumns, CopyField, copy_select};
pub use csv::{CsvError, CsvField, CsvReader, CsvRecord, Quoting, csv_sample};
pub use guess::{guess_header, guess_separator, match_fields, match_names};
pub use limit::{OutOfRange, ValueLimit};
pub use target::{ImportTarget, TargetColumn, TargetNull, TargetValue, UndoSupport};
