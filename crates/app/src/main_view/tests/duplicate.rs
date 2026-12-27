//! 연결 복제(#85): 메뉴의 `복제`, 비밀값 옮기기, 고르기, 알림.

use dadb_config::{
    ConnectionFolder, ConnectionId, ConnectionList, ConnectionProfile, ConnectionTag, FolderId,
    NetworkProfile, PasswordStorage, ProfileTarget, SecretKind, SshAuthProfile, SshProfile,
    SshServerProfile,
};
use dadb_core::{AccessMode, CommitMode, LoginMethod, Password, TlsMode};
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::{Fixture, Probes, exists, open_with, profiles, settle, shown, wait_ready, wait_saved};
use crate::main_view::MainView;

/// 연결 메뉴(연결, 편집, 복제, …)에서 `복제`의 자리.
pub(super) const MENU_DUPLICATE: usize = 2;

/// 운영 표시, 읽기 전용, 손으로 커밋, 키체인에 둔 비밀번호와 SSH 비밀번호.
fn production(id: u64) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId(id),
        name: "운영 PG".into(),
        driver: "fake".into(),
        target: ProfileTarget::Network(NetworkProfile {
            host: "db.internal".into(),
            port: 5433,
            login: LoginMethod::Password,
            user: "ops".into(),
            database: "sales".into(),
            password: PasswordStorage::Keychain,
            tls: TlsMode::Require,
            client_cert: None,
            ssh: Some(Box::new(SshProfile::direct(SshServerProfile {
                host: "bastion".into(),
                port: 2222,
                user: "jump".into(),
                auth: SshAuthProfile::Password,
                secret: PasswordStorage::Keychain,
            }))),
            proxy: None,
        }),
        access: AccessMode::ReadOnly,
        tag: ConnectionTag::Production,
        commit: CommitMode::Manual,
    }
}

/// 비밀번호를 연결할 때 묻는 연결.
fn asking(id: u64) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId(id),
        name: "로컬".into(),
        driver: "fake".into(),
        target: ProfileTarget::Network(NetworkProfile {
            host: "localhost".into(),
            port: 5432,
            login: LoginMethod::Password,
            user: "postgres".into(),
            database: "postgres".into(),
            password: PasswordStorage::Ask,
            tls: TlsMode::Prefer,
            client_cert: None,
            ssh: None,
            proxy: None,
        }),
        access: AccessMode::ReadWrite,
        tag: ConnectionTag::Untagged,
        commit: CommitMode::Auto,
    }
}

/// 운영(10) ⊃ `운영 PG`(1), 맨 위 `로컬`(2). `운영 PG`의 비밀값은 키체인에 있다.
fn open_seeded(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MainView>, Fixture) {
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let fx = Fixture::new();
    let list = ConnectionList::from_parts(
        vec![(production(1), Some(FolderId(10))), (asking(2), None)],
        vec![ConnectionFolder {
            id: FolderId(10),
            name: "운영".into(),
            parent: None,
        }],
    )
    .unwrap();
    dadb_config::save_connections(fx.dir.path(), &list).unwrap();
    let source = ConnectionId(1);
    let set = |kind, value| {
        fx.keychain
            .set_secret(source, kind, &Password::new(value))
            .unwrap();
    };
    set(SecretKind::Password, "db-pw 1");
    set(SecretKind::SshPassword, "ssh-pw 1");
    let (handle, view, _) = open_with(cx, &fx, Probes::default());
    wait_ready(cx, &view);
    (handle, view, fx)
}

/// `index`번째 연결 행의 메뉴에서 `복제`를 누르고, 복제본이 목록과 파일에 들 때까지 기다린다.
fn duplicate(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    view: &Entity<MainView>,
    index: usize,
) -> ConnectionProfile {
    let before = profiles(cx, view).len();
    super::menu_item(cx, handle, ("conn-item", index), MENU_DUPLICATE);
    settle(cx, |cx| profiles(cx, view).len() == before + 1);
    wait_saved(cx, view);
    profiles(cx, view).pop().unwrap()
}

fn secret(fx: &Fixture, id: ConnectionId, kind: SecretKind) -> Option<String> {
    fx.keychain
        .get_secret(id, kind)
        .unwrap()
        .map(|secret| secret.expose().to_owned())
}

fn outline(cx: &mut TestAppContext, view: &Entity<MainView>) -> Vec<String> {
    cx.update(|cx| view.read(cx).panel.read(cx).outline(cx))
}

/// 복제본은 `이름 (2)`로 같은 폴더의 끝에 들고, 운영 표시·읽기 전용·대상·SSH를 그대로 갖는다. 키체인의 비밀번호와 SSH
/// 비밀번호를 새 id로 옮기고 복제본을 고른다. 파일에도 남는다.
#[gpui_kit::test]
fn duplicate_copies_profile_and_secrets(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);

    let copy = duplicate(cx, handle, &view, 0);

    assert_ne!(copy.id, ConnectionId(1));
    assert_eq!(
        copy,
        ConnectionProfile {
            id: copy.id,
            name: "운영 PG (2)".into(),
            ..production(1)
        }
    );
    assert_eq!(
        secret(&fx, copy.id, SecretKind::Password).as_deref(),
        Some("db-pw 1")
    );
    assert_eq!(
        secret(&fx, copy.id, SecretKind::SshPassword).as_deref(),
        Some("ssh-pw 1")
    );
    assert_eq!(secret(&fx, copy.id, SecretKind::SshPassphrase), None);
    // 원본의 비밀값은 그대로다.
    assert_eq!(
        secret(&fx, ConnectionId(1), SecretKind::Password).as_deref(),
        Some("db-pw 1")
    );
    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.folder_of(copy.id), Some(FolderId(10)));
    assert_eq!(saved.connections().last(), Some(&copy));
    assert_eq!(
        outline(cx, &view),
        ["▾ 운영", "  운영 PG", "  *운영 PG (2)", "로컬"]
    );
    assert!(!exists(cx, handle, "duplicate-missed"));

    // 복제본을 다시 복제하면 같은 줄기에서 번호를 잇는다.
    let again = duplicate(cx, handle, &view, 2);
    assert_eq!(again.name, "운영 PG (3)");
}

/// 비밀번호를 묻는 연결은 키체인을 읽지 않는다(읽으면 실패해 알림이 뜬다). 맨 위 연결의 복제본은 맨 위에 든다.
#[gpui_kit::test]
fn duplicate_without_saved_secrets(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    for kind in SecretKind::ALL {
        fx.keychain.fail_always(ConnectionId(2), kind);
    }

    let copy = duplicate(cx, handle, &view, 1);

    assert_eq!(
        copy,
        ConnectionProfile {
            id: copy.id,
            name: "로컬 (2)".into(),
            ..asking(2)
        }
    );
    for kind in SecretKind::ALL {
        assert_eq!(secret(&fx, copy.id, kind), None, "{kind:?}");
    }
    let saved = dadb_config::parse_connections(&fx.file()).unwrap();
    assert_eq!(saved.folder_of(copy.id), None);
    assert_eq!(
        outline(cx, &view),
        ["▾ 운영", "  운영 PG", "로컬", "*로컬 (2)"]
    );
    assert!(!exists(cx, handle, "duplicate-missed"));
}

/// 키체인에서 읽지 못한 비밀값은 빼고 복제하고, 알림에는 그 종류만 쓴다(값은 쓰지 않는다).
#[gpui_kit::test]
fn duplicate_reports_unread_secret(cx: &mut TestAppContext) {
    let (handle, view, fx) = open_seeded(cx);
    fx.keychain
        .fail_always(ConnectionId(1), SecretKind::SshPassword);

    let copy = duplicate(cx, handle, &view, 0);
    settle(cx, |cx| exists(cx, handle, "duplicate-missed"));

    assert_eq!(copy.name, "운영 PG (2)");
    assert_eq!(
        secret(&fx, copy.id, SecretKind::Password).as_deref(),
        Some("db-pw 1")
    );
    assert_eq!(secret(&fx, copy.id, SecretKind::SshPassword), None);
    let text = shown(cx, handle, "duplicate-missed").unwrap_or_default();
    assert_eq!(
        text,
        "SSH 비밀번호를 키체인에서 읽지 못해 복제본에 넣지 못했습니다. 편집에서 다시 입력하세요"
    );
    assert!(!text.contains("pw 1"), "{text}");
}
