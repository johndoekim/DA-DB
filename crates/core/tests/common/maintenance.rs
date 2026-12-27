//! 유지보수 작업(#177)을 실제 서버에서 실행한다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use dadb_core::{
    ChunkLimit, Connection, Execution, MaintenanceEffect, MaintenanceTarget, MaintenanceTool,
    RelationKind, RelationTarget, Value,
};

pub fn relation(schema: &str, name: &str, kind: RelationKind) -> RelationTarget {
    RelationTarget {
        schema: schema.into(),
        name: name.into(),
        kind,
    }
}

/// 실행하고 결과의 행을 돌려준다. 열이 없는 결과면 비어 있다.
pub async fn run(conn: &mut dyn Connection, sql: &str) -> Vec<Vec<Value>> {
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: usize::MAX,
    };
    let mut rows = Vec::new();
    let done = conn.execute(sql).await;
    if let Execution::Rows(mut stream) = done.unwrap_or_else(|err| panic!("{sql}: {err:?}")) {
        while let Some(chunk) = stream
            .next_chunk(limit)
            .await
            .unwrap_or_else(|err| panic!("{sql}: {err:?}"))
        {
            let count = chunk.row_count();
            rows.extend((0..count).map(|ix| chunk.row(ix).expect("행이 있다").to_vec()));
        }
    }
    rows
}

/// 값 하나짜리 결과의 정수.
pub async fn count(conn: &mut dyn Connection, sql: &str) -> i64 {
    match &*run(conn, sql).await.concat() {
        [Value::Int(count)] => *count,
        other => panic!("{sql}: {other:?}"),
    }
}

/// `target`에 되는 작업들.
pub fn tools_for(conn: &dyn Connection, target: &MaintenanceTarget) -> Vec<MaintenanceTool> {
    conn.maintenance()
        .into_iter()
        .filter(|tool| tool.applies(target))
        .collect()
}

/// `target`에 되는 작업들의 이름.
pub fn labels(conn: &dyn Connection, target: &MaintenanceTarget) -> Vec<&'static str> {
    let tools = tools_for(conn, target);
    tools.iter().map(|tool| tool.label.get()).collect()
}

/// 이름이 `label`인 작업의 문장.
pub fn sql(
    conn: &dyn Connection,
    label: &str,
    target: &MaintenanceTarget,
    chosen: &[&'static str],
) -> String {
    let tool = tools_for(conn, target)
        .into_iter()
        .find(|tool| tool.label.get() == label)
        .unwrap_or_else(|| panic!("{label}이 있어야 한다"));
    (tool.sql)(target, chosen).expect("할 수 있는 작업이다")
}

/// `target`에 되는 작업을 고를 수 있는 모든 조합으로 실행한다. 실행한 문장들을 돌려준다. 행을 지우는 작업은 마지막에 한다.
pub async fn every_choice_runs(
    conn: &mut dyn Connection,
    target: &MaintenanceTarget,
) -> Vec<String> {
    let mut tools = tools_for(conn, target);
    tools.sort_by_key(|tool| tool.effect == MaintenanceEffect::DeletesRows);
    let mut ran = Vec::new();
    for tool in tools {
        for picked in 0..1_usize << tool.options.len() {
            let options = tool.options.iter().enumerate();
            let chosen: Vec<&'static str> = options
                .filter(|(ix, _)| picked & (1 << ix) != 0)
                .map(|(_, option)| option.word)
                .collect();
            let sql = (tool.sql)(target, &chosen).expect("할 수 있는 작업이다");
            run(conn, &sql).await;
            ran.push(sql);
        }
    }
    ran
}
