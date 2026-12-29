//! DA-DB의 설정 파일과 비밀값.
//!
//! 저장된 연결 목록(`connections.toml`)을 읽고 쓰고, 연결 입력값을 검증한다. 비밀번호는 이 파일에
//! 두지 않는다. SSH 호스트 키는 같은 폴더의 `known_hosts`에, 앱 설정은 `settings.toml`에, 화면 배치는 `layout.toml`에 둔다. 화면(`dadb-app`)은 파일과
//! 키체인을 이 크레이트를 통해서만 다룬다.

#![warn(missing_docs)]

mod client_cert;
mod dbeaver;
mod file;
mod folder;
mod history;
mod keychain;
mod known_hosts;
mod layout;
mod path;
mod profile;
mod proxy;
mod recent;
mod settings;
mod ssh;
mod tasks;
mod workspace;

pub use client_cert::{ClientCertInput, ClientCertProfile};
#[cfg(any(test, feature = "test-support"))]
pub use dbeaver::write_dbeaver_fixture;
pub use dbeaver::{
    DATA_SOURCES_FILE, DbeaverError, DbeaverWorkspace, ImportItem, ImportOutcome, ImportPlan,
    ItemState, apply_import, dbeaver_data_dir, dbeaver_driver_ids, default_dbeaver_dir,
    find_dbeaver_dir, plan_import, read_dbeaver,
};
pub use file::{
    CONNECTIONS_FILE, FORMAT_VERSION, LoadError, SaveError, StoredConnections, default_config_dir,
    load_connections, parse_connections, render_connections, save_connections,
};
pub use folder::{
    ConnectionFolder, ConnectionList, FolderContents, FolderError, FolderId, FolderItem,
    MoveTarget, TargetState,
};
pub use history::{
    HISTORY_DIR, HISTORY_FILE, HISTORY_SETTINGS_FILE, HISTORY_VERSION, HistoryEntry, HistoryLog,
    HistoryResult, HistorySettings, KEEP_HISTORY_ENTRIES, LoadedHistorySettings, MAX_HISTORY_BYTES,
    MAX_HISTORY_ENTRIES, MAX_SQL_BYTES, read_history, read_history_settings,
    write_history_settings,
};
#[cfg(any(test, feature = "test-support"))]
pub use keychain::InjectedFailure;
pub use keychain::{KEYCHAIN_SERVICE, Keychain, KeychainError, SecretKind, Secrets};
pub use known_hosts::{
    KNOWN_HOSTS_FILE, KnownHostsError, read_known_hosts, trust_host, user_known_hosts,
};
pub use layout::{
    LAYOUT_FILE, LAYOUT_VERSION, LoadedLayout, PanelFold, PanelLayout, UiLayout, ValuePanelLayout,
    ValuePanelTab, WindowLayout, WindowState, read_layout, write_layout,
};
pub use path::{
    PathError, PathField, PathProblem, clean_path, expand_home, is_usable_path, resolve_path,
};
pub use profile::{
    ConnectionId, ConnectionProfile, ConnectionTag, FieldError, FieldSection, NetworkProfile,
    PasswordStorage, ProfileInput, ProfileTarget, SecretChange, SecretChanges, TlsKind, TypedJump,
    TypedPassword, TypedSecrets, build_profile, connection_label, secret_change, secret_changes,
};
pub use proxy::{PROXY_DEFAULT_PORT, ProxyInput, ProxyLoginProfile, ProxyProfile};
pub use recent::{
    LoadedRecent, MAX_RECENT_FILES, RECENT_FILE, RECENT_VERSION, RecentFiles, read_recent_files,
    same_path, write_recent_files,
};
pub use settings::{
    CompletionSettings, DisplaySettings, ExportSettings, FontSetting, FontSize, LanguageSetting,
    LoadedSettings, SETTINGS_FILE, SETTINGS_VERSION, Settings, SettingsProblem, ThemeSetting,
    UpdateSettings, read_settings, write_settings,
};
pub use ssh::{
    JumpProfile, JumpServers, JumpSlot, MAX_JUMPS, SSH_DEFAULT_PORT, Shift, SshAuthKind,
    SshAuthProfile, SshInput, SshProfile, SshServerInput, SshServerProfile, check_ssh_server,
};
pub use tasks::{
    BackupTask, ExportTask, FileNaming, ImportTask, LoadedTasks, OutputFile, SavedField,
    SavedOption, SavedTask, ScriptTask, TASKS_FILE, TASKS_VERSION, TaskChange, TaskId, TaskJob,
    TaskPlace, TasksError, change_tasks, read_tasks,
};
pub use workspace::{
    LOCK_FILE, LoadedTab, LoadedWorkspace, LockError, SavedTab, SavedWorkspace, TabId,
    WORKSPACE_DIR, WORKSPACE_FILE, WORKSPACE_VERSION, WorkspaceError, WorkspaceLock,
    clean_workspace_dir, load_workspace, lock_workspace, parse_workspace, render_workspace,
    save_workspace,
};
