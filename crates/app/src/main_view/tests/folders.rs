//! 연결 폴더(#73): 폴더가 있는 연결 파일 읽기와 저장.

use dadb_config::{
    ConnectionFolder, ConnectionId, ConnectionList, ConnectionProfile, ConnectionTag, FolderId,
    NetworkProfile, PasswordStorage, ProfileTarget, SecretChange, SecretChanges,
};
use dadb_core::{AccessMode, CommitMode, TlsMode};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::{Fixture, Probes, open_with, profiles, wait_ready, wait_saved};
use crate::main_view::MainView;

fn profile(id: u64, name: &str) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId(id),
        name: name.into(),
        driver: "fake".into(),
        target: ProfileTarget::Network(NetworkProfile {
            host: "localhost".into(),
            port: 5432,
            user: "postgres".into(),
            database: "postgres".into(),
            password: PasswordStorage::Ask,
            tls: TlsMode::Prefer,
            ssh: None,
        }),
        access: AccessMode::ReadWrite,
        tag: ConnectionTag::Untagged,
        commit: CommitMode::Auto,
    }
}

fn folder(id: u64, name: &str, parent: Option<u64>) -> ConnectionFolder {
    ConnectionFolder {
        id: FolderId(id),
        name: name.into(),
        parent: parent.map(FolderId),
    }
}

/// 운영(10) ⊃ 서울(11) ⊃ `서울 PG`(2), 운영 ⊃ `운영 PG`(1), 개발(12), 맨 위 `로컬`(3).
fn seeded() -> ConnectionList {
    ConnectionList::from_parts(
        vec![
            (profile(1, "운영 PG"), Some(FolderId(10))),
            (profile(2, "서울 PG"), Some(FolderId(11))),
            (profile(3, "로컬"), None),
        ],
        vec![
            folder(10, "운영", None),
            folder(11, "서울", Some(10)),
            folder(12, "개발", None),
        ],
    )
    .unwrap()
}

/// [`seeded`] 파일을 둔 설정 폴더로 창을 열고 목록을 읽을 때까지 기다린다.
fn open_seeded(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    dadb_config::save_connections(fx.dir.path(), &seeded()).unwrap();
    let (handle, view, _) = open_with(cx, &fx, Probes::default());
    wait_ready(cx, &view);
    (handle, view, fx)
}

fn list(cx: &mut TestAppContext, view: &Entity<MainView>) -> ConnectionList {
    cx.update(|cx| view.read(cx).store.read(cx).list().clone())
}

/// 연결을 고쳐 저장해도 폴더와 배치가 파일에 남는다(편집은 폴더를 바꾸지 않는다).
#[gpui_kit::test]
fn saving_keeps_folders(cx: &mut TestAppContext) {
    let (_, view, fx) = open_seeded(cx);
    assert_eq!(list(cx, &view), seeded());
    let store = cx.update(|cx| view.read(cx).store.clone());
    let mut edited = profiles(cx, &view)[1].clone();
    edited.name = "서울 PG 2".into();

    store.update(cx, |store, cx| {
        store.upsert(edited, SecretChanges::password(SecretChange::Keep), cx);
    });
    wait_saved(cx, &view);

    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.folders(), seeded().folders());
    assert_eq!(saved.folder_of(ConnectionId(2)), Some(FolderId(11)));
    assert_eq!(saved.connections()[1].name, "서울 PG 2");
    assert_eq!(list(cx, &view), saved);
}
