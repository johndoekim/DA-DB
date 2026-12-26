//! 셀 편집 2(#71): 저장하지 않은 변경 목록. 화면과 상관없는 순수 자료라 DB 없이 테스트한다.
//!
//! 변경은 받은 행 번호와 결과 열 번호로 든다. 정렬하거나 걸러도 같은 행을 가리킨다. 받은 행 묶음은 바꾸지 않고
//! 이 목록을 덮어 그린다(수행계획서 3.2).
//!
//! 같은 테이블 열이 결과에 두 번 나오면(`SELECT id, v, v FROM t`) 앞 열 번호로 쌓는다([`EditColumns::canonical`]).
//! 한 칸을 고치면 같은 테이블 열의 칸이 함께 바뀌고, 문장에는 한 번 쓴다.

use std::collections::{BTreeMap, BTreeSet};

use dadb_core::{
    EditSqlError, EditTarget, InsertSql, Reread, ResultRows, RowChange, Sameness, SqlDialect, Text,
    UtcOffsetSource, Value, same_name, sameness, shows_type_only,
};

/// 한 번에 저장할 수 있는 변경 건수. 고친 행·지울 행·새 행을 하나씩 센다(`MySQL` 방언에서 다시 읽는 새 행은 문장이
/// 둘이다). 범위 전체를 지울 표시하면 10만 개 `DELETE`가 될 수 있다.
pub const SAVE_LIMIT: usize = 1_000;
/// 칸 안 입력란에서 고치는 값 글의 최대 크기(바이트). 넘으면 값 패널에서 고친다. 한 줄 입력란은 글 전체의 모양을
/// 한 번에 만든다.
pub const CELL_EDITOR_MAX_BYTES: usize = 4 << 10;

/// 칸 안 입력란의 접근성 이름.
pub const EDITOR_LABEL: Text = Text::new("셀 값 편집", "Edit cell value");
/// 새 행(#104) 칸 입력란의 접근성 이름. 화면 낭독기가 받은 행의 칸과 구별하게 한다.
pub const NEW_ROW_EDITOR_LABEL: Text = Text::new("새 행 값 편집", "Edit new row value");
/// 새 행(#104)에서 값을 주지 않은 칸의 글. 그 열은 `INSERT`에서 빠져 DB 기본값이 된다.
pub const DEFAULT_CELL_TEXT: Text = Text::new("기본값", "Default");
/// 새 행을 더하는 단추와 메뉴 항목의 이름(#104).
pub const ADD_ROW_LABEL: Text = Text::new("행 추가", "Add row");
/// 고른 행을 복제하는 메뉴 항목의 이름(#157).
pub const DUPLICATE_ROW_LABEL: Text = Text::new("행 복제", "Duplicate row");
/// 클립보드의 표를 붙여넣는 메뉴 항목의 이름(#157).
pub const PASTE_LABEL: Text = Text::new("붙여넣기", "Paste");

/// 결과 열마다 변경을 쌓을 열 번호. 고칠 수 없는 열(테이블 열이 아님)은 `None`이고, 같은 테이블 열이 여럿이면 앞 열
/// 번호다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditColumns {
    canonical: Box<[Option<usize>]>,
}

impl EditColumns {
    pub fn new(target: &EditTarget, dialect: SqlDialect) -> Self {
        let names = target.columns();
        let canonical = names
            .iter()
            .map(|name| {
                let name = name.as_deref()?;
                names.iter().position(|other| {
                    other
                        .as_deref()
                        .is_some_and(|other| same_name(name, other, dialect))
                })
            })
            .collect();
        Self { canonical }
    }

    /// `col`의 변경을 쌓을 열. 고칠 수 없는 열이면 `None`.
    pub fn canonical(&self, col: usize) -> Option<usize> {
        self.canonical.get(col).copied().flatten()
    }

    /// `canonical`과 같은 테이블 열인 결과 열들(그 열 포함).
    fn twins(&self, canonical: usize) -> impl Iterator<Item = usize> + '_ {
        self.canonical
            .iter()
            .enumerate()
            .filter(move |(_, of)| **of == Some(canonical))
            .map(|(col, _)| col)
    }
}

/// 저장 문장 하나와 세션이 그 답을 보는 방법(#104).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSql {
    pub sql: String,
    pub check: SaveCheck,
}

impl SaveSql {
    /// 영향받은 행이 1이어야 하는 문장.
    pub fn one_row(sql: String) -> Self {
        Self {
            sql,
            check: SaveCheck::OneRow,
        }
    }
}

/// 저장 문장의 답을 보는 방법(#104).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveCheck {
    /// 영향받은 행이 1이어야 한다(`UPDATE`, `DELETE`, `RETURNING` 없는 `INSERT`). 아니면 되돌린다.
    OneRow,
    /// 행 하나를 돌려줘야 한다(`INSERT … RETURNING`). 아니면 되돌린다. 그 행이 다시 읽은 새 행이다.
    ReturnsRow,
    /// 바로 앞 `INSERT`가 넣은 행을 읽는 `SELECT`. 행이 하나면 다시 읽은 새 행이고, 아니면 다시 읽지 못한 것이다
    /// (되돌리지 않는다).
    Reread,
}

/// 바꾸기 전에 지금 값을 읽어 받은 값과 견줄 행 하나(#121).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowCheck {
    /// 받은 행 번호.
    pub row: usize,
    /// 읽는 결과 열. 읽은 값의 차례다.
    pub columns: Vec<usize>,
    /// 지금 값을 읽는 `SELECT`. 행이 없으면 지워졌거나 키가 바뀐 것이다.
    pub sql: String,
}

impl RowCheck {
    /// 받은 행의 값(`received`)과 읽은 행(`current`)을 견준다. 달라진 것이 없으면 `None`.
    pub fn conflict(
        &self,
        received: &[Value],
        current: Option<Box<[Value]>>,
    ) -> Option<RowConflict> {
        let Some(current) = current else {
            return Some(RowConflict {
                row: self.row,
                found: FoundRow::Missing,
            });
        };
        let changed: Vec<(usize, Value)> = self
            .columns
            .iter()
            .zip(current)
            .filter(|(col, current)| {
                received
                    .get(**col)
                    .is_some_and(|was| sameness(was, current) == Sameness::Different)
            })
            .map(|(&col, current)| (col, current))
            .collect();
        (!changed.is_empty()).then_some(RowConflict {
            row: self.row,
            found: FoundRow::Changed(changed),
        })
    }
}

/// 받은 뒤 다른 곳에서 바뀐 행(#121).
#[derive(Debug, Clone, PartialEq)]
pub struct RowConflict {
    /// 받은 행 번호.
    pub row: usize,
    pub found: FoundRow,
}

/// 저장하려고 다시 읽은 행.
#[derive(Debug, Clone, PartialEq)]
pub enum FoundRow {
    /// 행이 없다. 지워졌거나 키가 바뀌었다.
    Missing,
    /// 받은 값과 다른 칸들: (결과 열, 지금 값).
    Changed(Vec<(usize, Value)>),
}

/// 다른 곳에서 바뀐 칸에서 내가 고친 것을 어떻게 할지(#121).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mine {
    /// 버린다. 지금 값이 보인다.
    Drop,
    /// 남긴다. 다시 저장하면 지금 값을 덮는다.
    Keep,
}

/// 새 행(#104)을 저장한 뒤 다시 읽는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewRowRead {
    /// 다시 읽는 문장이 있다(`INSERT … RETURNING`, 뒤 `SELECT`).
    Reread,
    /// 다시 읽을 길이 없다(서버가 정한 키를 알 수 없다). 표에 넣지 않는다.
    Unavailable,
}

/// 저장할 문장과 새 행마다 다시 읽는지(#104).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveStatements {
    /// 바꾸기 전에 견줄 행. 바꾸거나 지울 행마다 하나이고 받은 행 차례다(#121).
    pub checks: Vec<RowCheck>,
    /// 견줄 칸 가운데 드라이버가 타입 이름만 보여 바뀌었는지 알 수 없는 칸 수(#121).
    pub unseen: usize,
    /// `UPDATE`·`DELETE`(받은 행 차례) 다음 `INSERT`(만든 차례). 다시 읽는 `SELECT`는 그 `INSERT` 바로 뒤다.
    pub statements: Vec<SaveSql>,
    /// 새 행마다(만든 차례) 다시 읽는지.
    pub new_rows: Vec<NewRowRead>,
}

/// 저장한 뒤 다시 읽은 새 행(#104). [`read_back`]이 만든다.
#[derive(Debug, PartialEq)]
pub struct ReadBack {
    /// 다시 읽은 행들의 값. 결과 열 차례로 행마다 결과 열 수만큼이다.
    pub values: Vec<Value>,
    /// 다시 읽은 행 수.
    pub rows: usize,
    /// 다시 읽지 못한 새 행 수.
    pub unread: usize,
}

/// 세션이 다시 읽어 온 행(`rows`, 다시 읽는 문장마다 하나)을 새 행에 맞춰 결과 열 차례의 값으로 편다(#104).
/// 다시 읽은 행의 값은 `reread`(다시 읽은 결과 열) 차례다. 같은 테이블 열인 결과 열에는 같은 값을, 테이블 열이 아닌
/// 열(식·집계)에는 NULL을 둔다. 다시 읽지 못한 새 행(다시 읽을 길이 없거나 `SELECT`가 행 하나를 내지 않음)은 센다.
pub fn read_back(
    new_rows: &[NewRowRead],
    rows: &[Option<Box<[Value]>>],
    reread: &[usize],
    columns: &EditColumns,
    width: usize,
) -> ReadBack {
    let mut read = rows.iter();
    let mut back = ReadBack {
        values: Vec::new(),
        rows: 0,
        unread: 0,
    };
    for new_row in new_rows {
        let row = match new_row {
            NewRowRead::Reread => read.next().and_then(Option::as_deref),
            NewRowRead::Unavailable => None,
        };
        let Some(row) = row else {
            back.unread += 1;
            continue;
        };
        back.values.extend((0..width).map(|col| {
            columns
                .canonical(col)
                .and_then(|canonical| reread.iter().position(|&read| read == canonical))
                .and_then(|at| row.get(at))
                .map_or(Value::Null, Value::clone)
        }));
        back.rows += 1;
    }
    back
}

/// 저장할 문장들을 한 글로 잇는다: 문장마다 끝에 `;`을 붙여 줄을 바꾼다. 저장 확인 창과 실행 기록에 쓴다.
pub fn save_script(statements: &[SaveSql]) -> String {
    statements
        .iter()
        .map(|statement| format!("{};", statement.sql))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 행의 키 값. `cells`(그 행의 변경)를 주면 바꾼 키 열은 새 값이다. 키 열이 행에 없으면 `None`.
fn key_values<'a>(
    key: &[usize],
    columns: &EditColumns,
    values: &'a [Value],
    cells: Option<&'a BTreeMap<usize, Value>>,
) -> Option<Vec<&'a Value>> {
    key.iter()
        .map(|&col| {
            columns
                .canonical(col)
                .and_then(|canonical| cells?.get(&canonical))
                .or_else(|| values.get(col))
        })
        .collect()
}

/// 새 행 칸의 값(#104).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NewCell<'a> {
    /// 값을 줬다(NULL 포함).
    Given(&'a Value),
    /// 주지 않았다. `INSERT`에서 빠져 DB 기본값이 된다.
    Default,
}

/// 고쳐도 바뀌지 않는 값인지. `NaN`은 자기 자신과 `==`가 아니지만 같은 값으로 본다.
fn same_value(value: &Value, original: &Value) -> bool {
    match (value, original) {
        (Value::Float(value), Value::Float(original)) if value.is_nan() => original.is_nan(),
        _ => value == original,
    }
}

/// 저장하지 않은 변경.
#[derive(Debug, Default, Clone)]
pub struct EditBuffer {
    /// 받은 행 → (쌓는 열 → 새 값).
    cells: BTreeMap<usize, BTreeMap<usize, Value>>,
    /// 지울 받은 행.
    deleted: BTreeSet<usize>,
    /// 새 행(#104). 만든 차례이고, 행마다 쌓는 열 → 준 값이다.
    new_rows: Vec<BTreeMap<usize, Value>>,
    /// 바꾼 횟수. 바꿀 때마다 늘고 비워도 줄지 않는다. 값 패널이 보이는 값을 다시 만들지 정한다.
    revision: u64,
}

/// 저장한 뒤 결과에 반영할 것([`ResultRows::with_saved_edits`]).
#[derive(Debug, PartialEq)]
pub struct SavedEdits {
    /// (받은 행, 결과 열, 새 값). 같은 테이블 열의 칸이 모두 든다. 지운 행은 없다.
    pub cells: Vec<(usize, usize, Value)>,
    /// 지운 받은 행. 오름차순이다.
    pub removed: Vec<usize>,
}

impl EditBuffer {
    /// 받은 행의 변경만 든 사본(#104). 받은 행만 보는 작업(복사)에 넘긴다. 새 행의 값은 베끼지 않는다.
    pub fn received_only(&self) -> Self {
        Self {
            cells: self.cells.clone(),
            deleted: self.deleted.clone(),
            new_rows: Vec::new(),
            revision: self.revision,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.deleted.is_empty() && self.new_rows.is_empty()
    }

    /// 변경 건수: 바꾼 칸이 있는 행(지울 행 빼고), 지울 행, 새 행. 바꾸는 문장(`UPDATE`·`DELETE`·`INSERT`) 수와 같다.
    pub fn count(&self) -> usize {
        self.cells
            .keys()
            .filter(|row| !self.deleted.contains(row))
            .count()
            + self.deleted.len()
            + self.new_rows.len()
    }

    /// `rows`를 더 건드려도(바꾸거나 지울 표시) 건수가 [`SAVE_LIMIT`] 안인지. 이미 변경이 있는 행은 건수를 늘리지
    /// 않는다.
    pub fn fits(&self, rows: impl IntoIterator<Item = usize>) -> bool {
        self.fits_with_new(rows, 0)
    }

    /// [`Self::fits`]와 같고, 새 행 `new_rows`개를 더할 것까지 센다(#157).
    pub fn fits_with_new(&self, rows: impl IntoIterator<Item = usize>, new_rows: usize) -> bool {
        let added = rows
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|row| !self.cells.contains_key(row) && !self.deleted.contains(row))
            .count();
        self.count() + added + new_rows <= SAVE_LIMIT
    }

    /// `row`행 `col`칸의 새 값. 바꾸지 않았으면 `None`. 지울 행이어도 값은 그대로 보인다.
    pub fn cell(&self, row: usize, col: usize, columns: &EditColumns) -> Option<&Value> {
        self.cells.get(&row)?.get(&columns.canonical(col)?)
    }

    /// `row`행에 바꾼 칸이 있는지.
    pub fn has_cells(&self, row: usize) -> bool {
        self.cells.contains_key(&row)
    }

    pub fn is_deleted(&self, row: usize) -> bool {
        self.deleted.contains(&row)
    }

    /// 바꾼 횟수. 칸을 바꾸거나 되돌리거나, 지울 표시를 하거나 풀거나, 비울 때마다 는다.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `row`행 `col`칸을 `value`로 바꾼다. 원래 값과 같으면([`same_value`]) 변경에서 뺀다. 고칠 수 없는 열이면 `false`.
    pub fn set(
        &mut self,
        (row, col): (usize, usize),
        value: Value,
        original: &Value,
        columns: &EditColumns,
    ) -> bool {
        let Some(col) = columns.canonical(col) else {
            return false;
        };
        self.revision += 1;
        if same_value(&value, original) {
            self.revert_canonical(row, col);
        } else {
            self.cells.entry(row).or_default().insert(col, value);
        }
        true
    }

    /// `row`행 `col`칸의 변경을 되돌린다.
    pub fn revert_cell(&mut self, row: usize, col: usize, columns: &EditColumns) {
        if let Some(col) = columns.canonical(col) {
            self.revision += 1;
            self.revert_canonical(row, col);
        }
    }

    fn revert_canonical(&mut self, row: usize, col: usize) {
        if let Some(cells) = self.cells.get_mut(&row) {
            cells.remove(&col);
            if cells.is_empty() {
                self.cells.remove(&row);
            }
        }
    }

    /// 행들에 지울 표시를 한다. 바꾼 칸은 남는다(표시를 풀면 되살아난다).
    pub fn mark_deleted(&mut self, rows: impl IntoIterator<Item = usize>) {
        self.revision += 1;
        self.deleted.extend(rows);
    }

    /// 행들의 지울 표시를 푼다.
    pub fn unmark_deleted(&mut self, rows: impl IntoIterator<Item = usize>) {
        self.revision += 1;
        for row in rows {
            self.deleted.remove(&row);
        }
    }

    pub fn clear(&mut self) {
        self.revision += 1;
        self.cells.clear();
        self.deleted.clear();
        self.new_rows.clear();
    }

    /// 새 행 수(#104).
    pub fn new_rows(&self) -> usize {
        self.new_rows.len()
    }

    /// 값을 주지 않은 새 행을 끝에 더하고 그 번호를 돌려준다. 건수가 [`SAVE_LIMIT`]에 닿았으면 더하지 않고 `None`.
    pub fn add_row(&mut self) -> Option<usize> {
        if self.count() >= SAVE_LIMIT {
            return None;
        }
        self.revision += 1;
        self.new_rows.push(BTreeMap::new());
        Some(self.new_rows.len() - 1)
    }

    /// 값을 채운 새 행들(쌓는 열 → 값)을 끝에 더하고 첫 번호를 돌려준다(#157). 건수가 [`SAVE_LIMIT`]을 넘으면 하나도 더하지
    /// 않고 `None`.
    pub fn add_filled(&mut self, rows: Vec<BTreeMap<usize, Value>>) -> Option<usize> {
        if self.count() + rows.len() > SAVE_LIMIT {
            return None;
        }
        self.revision += 1;
        let first = self.new_rows.len();
        self.new_rows.extend(rows);
        Some(first)
    }

    /// `ix`번째 새 행 `col`칸. 새 행이 없거나 고칠 수 없는 열이면 `None`.
    pub fn new_cell(&self, ix: usize, col: usize, columns: &EditColumns) -> Option<NewCell<'_>> {
        let cells = self.new_rows.get(ix)?;
        let col = columns.canonical(col)?;
        Some(cells.get(&col).map_or(NewCell::Default, NewCell::Given))
    }

    /// `ix`번째 새 행 `col`칸에 값을 준다. 새 행이 없거나 고칠 수 없는 열이면 `false`.
    pub fn set_new(
        &mut self,
        (ix, col): (usize, usize),
        value: Value,
        columns: &EditColumns,
    ) -> bool {
        let (Some(cells), Some(col)) = (self.new_rows.get_mut(ix), columns.canonical(col)) else {
            return false;
        };
        self.revision += 1;
        cells.insert(col, value);
        true
    }

    /// `ix`번째 새 행 `col`칸의 값을 뺀다(다시 기본값).
    pub fn revert_new(&mut self, ix: usize, col: usize, columns: &EditColumns) {
        if let (Some(cells), Some(col)) = (self.new_rows.get_mut(ix), columns.canonical(col)) {
            self.revision += 1;
            cells.remove(&col);
        }
    }

    /// 새 행들을 뺀다. 뒤 새 행의 번호는 뺀 만큼 당겨진다. 없는 번호는 건너뛴다.
    pub fn remove_new(&mut self, rows: impl IntoIterator<Item = usize>) {
        let rows: BTreeSet<usize> = rows.into_iter().collect();
        self.revision += 1;
        let mut ix = 0;
        self.new_rows.retain(|_| {
            let keep = !rows.contains(&ix);
            ix += 1;
            keep
        });
    }

    /// 저장할 문장과 그 전에 견줄 행. 받은 행 차례로, 바꾼 칸이 있는 행은 `UPDATE` 하나(그 행의 바꾼 칸을 모두), 지울 행은 `DELETE` 하나다.
    /// 그 뒤 새 행마다 만든 차례로 `INSERT` 하나와, 방언에 따라 다시 읽는 `SELECT`다(#104). `INSERT`를 뒤에 두어 지운
    /// 행의 키로 새 행을 넣을 수 있고, 앞 문장의 `WHERE`가 새 행을 가리키지 않는다.
    ///
    /// 바꿀 행은 바꾼 칸만 견준다(#121). `UPDATE`가 그 칸만 바꾸므로 다른 칸의 남의 변경은 남는다. 지울 행은 받은 칸을 모두
    /// 견준다.
    ///
    /// # Errors
    ///
    /// 문장을 만들지 못하면(키 값이 NULL 등) 그 에러. 받은 행이 없으면 [`EditSqlError::RowWidth`]다.
    pub fn statements(
        &self,
        target: &EditTarget,
        rows: &ResultRows,
        dialect: SqlDialect,
        zone: &dyn UtcOffsetSource,
    ) -> Result<SaveStatements, EditSqlError> {
        let missing = || EditSqlError::RowWidth {
            expected: rows.columns().len(),
            actual: 0,
        };
        let touched: BTreeSet<usize> = self.cells.keys().chain(&self.deleted).copied().collect();
        let mut statements = SaveStatements {
            checks: Vec::with_capacity(touched.len()),
            unseen: 0,
            statements: Vec::with_capacity(touched.len() + self.new_rows.len()),
            new_rows: Vec::with_capacity(self.new_rows.len()),
        };
        for row in touched {
            let values = rows.row(row).ok_or_else(missing)?;
            let (columns, change, sql) = if self.deleted.contains(&row) {
                (
                    target.reread_columns(dialect),
                    RowChange::Delete,
                    target.delete_sql(values, dialect, zone)?,
                )
            } else {
                let changes: Vec<(usize, &Value)> = self.cells[&row]
                    .iter()
                    .map(|(&col, value)| (col, value))
                    .collect();
                (
                    changes.iter().map(|&(col, _)| col).collect(),
                    RowChange::Update,
                    target.update_sql(values, &changes, dialect, zone)?,
                )
            };
            statements.unseen += columns
                .iter()
                .filter(|&&col| values.get(col).is_some_and(shows_type_only))
                .count();
            statements.checks.push(RowCheck {
                row,
                sql: target.current_sql(values, &columns, change, dialect, zone)?,
                columns,
            });
            statements.statements.push(SaveSql::one_row(sql));
        }
        for cells in &self.new_rows {
            let values: Vec<(usize, &Value)> =
                cells.iter().map(|(&col, value)| (col, value)).collect();
            let InsertSql { insert, reread } = target.insert_row_sql(&values, dialect, zone)?;
            let read = match reread {
                Reread::Returning => {
                    statements.statements.push(SaveSql {
                        sql: insert,
                        check: SaveCheck::ReturnsRow,
                    });
                    NewRowRead::Reread
                }
                Reread::Select(select) => {
                    statements.statements.push(SaveSql::one_row(insert));
                    statements.statements.push(SaveSql {
                        sql: select,
                        check: SaveCheck::Reread,
                    });
                    NewRowRead::Reread
                }
                Reread::Unavailable => {
                    statements.statements.push(SaveSql::one_row(insert));
                    NewRowRead::Unavailable
                }
            };
            statements.new_rows.push(read);
        }
        Ok(statements)
    }

    /// 키를 바꾼 행의 새 키가 이번에 함께 저장할 다른 행(바꾸거나 지울 행)의 원래 키와 같은지(#71 최종 검토).
    ///
    /// 저장 문장은 받은 행 차례로 원래 키를 `WHERE`에 쓴다. 다른 행이 그사이 지워졌으면(다른 세션, 같은 저장의 앞
    /// `DELETE`가 부른 `ON DELETE CASCADE`) 그 행의 문장이 키를 바꾼 행을 가리키고, 영향받은 행이 1이라 확인을 지난다.
    /// 값은 그대로 견준다(대소문자를 가리지 않는 정렬로 같은 키는 보지 못한다).
    pub fn moves_key_onto_touched_row(
        &self,
        target: &EditTarget,
        columns: &EditColumns,
        rows: &ResultRows,
    ) -> bool {
        let key = target.key();
        let original = |row: usize| key_values(key, columns, rows.row(row)?, None);
        let touched: Vec<(usize, Vec<&Value>)> = self
            .cells
            .keys()
            .chain(&self.deleted)
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|row| Some((row, original(row)?)))
            .collect();
        self.cells
            .iter()
            .filter(|(row, cells)| {
                !self.deleted.contains(row)
                    && key.iter().any(|&col| {
                        columns
                            .canonical(col)
                            .is_some_and(|canonical| cells.contains_key(&canonical))
                    })
            })
            .filter_map(|(&row, cells)| {
                Some((row, key_values(key, columns, rows.row(row)?, Some(cells))?))
            })
            .any(|(row, new_key)| {
                touched
                    .iter()
                    .any(|(other, old_key)| *other != row && *old_key == new_key)
            })
    }

    /// 다른 곳에서 바뀐 행(#121)에 맞춰 변경을 고치고, 받은 행에 넣을 지금 값 (받은 행, 결과 열, 값)을 돌려준다. 같은
    /// 테이블 열의 칸이 모두 든다.
    ///
    /// 바뀐 칸의 내 변경은 `mine`에 따라 버리거나 남긴다. 남겨도 지금 값과 같으면 바꿀 것이 없어 뺀다. 지울 표시도 버리면
    /// 푼다. 찾지 못한 행은 바꿀 곳이 없어 어느 쪽이든 그 행의 변경을 버린다. 나머지 변경은 그대로다.
    pub fn settle(
        &mut self,
        conflicts: &[RowConflict],
        mine: Mine,
        columns: &EditColumns,
    ) -> Vec<(usize, usize, Value)> {
        self.revision += 1;
        let mut current = Vec::new();
        for RowConflict { row, found } in conflicts {
            let FoundRow::Changed(cells) = found else {
                self.cells.remove(row);
                self.deleted.remove(row);
                continue;
            };
            if mine == Mine::Drop {
                self.deleted.remove(row);
            }
            for (col, value) in cells {
                let same = self.cells.get(row).and_then(|cells| cells.get(col)) == Some(value);
                if same || mine == Mine::Drop {
                    self.revert_canonical(*row, *col);
                }
                current.extend(columns.twins(*col).map(|col| (*row, col, value.clone())));
            }
        }
        current
    }

    /// 저장한 뒤 반영할 것. 같은 테이블 열의 칸은 모두 새 값이다.
    pub fn saved(&self, columns: &EditColumns) -> SavedEdits {
        let cells = self
            .cells
            .iter()
            .filter(|(row, _)| !self.deleted.contains(row))
            .flat_map(|(&row, cells)| {
                cells.iter().flat_map(move |(&canonical, value)| {
                    columns
                        .twins(canonical)
                        .map(move |col| (row, col, value.clone()))
                })
            })
            .collect();
        SavedEdits {
            cells,
            removed: self.deleted.iter().copied().collect(),
        }
    }
}

#[cfg(test)]
mod tests;
