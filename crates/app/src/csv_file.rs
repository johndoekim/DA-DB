//! 가져올 CSV 파일 읽기(#169). 파일의 앞부분을 읽어 미리 보고([`read_head`]), 다 읽으며 `INSERT` 묶음을 만든다([`start`]).
//!
//! 파일을 조각으로 읽고 묶음은 채널에 둘까지만 쌓는다. 서버가 느리면 읽기도 기다리므로 파일이 커도 메모리는 늘지 않는다.
//! 파일 I/O라 모두 UI 스레드 밖에서 돈다.

use std::fmt;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use dadb_core::{
    CsvError, CsvReader, CsvSeparator, ImportBatch, ImportPlan, ImportWriter, RowError, tr,
    tr_format,
};
use encoding_rs::{Decoder, DecoderResult, EUC_KR, Encoding, UTF_8, UTF_16BE, UTF_16LE};
use tokio::sync::mpsc::{Receiver, Sender, channel};

use crate::local_zone::pc_time_zone;
use crate::sql_file::{FileStamp, file_stamp};

/// 미리 보고 짐작할 때 읽는 앞부분.
const HEAD_BYTES: u64 = 256 * 1024;
/// 한 번에 읽는 조각.
const CHUNK_BYTES: usize = 64 * 1024;
/// 서버가 받기를 기다리는 묶음 수.
const WAITING_BATCHES: usize = 2;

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
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Cp949 => dadb_core::CsvEncoding::Cp949.label(),
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
        }
    }

    fn decoder(self) -> Decoder {
        let encoding: &'static Encoding = match self {
            Self::Utf8 => UTF_8,
            Self::Cp949 => EUC_KR,
            Self::Utf16Le => UTF_16LE,
            Self::Utf16Be => UTF_16BE,
        };
        encoding.new_decoder_with_bom_removal()
    }
}

/// 파일의 앞부분.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHead {
    pub path: PathBuf,
    bytes: Vec<u8>,
    /// 읽을 때의 수정 시각과 크기. 가져오기를 시작할 때 다르면 미리 본 것과 다른 파일이다.
    stamp: FileStamp,
}

impl FileHead {
    /// 파일의 크기(바이트).
    pub fn size(&self) -> u64 {
        self.stamp.len
    }

    /// 앞부분이 파일 전체인지.
    pub fn is_whole(&self) -> bool {
        self.bytes.len() as u64 >= self.stamp.len
    }

    /// 인코딩을 짐작한다. BOM이 있으면 그것을 따르고, UTF-8로 읽히면 UTF-8, 아니면 CP949다.
    pub fn guess_encoding(&self) -> FileEncoding {
        match Encoding::for_bom(&self.bytes) {
            Some((encoding, _)) if encoding == UTF_16LE => FileEncoding::Utf16Le,
            Some((encoding, _)) if encoding == UTF_16BE => FileEncoding::Utf16Be,
            Some(_) => FileEncoding::Utf8,
            None => match std::str::from_utf8(&self.bytes) {
                Ok(_) => FileEncoding::Utf8,
                // 글자 가운데서 끊겼을 뿐이면 UTF-8이다.
                Err(error) if error.error_len().is_none() && !self.is_whole() => FileEncoding::Utf8,
                Err(_) => FileEncoding::Cp949,
            },
        }
    }

    /// 앞부분의 글. 읽을 수 없는 글자는 `�`로 보인다.
    pub fn text(&self, encoding: FileEncoding) -> String {
        let mut decoder = encoding.decoder();
        let mut text = String::with_capacity(
            decoder
                .max_utf8_buffer_length(self.bytes.len())
                .unwrap_or(self.bytes.len()),
        );
        // 끊긴 글자를 `�`로 바꾸지 않게, 파일 전체일 때만 끝이라고 알린다.
        let _ = decoder.decode_to_string(&self.bytes, &mut text, self.is_whole());
        text
    }
}

/// `path`의 앞부분을 읽는다. 막힐 수 있어 백그라운드에서 부른다.
///
/// # Errors
///
/// 파일을 열거나 읽지 못하면 그 에러다.
pub fn read_head(path: &Path) -> io::Result<FileHead> {
    let mut bytes = Vec::new();
    File::open(path)?.take(HEAD_BYTES).read_to_end(&mut bytes)?;
    Ok(FileHead {
        path: path.to_owned(),
        bytes,
        stamp: file_stamp(path)?,
    })
}

/// 첫 줄이 머리글인지. 머리글이면 넣지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstLine {
    Header,
    Data,
}

/// 읽을 파일과 읽는 방법.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvSource {
    pub path: PathBuf,
    /// 미리 볼 때의 파일.
    pub stamp: FileStamp,
    pub encoding: FileEncoding,
    pub separator: CsvSeparator,
    pub first_line: FirstLine,
}

impl CsvSource {
    pub fn of(
        head: &FileHead,
        encoding: FileEncoding,
        separator: CsvSeparator,
        first_line: FirstLine,
    ) -> Self {
        Self {
            path: head.path.clone(),
            stamp: head.stamp,
            encoding,
            separator,
            first_line,
        }
    }
}

/// 파일을 끝까지 읽지 못한 까닭. 글은 화면에 그대로 보인다.
#[derive(Debug)]
pub enum FileError {
    Io(io::Error),
    /// 미리 본 뒤에 파일이 바뀌었다. 열을 잘못 이을 수 있다.
    Changed,
    /// 읽는 스레드가 끝을 알리지 않고 사라졌다.
    Stopped,
    /// 고른 인코딩으로 읽을 수 없는 바이트가 있다.
    Encoding {
        line: u64,
        encoding: FileEncoding,
    },
    Csv(CsvError),
    Row(RowError),
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<CsvError> for FileError {
    fn from(error: CsvError) -> Self {
        Self::Csv(error)
    }
}

impl From<RowError> for FileError {
    fn from(error: RowError) -> Self {
        Self::Row(error)
    }
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Changed => f.write_str(tr!(
                "미리 본 뒤에 파일이 바뀌었습니다. 파일을 다시 고르세요",
                "The file changed after the preview. Choose the file again"
            )),
            Self::Stopped => f.write_str(tr!(
                "파일 읽기가 도중에 멈췄습니다",
                "Reading the file stopped unexpectedly"
            )),
            Self::Encoding { encoding, .. } => f.write_str(&encoding_text(*encoding)),
            Self::Csv(error) => error.fmt(f),
            Self::Row(error) => error.fmt(f),
        }
    }
}

fn encoding_text(encoding: FileEncoding) -> String {
    let name = encoding.label();
    tr_format!(
        "{name} 인코딩으로 읽을 수 없는 글자가 있습니다",
        "It has characters that cannot be read as {name}"
    )
}

impl FileError {
    /// 읽지 못한 줄. 줄과 상관없는 까닭이면 `None`이다.
    pub fn line(&self) -> Option<u64> {
        match self {
            Self::Io(_) | Self::Changed | Self::Stopped => None,
            Self::Encoding { line, .. } => Some(*line),
            Self::Csv(error) => Some(error.line()),
            Self::Row(error) => Some(error.line),
        }
    }
}

/// 읽은 묶음과, 거기까지 읽은 파일의 바이트 수.
#[derive(Debug)]
pub struct ReadBatch {
    pub batch: ImportBatch,
    pub read: u64,
}

/// 읽는 쪽이 보내는 것. 끝이나 실패 뒤로는 없다.
#[derive(Debug)]
pub enum FileStep {
    Batch(ReadBatch),
    /// 파일을 끝까지 읽었다. 이것 없이 채널이 닫히면 읽는 스레드가 죽은 것이라, 받은 것만 넣고 끝내면 안 된다.
    End,
    Failed(FileError),
}

pub type BatchReceiver = Receiver<FileStep>;

/// `source`를 읽어 `plan`대로 묶음을 만드는 스레드를 띄운다. 받는 쪽을 버리면 읽기도 멈춘다.
///
/// # Errors
///
/// 스레드를 띄우지 못하면 그 에러다.
pub fn start(source: CsvSource, plan: ImportPlan) -> io::Result<BatchReceiver> {
    let (sender, batches) = channel(WAITING_BATCHES);
    std::thread::Builder::new()
        .name("dadb-csv".into())
        .spawn(move || {
            let last = match feed(&source, plan, &sender) {
                Ok(()) => FileStep::End,
                Err(error) => FileStep::Failed(error),
            };
            // 받는 쪽이 없으면 알릴 곳이 없다.
            let _ = sender.blocking_send(last);
        })?;
    Ok(batches)
}

/// 파일을 끝까지 읽어 묶음을 보낸다. 받는 쪽이 사라지면 그만 읽는다.
fn feed(source: &CsvSource, plan: ImportPlan, batches: &Sender<FileStep>) -> Result<(), FileError> {
    let mut file = File::open(&source.path)?;
    if !source.stamp.unchanged(file_stamp(&source.path)?) {
        return Err(FileError::Changed);
    }
    let zone = pc_time_zone();
    let mut decoder = source.encoding.decoder();
    let mut reader = CsvReader::new(source.separator);
    let mut writer = ImportWriter::new(plan);
    let mut skip_header = source.first_line == FirstLine::Header;
    let mut bytes = vec![0; CHUNK_BYTES];
    let mut text = String::new();
    let mut read = 0;
    loop {
        let count = file.read(&mut bytes)?;
        read += count as u64;
        let last = count == 0;
        text.clear();
        text.reserve(decoder.max_utf8_buffer_length(count).unwrap_or(CHUNK_BYTES));
        let (result, _) =
            decoder.decode_to_string_without_replacement(&bytes[..count], &mut text, last);
        let mut rest = text.as_str();
        while let Some(after) = reader.read(rest)? {
            rest = after;
            if std::mem::take(&mut skip_header) {
                continue;
            }
            if let Some(batch) = writer.push(reader.record(), &zone)?
                && batches
                    .blocking_send(FileStep::Batch(ReadBatch { batch, read }))
                    .is_err()
            {
                return Ok(());
            }
        }
        if matches!(result, DecoderResult::Malformed(..)) {
            return Err(FileError::Encoding {
                line: reader.line(),
                encoding: source.encoding,
            });
        }
        if last {
            break;
        }
    }
    let full = if reader.finish()? && !skip_header {
        writer.push(reader.record(), &zone)?
    } else {
        None
    };
    for batch in full.into_iter().chain(writer.finish()) {
        if batches
            .blocking_send(FileStep::Batch(ReadBatch { batch, read }))
            .is_err()
        {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::PathBuf;

    use dadb_core::{
        ColumnKind, CsvSeparator, EmptyFields, IdentityValues, ImportColumn, ImportPlan, SqlDialect,
    };

    use super::{CsvSource, FileEncoding, FileError, FileStep, FirstLine, read_head, start};

    fn write(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    fn plan() -> ImportPlan {
        ImportPlan {
            schema: "s".into(),
            relation: "t".into(),
            columns: vec![
                ImportColumn {
                    name: "id".into(),
                    kind: ColumnKind::Int,
                    field: 0,
                },
                ImportColumn {
                    name: "name".into(),
                    kind: ColumnKind::Text,
                    field: 1,
                },
            ],
            width: 2,
            empty: EmptyFields::default(),
            null_text: None,
            identity: IdentityValues::default(),
            dialect: SqlDialect::Postgres,
        }
    }

    /// 파일을 다 읽은 묶음의 행 수와 마지막 문장. 실패하면 그 줄과 글.
    fn read_all(path: &std::path::Path) -> Result<(Vec<usize>, String), (Option<u64>, String)> {
        let head = read_head(path).unwrap();
        let source = CsvSource::of(
            &head,
            head.guess_encoding(),
            CsvSeparator::Comma,
            FirstLine::Header,
        );
        read_source(source)
    }

    fn read_source(source: CsvSource) -> Result<(Vec<usize>, String), (Option<u64>, String)> {
        let mut batches = start(source, plan()).unwrap();
        let (mut counts, mut last) = (Vec::new(), String::new());
        loop {
            match batches.blocking_recv().expect("끝이나 실패를 알린다") {
                FileStep::Batch(read) => {
                    counts.push(read.batch.row_count());
                    read.batch.sql().clone_into(&mut last);
                }
                FileStep::End => return Ok((counts, last)),
                FileStep::Failed(error) => return Err((error.line(), error.to_string())),
            }
        }
    }

    #[test]
    fn every_encoding_is_guessed_and_read() {
        let text = "id,name\n1,한글\n";
        let utf16 = |bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
            std::iter::once(0xFEFF)
                .chain(text.encode_utf16())
                .flat_map(bytes)
                .collect()
        };
        for (bytes, encoding) in [
            (text.as_bytes().to_vec(), FileEncoding::Utf8),
            (
                [b"\xEF\xBB\xBF", text.as_bytes()].concat(),
                FileEncoding::Utf8,
            ),
            (
                encoding_rs::EUC_KR.encode(text).0.into_owned(),
                FileEncoding::Cp949,
            ),
            (utf16(u16::to_le_bytes), FileEncoding::Utf16Le),
            (utf16(u16::to_be_bytes), FileEncoding::Utf16Be),
        ] {
            let (_dir, path) = write("a.csv", &bytes);
            let head = read_head(&path).unwrap();
            assert_eq!(head.guess_encoding(), encoding);
            assert_eq!(head.text(encoding), text, "{encoding:?}");
            assert_eq!(
                read_all(&path).unwrap(),
                (
                    vec![1],
                    "INSERT INTO s.t (id, name) VALUES (1,'한글')".to_owned()
                ),
                "{encoding:?}"
            );
        }
    }

    /// 앞부분보다 큰 파일도 한글이 조각의 경계에서 깨지지 않고 모두 읽힌다.
    #[test]
    fn large_file_is_read_in_batches() {
        let rows: Vec<String> = (1..=30_000).map(|n| format!("{n},가나다라{n}\n")).collect();
        let rows = rows.concat();
        let (_dir, path) = write("big.csv", format!("id,name\n{rows}").as_bytes());
        let head = read_head(&path).unwrap();
        assert!(!head.is_whole());
        assert_eq!(head.guess_encoding(), FileEncoding::Utf8);
        assert!(!head.text(FileEncoding::Utf8).contains('\u{fffd}'));

        let (counts, last) = read_all(&path).unwrap();
        assert_eq!(counts, [1_000; 30]);
        assert!(last.ends_with("(30000,'가나다라30000')"), "{last}");
    }

    /// 프로세스의 최대 메모리는 밖에서 잰다. 파일보다 훨씬 작아야 한다.
    #[test]
    #[ignore = "시간을 잰다. --release로 돌린다"]
    fn reading_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("million.csv");
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        writeln!(file, "id,name").unwrap();
        for id in 1..=1_000_000 {
            writeln!(file, "{id},{}{id}", "가나다라마바사아자차 ".repeat(8)).unwrap();
        }
        drop(file);
        let bytes = std::fs::metadata(&path).unwrap().len();
        let started = std::time::Instant::now();
        let (counts, _) = read_all(&path).unwrap();
        println!(
            "{}행, {} MB: {:?}",
            counts.iter().sum::<usize>(),
            bytes / 1_048_576,
            started.elapsed()
        );
    }

    #[test]
    fn failures_name_the_line() {
        let (_dir, path) = write("bad.csv", b"id,name\n1,a\nx,b\n");
        assert_eq!(read_all(&path).unwrap_err().0, Some(3));

        // CP949로 읽을 수 없는 바이트.
        let (_dir, path) = write("bad.csv", b"id,name\n1,a\n2,\xFF\xFF\n");
        assert_eq!(read_all(&path).unwrap_err().0, Some(3));

        let (_dir, path) = write("open.csv", b"id,name\n1,\"a\n2,b\n");
        assert_eq!(read_all(&path).unwrap_err().0, Some(2));
    }

    #[test]
    fn changed_file_is_not_read() {
        let (_dir, path) = write("a.csv", b"id,name\n1,a\n");
        let head = read_head(&path).unwrap();
        std::fs::write(&path, b"id,name\n1,a\n2,b\n").unwrap();
        let source = CsvSource::of(
            &head,
            FileEncoding::Utf8,
            CsvSeparator::Comma,
            FirstLine::Header,
        );
        let mut batches = start(source, plan()).unwrap();
        assert!(matches!(
            batches.blocking_recv(),
            Some(FileStep::Failed(FileError::Changed))
        ));
    }

    #[test]
    fn only_the_header_gives_no_rows() {
        for text in ["", "id,name", "id,name\n"] {
            let (_dir, path) = write("a.csv", text.as_bytes());
            assert_eq!(
                read_all(&path).unwrap(),
                (vec![], String::new()),
                "{text:?}"
            );
        }
    }
}
