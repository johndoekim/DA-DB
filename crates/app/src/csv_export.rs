//! CSV 파일 쓰기. 결과 패널이 보이는 탭을 내보낼 때 쓴다(수행계획서 3.5절).
//!
//! 칸 만들기는 core의 [`write_field`]이고, 여기서는 파일만 다룬다. `{고른 이름}.{프로세스}-{번호}.part`에
//! 쓰고 끝까지 쓴 뒤 고른 이름으로 바꾼다. 취소하거나 실패하면 `.part`를 지운다. 일부만 쓴 파일이 다 쓴
//! 파일처럼 남지 않게 하기 위해서다.
//!
//! 글자 만들기와 파일 쓰기는 백그라운드 작업([`start`])이 한다. UI 스레드는 명령([`ToWriter`])을 보내고
//! 진행([`FromWriter`])을 받기만 한다.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dadb_core::{
    CSV_BOM, ColumnInfo, FilterScratch, ResultChunk, ResultRows, RowFilter, TextTable,
    UtcOffsetSource, Value, row_matches, write_field, write_name,
};
use gpui_kit::BackgroundExecutor;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::row_view::RowView;

use crate::local_zone::pc_time_zone;

/// 쓰는 중인 CSV 파일. 버리면(끝내지 않고) `.part`를 지운다.
pub struct CsvFile {
    target: PathBuf,
    part: PathBuf,
    out: Option<BufWriter<File>>,
    /// 줄 하나를 모으는 곳. 줄마다 할당하지 않으려고 되쓴다.
    line: String,
    /// 거르기 판정에 되쓰는 버퍼.
    scratch: FilterScratch,
}

/// 저장 창의 기본 파일 이름: `result_{YYYYMMDD}_{HHMMSS}.csv`. `at`은 PC 시각이다.
pub fn default_file_name(at: chrono::NaiveDateTime) -> String {
    format!("result_{}.csv", at.format("%Y%m%d_%H%M%S"))
}

/// 내보내기마다 다른 `.part` 이름을 만드는 번호. 프로세스 안에서 늘어난다.
static PARTS: AtomicU64 = AtomicU64::new(0);

/// `path`를 쓰는 동안의 임시 파일 이름: `{path}.{프로세스}-{번호}.part`. 부를 때마다 다르다(23-2). 같은 이름으로
/// 두 번 내보내거나(다른 탭, 앱 둘) 한쪽이 끝나 `.part`를 지워도 다른 쪽이 쓰던 파일을 건드리지 않는다.
pub fn new_part_path(path: &Path) -> PathBuf {
    let number = PARTS.fetch_add(1, Ordering::Relaxed);
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}-{number}.part", std::process::id()));
    PathBuf::from(part)
}

/// `path`를 쓰던 `.part`가 남아 있는지(테스트용). 같은 폴더에서 `{파일 이름}.`으로 시작하고 `.part`로 끝나는
/// 파일을 찾는다.
#[cfg(test)]
pub fn has_part(path: &Path) -> bool {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            let file = entry.file_name();
            file.to_string_lossy().starts_with(&prefix)
                && Path::new(&file)
                    .extension()
                    .is_some_and(|ext| ext == "part")
        })
    })
}

/// 다 쓴 뒤에 `.part`로 `path`를 바꿀 수 있는지 미리 본다. 이미 있는 파일이면 지우지 않고 쓰기로 열어
/// 본다. 다른 프로그램(엑셀 등)이 쓰기를 막고 열어 두었거나 읽기 전용이면, 남은 행을 다 받아 쓴 뒤에야 이름
/// 바꾸기가 실패해 내보낸 것을 잃기 때문이다. 없는 파일은 통과한다. 파일 I/O라 백그라운드에서 부른다.
///
/// # Errors
///
/// 이미 있는 파일을 쓰기로 열지 못하면 그 에러다.
pub fn check_target(path: &Path) -> io::Result<()> {
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

impl CsvFile {
    /// `part`를 만들고 BOM을 쓴다. 끝내면 `path`로 이름을 바꾼다.
    ///
    /// # Errors
    ///
    /// 파일을 만들거나 쓰지 못하면 그 에러다.
    pub fn create(path: &Path, part: PathBuf) -> io::Result<Self> {
        let out = BufWriter::new(File::create(&part)?);
        let mut file = Self {
            target: path.to_owned(),
            part,
            out: Some(out),
            line: String::new(),
            scratch: FilterScratch::default(),
        };
        file.line.push_str(CSV_BOM);
        file.write_line()?;
        Ok(file)
    }

    /// 열 이름 줄을 `cols`(결과 열 번호) 순서로 쓴다.
    ///
    /// # Errors
    ///
    /// 쓰지 못하면 그 에러다.
    pub fn write_header(&mut self, columns: &[ColumnInfo], cols: &[usize]) -> io::Result<()> {
        for (ix, &col) in cols.iter().enumerate() {
            if ix > 0 {
                self.line.push(TABLE.separator());
            }
            if let Some(info) = columns.get(col) {
                write_name(&mut self.line, &info.name, TABLE);
            }
        }
        self.end_line()
    }

    /// 값 줄 하나를 `cols` 순서로 쓴다. 없는 값은 빈 칸이다.
    fn write_values<'v>(
        &mut self,
        mut value: impl FnMut(usize) -> Option<&'v Value>,
        cols: &[usize],
        zone: &dyn UtcOffsetSource,
    ) -> io::Result<()> {
        for (ix, &col) in cols.iter().enumerate() {
            if ix > 0 {
                self.line.push(TABLE.separator());
            }
            if let Some(value) = value(col) {
                write_field(&mut self.line, value, TABLE, zone);
            }
        }
        self.end_line()
    }

    /// 모은 줄에 줄 끝을 붙여 쓴다.
    fn end_line(&mut self) -> io::Result<()> {
        self.line.push_str(TABLE.line_end());
        self.write_line()
    }

    /// 모은 글자를 쓰고 비운다.
    fn write_line(&mut self) -> io::Result<()> {
        let out = self.out.as_mut().ok_or_else(closed)?;
        out.write_all(self.line.as_bytes())?;
        self.line.clear();
        Ok(())
    }

    /// 받아 둔 행 가운데 보이는 행을 보이는 순서로 쓴다(`view`, 표와 같은 갈래). `filters`가 있으면 그 조건을
    /// 모두 맞는 행만 쓴다. 쓴 행 수를 돌려준다.
    ///
    /// # Errors
    ///
    /// 쓰지 못하면 그 에러다.
    pub fn write_rows(
        &mut self,
        rows: &ResultRows,
        view: &RowView,
        filters: &[RowFilter],
        cols: &[usize],
        zone: &dyn UtcOffsetSource,
    ) -> io::Result<usize> {
        let received = rows.row_count();
        let mut written = 0;
        for shown in 0..view.len(received) {
            let values = view.received(shown, received).and_then(|row| rows.row(row));
            if self.keeps(values, filters, zone) {
                self.write_values(|col| values?.get(col), cols, zone)?;
                written += 1;
            }
        }
        Ok(written)
    }

    /// 이어 받은 묶음 하나를 받은 순서로 쓴다. `filters`가 있으면 그 조건을 모두 맞는 행만 쓴다. 쓴 행 수를
    /// 돌려준다.
    ///
    /// # Errors
    ///
    /// 쓰지 못하면 그 에러다.
    pub fn write_chunk(
        &mut self,
        chunk: &ResultChunk,
        filters: &[RowFilter],
        cols: &[usize],
        zone: &dyn UtcOffsetSource,
    ) -> io::Result<usize> {
        let mut written = 0;
        for row in 0..chunk.row_count() {
            let values = chunk.row(row);
            if self.keeps(values, filters, zone) {
                self.write_values(|col| values?.get(col), cols, zone)?;
                written += 1;
            }
        }
        Ok(written)
    }

    /// 행을 쓸지: 조건이 없으면 늘, 있으면 모두 맞을 때.
    fn keeps(
        &mut self,
        values: Option<&[Value]>,
        filters: &[RowFilter],
        zone: &dyn UtcOffsetSource,
    ) -> bool {
        filters.is_empty()
            || values.is_some_and(|values| row_matches(filters, values, &mut self.scratch, zone))
    }

    /// 남은 글자를 내보내고 `.part`를 고른 이름으로 바꾼다. 같은 이름의 파일이 있으면 바꾼다. 실패하면
    /// `.part`를 지운다.
    ///
    /// # Errors
    ///
    /// 내보내거나 이름을 바꾸지 못하면 그 에러다.
    pub fn finish(mut self) -> io::Result<PathBuf> {
        let out = self.out.take().ok_or_else(closed)?;
        let renamed = out
            .into_inner()
            .map_err(io::IntoInnerError::into_error)
            // 파일을 닫은 뒤에 이름을 바꾼다.
            .map(drop)
            .and_then(|()| std::fs::rename(&self.part, &self.target));
        match renamed {
            Ok(()) => Ok(std::mem::take(&mut self.target)),
            Err(err) => {
                let _ = std::fs::remove_file(&self.part);
                Err(err)
            }
        }
    }

    /// 쓰던 것을 버리고 `.part`를 지운다.
    pub fn abandon(self) {
        drop(self);
    }
}

impl Drop for CsvFile {
    /// 끝내지 않고 버리면 `.part`를 지운다. 모은 글자는 내보내지 않는다.
    fn drop(&mut self) {
        if let Some(out) = self.out.take() {
            let (file, _unwritten) = out.into_parts();
            drop(file);
            let _ = std::fs::remove_file(&self.part);
        }
    }
}

/// CSV 형식(쉼표, CRLF).
const TABLE: TextTable = TextTable::CSV;

/// 이미 끝냈거나 버린 파일에 쓰려 했다. `finish`와 `abandon`이 `self`를 가져가므로 일어나지 않는다.
fn closed() -> io::Error {
    io::Error::other("이미 닫은 CSV 파일이다")
}

/// 쓰는 작업에 보내는 명령.
pub enum ToWriter {
    /// 받아 둔 행. `view`는 보일 행과 순서다(이어 받을 때는 받은 순서).
    Rows { rows: ResultRows, view: RowView },
    /// 이어 받은 묶음.
    Chunk(ResultChunk),
    /// 다 보냈다. 파일을 끝낸다.
    Finish,
    /// 그만둔다. `.part`를 지운다.
    Abort,
}

/// 쓰는 작업이 보내는 진행.
#[derive(Debug, PartialEq, Eq)]
pub enum FromWriter {
    /// 명령 하나를 썼다. `rows`는 지금까지 쓴 전체 행 수다.
    Wrote { rows: usize },
    /// 파일을 끝냈다.
    Done { path: PathBuf, rows: usize },
    /// 쓰지 못했다(`std::io::Error`의 글). `.part`는 지웠고 작업은 끝났다.
    Failed(String),
}

/// 띄운 쓰는 작업.
pub struct Writer {
    /// 명령을 보낼 곳.
    pub to: UnboundedSender<ToWriter>,
    /// 진행을 받을 곳.
    pub from: UnboundedReceiver<FromWriter>,
    /// 쓰는 중인 `.part`. 창을 닫을 때 작업을 기다리지 않고 지운다.
    pub part: PathBuf,
}

/// `path`에 CSV를 쓰는 백그라운드 작업을 띄운다. 열 이름 줄을 먼저 쓰고, 받은 명령을 차례로 처리한다.
/// `cols`는 보이는 열 → 결과 열 번호다. `filters`가 있으면 받아 둔 행과 이어 받은 묶음 모두 그 조건을 맞는
/// 행만 쓴다. 명령 송신자를 모두 버리면 `Abort`와 같다.
pub fn start(
    path: PathBuf,
    columns: Arc<[ColumnInfo]>,
    cols: Vec<usize>,
    filters: Arc<[RowFilter]>,
    executor: &BackgroundExecutor,
) -> Writer {
    let (to, mut commands) = unbounded_channel();
    let (progress, from) = unbounded_channel();
    let part = new_part_path(&path);
    let writing = part.clone();
    executor
        .spawn(async move {
            // 받는 쪽이 없어졌으면(패널이 내보내기를 버림) 알릴 곳이 없다.
            let send = |message| {
                let _ = progress.send(message);
            };
            let mut file = match CsvFile::create(&path, writing).and_then(|mut file| {
                file.write_header(&columns, &cols)?;
                Ok(file)
            }) {
                Ok(file) => file,
                Err(err) => return send(FromWriter::Failed(err.to_string())),
            };
            // 이 작업 안에서만 쓰는 PC 시간대. 화면과 같은 오프셋으로 쓴다.
            let zone = pc_time_zone();
            let mut written = 0;
            while let Some(command) = commands.recv().await {
                let wrote = match command {
                    ToWriter::Rows { rows, view } => {
                        file.write_rows(&rows, &view, &filters, &cols, &zone)
                    }
                    ToWriter::Chunk(chunk) => file.write_chunk(&chunk, &filters, &cols, &zone),
                    ToWriter::Finish => {
                        return send(match file.finish() {
                            Ok(path) => FromWriter::Done {
                                path,
                                rows: written,
                            },
                            Err(err) => FromWriter::Failed(err.to_string()),
                        });
                    }
                    ToWriter::Abort => return file.abandon(),
                };
                match wrote {
                    Ok(rows) => {
                        written += rows;
                        send(FromWriter::Wrote { rows: written });
                    }
                    Err(err) => {
                        file.abandon();
                        return send(FromWriter::Failed(err.to_string()));
                    }
                }
            }
            // 명령 송신자가 모두 없어졌다. `file`을 버리며 `.part`를 지운다.
        })
        .detach();
    Writer { to, from, part }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dadb_core::{
        ColumnInfo, ColumnKind, FilterOp, FixedOffset, ResultChunk, ResultRows, RowFilter, Value,
    };
    use gpui_kit::TestAppContext;

    use super::{
        CsvFile, FromWriter, ToWriter, Writer, check_target, default_file_name, has_part,
        new_part_path, start,
    };
    use crate::row_view::RowView;

    /// `path`를 쓸 새 파일.
    fn create(path: &std::path::Path) -> CsvFile {
        CsvFile::create(path, new_part_path(path)).unwrap()
    }

    /// 조건 없음.
    fn all() -> Arc<[RowFilter]> {
        Arc::from([])
    }

    fn columns() -> Arc<[ColumnInfo]> {
        Arc::from([
            ColumnInfo::new("a", "int8", ColumnKind::Int),
            ColumnInfo::new("b", "text", ColumnKind::Text),
        ])
    }

    fn chunk(values: &[(i64, &str)]) -> ResultChunk {
        let values = values
            .iter()
            .flat_map(|&(a, b)| [Value::Int(a), Value::Text(b.into())])
            .collect();
        ResultChunk::new(2, values).unwrap()
    }

    fn rows(values: &[(i64, &str)]) -> ResultRows {
        let mut rows = ResultRows::new(columns());
        rows.push_chunk(chunk(values)).unwrap();
        rows
    }

    #[test]
    fn default_name_uses_local_time() {
        let at = chrono::NaiveDate::from_ymd_opt(2026, 11, 26)
            .unwrap()
            .and_hms_opt(9, 5, 3)
            .unwrap();

        assert_eq!(default_file_name(at), "result_20261126_090503.csv");
    }

    /// 23-2: 같은 이름으로 두 번 내보내도 `.part`가 다르다.
    #[test]
    fn part_path_differs_for_each_export() {
        let path = std::path::Path::new("dir").join("result.csv");

        let first = new_part_path(&path);
        let second = new_part_path(&path);

        assert_ne!(first, second);
        let name = first.file_name().unwrap().to_string_lossy().into_owned();
        let pid = std::process::id();
        assert!(name.starts_with(&format!("result.csv.{pid}-")), "{name}");
        assert!(first.extension().is_some_and(|ext| ext == "part"), "{name}");
        assert_eq!(first.parent(), path.parent());
    }

    /// 23-2: 같은 이름으로 쓰는 둘 중 하나를 버려도 다른 하나는 끝까지 쓴다.
    #[test]
    fn two_exports_to_same_name_do_not_clash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let mut kept = create(&path);
        let mut dropped = create(&path);
        kept.write_header(&columns(), &[0]).unwrap();
        dropped.write_header(&columns(), &[1]).unwrap();

        dropped.abandon();
        kept.finish().unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "\u{feff}a\r\n");
        assert!(!has_part(&path));
    }

    #[test]
    fn writes_bom_header_and_rows_then_renames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");

        let mut file = create(&path);
        file.write_header(&columns(), &[0, 1]).unwrap();
        let written = file
            .write_rows(
                &rows(&[(1, "x,y")]),
                &RowView::Received,
                &[],
                &[0, 1],
                &FixedOffset::UTC,
            )
            .unwrap();
        let finished = file.finish().unwrap();

        assert_eq!(written, 1);
        assert_eq!(finished, path);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}a,b\r\n1,\"x,y\"\r\n"
        );
        assert!(!has_part(&path));
    }

    #[test]
    fn rows_follow_given_order_and_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let mut received = rows(&[(1, "x"), (2, "y")]);
        received.push_chunk(chunk(&[(3, "z")])).unwrap();

        let mut file = create(&path);
        file.write_header(&columns(), &[1, 0]).unwrap();
        // 정렬 순서가 행보다 짧으면(다시 정렬하는 중에 붙은 행) 나머지는 받은 순서로 뒤에 온다.
        let written = file
            .write_rows(
                &received,
                &RowView::Sorted(vec![1, 0].into()),
                &[],
                &[1, 0],
                &FixedOffset::UTC,
            )
            .unwrap();
        let written_chunk = file
            .write_chunk(&chunk(&[(4, "w")]), &[], &[1, 0], &FixedOffset::UTC)
            .unwrap();
        file.finish().unwrap();

        assert_eq!((written, written_chunk), (3, 1));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}b,a\r\ny,2\r\nx,1\r\nz,3\r\nw,4\r\n"
        );
    }

    #[test]
    fn finish_replaces_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        std::fs::write(&path, "옛 내용").unwrap();

        let mut file = create(&path);
        file.write_header(&columns(), &[0]).unwrap();
        file.finish().unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "\u{feff}a\r\n");
        assert!(!has_part(&path));
    }

    /// 끝에 이름을 바꿀 수 없는 파일(읽기 전용, 다른 프로그램이 쓰기를 막고 연 파일)은 미리 거른다. 없는
    /// 파일과 쓸 수 있는 파일은 통과하고, 미리 보는 것만으로 내용을 지우지 않는다(최종 검토 3번).
    #[test]
    fn check_target_refuses_files_that_could_not_be_replaced() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_target(&dir.path().join("new.csv")).is_ok());
        let path = dir.path().join("out.csv");
        std::fs::write(&path, "옛 내용").unwrap();
        assert!(check_target(&path).is_ok());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "옛 내용");

        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        std::fs::set_permissions(&path, read_only).unwrap();
        let refused = check_target(&path);
        std::fs::set_permissions(&path, writable).unwrap();
        assert!(refused.is_err(), "읽기 전용 파일은 바꿀 수 없다");

        // 엑셀처럼 다른 프로그램이 읽기만 함께 허락하고 열어 두었다.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            const FILE_SHARE_READ: u32 = 1;
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&path)
                .unwrap();
            assert!(check_target(&path).is_err(), "열어 둔 파일은 바꿀 수 없다");
            drop(held);
        }
    }

    #[test]
    fn abandon_removes_part_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let mut file = create(&path);
        file.write_header(&columns(), &[0, 1]).unwrap();
        assert!(has_part(&path));

        file.abandon();

        assert!(!has_part(&path));
        assert!(!path.exists());
    }

    /// 쓰는 작업이 보낸 진행을 모두 꺼낸다.
    fn drain(
        cx: &mut TestAppContext,
        from: &mut tokio::sync::mpsc::UnboundedReceiver<FromWriter>,
    ) -> Vec<FromWriter> {
        cx.run_until_parked();
        std::iter::from_fn(|| from.try_recv().ok()).collect()
    }

    #[test]
    fn filtered_view_writes_only_its_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let received = rows(&[(1, "x"), (2, "y"), (3, "z")]);

        let mut file = create(&path);
        file.write_header(&columns(), &[0, 1]).unwrap();
        let written = file
            .write_rows(
                &received,
                &RowView::Filtered(vec![2, 0].into()),
                &[],
                &[0, 1],
                &FixedOffset::UTC,
            )
            .unwrap();
        file.finish().unwrap();

        assert_eq!(written, 2);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}a,b\r\n3,z\r\n1,x\r\n"
        );
    }

    #[gpui_kit::test]
    fn writer_reports_progress_then_done(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let Writer { to, mut from, .. } =
            start(path.clone(), columns(), vec![0, 1], all(), &cx.executor());

        to.send(ToWriter::Rows {
            rows: rows(&[(1, "x"), (2, "y")]),
            view: RowView::Sorted(vec![1, 0].into()),
        })
        .unwrap();
        to.send(ToWriter::Chunk(chunk(&[(3, "z")]))).unwrap();
        to.send(ToWriter::Finish).unwrap();

        assert_eq!(
            drain(cx, &mut from),
            vec![
                FromWriter::Wrote { rows: 2 },
                FromWriter::Wrote { rows: 3 },
                FromWriter::Done {
                    path: path.clone(),
                    rows: 3
                },
            ]
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}a,b\r\n2,y\r\n1,x\r\n3,z\r\n"
        );
    }

    /// 열린 결과를 거르며 내보낸다: 받아 둔 행과 이어 받은 묶음 모두 맞는 행만 받은 순서로 쓴다.
    #[gpui_kit::test]
    fn writer_filters_rows_and_chunks(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let odd = RowFilter::new(1, FilterOp::Contains, "홀", ColumnKind::Text).unwrap();
        let Writer { to, mut from, part } = start(
            path.clone(),
            columns(),
            vec![0, 1],
            Arc::from([odd]),
            &cx.executor(),
        );

        to.send(ToWriter::Rows {
            rows: rows(&[(1, "홀"), (2, "짝"), (3, "홀")]),
            view: RowView::Received,
        })
        .unwrap();
        to.send(ToWriter::Chunk(chunk(&[(4, "짝"), (5, "홀")])))
            .unwrap();
        to.send(ToWriter::Finish).unwrap();

        assert_eq!(
            drain(cx, &mut from),
            vec![
                FromWriter::Wrote { rows: 2 },
                FromWriter::Wrote { rows: 3 },
                FromWriter::Done {
                    path: path.clone(),
                    rows: 3
                },
            ]
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}a,b\r\n1,홀\r\n3,홀\r\n5,홀\r\n"
        );
        assert!(!part.exists());
    }

    #[gpui_kit::test]
    fn create_failure_reports_failed(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("없는 폴더").join("out.csv");

        let Writer {
            to: _to, mut from, ..
        } = start(path.clone(), columns(), vec![0, 1], all(), &cx.executor());

        let sent = drain(cx, &mut from);
        assert!(
            matches!(sent.as_slice(), [FromWriter::Failed(_)]),
            "{sent:?}"
        );
        assert!(!path.exists());
        assert!(!has_part(&path));
    }

    #[gpui_kit::test]
    fn abort_or_dropped_sender_leaves_no_file(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        for abort in [true, false] {
            let path = dir.path().join(format!("{abort}.csv"));
            let Writer { to, mut from, .. } =
                start(path.clone(), columns(), vec![0, 1], all(), &cx.executor());
            to.send(ToWriter::Rows {
                rows: rows(&[(1, "x")]),
                view: RowView::Received,
            })
            .unwrap();
            if abort {
                to.send(ToWriter::Abort).unwrap();
            } else {
                drop(to);
            }

            assert_eq!(drain(cx, &mut from), vec![FromWriter::Wrote { rows: 1 }]);
            assert!(!path.exists());
            assert!(!has_part(&path));
        }
    }
}
