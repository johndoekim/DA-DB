//! 실행 계획(#163)을 서버로 확인하는 도우미. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use std::fmt::Write as _;
use std::sync::Arc;

use dadb_core::{
    ChunkLimit, Connection, Execution, PlanMode, PlanNode, QueryError, QueryPlan, ResultRows,
    SqlDialect,
};

/// [`JOINED`]가 읽는 테이블을 만든다. 고객 3명, 주문 60건이다.
pub const SETUP: [&str; 4] = [
    "CREATE TABLE plan_customer (id INT NOT NULL PRIMARY KEY, name VARCHAR(20) NOT NULL)",
    "CREATE TABLE plan_order (id INT NOT NULL PRIMARY KEY, customer_id INT NOT NULL, amount INT NOT NULL)",
    "INSERT INTO plan_customer VALUES (1, 'a'), (2, 'b'), (3, 'c')",
    "INSERT INTO plan_order SELECT a.id * 9 + b.id * 3 + c.id, a.id, b.id * 10 + c.id \
     FROM plan_customer a, plan_customer b, plan_customer c",
];

/// 조인, 조건, 집계, 정렬, 서브쿼리가 든 문장. 결과는 두 행이다.
pub const JOINED: &str = "SELECT c.name, COUNT(*) AS n, SUM(o.amount) AS total \
     FROM plan_customer c JOIN plan_order o ON o.customer_id = c.id \
     WHERE o.amount > 15 AND c.id < (SELECT MAX(id) FROM plan_customer) \
     GROUP BY c.name ORDER BY total DESC, c.name";

/// 계획을 물어 받은 행. 결과를 끝까지 읽는다.
pub async fn explain(
    conn: &mut dyn Connection,
    sql: &str,
    mode: PlanMode,
) -> Result<ResultRows, QueryError> {
    let Execution::Rows(mut stream) = conn.explain(sql, mode).await? else {
        panic!("계획은 행으로 와야 한다: {sql}");
    };
    let mut rows = ResultRows::new(Arc::clone(stream.columns()));
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: usize::MAX,
    };
    while let Some(chunk) = stream.next_chunk(limit).await? {
        rows.push_chunk(chunk).expect("열 수가 같다");
    }
    Ok(rows)
}

/// 읽은 계획. 읽지 못하면 받은 행을 보이며 실패한다. 서버의 답을 눈으로 볼 수 있게 찍는다(`--nocapture`).
#[expect(clippy::print_stdout, reason = "시험에서만 쓰는 도우미다")]
pub async fn plan(
    conn: &mut dyn Connection,
    sql: &str,
    mode: PlanMode,
    dialect: SqlDialect,
) -> QueryPlan {
    let rows = explain(conn, sql, mode)
        .await
        .unwrap_or_else(|err| panic!("계획을 받아야 한다: {err:?}\n{sql}"));
    let plan = QueryPlan::read(&rows, dialect).unwrap_or_else(|| {
        let raw: Vec<_> = (0..).map_while(|row| rows.row(row)).collect();
        panic!("계획을 읽어야 한다: {sql}\n{raw:?}")
    });
    println!("{sql}\n{}", printed(&plan));
    plan
}

/// 대상이나 하는 일에 `word`가 든 첫 단계. SQL Server는 문장의 글도 하는 일로 와서 대상을 먼저 찾는다.
pub fn step<'a>(plan: &'a QueryPlan, word: &str) -> &'a PlanNode {
    let target = |node: &&PlanNode| node.target.as_deref().is_some_and(|it| it.contains(word));
    plan.nodes
        .iter()
        .find(target)
        .or_else(|| plan.nodes.iter().find(|node| node.operation.contains(word)))
        .unwrap_or_else(|| panic!("`{word}` 단계가 있어야 한다\n{}", printed(plan)))
}

/// 이 이름(별칭)의 테이블을 읽는 첫 단계. 서버에 따라 대상이 따로 오거나 하는 일의 글에 들어 있다.
pub fn on_table<'a>(plan: &'a QueryPlan, table: &str) -> &'a PlanNode {
    let inside = format!(" on {table}");
    plan.nodes
        .iter()
        .find(|node| {
            node.target.as_deref() == Some(table)
                || node.operation.ends_with(&inside)
                || node.operation.contains(&format!("{inside} "))
        })
        .unwrap_or_else(|| panic!("`{table}`을 읽는 단계가 있어야 한다\n{}", printed(plan)))
}

/// 모든 단계의 모양이 맞는지 본다: 맨 위가 0이고 깊이는 하나씩만 늘며, 비중은 0~1이고 합이 1이다.
pub fn check_shape(plan: &QueryPlan) {
    let shown = printed(plan);
    assert_eq!(plan.nodes[0].depth, 0, "{shown}");
    assert!(
        plan.nodes
            .windows(2)
            .all(|pair| pair[1].depth <= pair[0].depth + 1),
        "{shown}"
    );
    assert!(
        plan.nodes.iter().all(|node| !node.operation.is_empty()),
        "{shown}"
    );
    if plan.share_of.is_some() {
        let shares: Vec<f64> = plan.nodes.iter().filter_map(|node| node.share).collect();
        assert_eq!(shares.len(), plan.nodes.len(), "{shown}");
        assert!(
            shares.iter().all(|share| (0.0..=1.0).contains(share)),
            "{shown}"
        );
        let sum: f64 = shares.iter().sum();
        assert!((sum - 1.0).abs() < 1e-6, "{sum}\n{shown}");
    }
}

/// 실패를 볼 때 쓰는 글.
pub fn printed(plan: &QueryPlan) -> String {
    let mut out = String::new();
    for node in &plan.nodes {
        writeln!(
            out,
            "{:indent$}{} [{}] cost={:?} rows={:?} actual={:?} loops={:?} ms={:?} share={:?} {:?}",
            "",
            node.operation,
            node.target.as_deref().unwrap_or(""),
            node.cost,
            node.rows,
            node.actual_rows,
            node.loops,
            node.time_ms,
            node.share,
            node.details
                .iter()
                .map(|detail| format!("{}={}", detail.name, detail.value))
                .collect::<Vec<_>>(),
            indent = node.depth * 2,
        )
        .expect("String에 쓰는 일은 실패하지 않는다");
    }
    writeln!(out, "{:?} {:?}", plan.share_of, plan.facts)
        .expect("String에 쓰는 일은 실패하지 않는다");
    out
}
