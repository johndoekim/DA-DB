//! 새 DB 파일 만들기: 빈 DB, 이미 있는 파일 거절, 만들지 못하는 경로.

#[allow(dead_code, reason = "테스트 파일마다 쓰는 도우미가 다르다")]
mod common;

use dadb_core::{AccessMode, CreateFileError, Driver, Value};
use dadb_driver_sqlite::SqliteDriver;

use common::{connect, file_config, single};

#[tokio::test]
async fn create_file_makes_empty_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("새 DB.sqlite");

    SqliteDriver.create_file(&path).await.unwrap();

    let bytes = std::fs::read(&path).unwrap();
    assert!(
        bytes.starts_with(b"SQLite format 3\0"),
        "{:?}",
        &bytes[..bytes.len().min(16)]
    );
    let mut conn = connect(&file_config(&path, AccessMode::ReadWrite)).await;
    assert_eq!(
        single(conn.as_mut(), "SELECT count(*) FROM sqlite_master").await,
        Value::Int(0)
    );
}

#[tokio::test]
async fn create_file_refuses_existing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("있는 파일.db");
    std::fs::write(&path, "지우면 안 되는 내용").unwrap();

    let err = SqliteDriver.create_file(&path).await.unwrap_err();

    assert!(matches!(err, CreateFileError::Exists), "{err:?}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "지우면 안 되는 내용"
    );
}

#[tokio::test]
async fn create_file_missing_folder_fails() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("없는 폴더");
    let path = folder.join("새 DB.sqlite");

    let err = SqliteDriver.create_file(&path).await.unwrap_err();

    assert!(matches!(err, CreateFileError::Io(_)), "{err:?}");
    assert!(!folder.exists());
}
