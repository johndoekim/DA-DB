//! 셀 편집 2(#71): 저장하지 않은 변경 목록. 화면과 상관없는 순수 자료라 DB 없이 테스트한다.
//!
//! 변경은 받은 행 번호와 결과 열 번호로 든다. 정렬하거나 걸러도 같은 행을 가리킨다. 받은 행 묶음은 바꾸지 않고
//! 이 목록을 덮어 그린다(수행계획서 3.2).
//!
//! 같은 테이블 열이 결과에 두 번 나오면(`SELECT id, v, v FROM t`) 앞 열 번호로 쌓는다([`EditColumns::canonical`]).
//! 한 칸을 고치면 같은 테이블 열의 칸이 함께 바뀌고, 문장에는 한 번 쓴다.

use std::collections::{BTreeMap, BTreeSet};

use dadb_core::{
    EditSqlError, EditTarget, ResultRows, SqlDialect, UtcOffsetSource, Value, same_name,
};

/// 한 번에 저장할 수 있는 변경 건수(문장 수). 범위 전체를 지울 표시하면 10만 개 `DELETE`가 될 수 있다.
pub const SAVE_LIMIT: usize = 1_000;
/// 칸 안 입력란에서 고치는 값 글의 최대 크기(바이트). 넘으면 값 패널에서 고친다. 한 줄 입력란은 글 전체의 모양을
/// 한 번에 만든다.
pub const CELL_EDITOR_MAX_BYTES: usize = 4 << 10;

/// 칸 안 입력란의 접근성 이름.
pub const EDITOR_LABEL: &str = "셀 값 편집";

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

/// 저장할 문장들을 한 글로 잇는다: 문장마다 끝에 `;`을 붙여 줄을 바꾼다. 저장 확인 창과 실행 기록에 쓴다.
pub fn save_script(statements: &[String]) -> String {
    statements
        .iter()
        .map(|sql| format!("{sql};"))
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

/// 저장하지 않은 변경.
#[derive(Debug, Default, Clone)]
pub struct EditBuffer {
    /// 받은 행 → (쌓는 열 → 새 값).
    cells: BTreeMap<usize, BTreeMap<usize, Value>>,
    /// 지울 받은 행.
    deleted: BTreeSet<usize>,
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
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.deleted.is_empty()
    }

    /// 변경 건수: 바꾼 칸이 있는 행(지울 행 빼고)과 지울 행. 저장할 문장 수와 같다.
    pub fn count(&self) -> usize {
        self.cells
            .keys()
            .filter(|row| !self.deleted.contains(row))
            .count()
            + self.deleted.len()
    }

    /// `rows`를 더 건드려도(바꾸거나 지울 표시) 건수가 [`SAVE_LIMIT`] 안인지. 이미 변경이 있는 행은 건수를 늘리지
    /// 않는다.
    pub fn fits(&self, rows: impl IntoIterator<Item = usize>) -> bool {
        let added = rows
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|row| !self.cells.contains_key(row) && !self.deleted.contains(row))
            .count();
        self.count() + added <= SAVE_LIMIT
    }

    /// `row`행 `col`칸의 새 값. 바꾸지 않았으면 `None`. 지울 행이어도 값은 그대로 보인다.
    pub fn cell(&self, row: usize, col: usize, columns: &EditColumns) -> Option<&Value> {
        self.cells.get(&row)?.get(&columns.canonical(col)?)
    }

    pub fn is_deleted(&self, row: usize) -> bool {
        self.deleted.contains(&row)
    }

    /// 바꾼 횟수. 칸을 바꾸거나 되돌리거나, 지울 표시를 하거나 풀거나, 비울 때마다 는다.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `row`행 `col`칸을 `value`로 바꾼다. 원래 값과 같으면(`==`) 변경에서 뺀다. 고칠 수 없는 열이면 `false`.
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
        if value == *original {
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
    }

    /// 저장할 문장. 받은 행 차례로, 바꾼 칸이 있는 행은 `UPDATE` 하나(그 행의 바꾼 칸을 모두), 지울 행은 `DELETE` 하나다.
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
    ) -> Result<Vec<String>, EditSqlError> {
        let missing = || EditSqlError::RowWidth {
            expected: rows.columns().len(),
            actual: 0,
        };
        let touched: BTreeSet<usize> = self.cells.keys().chain(&self.deleted).copied().collect();
        touched
            .into_iter()
            .map(|row| {
                let values = rows.row(row).ok_or_else(missing)?;
                if self.deleted.contains(&row) {
                    return target.delete_sql(values, dialect, zone);
                }
                let changes: Vec<(usize, &Value)> = self.cells[&row]
                    .iter()
                    .map(|(&col, value)| (col, value))
                    .collect();
                target.update_sql(values, &changes, dialect, zone)
            })
            .collect()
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
