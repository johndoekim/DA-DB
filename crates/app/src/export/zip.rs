//! 크기를 미리 모르는 항목을 차례로 압축해 쓰는 ZIP(#83 XLSX).
//!
//! 항목마다 로컬 머리를 크기·CRC 없이 쓰고(일반 플래그 3번 비트), 압축한 데이터 뒤에 데이터 서술자로 CRC와 크기를
//! 쓴다. 끝에 중앙 디렉터리를 쓴다. 메모리는 압축기 상태와 출력 버퍼뿐이다. `ZIP64`는 쓰지 않으므로 항목 크기나 파일
//! 위치가 4 GiB(2³² 바이트)를 넘으면 에러다.

use std::io::{self, Write};

use dadb_core::tr;
use flate2::{Compress, Compression, Crc, FlushCompress, Status};

/// 압축한 데이터를 내보내는 버퍼 크기.
const OUT_CHUNK: usize = 64 * 1024;
/// 일반 플래그: 3번 비트(데이터 서술자에 CRC와 크기).
const FLAGS: u16 = 0x0008;
/// 압축 방법: deflate.
const DEFLATE: u16 = 8;
/// 풀 때 필요한 버전 2.0.
const VERSION: u16 = 20;

/// 다 쓴 항목.
struct Entry {
    name: String,
    offset: u32,
    crc: u32,
    compressed: u32,
    size: u32,
}

/// 쓰는 중인 항목.
struct Current {
    name: String,
    offset: u32,
    crc: Crc,
}

/// ZIP 파일 쓰기.
pub(super) struct ZipWriter<W: Write> {
    out: W,
    /// 지금까지 쓴 바이트 수(다음 항목의 위치).
    offset: u64,
    /// 파일 시각(DOS 형식 시각, 날짜).
    stamp: (u16, u16),
    compress: Compress,
    buffer: Vec<u8>,
    entries: Vec<Entry>,
    current: Option<Current>,
}

impl<W: Write> ZipWriter<W> {
    /// `out`에 쓸 ZIP. 항목 시각은 `at`(PC 시각)이다.
    pub(super) fn new(out: W, at: chrono::NaiveDateTime) -> Self {
        Self {
            out,
            offset: 0,
            stamp: dos_stamp(at),
            // 빠른 압축이다. 표 XML은 낮은 단계에서도 충분히 줄고, 내보내는 시간이 압축에 묶이지 않는다.
            compress: Compress::new(Compression::fast(), false),
            buffer: Vec::with_capacity(OUT_CHUNK),
            entries: Vec::new(),
            current: None,
        }
    }

    /// 항목 `name`을 시작한다. 쓰던 항목이 있으면 끝낸다.
    pub(super) fn start_entry(&mut self, name: &str) -> io::Result<()> {
        self.finish_entry()?;
        let offset = u32_or_too_big(self.offset)?;
        let name_len = u16::try_from(name.len()).map_err(|_| too_big())?;
        let mut header = Vec::with_capacity(30 + name.len());
        put32(&mut header, 0x0403_4b50);
        put16(&mut header, VERSION);
        put16(&mut header, FLAGS);
        put16(&mut header, DEFLATE);
        put16(&mut header, self.stamp.0);
        put16(&mut header, self.stamp.1);
        // CRC, 압축한 크기, 원래 크기는 데이터 서술자에 쓴다.
        put32(&mut header, 0);
        put32(&mut header, 0);
        put32(&mut header, 0);
        put16(&mut header, name_len);
        put16(&mut header, 0);
        header.extend_from_slice(name.as_bytes());
        self.emit(&header)?;
        self.current = Some(Current {
            name: name.to_owned(),
            offset,
            crc: Crc::new(),
        });
        Ok(())
    }

    /// 쓰는 중인 항목의 원래 크기(압축 전 바이트 수).
    pub(super) fn entry_size(&self) -> u64 {
        self.compress.total_in()
    }

    /// 쓰는 중인 항목에 `data`를 더한다.
    pub(super) fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        let Some(current) = self.current.as_mut() else {
            return Err(io::Error::other(tr!(
                "ZIP 항목을 시작하지 않고 썼습니다",
                "Data was written before a ZIP entry was started"
            )));
        };
        current.crc.update(data);
        let mut rest = data;
        while !rest.is_empty() {
            let before = self.compress.total_in();
            self.buffer.clear();
            self.compress
                .compress_vec(rest, &mut self.buffer, FlushCompress::None)
                .map_err(io::Error::other)?;
            let read = usize::try_from(self.compress.total_in() - before).map_err(|_| too_big())?;
            rest = &rest[read..];
            let out = std::mem::take(&mut self.buffer);
            let emitted = self.emit(&out);
            self.buffer = out;
            emitted?;
        }
        Ok(())
    }

    /// 쓰는 중인 항목을 끝낸다(압축을 마치고 데이터 서술자를 쓴다). 없으면 아무것도 하지 않는다.
    pub(super) fn finish_entry(&mut self) -> io::Result<()> {
        let Some(current) = self.current.take() else {
            return Ok(());
        };
        loop {
            self.buffer.clear();
            let status = self
                .compress
                .compress_vec(&[], &mut self.buffer, FlushCompress::Finish)
                .map_err(io::Error::other)?;
            let out = std::mem::take(&mut self.buffer);
            let emitted = self.emit(&out);
            self.buffer = out;
            emitted?;
            if status == Status::StreamEnd {
                break;
            }
        }
        let size = u32_or_too_big(self.compress.total_in())?;
        let compressed = u32_or_too_big(self.compress.total_out())?;
        self.compress.reset();
        let crc = current.crc.sum();
        let mut descriptor = Vec::with_capacity(16);
        put32(&mut descriptor, 0x0807_4b50);
        put32(&mut descriptor, crc);
        put32(&mut descriptor, compressed);
        put32(&mut descriptor, size);
        self.emit(&descriptor)?;
        self.entries.push(Entry {
            name: current.name,
            offset: current.offset,
            crc,
            compressed,
            size,
        });
        Ok(())
    }

    /// 쓰던 항목을 끝내고 중앙 디렉터리를 써서 파일을 닫는다. 쓴 곳을 돌려준다.
    pub(super) fn finish(mut self) -> io::Result<W> {
        self.finish_entry()?;
        let start = u32_or_too_big(self.offset)?;
        let count = u16::try_from(self.entries.len()).map_err(|_| too_big())?;
        let mut directory = Vec::new();
        for entry in &self.entries {
            put32(&mut directory, 0x0201_4b50);
            put16(&mut directory, VERSION);
            put16(&mut directory, VERSION);
            put16(&mut directory, FLAGS);
            put16(&mut directory, DEFLATE);
            put16(&mut directory, self.stamp.0);
            put16(&mut directory, self.stamp.1);
            put32(&mut directory, entry.crc);
            put32(&mut directory, entry.compressed);
            put32(&mut directory, entry.size);
            put16(
                &mut directory,
                u16::try_from(entry.name.len()).map_err(|_| too_big())?,
            );
            // 추가 필드, 주석, 시작 디스크, 내부·외부 속성.
            put16(&mut directory, 0);
            put16(&mut directory, 0);
            put16(&mut directory, 0);
            put16(&mut directory, 0);
            put32(&mut directory, 0);
            put32(&mut directory, entry.offset);
            directory.extend_from_slice(entry.name.as_bytes());
        }
        let size = u32::try_from(directory.len()).map_err(|_| too_big())?;
        put32(&mut directory, 0x0605_4b50);
        put16(&mut directory, 0);
        put16(&mut directory, 0);
        put16(&mut directory, count);
        put16(&mut directory, count);
        put32(&mut directory, size);
        put32(&mut directory, start);
        put16(&mut directory, 0);
        self.emit(&directory)?;
        // 중앙 디렉터리를 쓴 뒤 파일 위치가 4 GiB를 넘으면 읽는 쪽이 디렉터리 끝을 찾지 못한다.
        u32_or_too_big(self.offset)?;
        self.out.flush()?;
        Ok(self.out)
    }

    /// 쓰던 것을 버리고 쓴 곳을 돌려준다.
    pub(super) fn into_inner(self) -> W {
        self.out
    }

    fn emit(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.offset += bytes.len() as u64;
        Ok(())
    }
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn u32_or_too_big(value: u64) -> io::Result<u32> {
    u32::try_from(value).map_err(|_| too_big())
}

fn too_big() -> io::Error {
    io::Error::other(tr!(
        "XLSX 파일이 4 GiB를 넘습니다(ZIP64를 쓰지 않습니다)",
        "The XLSX file exceeds 4 GiB (ZIP64 is not used)"
    ))
}

/// DOS 형식 시각과 날짜. 1980년 앞이면 1980-01-01 00:00이다.
fn dos_stamp(at: chrono::NaiveDateTime) -> (u16, u16) {
    use chrono::{Datelike as _, Timelike as _};
    let Ok(year) = u16::try_from(at.year() - 1980) else {
        return (0, (1 << 5) | 1);
    };
    let field = |value: u32| u16::try_from(value).unwrap_or(0);
    let time = (field(at.hour()) << 11) | (field(at.minute()) << 5) | (field(at.second()) / 2);
    let date = (year.min(127) << 9) | (field(at.month()) << 5) | field(at.day());
    (time, date)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read as _};

    use super::{ZipWriter, dos_stamp};

    fn at() -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 13)
            .unwrap()
            .and_hms_opt(9, 30, 58)
            .unwrap()
    }

    /// 다른 구현(`zip` 크레이트)으로 읽어 이름과 내용을 본다.
    #[test]
    fn entries_read_back_with_zip_crate() {
        let big: Vec<u8> = (0..1_048_576_u32)
            .map(|n| u8::try_from(n % 251).unwrap())
            .collect();
        let mut zip = ZipWriter::new(Vec::new(), at());
        zip.start_entry("a.txt").unwrap();
        zip.write_all("가나다".as_bytes()).unwrap();
        zip.start_entry("empty").unwrap();
        zip.start_entry("dir/big.bin").unwrap();
        for part in big.chunks(10_000) {
            zip.write_all(part).unwrap();
        }
        assert_eq!(zip.entry_size(), 1_048_576);
        let bytes = zip.finish().unwrap();

        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        assert_eq!(names, ["a.txt", "empty", "dir/big.bin"]);
        let mut read = |name: &str| {
            let mut out = Vec::new();
            archive
                .by_name(name)
                .unwrap()
                .read_to_end(&mut out)
                .unwrap();
            out
        };
        assert_eq!(read("a.txt"), "가나다".as_bytes());
        assert_eq!(read("empty"), b"");
        assert_eq!(read("dir/big.bin"), big);
    }

    /// 앞에서부터 차례로 읽는 쪽(중앙 디렉터리를 보지 않음)이 보는 것: 로컬 머리는 크기·CRC 없이 플래그 3번 비트를
    /// 켜고, 압축한 데이터 바로 뒤의 데이터 서술자가 중앙 디렉터리와 같은 CRC·크기를 들며, 그 뒤에 다음 로컬 머리가
    /// 온다(#83 최종 검토).
    #[test]
    fn local_headers_and_descriptors_walk_in_order() {
        let u16_at = |bytes: &[u8], at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let u32_at = |bytes: &[u8], at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let mut zip = ZipWriter::new(Vec::new(), at());
        zip.start_entry("a.txt").unwrap();
        zip.write_all("가나다".repeat(1_000).as_bytes()).unwrap();
        zip.start_entry("empty").unwrap();
        zip.start_entry("b.xml").unwrap();
        zip.write_all(b"<x/>").unwrap();
        let bytes = zip.finish().unwrap();

        let mut archive = zip::ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        let mut at = 0;
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).unwrap();
            assert_eq!(u64::try_from(at).unwrap(), entry.header_start());
            assert_eq!(u32_at(&bytes, at), 0x0403_4b50, "로컬 머리");
            assert_eq!(
                u16_at(&bytes, at + 6) & 0x0008,
                0x0008,
                "데이터 서술자 플래그"
            );
            assert_eq!(u16_at(&bytes, at + 8), 8, "deflate");
            assert_eq!(
                [
                    u32_at(&bytes, at + 14),
                    u32_at(&bytes, at + 18),
                    u32_at(&bytes, at + 22)
                ],
                [0, 0, 0],
                "CRC와 크기는 서술자에 쓴다"
            );
            let name_len = usize::from(u16_at(&bytes, at + 26));
            let extra_len = usize::from(u16_at(&bytes, at + 28));
            assert_eq!(&bytes[at + 30..at + 30 + name_len], entry.name_raw());
            let data = at + 30 + name_len + extra_len;
            let descriptor = data + usize::try_from(entry.compressed_size()).unwrap();
            assert_eq!(u32_at(&bytes, descriptor), 0x0807_4b50, "데이터 서술자");
            assert_eq!(u32_at(&bytes, descriptor + 4), entry.crc32());
            assert_eq!(
                u64::from(u32_at(&bytes, descriptor + 8)),
                entry.compressed_size()
            );
            assert_eq!(u64::from(u32_at(&bytes, descriptor + 12)), entry.size());
            at = descriptor + 16;
        }
        assert_eq!(
            u32_at(&bytes, at),
            0x0201_4b50,
            "서술자 뒤는 중앙 디렉터리다"
        );
    }

    #[test]
    fn dos_stamp_packs_local_time() {
        let (time, date) = dos_stamp(at());
        // 시(5비트)·분(6비트)·초/2(5비트), 1980년부터 해(7비트)·월(4비트)·일(5비트).
        assert_eq!((time >> 11, (time >> 5) & 0x3f, time & 0x1f), (9, 30, 29));
        assert_eq!((date >> 9, (date >> 5) & 0xf, date & 0x1f), (46, 12, 13));
        let old = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        assert_eq!(dos_stamp(old), (0, 33));
    }
}
