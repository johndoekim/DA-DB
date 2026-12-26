//! 결과를 파일로 쓰기: CSV, JSON, SQL `INSERT`, XLSX(#83). 결과 패널이 보이는 탭을 내보낼 때 쓴다.
//!
//! 값 글자는 core([`dadb_core::write_field`], `write_json_value`, `write_sql_literal`, `write_xlsx_cell`)가 만들고,
//! 여기서는 파일과 인코딩, 압축을 다룬다. `{고른 이름}.{프로세스}-{번호}.part`에 쓰고 끝까지 쓴 뒤 고른 이름으로
//! 바꾼다. 취소하거나 실패하면 `.part`를 지운다. 일부만 쓴 파일이 다 쓴 파일처럼 남지 않게 하기 위해서다.
//!
//! 쓰기는 백그라운드 작업([`start`])이 한다. UI 스레드는 명령([`ToWriter`])을 보내고 진행([`FromWriter`])을 받기만
//! 한다. 작업은 줄(XLSX는 행) 하나 분량의 버퍼를 되쓰므로, 메모리는 받은 묶음과 압축기 상태보다 늘지 않는다.

mod format;
mod text;
mod xlsx;
mod zip;

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dadb_core::{
    ColumnInfo, FilterScratch, ResultChunk, ResultRows, RowFilter, UtcOffsetSource, Value,
    row_matches, tr,
};
use gpui_kit::BackgroundExecutor;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub use dadb_core::{CsvEncoding, ExportFormat};
pub use format::{ExportSpec, WriteNotes, default_file_name, separator_label};
pub use text::text_of;

use crate::local_zone::pc_time_zone;
use crate::row_view::RowView;
use text::TextBody;
use xlsx::XlsxBody;

/// 파일에 쓰는 곳.
type Out = BufWriter<File>;

/// 형식마다의 몸통.
enum Body {
    Text(TextBody<Out>),
    Xlsx(XlsxBody<Out>),
}

/// 쓰는 중인 파일. 버리면(끝내지 않고) `.part`를 지운다.
pub struct ExportFile {
    target: PathBuf,
    part: PathBuf,
    body: Option<Body>,
    /// 거르기 판정에 되쓰는 버퍼.
    scratch: FilterScratch,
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

impl ExportFile {
    /// `part`를 만들고 `spec` 형식의 앞부분(CSV BOM, XLSX 고정 부분)을 쓴다. 끝내면 `path`로 이름을 바꾼다.
    ///
    /// # Errors
    ///
    /// 파일을 만들거나 쓰지 못하면 그 에러다.
    pub fn create(path: &Path, part: PathBuf, spec: &ExportSpec) -> io::Result<Self> {
        let out = BufWriter::new(File::create(&part)?);
        let body = match spec {
            ExportSpec::Xlsx => {
                XlsxBody::new(out, chrono::Local::now().naive_local()).map(Body::Xlsx)
            }
            spec => TextBody::new(out, spec).map(Body::Text),
        };
        // 앞부분을 쓰다 실패하면 몸통(과 파일)은 이미 버려졌으므로 `.part`만 지운다.
        let body = body.inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })?;
        Ok(Self {
            target: path.to_owned(),
            part,
            body: Some(body),
            scratch: FilterScratch::default(),
        })
    }

    /// 열 이름(CSV 머리글 줄, JSON 키, SQL 열 목록, XLSX 머리글 행)을 `cols`(결과 열 번호) 순서로 쓴다.
    ///
    /// # Errors
    ///
    /// 쓰지 못하면 그 에러다.
    pub fn write_header(&mut self, columns: &[ColumnInfo], cols: &[usize]) -> io::Result<()> {
        match self.body.as_mut().ok_or_else(closed)? {
            Body::Text(body) => body.write_header(columns, cols),
            Body::Xlsx(body) => body.write_header(columns, cols),
        }
    }

    /// 값 행 하나를 `cols` 순서로 쓴다.
    fn write_values<'v>(
        &mut self,
        value: impl FnMut(usize) -> Option<&'v Value>,
        cols: &[usize],
        zone: &dyn UtcOffsetSource,
    ) -> io::Result<()> {
        match self.body.as_mut().ok_or_else(closed)? {
            Body::Text(body) => body.write_row(value, cols, zone),
            Body::Xlsx(body) => body.write_row(value, cols, zone),
        }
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

    /// 끝(JSON `]`, XLSX 통합 문서와 목차)을 쓰고 `.part`를 고른 이름으로 바꾼다. 같은 이름의 파일이 있으면
    /// 바꾼다. 실패하면 `.part`를 지운다. 바꾼 이름과 쓰면서 바꾼 것을 돌려준다.
    ///
    /// # Errors
    ///
    /// 끝을 쓰거나 이름을 바꾸지 못하면 그 에러다.
    pub fn finish(mut self) -> io::Result<(PathBuf, WriteNotes)> {
        let body = self.body.take().ok_or_else(closed)?;
        let finished = match body {
            Body::Text(body) => body.finish().map(|(out, replaced)| {
                (
                    out,
                    WriteNotes {
                        replaced,
                        ..WriteNotes::default()
                    },
                )
            }),
            Body::Xlsx(body) => body.finish(),
        };
        let renamed = finished.and_then(|(out, notes)| {
            out.into_inner()
                .map_err(io::IntoInnerError::into_error)
                // 파일을 닫은 뒤에 이름을 바꾼다.
                .map(drop)
                .and_then(|()| std::fs::rename(&self.part, &self.target))
                .map(|()| notes)
        });
        match renamed {
            Ok(notes) => Ok((std::mem::take(&mut self.target), notes)),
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

    /// `path`를 쓸 새 XLSX 파일의 시트 행 한도를 바꾼다(테스트용).
    #[cfg(test)]
    fn set_sheet_rows(&mut self, rows: u32) {
        if let Some(Body::Xlsx(body)) = self.body.as_mut() {
            body.set_max_rows(rows);
        }
    }
}

impl Drop for ExportFile {
    /// 끝내지 않고 버리면 `.part`를 지운다. 모은 글자는 내보내지 않는다.
    fn drop(&mut self) {
        let Some(body) = self.body.take() else {
            return;
        };
        let out = match body {
            Body::Text(body) => body.into_inner(),
            Body::Xlsx(body) => body.into_inner(),
        };
        let (file, _unwritten) = out.into_parts();
        drop(file);
        let _ = std::fs::remove_file(&self.part);
    }
}

/// 이미 끝냈거나 버린 파일에 쓰려 했다. `finish`와 `abandon`이 `self`를 가져가므로 일어나지 않는다.
fn closed() -> io::Error {
    io::Error::other(tr!(
        "이미 닫은 내보내기 파일입니다",
        "The export file is already closed"
    ))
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
    /// 파일을 끝냈다. `notes`는 쓰면서 바꾼 것이다(CP949로 바꿀 수 없던 글자, 자른 XLSX 칸, 시트 수).
    Done {
        path: PathBuf,
        rows: usize,
        notes: WriteNotes,
    },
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

/// `path`에 `spec` 형식으로 쓰는 백그라운드 작업을 띄운다. 열 이름을 먼저 쓰고, 받은 명령을 차례로 처리한다.
/// `cols`는 보이는 열 → 결과 열 번호다. `filters`가 있으면 받아 둔 행과 이어 받은 묶음 모두 그 조건을 맞는
/// 행만 쓴다. 명령 송신자를 모두 버리면 `Abort`와 같다.
pub fn start(
    path: PathBuf,
    spec: ExportSpec,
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
            let mut file = match ExportFile::create(&path, writing, &spec).and_then(|mut file| {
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
                            Ok((path, notes)) => FromWriter::Done {
                                path,
                                rows: written,
                                notes,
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
        ColumnInfo, ColumnKind, CsvSeparator, FilterOp, FixedOffset, ResultChunk, ResultRows,
        RowFilter, SqlDialect, Value,
    };
    use gpui_kit::TestAppContext;

    use super::{
        CsvEncoding, ExportFile, ExportFormat, ExportSpec, FromWriter, ToWriter, WriteNotes,
        Writer, check_target, default_file_name, has_part, new_part_path, start,
    };
    use crate::row_view::RowView;

    /// `path`를 쓸 새 파일.
    fn create(path: &std::path::Path) -> ExportFile {
        ExportFile::create(path, new_part_path(path), &ExportSpec::CSV).unwrap()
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

        assert_eq!(
            default_file_name(at, ExportFormat::Csv),
            "result_20261126_090503.csv"
        );
        assert_eq!(
            default_file_name(at, ExportFormat::Xlsx),
            "result_20261126_090503.xlsx"
        );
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
        let (finished, _) = file.finish().unwrap();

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
        let Writer { to, mut from, .. } = start(
            path.clone(),
            ExportSpec::CSV,
            columns(),
            vec![0, 1],
            all(),
            &cx.executor(),
        );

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
                    rows: 3,
                    notes: WriteNotes::default(),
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
            ExportSpec::CSV,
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
                    rows: 3,
                    notes: WriteNotes::default(),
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
        } = start(
            path.clone(),
            ExportSpec::CSV,
            columns(),
            vec![0, 1],
            all(),
            &cx.executor(),
        );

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
            let Writer { to, mut from, .. } = start(
                path.clone(),
                ExportSpec::CSV,
                columns(),
                vec![0, 1],
                all(),
                &cx.executor(),
            );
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

    /// `spec`으로 `rows`를 쓴 파일과 쓰면서 바꾼 것.
    fn write_with(
        spec: &ExportSpec,
        rows: &ResultRows,
        sheet_rows: Option<u32>,
    ) -> (tempfile::TempDir, std::path::PathBuf, WriteNotes) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out");
        let mut file = ExportFile::create(&path, new_part_path(&path), spec).unwrap();
        if let Some(sheet_rows) = sheet_rows {
            file.set_sheet_rows(sheet_rows);
        }
        file.write_header(&columns(), &[0, 1]).unwrap();
        file.write_rows(rows, &RowView::Received, &[], &[0, 1], &FixedOffset::UTC)
            .unwrap();
        let (path, notes) = file.finish().unwrap();
        assert!(!has_part(&path));
        (dir, path, notes)
    }

    #[test]
    fn csv_uses_chosen_separator_and_encoding() {
        let spec = ExportSpec::Csv {
            separator: CsvSeparator::Semicolon,
            encoding: CsvEncoding::Utf8,
        };
        let (_dir, path, notes) = write_with(&spec, &rows(&[(1, "a;b"), (2, "c,d")]), None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "a;b\r\n1;\"a;b\"\r\n2;c,d\r\n"
        );
        assert_eq!(notes, WriteNotes::default());
    }

    /// CP949로 바꿀 수 없는 글자(이모지)는 `?`로 쓰고 센다. 한글과 확장 완성형(똠)은 그대로다.
    #[test]
    fn cp949_csv_replaces_unmappable_characters() {
        let spec = ExportSpec::Csv {
            separator: CsvSeparator::Comma,
            encoding: CsvEncoding::Cp949,
        };
        let (_dir, path, notes) = write_with(&spec, &rows(&[(1, "가똠😀"), (2, "😀😀")]), None);
        let bytes = std::fs::read(&path).unwrap();
        let (text, _, malformed) = encoding_rs::EUC_KR.decode(&bytes);
        assert!(!malformed);
        assert_eq!(text, "a,b\r\n1,가똠?\r\n2,??\r\n");
        assert_eq!(notes.replaced, 3);
    }

    #[test]
    fn json_file_is_an_array_of_objects() {
        let (_dir, path, notes) =
            write_with(&ExportSpec::Json, &rows(&[(1, "x\"y"), (2, "한글")]), None);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "[\n{\"a\":1,\"b\":\"x\\\"y\"},\n{\"a\":2,\"b\":\"한글\"}\n]\n"
        );
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed[1]["b"], "한글");
        assert_eq!(notes, WriteNotes::default());

        let (_dir, path, _) = write_with(&ExportSpec::Json, &rows(&[]), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]\n");
    }

    #[test]
    fn sql_file_has_one_insert_per_row() {
        let spec = ExportSpec::Sql {
            table: "public.t".to_owned(),
            dialect: SqlDialect::Postgres,
        };
        let (_dir, path, _) = write_with(&spec, &rows(&[(1, "it's"), (2, "b")]), None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "INSERT INTO public.t (a, b) VALUES (1, 'it''s');\n\
             INSERT INTO public.t (a, b) VALUES (2, 'b');\n"
        );
    }

    /// XLSX 파일의 항목 하나를 글자로 읽는다.
    fn xlsx_entry(path: &std::path::Path, name: &str) -> String {
        use std::io::Read as _;
        let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut text = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    #[test]
    fn xlsx_file_reads_back_as_workbook() {
        let (_dir, path, notes) =
            write_with(&ExportSpec::Xlsx, &rows(&[(1, "x<y"), (2, "")]), None);

        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "[Content_Types].xml",
                "_rels/.rels",
                "xl/styles.xml",
                "xl/worksheets/sheet1.xml",
                "xl/workbook.xml",
                "xl/_rels/workbook.xml.rels",
            ]
        );
        drop(archive.by_name("xl/styles.xml").unwrap());
        let sheet = xlsx_entry(&path, "xl/worksheets/sheet1.xml");
        assert!(sheet.starts_with("<?xml"), "{sheet}");
        assert!(
            sheet.contains(
                "<row r=\"1\"><c r=\"A1\" s=\"1\" t=\"inlineStr\"><is><t>a</t></is></c>\
                 <c r=\"B1\" s=\"1\" t=\"inlineStr\"><is><t>b</t></is></c></row>\
                 <row r=\"2\"><c r=\"A2\"><v>1</v></c>\
                 <c r=\"B2\" t=\"inlineStr\"><is><t>x&lt;y</t></is></c></row>\
                 <row r=\"3\"><c r=\"A3\"><v>2</v></c>\
                 <c r=\"B3\" t=\"inlineStr\"><is><t></t></is></c></row>"
            ),
            "{sheet}"
        );
        assert!(sheet.ends_with("</sheetData></worksheet>"), "{sheet}");
        assert!(xlsx_entry(&path, "xl/workbook.xml").contains("<sheet name=\"결과\""));
        assert_eq!(
            notes,
            WriteNotes {
                replaced: 0,
                cut: 0,
                sheets: 1
            }
        );
    }

    /// 시트 행 한도에 닿으면 다음 시트를 열고 머리글부터 다시 쓴다.
    #[test]
    fn xlsx_splits_rows_across_sheets() {
        let five = rows(&[(1, "a"), (2, "b"), (3, "c"), (4, "d"), (5, "e")]);
        let (_dir, path, notes) = write_with(&ExportSpec::Xlsx, &five, Some(3));

        assert_eq!(notes.sheets, 3);
        let ids = |sheet: &str| -> Vec<String> {
            let text = xlsx_entry(&path, sheet);
            assert!(text.contains("<row r=\"1\"><c r=\"A1\" s=\"1\""), "{text}");
            text.split("<c r=\"A")
                .skip(2)
                .map(|cell| {
                    cell.split("<v>")
                        .nth(1)
                        .unwrap()
                        .split('<')
                        .next()
                        .unwrap()
                        .to_owned()
                })
                .collect()
        };
        assert_eq!(ids("xl/worksheets/sheet1.xml"), ["1", "2"]);
        assert_eq!(ids("xl/worksheets/sheet2.xml"), ["3", "4"]);
        assert_eq!(ids("xl/worksheets/sheet3.xml"), ["5"]);
        let workbook = xlsx_entry(&path, "xl/workbook.xml");
        assert!(
            workbook.contains("name=\"결과 3\" sheetId=\"3\""),
            "{workbook}"
        );
        let rels = xlsx_entry(&path, "xl/_rels/workbook.xml.rels");
        assert!(rels.contains("worksheets/sheet3.xml"), "{rels}");
    }

    #[test]
    fn xlsx_counts_cut_cells() {
        let long = "가".repeat(40_000);
        let (_dir, path, notes) =
            write_with(&ExportSpec::Xlsx, &rows(&[(1, &long), (2, "짧다")]), None);
        assert_eq!(notes.cut, 1);
        let sheet = xlsx_entry(&path, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(&format!("<t>{}</t>", "가".repeat(32_767))));
    }

    /// 시트마다 다시 쓰는 머리글의 잘린 칸은 한 번만 센다.
    #[test]
    fn xlsx_counts_cut_header_once() {
        let long_name = "열".repeat(40_000);
        let columns: Arc<[ColumnInfo]> = Arc::from([
            ColumnInfo::new(long_name.as_str(), "int8", ColumnKind::Int),
            ColumnInfo::new("b", "text", ColumnKind::Text),
        ]);
        let mut three = ResultRows::new(Arc::clone(&columns));
        three
            .push_chunk(chunk(&[(1, "a"), (2, "b"), (3, "c")]))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out");
        let mut file = ExportFile::create(&path, new_part_path(&path), &ExportSpec::Xlsx).unwrap();
        file.set_sheet_rows(2);
        file.write_header(&columns, &[0, 1]).unwrap();
        file.write_rows(&three, &RowView::Received, &[], &[0, 1], &FixedOffset::UTC)
            .unwrap();
        let (_path, notes) = file.finish().unwrap();

        assert_eq!(notes.sheets, 3);
        assert_eq!(notes.cut, 1);
    }

    /// 쓰는 작업은 형식마다 끝 진행에 바꾼 것을 싣고, 그만두면 `.part`를 남기지 않는다.
    #[gpui_kit::test]
    fn writer_finishes_and_aborts_every_format(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let specs = [
            ExportSpec::CSV,
            ExportSpec::Json,
            ExportSpec::Sql {
                table: "t".to_owned(),
                dialect: SqlDialect::Sqlite,
            },
            ExportSpec::Xlsx,
        ];
        for spec in specs {
            let format = spec.format();
            let path = dir.path().join(format!("done.{}", format.extension()));
            let Writer { to, mut from, .. } = start(
                path.clone(),
                spec.clone(),
                columns(),
                vec![0, 1],
                all(),
                &cx.executor(),
            );
            to.send(ToWriter::Rows {
                rows: rows(&[(1, "x")]),
                view: RowView::Received,
            })
            .unwrap();
            to.send(ToWriter::Chunk(chunk(&[(2, "y")]))).unwrap();
            to.send(ToWriter::Finish).unwrap();
            let sheets = usize::from(format == ExportFormat::Xlsx);
            assert_eq!(
                drain(cx, &mut from),
                vec![
                    FromWriter::Wrote { rows: 1 },
                    FromWriter::Wrote { rows: 2 },
                    FromWriter::Done {
                        path: path.clone(),
                        rows: 2,
                        notes: WriteNotes {
                            sheets,
                            ..WriteNotes::default()
                        },
                    },
                ],
                "{format:?}"
            );
            assert!(path.exists());

            let aborted = dir.path().join(format!("aborted.{}", format.extension()));
            let Writer { to, mut from, .. } = start(
                aborted.clone(),
                spec,
                columns(),
                vec![0, 1],
                all(),
                &cx.executor(),
            );
            to.send(ToWriter::Chunk(chunk(&[(1, "x")]))).unwrap();
            to.send(ToWriter::Abort).unwrap();
            assert_eq!(drain(cx, &mut from), vec![FromWriter::Wrote { rows: 1 }]);
            assert!(!aborted.exists());
            assert!(!has_part(&aborted));
        }
    }
}
