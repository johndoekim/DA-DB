//! 단계마다 행 하나로 오는 계획: `SQLite`의 `EXPLAIN QUERY PLAN`과 SQL Server의 `SHOWPLAN_ALL`·`STATISTICS PROFILE`.

use super::{Draft, PlanDetail, Spent, text_of};
use crate::result::ResultRows;
use crate::value::Value;

/// 이름으로 찾은 열.
struct Columns<'a> {
    rows: &'a ResultRows,
}

impl<'a> Columns<'a> {
    fn find(&self, name: &str) -> Option<usize> {
        self.rows
            .columns()
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    }

    fn text(&self, row: usize, col: Option<usize>) -> Option<&'a str> {
        text_of(self.rows.cell(row, col?)?).map(str::trim)
    }

    fn number(&self, row: usize, col: Option<usize>) -> Option<f64> {
        match self.rows.cell(row, col?)? {
            #[expect(
                clippy::cast_precision_loss,
                reason = "행 수와 번호다. 2^53을 넘지 않는다"
            )]
            Value::Int(number) => Some(*number as f64),
            Value::Float(number) => Some(*number),
            Value::Decimal(text) => text.parse().ok(),
            _ => None,
        }
        .filter(|number| number.is_finite())
    }

    /// 자세한 값으로 보일 글. 비었거나 `false`면 알려 주는 것이 없어 `None`이다.
    fn shown(&self, row: usize, col: usize) -> Option<String> {
        if let Some(text) = self.text(row, Some(col)) {
            return (!text.is_empty()).then(|| text.to_owned());
        }
        match self.rows.cell(row, col)? {
            Value::Bool(value) => value.then(|| value.to_string()),
            _ => self.number(row, Some(col)).map(|number| number.to_string()),
        }
    }

    fn id(&self, row: usize, col: Option<usize>) -> Option<i64> {
        match self.rows.cell(row, col?)? {
            Value::Int(id) => Some(*id),
            _ => None,
        }
    }
}

/// 부모의 번호로 깊이를 찾는다. 행은 부모가 자식보다 먼저 온다.
#[derive(Default)]
struct Depths {
    /// 지금 자리까지의 부모들(번호). 자리가 깊이다.
    path: Vec<i64>,
}

impl Depths {
    fn enter(&mut self, id: i64, parent: i64) -> usize {
        let depth = self
            .path
            .iter()
            .rposition(|above| *above == parent)
            .map_or(0, |at| at + 1);
        self.path.truncate(depth);
        self.path.push(id);
        depth
    }
}

pub(super) fn read_sqlite(rows: &ResultRows) -> Option<Vec<Draft>> {
    let columns = Columns { rows };
    let (id, parent) = (columns.find("id")?, columns.find("parent")?);
    let detail = Some(columns.find("detail")?);
    let mut depths = Depths::default();
    (0..rows.row_count())
        .map(|row| {
            let mut draft = Draft::default();
            draft.node.depth =
                depths.enter(columns.id(row, Some(id))?, columns.id(row, Some(parent))?);
            draft.node.operation = columns.text(row, detail)?.into();
            Some(draft)
        })
        .collect()
}

/// 칸으로 보이거나, 이미 보인 글에 든 열.
const SHOWN: [&str; 13] = [
    "StmtText",
    "StmtId",
    "NodeId",
    "Parent",
    "PhysicalOp",
    "LogicalOp",
    "Argument",
    "EstimateRows",
    "TotalSubtreeCost",
    "Type",
    "EstimateExecutions",
    "Rows",
    "Executes",
];

pub(super) fn read_sqlserver(rows: &ResultRows) -> Option<Vec<Draft>> {
    let columns = Columns { rows };
    let (node, parent) = (columns.find("NodeId")?, columns.find("Parent")?);
    let statement = columns.find("StmtId")?;
    let text = Some(columns.find("StmtText")?);
    let [
        physical,
        logical,
        argument,
        estimate,
        cost,
        actual,
        executes,
    ] = [
        "PhysicalOp",
        "LogicalOp",
        "Argument",
        "EstimateRows",
        "TotalSubtreeCost",
        "Rows",
        "Executes",
    ]
    .map(|name| columns.find(name));
    let mut depths = Depths::default();
    let mut current = None;
    (0..rows.row_count())
        .map(|row| {
            let id = columns.id(row, Some(statement))?;
            if current.replace(id) != Some(id) {
                // 문장마다 번호를 새로 매길 수 있다.
                depths = Depths::default();
            }
            let mut draft = Draft::default();
            draft.node.depth =
                depths.enter(columns.id(row, Some(node))?, columns.id(row, Some(parent))?);
            match (columns.text(row, physical), columns.text(row, logical)) {
                (Some(physical), Some(logical)) if physical != logical => {
                    draft.node.operation = format!("{physical} ({logical})").into();
                }
                (Some(physical), _) => draft.node.operation = physical.into(),
                // 문장 자신의 행이다. 글이 길 수 있어 첫 줄만 쓴다.
                (None, _) => {
                    let whole = columns.text(row, text)?;
                    draft.node.operation = whole.lines().next().unwrap_or(whole).into();
                }
            }
            // 문장 자신의 행에는 번호가 들어 있다.
            let argument = columns.text(row, argument);
            if let Some(argument) = argument.filter(|_| columns.text(row, physical).is_some()) {
                draft.node.target = object_of(argument).map(Into::into);
                draft
                    .node
                    .details
                    .push(PlanDetail::new("Argument", argument));
            }
            draft.node.rows = columns.number(row, estimate);
            draft.set_cost(
                columns
                    .number(row, cost)
                    .map_or(Spent::Unknown, Spent::Total),
            );
            // `Compute Scalar`는 셈을 위 단계로 미뤄, 돌았어도 0번에 0행으로 온다. 모르는 것으로 둔다.
            let counted = columns.text(row, physical) != Some("Compute Scalar");
            let loops = columns
                .number(row, executes)
                .filter(|loops| counted || *loops > 0.0);
            draft.node.loops = loops;
            // 모든 횟수를 합친 행 수로 온다. 어림한 값과 견줄 수 있게 한 번의 수로 바꾼다.
            draft.node.actual_rows = loops.and_then(|loops| {
                let rows = columns.number(row, actual)?;
                Some(if loops > 0.0 { rows / loops } else { rows })
            });
            for (col, column) in rows.columns().iter().enumerate() {
                if SHOWN.contains(&&*column.name) {
                    continue;
                }
                if let Some(value) = columns.shown(row, col) {
                    let detail = PlanDetail::new(column.name.clone(), value);
                    draft.node.details.push(detail);
                }
            }
            Some(draft)
        })
        .collect()
}

/// `OBJECT:([db].[dbo].[orders].[pk] AS [o]), SEEK:(…)`에서 테이블과 인덱스. DB와 스키마 이름은 뺀다.
fn object_of(argument: &str) -> Option<String> {
    let inside = argument.strip_prefix("OBJECT:(")?;
    let end = inside.find("])")? + 1;
    let (path, alias) = match inside[..end].split_once(" AS ") {
        Some((path, alias)) => (path, Some(alias)),
        None => (&inside[..end], None),
    };
    let names: Vec<&str> = path
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split("].[")
        .collect();
    let mut out = (*names.get(2).or(names.last())?).to_owned();
    if let Some(alias) = alias {
        out.push(' ');
        out.push_str(alias.trim_matches(['[', ']']));
    }
    if let Some(index) = names.get(3) {
        out.push_str(" (");
        out.push_str(index);
        out.push(')');
    }
    Some(out)
}
