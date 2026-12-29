//! 실행 계획(#163). 드라이버의 [`Connection::explain`](crate::Connection::explain)이 돌려준 행을 단계들로 읽는다. I/O가 없는
//! 순수 함수다.
//!
//! DB마다 모양이 다르다. `PostgreSQL`은 JSON, `MySQL`은 들여쓴 글이나 JSON, `MariaDB`는 JSON, `SQLite`와 SQL Server는 행이다.
//! 이름을 아는 값만 칸에 넣고, 나머지는 서버가 준 이름 그대로 자세한 값([`PlanNode::details`])에 둔다. 모르는 단계도 버리지
//! 않는다.

mod blocks;
mod duckdb;
mod json;
mod postgres;
mod table;
#[cfg(test)]
mod tests;
mod tree;

use crate::result::ResultRows;
use crate::sql_check::lexer::{TokenKind, tokenize};
use crate::sql_check::{SqlDialect, is_read_only_sql, split_statements};
use crate::value::Value;

/// 단계가 이보다 많으면 읽지 않는다.
const MOST_NODES: usize = 10_000;

/// 계획을 얻는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanMode {
    /// 실행하지 않고 어림한 계획만 묻는다.
    Estimate,
    /// 문장을 실제로 실행해 단계마다 행 수와 시간을 잰다.
    Measure,
}

/// 계획을 물을 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanGap {
    /// 문장이 없다.
    Empty,
    /// 문장이 둘 이상이다.
    Several,
    /// 이미 `EXPLAIN`이다.
    AlreadyPlan,
    /// 계획이 없는 종류의 문장이다(`SET`, `CREATE TABLE` 등).
    NoPlan,
    /// 데이터를 바꾸는 문장이라 실제로 실행하지 않는다.
    Writes,
    /// 이 DB는 실행하며 잰 계획을 주지 않는다.
    CannotMeasure,
}

/// `sql`의 계획을 `mode`로 물을 수 없으면 그 까닭. 물어도 되면 `None`이다.
///
/// [`PlanMode::Measure`]는 문장을 정말로 실행하므로 읽기 문장([`is_read_only_sql`])에만 쓴다.
#[must_use]
pub fn plan_gap(sql: &str, dialect: SqlDialect, mode: PlanMode) -> Option<PlanGap> {
    match split_statements(sql, dialect).len() {
        0 => return Some(PlanGap::Empty),
        1 => {}
        _ => return Some(PlanGap::Several),
    }
    let tokens = tokenize(sql, dialect);
    let first = tokens
        .iter()
        .find(|token| !matches!(token.kind, TokenKind::LParen));
    let starts_with = |words: &[&str]| {
        first.is_some_and(|first| words.iter().any(|word| first.is_word(sql, word)))
    };
    if starts_with(&["EXPLAIN", "DESCRIBE", "DESC"]) {
        return Some(PlanGap::AlreadyPlan);
    }
    let planned: &[&str] = match dialect {
        SqlDialect::ClickHouse => &["SELECT", "WITH", "FROM"],
        SqlDialect::DuckDb => &[
            "SELECT",
            "WITH",
            "FROM",
            "VALUES",
            "TABLE",
            "PIVOT",
            "UNPIVOT",
            "SUMMARIZE",
            "INSERT",
            "UPDATE",
            "DELETE",
            "MERGE",
            "COPY",
        ],
        _ => &[
            "SELECT", "WITH", "VALUES", "TABLE", "INSERT", "REPLACE", "UPDATE", "DELETE", "MERGE",
        ],
    };
    if !starts_with(planned) {
        return Some(PlanGap::NoPlan);
    }
    if mode == PlanMode::Measure {
        if dialect == SqlDialect::Sqlite {
            return Some(PlanGap::CannotMeasure);
        }
        if !is_read_only_sql(sql, dialect) {
            return Some(PlanGap::Writes);
        }
    }
    None
}

/// 서버가 준 이름과 값.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanDetail {
    /// 서버가 쓰는 이름(`Filter`, `Sort Method`). 옮기지 않는다.
    pub name: Box<str>,
    /// 값의 글.
    pub value: Box<str>,
}

impl PlanDetail {
    fn new(name: impl Into<Box<str>>, value: impl Into<Box<str>>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// 계획의 단계 하나.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanNode {
    /// 맨 위가 0인 깊이. 앞 단계보다 많아야 하나 깊다.
    pub depth: usize,
    /// 하는 일(`Hash Join`, `Index Lookup on …`).
    pub operation: Box<str>,
    /// 읽거나 바꾸는 테이블이나 인덱스. 하는 일에 이미 들어 있으면 `None`이다.
    pub target: Option<Box<str>>,
    /// 이 단계의 비용. 단위는 서버마다 다르다. 대개 아래 단계의 비용이 들어 있다.
    pub cost: Option<f64>,
    /// 한 번 돌 때 나올 것으로 어림한 행 수.
    pub rows: Option<f64>,
    /// 한 번 돌 때 실제로 나온 행 수. 실행하지 않았으면 `None`이다.
    pub actual_rows: Option<f64>,
    /// 실제로 돈 횟수. 0이면 돌지 않은 단계다.
    pub loops: Option<f64>,
    /// 모든 횟수를 합쳐 걸린 시간(ms).
    pub time_ms: Option<f64>,
    /// 전체에서 이 단계 자신이 쓴 몫(0~1). 아래 단계의 것은 뺀다. 실제로 쟀으면 시간, 아니면 비용의 몫이다.
    pub share: Option<f64>,
    /// 나머지 값. 서버가 준 차례다.
    pub details: Vec<PlanDetail>,
}

/// 비중을 무엇으로 셌는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareOf {
    /// 걸린 시간.
    Time,
    /// 어림한 비용.
    Cost,
}

/// 읽은 실행 계획.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryPlan {
    /// 위에서 아래로, 부모가 자식보다 먼저 오는 단계들. 하나는 있다.
    pub nodes: Vec<PlanNode>,
    /// 계획 전체에 대한 값(`Planning Time` 등).
    pub facts: Vec<PlanDetail>,
    /// 비중을 센 기준. 시간도 비용도 없으면 `None`이다.
    pub share_of: Option<ShareOf>,
}

impl QueryPlan {
    /// `explain`이 준 행을 읽는다. 모르는 모양이면 `None`이다. 그때 화면은 행을 그대로 보인다.
    #[must_use]
    pub fn read(rows: &ResultRows, dialect: SqlDialect) -> Option<Self> {
        let (drafts, facts) = match dialect {
            SqlDialect::Postgres => postgres::read(&joined(rows)?)?,
            SqlDialect::MySql => {
                let text = joined(rows)?;
                if text.trim_start().starts_with('{') {
                    blocks::read(&text)?
                } else {
                    (tree::read(&text)?, Vec::new())
                }
            }
            SqlDialect::Sqlite => (table::read_sqlite(rows)?, Vec::new()),
            // 첫 열은 계획의 종류이고 둘째 열이 글이다.
            SqlDialect::DuckDb => duckdb::read(text_of(rows.cell(0, 1)?)?)?,
            SqlDialect::SqlServer => (table::read_sqlserver(rows)?, Vec::new()),
            // 단계마다 줄 하나인 글이다. 비용도 시간도 없어 표로 옮겨도 더 보일 것이 없다.
            SqlDialect::ClickHouse => return None,
        };
        if drafts.is_empty() || drafts.len() > MOST_NODES {
            return None;
        }
        Some(Self::finish(drafts, facts))
    }

    /// 읽은 단계들의 비중을 센다.
    fn finish(drafts: Vec<Draft>, facts: Vec<PlanDetail>) -> Self {
        let times: Vec<Spent> = drafts.iter().map(|draft| draft.time).collect();
        let costs: Vec<Spent> = drafts.iter().map(|draft| draft.cost).collect();
        let mut nodes: Vec<PlanNode> = drafts.into_iter().map(|draft| draft.node).collect();
        let share_of = [(ShareOf::Time, times), (ShareOf::Cost, costs)]
            .into_iter()
            .find_map(|(of, spent)| {
                let shares = shares(&nodes, &spent)?;
                for (node, share) in nodes.iter_mut().zip(shares) {
                    node.share = Some(share);
                }
                Some(of)
            });
        Self {
            nodes,
            facts,
            share_of,
        }
    }
}

/// 첫 열의 글을 줄로 이은 것. 서버에 따라 한 행에 모두 주거나 줄마다 행 하나로 준다.
fn joined(rows: &ResultRows) -> Option<String> {
    let mut text = String::new();
    for row in 0.. {
        let Some(value) = rows.cell(row, 0) else {
            break;
        };
        if row > 0 {
            text.push('\n');
        }
        text.push_str(text_of(value)?);
    }
    (!text.is_empty()).then_some(text)
}

fn text_of(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) | Value::Json(text) | Value::Other(text) => Some(text),
        _ => None,
    }
}

/// 단계가 쓴 비용이나 시간. 서버마다 아래 단계의 것을 넣기도 하고 빼기도 한다.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Spent {
    /// 모른다.
    #[default]
    Unknown,
    /// 아래 단계의 것이 든 합계.
    Total(f64),
    /// 이 단계만의 것.
    Own(f64),
}

/// 읽는 중인 단계.
#[derive(Debug, Default)]
struct Draft {
    node: PlanNode,
    cost: Spent,
    time: Spent,
}

impl Draft {
    /// 비용을 적는다.
    fn set_cost(&mut self, cost: Spent) {
        self.cost = cost;
        self.node.cost = cost.shown();
    }

    /// 시간(ms)을 적는다.
    fn set_time(&mut self, time: Spent) {
        self.time = time;
        self.node.time_ms = time.shown();
    }
}

impl Spent {
    fn shown(self) -> Option<f64> {
        match self {
            Self::Unknown => None,
            Self::Total(value) | Self::Own(value) => Some(value),
        }
    }
}

/// 단계마다 자신이 쓴 몫. 아무 단계도 값을 모르거나 합이 0이면 `None`이다.
///
/// 아래 단계의 합계가 위보다 클 수 있다(행을 다 읽지 않는 `LIMIT`의 비용, 여러 프로세스가 함께 돈 시간). 그때는 위의 합계까지만
/// 센다.
fn shares(nodes: &[PlanNode], spent: &[Spent]) -> Option<Vec<f64>> {
    if spent.iter().all(|spent| *spent == Spent::Unknown) {
        return None;
    }
    let mut totals = vec![0.0; nodes.len()];
    // 아래에서 위로: 깊이마다 아직 부모를 만나지 않은 단계들의 합.
    let mut waiting: Vec<f64> = Vec::new();
    for (index, node) in nodes.iter().enumerate().rev() {
        let below = if waiting.len() > node.depth + 1 {
            waiting.drain(node.depth + 1..).sum()
        } else {
            0.0
        };
        totals[index] = match spent[index] {
            Spent::Total(total) => total.max(0.0),
            Spent::Own(own) => own.max(0.0) + below,
            Spent::Unknown => below,
        };
        if waiting.len() <= node.depth {
            waiting.resize(node.depth + 1, 0.0);
        }
        waiting[node.depth] += totals[index];
    }
    // 위에서 아래로: 부모의 합계를 넘지 않게 자르고, 부모 자신의 몫에서 뺀다.
    let mut own = vec![0.0; nodes.len()];
    let mut parents: Vec<usize> = Vec::new();
    let mut whole = 0.0;
    for (index, node) in nodes.iter().enumerate() {
        parents.truncate(node.depth);
        if let Some(parent) = parents.last() {
            let part = totals[index].min(own[*parent]);
            own[*parent] -= part;
            own[index] = part;
        } else {
            whole += totals[index];
            own[index] = totals[index];
        }
        parents.push(index);
    }
    (whole > 0.0).then(|| own.into_iter().map(|own| own / whole).collect())
}
