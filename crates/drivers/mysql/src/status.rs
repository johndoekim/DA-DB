//! 서버 상태의 표본(#176). `SHOW GLOBAL STATUS`에서 읽는다. 권한이 필요 없다.

use std::collections::HashMap;
use std::time::Instant;

use dadb_core::{QueryError, StatusGraph, StatusLine, StatusSample, StatusUnit, Text};

use crate::catalog::{cell, text_rows};
use crate::connection::MySqlConnection;
use crate::handshake::Flavor;

/// 서버의 상태 변수와 그것을 그릴 선.
type Variable = (&'static str, StatusLine);

/// 그래프 하나의 제목, 단위, 변수들.
type Graph = (Text, StatusUnit, &'static [Variable]);

/// 커밋 수(`Com_commit`)는 두지 않는다. 자동 커밋을 세지 않아 대부분의 프로그램에서 0으로 보인다.
const REQUESTS: [Graph; 2] = [
    (
        Text::new("세션", "Sessions"),
        StatusUnit::Count,
        &[
            (
                "Threads_connected",
                StatusLine::now(Text::new("전체", "All")),
            ),
            (
                "Threads_running",
                StatusLine::now(Text::new("실행 중", "Running")),
            ),
        ],
    ),
    (
        Text::new("쿼리", "Queries"),
        StatusUnit::PerSecond,
        &[
            ("Questions", StatusLine::total(Text::new("전체", "All"))),
            (
                "Com_select",
                StatusLine::total(Text::new("SELECT", "SELECT")),
            ),
        ],
    ),
];

/// 행과 디스크. `Handler_*`는 서버가 쿼리를 처리하며 만든 임시 테이블의 행까지 세어 쓰지 않는다. `Innodb_data_written`에는 로그에 쓴 것도
/// 들어 있다.
const MYSQL_WORK: [Graph; 3] = [
    (
        Text::new("읽은 행", "Rows read"),
        StatusUnit::PerSecond,
        &[(
            "Innodb_rows_read",
            StatusLine::total(Text::new("InnoDB", "InnoDB")),
        )],
    ),
    (
        Text::new("쓴 행", "Rows written"),
        StatusUnit::PerSecond,
        &[
            (
                "Innodb_rows_inserted",
                StatusLine::total(Text::new("추가", "Inserted")),
            ),
            (
                "Innodb_rows_updated",
                StatusLine::total(Text::new("수정", "Updated")),
            ),
            (
                "Innodb_rows_deleted",
                StatusLine::total(Text::new("삭제", "Deleted")),
            ),
        ],
    ),
    (
        Text::new("디스크", "Disk"),
        StatusUnit::BytesPerSecond,
        &[
            (
                "Innodb_data_read",
                StatusLine::total(Text::new("읽기", "Read")),
            ),
            (
                "Innodb_data_written",
                StatusLine::total(Text::new("쓰기", "Written")),
            ),
        ],
    ),
];

/// MariaDB 서버에는 `Innodb_rows_*`가 없다(12.3에서 봤다). 임시 테이블의 행은 `Handler_tmp_*`가 따로 센다. `Innodb_data_written`은 데이터
/// 파일에 쓴 것만 센다.
const MARIADB_WORK: [Graph; 3] = [
    (
        Text::new("읽은 행", "Rows read"),
        StatusUnit::PerSecond,
        &[("Rows_read", StatusLine::total(Text::new("전체", "All")))],
    ),
    (
        Text::new("쓴 행", "Rows written"),
        StatusUnit::PerSecond,
        &[
            (
                "Handler_write",
                StatusLine::total(Text::new("추가", "Inserted")),
            ),
            (
                "Handler_update",
                StatusLine::total(Text::new("수정", "Updated")),
            ),
            (
                "Handler_delete",
                StatusLine::total(Text::new("삭제", "Deleted")),
            ),
        ],
    ),
    (
        Text::new("디스크", "Disk"),
        StatusUnit::BytesPerSecond,
        &[
            (
                "Innodb_data_read",
                StatusLine::total(Text::new("데이터 읽기", "Data read")),
            ),
            (
                "Innodb_data_written",
                StatusLine::total(Text::new("데이터 쓰기", "Data written")),
            ),
            (
                "Innodb_os_log_written",
                StatusLine::total(Text::new("로그 쓰기", "Log written")),
            ),
        ],
    ),
];

const NETWORK: Graph = (
    Text::new("네트워크", "Network"),
    StatusUnit::BytesPerSecond,
    &[
        (
            "Bytes_sent",
            StatusLine::total(Text::new("서버가 보냄", "Sent by the server")),
        ),
        (
            "Bytes_received",
            StatusLine::total(Text::new("서버가 받음", "Received by the server")),
        ),
    ],
);

fn shown(flavor: Flavor) -> impl Iterator<Item = &'static Graph> {
    let work = match flavor {
        Flavor::MySql => &MYSQL_WORK,
        Flavor::MariaDb => &MARIADB_WORK,
    };
    REQUESTS.iter().chain(work).chain(std::iter::once(&NETWORK))
}

pub(crate) fn graphs(flavor: Flavor) -> Vec<StatusGraph> {
    shown(flavor)
        .map(|(title, unit, variables)| StatusGraph {
            title: *title,
            unit: *unit,
            lines: variables.iter().map(|(_, line)| *line).collect(),
        })
        .collect()
}

pub(crate) async fn sample(
    conn: &mut MySqlConnection,
    flavor: Flavor,
) -> Result<StatusSample, QueryError> {
    let variables = shown(flavor).flat_map(|(_, _, variables)| *variables);
    let names: Vec<&str> = variables.map(|(name, _)| *name).collect();
    let sql = format!(
        "SHOW GLOBAL STATUS WHERE Variable_name IN ('{}')",
        names.join("', '")
    );
    let rows = text_rows(conn, &sql).await?;
    let taken = Instant::now();
    let found: HashMap<&str, u64> = rows
        .iter()
        .filter_map(|row| Some((cell(row, 0)?, cell(row, 1)?.parse().ok()?)))
        .collect();
    Ok(StatusSample {
        taken,
        values: names.iter().map(|name| found.get(name).copied()).collect(),
    })
}
