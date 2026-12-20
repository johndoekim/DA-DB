//! DBeaver 연결 파일(`data-sources.json`) 읽기.
//!
//! 형식은 DBeaver 앱의 `DataSourceSerializerModern`이 쓰는 꼴이다. 쓰는 칸만 읽고 모르는 칸은 무시한다. 칸이 모자라도
//! 그 연결만 가져오지 못하고(판단은 `plan`), 파일 전체를 버리는 것은 JSON 문법 오류뿐이다. 오류 글은 위치만 담는다.

use dadb_core::Password;
use serde_json::{Map, Value};

/// 파일 하나에서 읽은 것. 폴더 표(`folders`)는 읽지 않는다: 가져오기는 고른 연결의 폴더 경로로 폴더를 만든다.
#[derive(Default)]
pub(super) struct SourceFile {
    pub connections: Vec<SourceConnection>,
    pub types: Vec<ConnectionType>,
}

/// DBeaver 연결 하나. `configuration`의 비밀번호(옛 판)를 담을 수 있어 `Debug`를 두지 않는다.
#[derive(Default)]
pub(super) struct SourceConnection {
    pub id: String,
    pub name: String,
    pub provider: Option<String>,
    pub driver: Option<String>,
    pub folder: Option<String>,
    pub read_only: bool,
    pub save_password: bool,
    pub host: Option<String>,
    pub port: Option<String>,
    pub database: Option<String>,
    pub url: Option<String>,
    /// `MANUAL`이나 `URL`.
    pub configuration_type: Option<String>,
    /// 연결 유형 id. 없으면 DBeaver 앱은 `dev`로 본다.
    pub connection_type: Option<String>,
    pub auth_model: Option<String>,
    /// 네트워크 프로필 이름(`config-profile`). 있으면 네트워크 처리기 설정은 그 프로필에 있고, 연결에는 켜짐만 적힌다.
    pub config_profile: Option<String>,
    /// `configuration`에 바로 쓴 사용자와 비밀번호(옛 판, DBeaver #6564).
    pub user: Option<String>,
    pub password: Option<Password>,
    /// 사용자가 넣은 드라이버 속성의 이름.
    pub properties: Vec<String>,
    /// SQL Server의 인증서를 검증하지 않는다(`sslTrustServerCertificate`).
    pub trusts_server_certificate: bool,
    pub bootstrap: Bootstrap,
    pub handlers: Vec<Handler>,
}

/// 연결할 때 하는 일(`bootstrap`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Bootstrap {
    pub autocommit: Option<bool>,
    /// 기본 카탈로그·스키마, 시작 쿼리, 격리 수준 가운데 무엇이든 있다.
    pub other: bool,
}

/// 네트워크 처리기(`handlers`) 하나. 속성은 SSH 키 글(`keyValue`)을 담을 수 있어 `Debug`를 두지 않고, 버릴 때
/// 글을 0으로 덮는다.
pub(super) struct Handler {
    pub id: String,
    pub enabled: bool,
    pub save_password: bool,
    pub properties: Map<String, Value>,
}

impl Handler {
    /// 속성 글. 숫자로 저장된 값(포트)도 글로 돌려준다. 빈 글은 없는 것이다.
    pub fn text(&self, key: &str) -> Option<String> {
        value_text(self.properties.get(key)?)
    }

    /// 켜짐·꺼짐 속성. DBeaver 앱은 참·거짓이나 그 글(`"true"`)로 쓴다. 없거나 알 수 없으면 `None`이다.
    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.properties.get(key)? {
            Value::Bool(flag) => Some(*flag),
            Value::String(text) => text.trim().parse().ok(),
            _ => None,
        }
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        self.properties.values_mut().for_each(super::wipe_json);
    }
}

/// 연결 유형 정의(`connection-types`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConnectionType {
    pub id: String,
    pub name: Option<String>,
    pub auto_commit: Option<bool>,
    pub confirm_execute: bool,
    pub confirm_data_change: bool,
}

/// JSON 문법 오류의 위치.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct JsonPosition {
    pub line: usize,
    pub column: usize,
}

/// 파일 글을 읽는다.
pub(super) fn parse_source(json: &str) -> Result<SourceFile, JsonPosition> {
    let mut root: Value = serde_json::from_str(json).map_err(|err| JsonPosition {
        line: err.line(),
        column: err.column(),
    })?;
    let file = source_file(&root);
    // 옛 판의 비밀번호와 SSH 키 글을 다 옮겼으니 읽은 값을 지운다.
    super::wipe_json(&mut root);
    Ok(file)
}

fn source_file(root: &Value) -> SourceFile {
    let objects = |key: &str| {
        root.get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
    };
    SourceFile {
        connections: objects("connections")
            .map(|(id, value)| source_connection(id, value))
            .collect(),
        types: objects("connection-types")
            .map(|(id, value)| ConnectionType {
                id: id.clone(),
                name: text(value, "name"),
                auto_commit: value.get("auto-commit").and_then(Value::as_bool),
                confirm_execute: flag(value, "confirm-execute"),
                confirm_data_change: flag(value, "confirm-data-change"),
            })
            .collect(),
    }
}

fn source_connection(id: &str, value: &Value) -> SourceConnection {
    let empty = Value::Null;
    let config = value.get("configuration").unwrap_or(&empty);
    let bootstrap = config.get("bootstrap").and_then(Value::as_object);
    SourceConnection {
        id: id.to_owned(),
        name: text(value, "name").unwrap_or_default(),
        provider: text(value, "provider"),
        driver: text(value, "driver"),
        folder: text(value, "folder"),
        read_only: flag(value, "read-only"),
        save_password: flag(value, "save-password"),
        host: text(config, "host"),
        port: config.get("port").and_then(value_text),
        database: text(config, "database"),
        url: text(config, "url"),
        configuration_type: text(config, "configurationType"),
        connection_type: text(config, "type"),
        auth_model: text(config, "auth-model"),
        config_profile: text(config, "config-profile"),
        user: text(config, "user"),
        password: config
            .get("password")
            .and_then(Value::as_str)
            .filter(|password| !password.is_empty())
            .map(Password::new),
        properties: config
            .get("properties")
            .and_then(Value::as_object)
            .map_or_else(Vec::new, |properties| properties.keys().cloned().collect()),
        trusts_server_certificate: config
            .get("provider-properties")
            .and_then(|properties| properties.get("sslTrustServerCertificate"))
            .and_then(value_text)
            .is_some_and(|text| text == "true"),
        bootstrap: Bootstrap {
            autocommit: bootstrap
                .and_then(|bootstrap| bootstrap.get("autocommit"))
                .and_then(Value::as_bool),
            other: bootstrap.is_some_and(|bootstrap| {
                ["defaultCatalog", "defaultSchema", "query", "txnIsolation"]
                    .iter()
                    .any(|key| bootstrap.get(*key).is_some_and(|value| !is_blank(value)))
            }),
        },
        handlers: config
            .get("handlers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(id, handler)| Handler {
                id: id.clone(),
                enabled: flag(handler, "enabled"),
                save_password: flag(handler, "save-password"),
                properties: handler
                    .get("properties")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect(),
    }
}

/// 글 칸. 빈 글은 없는 것이다.
fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// 글이나 숫자를 글로. DBeaver 앱은 연결 포트를 글로, SSH 포트를 실수(`22.0`)로 쓴다.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        Value::Number(number) => Some(match number.as_f64() {
            Some(float) if float.fract() == 0.0 && number.as_i64().is_none() => {
                format!("{float:.0}")
            }
            _ => number.to_string(),
        }),
        _ => None,
    }
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DBeaver 문서(Data-Sources-Json-Reference)의 예시 꼴에 SSH와 연결 유형을 더한 것.
    const SAMPLE: &str = r#"{
        "folders": {"prod": {}, "prod/finance": {"description": "회계"}, "child": {"parent": "dev"}},
        "connections": {
            "postgres-jdbc-1": {
                "provider": "postgresql", "driver": "postgres-jdbc", "name": "회계 DB",
                "folder": "prod/finance", "read-only": true, "save-password": true,
                "configuration": {
                    "host": "db.example", "port": "5433", "database": "books", "url": "jdbc:postgresql://db.example:5433/books",
                    "configurationType": "MANUAL", "type": "prod", "auth-model": "native",
                    "properties": {"connectTimeout": "20"},
                    "bootstrap": {"autocommit": false, "defaultSchema": "acc"},
                    "handlers": {"ssh_tunnel": {"type": "TUNNEL", "enabled": true, "save-password": true,
                        "properties": {"host": "bastion", "port": 22.0, "authType": "PUBLIC_KEY", "keyPath": "C:\\keys\\id"}}}
                }
            },
            "sqlite_jdbc-2": {"provider": "sqlite", "driver": "sqlite_jdbc", "name": "",
                "configuration": {"database": "C:\\data\\a.db", "bootstrap": {"query": []}}}
        },
        "connection-types": {"prod": {"name": "Production", "auto-commit": false, "confirm-execute": true}}
    }"#;

    #[test]
    fn reads_connections_and_folders() {
        let file = parse_source(SAMPLE).unwrap();

        let first = file
            .connections
            .iter()
            .find(|connection| connection.id == "postgres-jdbc-1")
            .unwrap();
        assert_eq!(first.name, "회계 DB");
        assert_eq!(first.provider.as_deref(), Some("postgresql"));
        assert_eq!(first.folder.as_deref(), Some("prod/finance"));
        assert!(first.read_only && first.save_password);
        assert_eq!(first.port.as_deref(), Some("5433"));
        assert_eq!(first.connection_type.as_deref(), Some("prod"));
        assert_eq!(first.properties, ["connectTimeout"]);
        assert_eq!(
            first.bootstrap,
            Bootstrap {
                autocommit: Some(false),
                other: true
            }
        );
        let ssh = &first.handlers[0];
        assert_eq!(ssh.id, "ssh_tunnel");
        assert!(ssh.enabled && ssh.save_password);
        assert_eq!(ssh.text("port").as_deref(), Some("22"));
        assert_eq!(ssh.text("authType").as_deref(), Some("PUBLIC_KEY"));
        assert_eq!(file.types[0].auto_commit, Some(false));
        assert!(file.types[0].confirm_execute && !file.types[0].confirm_data_change);
    }

    #[test]
    fn missing_fields_block_only_that_connection() {
        let file = parse_source(
            r#"{"connections": {"a": {"name": "이름만"}, "b": 3, "c": {"provider": "mysql", "configuration": []}}}"#,
        )
        .unwrap();

        assert_eq!(file.connections.len(), 3);
        let only_name = file.connections.iter().find(|c| c.id == "a").unwrap();
        assert_eq!(only_name.name, "이름만");
        assert!(only_name.provider.is_none() && only_name.host.is_none());
        // 빈 시작 설정은 없는 것이다.
        let sqlite = parse_source(SAMPLE).unwrap();
        let sqlite = sqlite
            .connections
            .iter()
            .find(|c| c.id == "sqlite_jdbc-2")
            .unwrap();
        assert!(!sqlite.bootstrap.other);
        assert_eq!(sqlite.name, "");
    }

    #[test]
    fn json_error_has_position_only() {
        let err = parse_source("{\n  \"connections\": {\"a\": \"s3cret\" \n")
            .err()
            .unwrap();
        assert_eq!(err.line, 3);
        assert!(!format!("{err:?}").contains("s3cret"));
    }

    #[test]
    fn plain_password_in_configuration_is_read() {
        let file = parse_source(
            r#"{"connections": {"a": {"configuration": {"user": "u", "password": "p"}}}}"#,
        )
        .unwrap();
        assert_eq!(file.connections[0].user.as_deref(), Some("u"));
        assert_eq!(
            file.connections[0].password.as_ref().map(Password::expose),
            Some("p")
        );
    }
}
