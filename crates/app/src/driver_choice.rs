//! 이 빌드에 있는 드라이버 목록과, 저장된 연결이 어느 드라이버로 열리는지.
//!
//! 대화상자는 목록으로 DB 칸과 입력란 모양을 정하고, 패널과 연결 흐름은 [`match_driver`]로 연결할 수
//! 있는지 본다. 드라이버 이름으로 분기하지 않는다.

use dadb_config::ConnectionProfile;
use dadb_core::{AccessMode, BackupTools, BackupUnit, Driver, SqlDialect, TargetForm, tr_format};

/// 대화상자와 패널에 넘기는 드라이버 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverChoice {
    pub id: &'static str,
    pub name: &'static str,
    pub form: TargetForm,
    pub dialect: SqlDialect,
    /// 도구로 백업하고 복원하는 가장 큰 것(#171). 그런 도구가 없으면 `None`이고 메뉴도 없다.
    pub backup: Option<BackupUnit>,
}

impl DriverChoice {
    pub fn of(driver: &dyn Driver) -> Self {
        Self {
            id: driver.id(),
            name: driver.name(),
            form: driver.target_form(),
            dialect: driver.dialect(),
            backup: driver.backup_tools().map(BackupTools::unit),
        }
    }
}

/// 저장된 연결과 드라이버를 맞춘 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverMatch<'a> {
    /// 연결할 수 있다.
    Usable(&'a DriverChoice),
    /// 이 빌드에 없는 드라이버다.
    Missing,
    /// 드라이버는 있지만 연결 설정의 모양이 다르다(손으로 고친 연결 목록).
    Mismatch,
}

impl DriverMatch<'_> {
    pub fn usable(self) -> bool {
        matches!(self, Self::Usable(_))
    }
}

/// `profile`을 열 드라이버를 찾는다.
pub fn match_driver<'a>(
    drivers: &'a [DriverChoice],
    profile: &ConnectionProfile,
) -> DriverMatch<'a> {
    match drivers.iter().find(|choice| choice.id == profile.driver) {
        None => DriverMatch::Missing,
        Some(choice) if choice.form.kind() != profile.target.kind() => DriverMatch::Mismatch,
        Some(choice) => DriverMatch::Usable(choice),
    }
}

/// 연결 목록 행의 둘째 줄. 긴 줄은 패널 폭에서 끝이 잘리므로 읽기 전용과 SSH 터널 표시는 줄 앞에 둔다.
pub fn row_target_text(matched: DriverMatch<'_>, profile: &ConnectionProfile) -> String {
    let target = match matched {
        DriverMatch::Usable(choice) => format!("{} · {}", choice.name, profile.target()),
        DriverMatch::Missing => tr_format!(
            "이 빌드에 없는 드라이버: {}",
            "Driver not in this build: {}",
            profile.driver
        ),
        DriverMatch::Mismatch => {
            tr_format!(
                "연결 설정이 드라이버와 맞지 않습니다: {}",
                "The connection settings do not match the driver: {}",
                profile.driver
            )
        }
    };
    let target = match profile.ssh() {
        Some(_) => format!("SSH · {target}"),
        None => target,
    };
    match profile.access {
        AccessMode::ReadOnly => tr_format!("읽기 전용 · {target}", "Read-only · {target}"),
        AccessMode::ReadWrite => target,
    }
}

#[cfg(test)]
mod tests {
    use dadb_config::{
        ConnectionId, ConnectionTag, NetworkProfile, PasswordStorage, ProfileTarget,
        SshAuthProfile, SshProfile, SshServerProfile,
    };
    use dadb_core::{HostForm, LoginMethod, NetworkDefaults, TlsMode};

    use super::*;

    const NETWORK: DriverChoice = DriverChoice {
        id: "net",
        name: "네트워크 DB",
        form: TargetForm::Network(NetworkDefaults {
            port: 3306,
            user: "root",
            database: "",
            logins: LoginMethod::PASSWORD_ONLY,
            host: HostForm::Address,
            client_cert: dadb_core::ClientCertSupport::Unsupported,
        }),
        dialect: SqlDialect::MySql,
        backup: None,
    };
    const FILE: DriverChoice = DriverChoice {
        id: "file",
        name: "파일 DB",
        form: TargetForm::File,
        dialect: SqlDialect::Sqlite,
        backup: None,
    };

    fn network_profile(driver: &str, access: AccessMode) -> ConnectionProfile {
        ConnectionProfile {
            id: ConnectionId(1),
            name: "연결".into(),
            driver: driver.into(),
            target: ProfileTarget::Network(NetworkProfile {
                host: "localhost".into(),
                port: 3306,
                login: LoginMethod::Password,
                user: "root".into(),
                database: String::new(),
                password: PasswordStorage::Ask,
                tls: TlsMode::Disable,
                client_cert: None,
                ssh: None,
                proxy: None,
            }),
            access,
            tag: ConnectionTag::Untagged,
            commit: dadb_core::CommitMode::Auto,
        }
    }

    fn file_profile(driver: &str) -> ConnectionProfile {
        ConnectionProfile {
            target: ProfileTarget::File {
                path: r"C:\data\app.db".into(),
            },
            ..network_profile(driver, AccessMode::ReadWrite)
        }
    }

    #[test]
    fn profile_opens_with_driver_of_same_id_and_shape() {
        let drivers = [NETWORK, FILE];

        assert_eq!(
            match_driver(&drivers, &network_profile("net", AccessMode::ReadWrite)),
            DriverMatch::Usable(&NETWORK)
        );
        assert_eq!(
            match_driver(&drivers, &file_profile("file")),
            DriverMatch::Usable(&FILE)
        );
        assert_eq!(
            match_driver(&drivers, &network_profile("nope", AccessMode::ReadWrite)),
            DriverMatch::Missing
        );
        assert_eq!(
            match_driver(&drivers, &file_profile("net")),
            DriverMatch::Mismatch
        );
        assert_eq!(
            match_driver(&drivers, &network_profile("file", AccessMode::ReadWrite)),
            DriverMatch::Mismatch
        );
    }

    #[test]
    fn row_text_names_driver_or_reason() {
        let drivers = [NETWORK, FILE];
        let text =
            |profile: &ConnectionProfile| row_target_text(match_driver(&drivers, profile), profile);

        assert_eq!(
            text(&network_profile("net", AccessMode::ReadWrite)),
            "네트워크 DB · root@localhost:3306"
        );
        assert_eq!(
            text(&network_profile("net", AccessMode::ReadOnly)),
            "읽기 전용 · 네트워크 DB · root@localhost:3306"
        );
        let mut tunneled = network_profile("net", AccessMode::ReadOnly);
        if let ProfileTarget::Network(network) = &mut tunneled.target {
            network.ssh = Some(Box::new(SshProfile::direct(SshServerProfile {
                host: "bastion".into(),
                port: 22,
                user: "dev".into(),
                auth: SshAuthProfile::Password,
                secret: PasswordStorage::Ask,
            })));
        }
        assert_eq!(
            text(&tunneled),
            "읽기 전용 · SSH · 네트워크 DB · root@localhost:3306"
        );
        assert_eq!(text(&file_profile("file")), r"파일 DB · C:\data\app.db");
        assert_eq!(
            text(&network_profile("nope", AccessMode::ReadOnly)),
            "읽기 전용 · 이 빌드에 없는 드라이버: nope"
        );
        assert_eq!(
            text(&file_profile("net")),
            "연결 설정이 드라이버와 맞지 않습니다: net"
        );
    }
}
