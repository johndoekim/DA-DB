use std::fs;

use chrono::NaiveDate;
use dadb_core::{BackupFormat, BackupScope};

use super::{file_name, read_file};
use crate::backup::fake_tool::ARCHIVE_HEAD;
use crate::fake_driver::FakeDriver;

#[test]
fn default_name_tells_what_was_saved() {
    let at = NaiveDate::from_ymd_opt(2026, 12, 27)
        .unwrap()
        .and_hms_opt(9, 5, 1)
        .unwrap();
    let name = |scope, format| file_name(&scope, "가게", at, format);
    assert_eq!(
        name(BackupScope::Database, BackupFormat::Archive),
        "가게_20261227_090501.dump"
    );
    assert_eq!(
        name(BackupScope::Schema("shop".into()), BackupFormat::Sql),
        "shop_20261227_090501.sql"
    );
    let odd = BackupScope::Relation {
        schema: "a/b".into(),
        name: "c:\"d\"\n".into(),
    };
    assert_eq!(
        name(odd, BackupFormat::Sql),
        "a_b.c__d___20261227_090501.sql",
        "파일 이름에 쓸 수 없는 글자"
    );
}

/// 앞부분으로 형식을 알아보고, 복원할 수 없는 파일은 고를 때 거절한다.
#[test]
fn only_backup_files_are_accepted() {
    let folder = tempfile::tempdir().unwrap();
    let driver = FakeDriver::with_tools();
    let read = |name: &str, bytes: &[u8]| {
        let path = folder.path().join(name);
        fs::write(&path, bytes).unwrap();
        read_file(path, &driver).map(|file| (file.format, file.size))
    };
    assert_eq!(read("a", ARCHIVE_HEAD), Ok((BackupFormat::Archive, 12)));
    let long = "-- 백업\n".repeat(200);
    assert_eq!(
        read("b", long.as_bytes()),
        Ok((BackupFormat::Sql, long.len() as u64))
    );
    for (name, bytes) in [("c", b"\x1f\x8b\x08".as_slice()), ("d", b"")] {
        let refused = read(name, bytes).unwrap_err();
        assert!(refused.contains("복원할 수 없는 파일"), "{refused}");
    }
    let missing = read_file(folder.path().join("없음"), &driver).unwrap_err();
    assert!(missing.contains("읽지 못했습니다"), "{missing}");
}
