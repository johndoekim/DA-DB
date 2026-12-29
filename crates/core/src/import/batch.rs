//! 파일의 줄을 `INSERT` 묶음으로 바꾼다(#169).
//!
//! 여러 행을 한 문장으로 보내야 네트워크 왕복이 준다. 대신 서버는 어느 행이 틀렸는지 알려 주지 않으므로, 묶음은 행마다의
//! 자리와 줄 번호를 들고 있다가 일부만 다시 쓸 수 있다([`ImportBatch::part`]).

use std::borrow::Cow;
use std::ops::Range;

use thiserror::Error;

use super::convert::{CopyValueError, copy_value};
use super::csv::{CsvField, CsvRecord, Quoting};
use super::limit::{OutOfRange, ValueLimit};
use super::value::read_import_value;
use crate::edit::EditValueError;
use crate::export::{CsvEncoding, Escapes, insert_prefix, write_literal};
use crate::ident::qualified_name;
use crate::result::ColumnKind;
use crate::sql_check::SqlDialect;
use crate::transaction::StrictMode;
use crate::value::{UtcOffsetSource, Value};
use crate::{plural, tr_format};

/// 묶음 하나의 글 크기. 넘기면 다음 묶음으로 넘어간다. `MySQL`의 `max_allowed_packet`은 작으면 4 MB다.
const BATCH_BYTES: usize = 1024 * 1024;

/// 오류에 보일 칸의 글자 수.
const SHOWN_CHARS: usize = 40;

/// 가져올 파일의 인코딩.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileEncoding {
    /// UTF-8. 맨 앞의 BOM은 있어도 없어도 된다.
    #[default]
    Utf8,
    /// CP949(windows-949, EUC-KR 확장).
    Cp949,
    /// UTF-16 LE. 엑셀의 `유니코드 텍스트`가 쓴다.
    Utf16Le,
    /// UTF-16 BE.
    Utf16Be,
}

impl FileEncoding {
    /// 모든 인코딩(고르는 창의 순서).
    pub const ALL: [Self; 4] = [Self::Utf8, Self::Cp949, Self::Utf16Le, Self::Utf16Be];

    /// 고르는 창의 이름.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Cp949 => CsvEncoding::Cp949.label(),
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }
}

/// 첫 줄이 머리글인지. 머리글이면 넣지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstLine {
    /// 칸의 이름
    Header,
    /// 넣을 값
    Data,
}

/// 빈 칸을 무엇으로 넣을지. 글자가 아닌 열의 빈 칸은 늘 NULL이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmptyFields {
    /// 따옴표 없는 빈 칸(`,,`)만 NULL이다. `,"",`는 빈 글자다.
    #[default]
    NullUnlessQuoted,
    /// 모두 NULL이다.
    Null,
    /// 모두 빈 글자다.
    Text,
}

impl EmptyFields {
    /// 모든 규칙(고르는 창의 순서).
    pub const ALL: [Self; 3] = [Self::NullUnlessQuoted, Self::Null, Self::Text];
}

/// 자동 번호 열에 파일의 값을 넣는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdentityValues {
    /// 넣지 않는다. 서버가 매긴다.
    #[default]
    Generated,
    /// 파일의 값을 넣는다. `PostgreSQL`의 `GENERATED ALWAYS`와 SQL Server의 `IDENTITY`는 그렇게 알려야 받는다.
    FromFile,
}

/// 바이너리 열에 온 글자를 어떻게 할지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextInBinary {
    /// 넣지 않는다. 글자를 어느 인코딩의 바이트로 넣을지 알 수 없다.
    #[default]
    Refused,
    /// 그 글의 바이트를 넣는다. 보낸 열이 바이트를 담는 타입(`ClickHouse`의 `String`)이라 원래 바이트 그대로다.
    ItsBytes,
}

/// 값을 넣을 테이블 열.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportColumn {
    /// 열 이름.
    pub name: Box<str>,
    /// 값 종류.
    pub kind: ColumnKind,
    /// 이은 파일의 칸(0부터).
    pub field: usize,
    /// 담을 수 있는 값의 범위. 넘는 값을 서버가 거절하면 `None`이다.
    pub limit: Option<ValueLimit>,
    /// 바이너리 열일 때 다른 DB에서 온 글자를 어떻게 할지.
    pub text: TextInBinary,
}

/// 무엇을 어디에 넣을지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    /// 테이블의 스키마.
    pub schema: Box<str>,
    /// 테이블.
    pub relation: Box<str>,
    /// 값을 넣을 열. 하나 이상이다. 넣지 않는 열에는 DB의 기본값이 들어간다.
    pub columns: Vec<ImportColumn>,
    /// 파일의 칸 수. 다른 줄은 오류다.
    pub width: usize,
    /// 빈 칸의 규칙.
    pub empty: EmptyFields,
    /// NULL로 읽을 글(`NULL`, `\N` 등). 따옴표로 감싼 칸은 글자 그대로 둔다.
    pub null_text: Option<Box<str>>,
    /// 자동 번호 열에 값을 넣는지.
    pub identity: IdentityValues,
    /// 연결의 방언.
    pub dialect: SqlDialect,
}

impl ImportPlan {
    fn table(&self) -> String {
        qualified_name(&self.schema, &self.relation, self.dialect)
    }

    /// 묶음마다 앞에 오는 글: `INSERT INTO … (…) VALUES `.
    #[must_use]
    pub fn insert_head(&self) -> String {
        let names = self.columns.iter().map(|column| &*column.name);
        let mut head = insert_prefix(&self.table(), names, self.dialect);
        head.truncate(head.len() - "VALUES (".len());
        if self.identity == IdentityValues::FromFile && self.dialect == SqlDialect::Postgres {
            head.push_str("OVERRIDING SYSTEM VALUE ");
        }
        head.push_str("VALUES ");
        head
    }

    /// 넣기 전에 보낼 문장.
    ///
    /// - SQL Server는 `IDENTITY` 열에 값을 넣겠다고 먼저 알려야 한다.
    /// - `MySQL`은 넣는 동안만 엄격 모드로 둔다. 엄격하지 않은 서버는 열보다 긴 글을 잘라 넣고 경고만 한다.
    #[must_use]
    pub fn before(&self) -> Option<String> {
        StrictMode::new(self.dialect).map_or_else(
            || self.identity_insert("ON"),
            |strict| Some(strict.on.to_owned()),
        )
    }

    /// 다 넣거나 되돌린 뒤에 보낼 문장. [`Self::before`]가 바꾼 세션의 설정을 되돌린다.
    #[must_use]
    pub fn after(&self) -> Option<String> {
        StrictMode::new(self.dialect).map_or_else(
            || self.identity_insert("OFF"),
            |strict| Some(strict.restore.to_owned()),
        )
    }

    fn identity_insert(&self, state: &str) -> Option<String> {
        (self.identity == IdentityValues::FromFile && self.dialect == SqlDialect::SqlServer)
            .then(|| format!("SET IDENTITY_INSERT {} {state}", self.table()))
    }

    /// 칸 하나를 `kind` 열에 넣을 값.
    ///
    /// # Errors
    ///
    /// 그 종류로 읽지 못하면 까닭.
    pub fn value(
        &self,
        field: CsvField<'_>,
        kind: ColumnKind,
        zone: &dyn UtcOffsetSource,
    ) -> Result<Value, EditValueError> {
        let plain = field.quoting == Quoting::Plain;
        if plain && self.null_text.as_deref() == Some(field.text) {
            return Ok(Value::Null);
        }
        // 사용자 정의 타입(citext 등)에는 빈 글자가 맞는 값일 수 있다.
        let is_text = matches!(kind, ColumnKind::Text | ColumnKind::Other);
        let null = match self.empty {
            _ if !is_text => field.text.trim().is_empty(),
            EmptyFields::NullUnlessQuoted => plain && field.text.is_empty(),
            EmptyFields::Null => field.text.is_empty(),
            EmptyFields::Text => false,
        };
        if null {
            return Ok(Value::Null);
        }
        read_import_value(field.text, kind, self.dialect, zone)
    }
}

/// 한 묶음의 최대 행 수. SQL Server의 `VALUES`에 쓸 수 있는 행 수이기도 하다.
const BATCH_ROWS: usize = 1_000;
/// `ClickHouse`에 보내는 한 묶음의 최대 행 수. 문장마다 디스크에 조각을 만들어, 잘게 나누면 서버가 합치느라 느려지고 조각이 너무
/// 많으면 거절한다. 글이 [`BATCH_BYTES`]를 넘으면 그 앞에서 끊는다.
const CLICKHOUSE_ROWS: usize = 10_000;
/// SQL Server에 보내는 한 문장의 최대 값 수. 넘으면 서버가 문장을 준비하는 시간이 행마다 다섯 배쯤 는다(#170에서 쟀다).
const SQL_SERVER_VALUES: usize = 1_000;

/// 열이 `columns`개인 묶음의 최대 행 수.
fn batch_rows(dialect: SqlDialect, columns: usize) -> usize {
    match dialect {
        SqlDialect::SqlServer => (SQL_SERVER_VALUES / columns.max(1)).clamp(1, BATCH_ROWS),
        SqlDialect::ClickHouse => CLICKHOUSE_ROWS,
        SqlDialect::Postgres | SqlDialect::MySql | SqlDialect::Sqlite | SqlDialect::DuckDb => {
            BATCH_ROWS
        }
    }
}

/// 줄이나 행 하나를 넣을 행으로 바꾸지 못했다.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{problem}")]
pub struct RowError {
    /// 파일의 줄이나 결과의 행(1부터).
    pub line: u64,
    /// 까닭.
    pub problem: RowProblem,
}

/// 줄의 무엇이 틀렸는지.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RowProblem {
    /// 칸 수가 다르다.
    #[error("{}", width_text(*expected, *actual))]
    Width {
        /// 첫 줄의 칸 수.
        expected: usize,
        /// 이 줄의 칸 수.
        actual: usize,
    },
    /// 열의 종류로 읽을 수 없다.
    #[error("{}", tr_format!(
        "{column} 열에 넣을 수 없는 값입니다: `{text}`. {error}",
        "This value cannot go into column {column}: `{text}`. {error}"
    ))]
    Value {
        /// 테이블의 열.
        column: Box<str>,
        /// 칸의 글. 길면 자른다.
        text: Box<str>,
        /// 까닭.
        error: EditValueError,
    },
    /// 다른 DB에서 읽은 값을 이 열에 담을 수 없다(#170).
    #[error("{}", tr_format!(
        "{column} 열에 넣을 수 없는 값입니다: `{text}`. {error}",
        "This value cannot go into column {column}: `{text}`. {error}"
    ))]
    Copy {
        /// 테이블의 열.
        column: Box<str>,
        /// 화면에 보이는 값. 길면 자른다.
        text: Box<str>,
        /// 까닭.
        error: CopyValueError,
    },
    /// 열의 범위를 넘는다. 서버가 거절하지 않고 다른 값으로 넣는 DB에서 앱이 막은 것이다.
    #[error("{}", tr_format!(
        "{column} 열에 넣을 수 없는 값입니다: `{text}`. {error}",
        "This value cannot go into column {column}: `{text}`. {error}"
    ))]
    Range {
        /// 테이블의 열.
        column: Box<str>,
        /// 화면에 보이는 값. 길면 자른다.
        text: Box<str>,
        /// 담을 수 있는 범위.
        error: OutOfRange,
    },
}

fn width_text(expected: usize, actual: usize) -> String {
    let fields_en = plural(actual, "field", "fields");
    tr_format!(
        "칸이 {actual}개입니다. 첫 줄은 {expected}개입니다",
        "It has {actual} {fields_en}, but the first line has {expected}"
    )
}

/// 묶음의 행 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BatchRow {
    /// 글에서 `(…)`의 자리.
    at: Range<usize>,
    line: u64,
}

/// 한 문장으로 넣을 행들.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportBatch {
    sql: String,
    /// 앞 글의 길이.
    head: usize,
    rows: Vec<BatchRow>,
}

impl ImportBatch {
    /// 모든 행을 넣는 문장.
    #[must_use]
    pub fn sql(&self) -> &str {
        &self.sql
    }

    /// 행 수. 하나 이상이다.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// `rows`번째 행들만 넣는 문장. 비어 있지 않아야 한다.
    #[must_use]
    pub fn part(&self, rows: Range<usize>) -> String {
        let rows = &self.rows[rows];
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            return String::new();
        };
        format!(
            "{}{}",
            &self.sql[..self.head],
            &self.sql[first.at.start..last.at.end]
        )
    }

    /// `row`번째 행이 파일에서 시작한 줄. 다른 DB에서 읽은 행이면 결과의 몇 번째 행인지다.
    #[must_use]
    pub fn line(&self, row: usize) -> u64 {
        self.rows[row].line
    }

    /// 처음 행과 마지막 행의 줄.
    #[must_use]
    pub fn lines(&self) -> (u64, u64) {
        (self.line(0), self.line(self.rows.len() - 1))
    }
}

/// 줄을 모아 묶음을 만든다.
#[derive(Debug)]
pub struct ImportWriter {
    plan: ImportPlan,
    head: String,
    max_rows: usize,
    batch: ImportBatch,
}

impl ImportWriter {
    /// `plan`대로 넣을 묶음을 만든다.
    #[must_use]
    pub fn new(plan: ImportPlan) -> Self {
        let head = plan.insert_head();
        Self {
            max_rows: batch_rows(plan.dialect, plan.columns.len()),
            batch: empty_batch(&head),
            head,
            plan,
        }
    }

    /// 줄 하나를 더한다. 묶음이 찼으면 그 묶음을 준다. 칸이 둘 이상인 파일의 빈 줄은 건너뛴다.
    ///
    /// # Errors
    ///
    /// 칸 수가 다르거나 값을 읽을 수 없으면 까닭. 그 줄은 묶음에 들어가지 않는다.
    pub fn push(
        &mut self,
        record: &CsvRecord,
        zone: &dyn UtcOffsetSource,
    ) -> Result<Option<ImportBatch>, RowError> {
        if record.is_blank() && self.plan.width > 1 {
            return Ok(None);
        }
        if record.width() != self.plan.width {
            return Err(RowError {
                line: record.line(),
                problem: RowProblem::Width {
                    expected: self.plan.width,
                    actual: record.width(),
                },
            });
        }
        self.push_row(record.line(), zone, |plan, column| {
            let field = record.field(column.field).unwrap_or(CsvField {
                text: "",
                quoting: Quoting::Plain,
            });
            plan.value(field, column.kind, zone)
                .map(Cow::Owned)
                .map_err(|error| RowProblem::Value {
                    column: column.name.clone(),
                    text: shortened(field.text),
                    error,
                })
        })
    }

    /// 다른 DB에서 읽은 행 하나를 더한다(#170). `number`는 결과의 몇 번째 행인지(1부터)이고, 열의 `field`는 그 결과의 열
    /// 번호다. 묶음이 찼으면 그 묶음을 준다.
    ///
    /// # Errors
    ///
    /// 받는 열에 담을 수 없는 값이면 까닭. 그 행은 묶음에 들어가지 않는다.
    pub fn push_values(
        &mut self,
        row: &[Value],
        number: u64,
        zone: &dyn UtcOffsetSource,
    ) -> Result<Option<ImportBatch>, RowError> {
        self.push_row(number, zone, |plan, column| {
            let value = row.get(column.field).unwrap_or(&Value::Null);
            if let (Value::Text(text), ColumnKind::Bytes, TextInBinary::ItsBytes) =
                (value, column.kind, column.text)
            {
                return Ok(Cow::Owned(Value::Bytes(text.as_bytes().into())));
            }
            copy_value(value, column.kind, plan.dialect, zone).map_err(|error| {
                let mut text = String::new();
                value.write_plain(&mut text, zone);
                RowProblem::Copy {
                    column: column.name.clone(),
                    text: shortened(&text),
                    error,
                }
            })
        })
    }

    /// 열마다 `value`가 준 값으로 행 하나를 쓴다. 하나라도 실패하면 쓰던 것을 지운다.
    fn push_row<'v>(
        &mut self,
        line: u64,
        zone: &dyn UtcOffsetSource,
        value: impl Fn(&ImportPlan, &ImportColumn) -> Result<Cow<'v, Value>, RowProblem>,
    ) -> Result<Option<ImportBatch>, RowError> {
        let sql = &mut self.batch.sql;
        let before = sql.len();
        if !self.batch.rows.is_empty() {
            sql.push_str(", ");
        }
        let start = sql.len();
        for (index, column) in self.plan.columns.iter().enumerate() {
            sql.push(if index == 0 { '(' } else { ',' });
            match value(&self.plan, column).and_then(|value| within_limit(value, column, zone)) {
                Ok(value) => write_literal(
                    sql,
                    &value,
                    self.plan.dialect,
                    zone,
                    Escapes::ModeIndependent,
                ),
                Err(problem) => {
                    sql.truncate(before);
                    return Err(RowError { line, problem });
                }
            }
        }
        sql.push(')');
        self.batch.rows.push(BatchRow {
            at: start..sql.len(),
            line,
        });
        let full = self.batch.rows.len() >= self.max_rows || self.batch.sql.len() >= BATCH_BYTES;
        Ok(full.then(|| std::mem::replace(&mut self.batch, empty_batch(&self.head))))
    }

    /// 남은 행의 묶음. 없으면 `None`이다.
    #[must_use]
    pub fn finish(self) -> Option<ImportBatch> {
        (!self.batch.rows.is_empty()).then_some(self.batch)
    }
}

/// 열이 담을 수 있는 값만 돌려준다.
fn within_limit<'v>(
    value: Cow<'v, Value>,
    column: &ImportColumn,
    zone: &dyn UtcOffsetSource,
) -> Result<Cow<'v, Value>, RowProblem> {
    match column.limit.map_or(Ok(()), |limit| limit.check(&value)) {
        Ok(()) => Ok(value),
        Err(error) => {
            let mut text = String::new();
            value.write_plain(&mut text, zone);
            Err(RowProblem::Range {
                column: column.name.clone(),
                text: shortened(&text),
                error,
            })
        }
    }
}

fn empty_batch(head: &str) -> ImportBatch {
    ImportBatch {
        sql: head.to_owned(),
        head: head.len(),
        rows: Vec::new(),
    }
}

/// 오류에 보일 만큼 자른 글.
fn shortened(text: &str) -> Box<str> {
    match text.char_indices().nth(SHOWN_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]).into(),
        None => text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EmptyFields, IdentityValues, ImportColumn, ImportPlan, ImportWriter, RowError, RowProblem,
        TextInBinary,
    };
    use crate::edit::EditValueError;
    use crate::export::CsvSeparator;
    use crate::import::convert::CopyValueError;
    use crate::import::csv::csv_sample;
    use crate::import::limit::ValueLimit;
    use crate::result::ColumnKind;
    use crate::sql_check::SqlDialect::{self, MySql, Postgres, SqlServer, Sqlite};
    use crate::value::{FixedOffset, Value};

    fn plan(dialect: SqlDialect) -> ImportPlan {
        let column = |name: &str, kind, field| ImportColumn {
            name: name.into(),
            kind,
            field,
            limit: None,
            text: TextInBinary::default(),
        };
        ImportPlan {
            schema: "s".into(),
            relation: "t".into(),
            columns: vec![
                column("id", ColumnKind::Int, 1),
                column("Full Name", ColumnKind::Text, 0),
            ],
            width: 2,
            empty: EmptyFields::default(),
            null_text: None,
            identity: IdentityValues::default(),
            dialect,
        }
    }

    /// `text`의 모든 줄을 넣은 마지막 묶음의 문장과, 찬 묶음마다의 행 수.
    fn write(plan: ImportPlan, text: &str) -> Result<(String, Vec<usize>), RowError> {
        let mut writer = ImportWriter::new(plan);
        let mut full = Vec::new();
        for record in csv_sample(text, CsvSeparator::Comma, usize::MAX, true) {
            if let Some(batch) = writer.push(&record, &FixedOffset::UTC)? {
                full.push(batch.row_count());
            }
        }
        let last = writer.finish();
        Ok((
            last.map_or_else(String::new, |batch| batch.sql().to_owned()),
            full,
        ))
    }

    /// 서버가 조용히 바꿔 넣을 값은 묶음에 넣지 않고 줄과 범위를 알린다.
    #[test]
    fn values_beyond_the_limit_are_told_with_their_line() {
        let mut plan = plan(SqlDialect::ClickHouse);
        plan.columns.truncate(1);
        plan.columns[0].field = 0;
        plan.columns[0].limit = ValueLimit::of("UInt8", SqlDialect::ClickHouse);
        plan.width = 1;
        let mut writer = ImportWriter::new(plan);
        let records = csv_sample("255\n256\n\"7\"\n", CsvSeparator::Comma, usize::MAX, true);
        let told: Vec<Option<String>> = records
            .iter()
            .map(|record| {
                let pushed = writer.push(record, &FixedOffset::UTC);
                pushed.err().map(|error| format!("{}: {error}", error.line))
            })
            .collect();
        assert_eq!(
            told,
            [
                None,
                Some(
                    "2: id 열에 넣을 수 없는 값입니다: `256`. 0부터 255까지의 정수만 넣을 수 있습니다"
                        .to_owned()
                ),
                None
            ]
        );
        let batch = writer.finish().expect("두 줄이 남는다");
        assert!(
            batch.sql().ends_with("VALUES (255), (7)"),
            "{}",
            batch.sql()
        );

        // 다른 DB에서 읽은 값도 같다.
        let mut plan = self::plan(SqlDialect::ClickHouse);
        plan.columns.truncate(1);
        plan.columns[0].field = 0;
        plan.columns[0].limit = ValueLimit::of("UInt8", SqlDialect::ClickHouse);
        let mut writer = ImportWriter::new(plan);
        let refused = writer.push_values(&[Value::Int(-1)], 1, &FixedOffset::UTC);
        assert!(matches!(
            refused.expect_err("음수는 담지 못한다").problem,
            RowProblem::Range { .. }
        ));
    }

    #[test]
    fn rows_become_one_insert_in_column_order() {
        assert_eq!(
            write(plan(Postgres), "kim,1\n\nO'Hara,2\n").unwrap().0,
            "INSERT INTO s.t (id, \"Full Name\") VALUES (1,'kim'), (2,'O''Hara')"
        );
        assert_eq!(
            write(plan(MySql), "kim,1").unwrap().0,
            "INSERT INTO s.t (id, `Full Name`) VALUES (1,'kim')"
        );
    }

    #[test]
    fn empty_fields_follow_the_rule() {
        // 글자 열의 따옴표 없는 빈 칸, 감싼 빈 칸, NULL로 읽을 글, 감싼 그 글.
        let text = ",1\n\"\",\"\"\nNULL,2\n\"NULL\",3\n";
        for (empty, expected) in [
            (
                EmptyFields::NullUnlessQuoted,
                "(1,NULL), (NULL,''), (2,NULL), (3,'NULL')",
            ),
            (
                EmptyFields::Null,
                "(1,NULL), (NULL,NULL), (2,NULL), (3,'NULL')",
            ),
            (EmptyFields::Text, "(1,''), (NULL,''), (2,NULL), (3,'NULL')"),
        ] {
            let plan = ImportPlan {
                empty,
                null_text: Some("NULL".into()),
                ..plan(Sqlite)
            };
            let (sql, _) = write(plan, text).unwrap();
            assert_eq!(sql.split_once(" VALUES ").unwrap().1, expected, "{empty:?}");
        }
    }

    #[test]
    fn full_batches_come_out_and_parts_can_be_rewritten() {
        let lines: Vec<String> = (1..=1_200).map(|n| format!("n{n},{n}\n")).collect();
        let text = lines.concat();
        let (last, full) = write(plan(Postgres), &text).unwrap();
        assert_eq!(full, [1_000]);
        assert!(last.ends_with("(1200,'n1200')"), "{last}");
        // 열이 둘이면 500행이 값 1,000개다.
        let (last, full) = write(plan(SqlServer), &text).unwrap();
        assert_eq!(full, [500, 500]);
        assert!(last.ends_with("(1200,N'n1200')"), "{last}");

        let mut writer = ImportWriter::new(plan(Postgres));
        for record in csv_sample("a,1\n\"b\nb\",2\nc,3\n", CsvSeparator::Comma, 9, true) {
            assert_eq!(writer.push(&record, &FixedOffset::UTC), Ok(None));
        }
        let batch = writer.finish().unwrap();
        assert_eq!((batch.row_count(), batch.lines()), (3, (1, 4)));
        assert_eq!(batch.part(0..3), batch.sql());
        assert_eq!(
            batch.part(1..2),
            "INSERT INTO s.t (id, \"Full Name\") VALUES (2,'b\nb')"
        );
    }

    #[test]
    fn large_rows_fill_a_batch_by_size() {
        let text = format!("{},1\n", "x".repeat(600_000)).repeat(3);
        assert_eq!(write(plan(Postgres), &text).unwrap().1, [2]);
    }

    #[test]
    fn wrong_rows_say_where_and_why() {
        assert_eq!(
            write(plan(Postgres), "kim,1\nlee,2,x\n"),
            Err(RowError {
                line: 2,
                problem: RowProblem::Width {
                    expected: 2,
                    actual: 3
                }
            })
        );
        assert_eq!(
            write(plan(Postgres), "kim,1\nlee,one\n"),
            Err(RowError {
                line: 2,
                problem: RowProblem::Value {
                    column: "id".into(),
                    text: "one".into(),
                    error: EditValueError::Int
                }
            })
        );
    }

    /// 다른 DB에서 읽은 행은 열의 종류로 바꿔 넣고, 담을 수 없는 값은 몇 번째 행인지 알린다. 그 행은 묶음에 남지 않는다.
    #[test]
    fn rows_from_another_database_are_converted() {
        let mut writer = ImportWriter::new(plan(Postgres));
        let mut push = |row: &[Value], number| writer.push_values(row, number, &FixedOffset::UTC);
        assert_eq!(
            push(&[Value::Bool(true), Value::Text("7".into())], 1),
            Ok(None)
        );
        assert_eq!(push(&[Value::Null, Value::Bool(false)], 2), Ok(None));
        assert_eq!(
            push(&[Value::Null, Value::Text("x".repeat(50).into())], 3),
            Err(RowError {
                line: 3,
                problem: RowProblem::Copy {
                    column: "id".into(),
                    text: format!("{}…", "x".repeat(40)).into(),
                    error: CopyValueError::Read(EditValueError::Int),
                }
            })
        );
        let batch = writer.finish().unwrap();
        assert_eq!(
            (batch.sql(), batch.lines()),
            (
                "INSERT INTO s.t (id, \"Full Name\") VALUES (7,'true'), (0,NULL)",
                (1, 2)
            )
        );
    }

    #[test]
    fn identity_values_are_announced() {
        let from_file = |dialect| ImportPlan {
            identity: IdentityValues::FromFile,
            ..plan(dialect)
        };
        assert!(
            from_file(Postgres)
                .insert_head()
                .ends_with(") OVERRIDING SYSTEM VALUE VALUES ")
        );
        assert_eq!(
            from_file(SqlServer).before().as_deref(),
            Some("SET IDENTITY_INSERT s.t ON")
        );
        assert_eq!(
            from_file(SqlServer).after().as_deref(),
            Some("SET IDENTITY_INSERT s.t OFF")
        );
        for plan in [plan(SqlServer), plan(Postgres), from_file(Sqlite)] {
            assert_eq!((plan.before(), plan.after()), (None, None));
        }
        for plan in [plan(SqlServer), from_file(MySql), from_file(Sqlite)] {
            assert!(plan.insert_head().ends_with(") VALUES "));
        }
    }
}
