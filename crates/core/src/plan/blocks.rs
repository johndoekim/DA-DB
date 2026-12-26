//! `MySQL`과 `MariaDB`의 `EXPLAIN FORMAT=JSON`, `MariaDB`의 `ANALYZE FORMAT=JSON`.
//!
//! 단계의 종류가 칸의 이름이고(`"filesort": {…}`, `"table": {…}`), 버전마다 이름이 늘어난다. 그래서 이름을 하나하나 적지 않고,
//! 묶음(`{…}`)은 단계로, 값은 그 단계의 자세한 값으로 읽는다.

use super::json::Json;
use super::{Draft, PlanDetail, Spent};

/// 단계가 아니라 값의 모음인 묶음. 안의 값을 그 단계의 값으로 편다.
const VALUE_GROUPS: [&str; 2] = ["cost_info", "r_engine_stats"];

/// 아래 단계를 담기만 하는 목록과 묶음. 단계로 보이지 않고 안의 것만 한 단계 아래에 둔다.
const HOLDERS: [&str; 5] = [
    "nested_loop",
    "inputs",
    "query_specifications",
    "subqueries",
    "query_plan",
];

type Fields = [(Box<str>, Json)];

pub(super) fn read(text: &str) -> Option<(Vec<Draft>, Vec<PlanDetail>)> {
    let Json::Object(fields) = Json::parse(text)? else {
        return None;
    };
    let mut reader = Reader::default();
    let mut facts = Vec::new();
    for (name, value) in &fields {
        match value {
            Json::Scalar(_) => facts.push(PlanDetail::new(name.clone(), value.line())),
            // 단계가 아니라 계획을 짜는 데 든 시간이다.
            Json::Object(values) if &**name == "query_optimization" => facts.extend(
                values
                    .iter()
                    .map(|(inner, value)| PlanDetail::new(format!("{name} {inner}"), value.line())),
            ),
            value => reader.child(name, value, 0),
        }
    }
    Some((reader.drafts, facts))
}

#[derive(Default)]
struct Reader {
    drafts: Vec<Draft>,
}

impl Reader {
    /// 단계 안의 묶음이나 목록.
    fn child(&mut self, name: &str, value: &Json, depth: usize) {
        match value {
            Json::Object(fields) if HOLDERS.contains(&name) && !has(fields, "operation") => {
                for (name, value) in fields {
                    self.child(name, value, depth);
                }
            }
            Json::Object(fields) => self.step(name, fields, depth),
            Json::List(items) => {
                for item in items {
                    match item {
                        // `{"table": {…}}`처럼 이름 하나만 든 묶음은 그 이름의 단계다.
                        Json::Object(fields) => match &fields[..] {
                            [(name, inner @ Json::Object(_))] => self.child(name, inner, depth),
                            fields => self.step(name, fields, depth),
                        },
                        item => self.child(name, item, depth),
                    }
                }
            }
            Json::Scalar(_) => {}
        }
    }

    fn step(&mut self, name: &str, fields: &Fields, depth: usize) {
        let mut draft = Draft::default();
        draft.node.depth = depth;
        (draft.node.operation, draft.node.target) = title(name, fields);
        let mut below: Vec<(&str, &Json)> = Vec::new();
        for (name, value) in fields {
            match value {
                Json::Object(values) if VALUE_GROUPS.contains(&&**name) => {
                    draft.node.details.extend(
                        values
                            .iter()
                            .map(|(name, value)| PlanDetail::new(name.clone(), value.line())),
                    );
                }
                Json::List(items) if !items.iter().any(|item| matches!(item, Json::Object(_))) => {
                    draft
                        .node
                        .details
                        .push(PlanDetail::new(name.clone(), value.line()));
                }
                Json::Object(_) | Json::List(_) => below.push((name, value)),
                Json::Scalar(_)
                    if matches!(&**name, "operation" | "table_name" | "access_type") => {}
                Json::Scalar(_) => {
                    draft
                        .node
                        .details
                        .push(PlanDetail::new(name.clone(), value.line()));
                }
            }
        }
        figures(&mut draft);
        // `MariaDB`는 임시 테이블을 채운 뒤에 정렬의 시간을 재기 시작한다. 바로 읽어 정렬하면 읽는 시간도 든다.
        if name == "filesort"
            && below.iter().any(|(name, _)| *name == "temporary_table")
            && let Spent::Total(sorting) = draft.time
        {
            draft.time = Spent::Own(sorting);
        }
        self.drafts.push(draft);
        for (name, value) in below {
            self.child(name, value, depth + 1);
        }
    }
}

fn has(fields: &Fields, name: &str) -> bool {
    fields.iter().any(|(field, _)| &**field == name)
}

/// 하는 일과 대상. `MySQL` 새 형식은 `operation`에 글이 있고, 나머지는 칸의 이름과 테이블을 읽는 방법이다.
fn title(name: &str, fields: &Fields) -> (Box<str>, Option<Box<str>>) {
    let text = |name: &str| {
        fields.iter().find_map(|(field, value)| match value {
            Json::Scalar(text) if &**field == name => Some(text.clone()),
            _ => None,
        })
    };
    if let Some(operation) = text("operation") {
        return (operation, None);
    }
    let name = name.replace('_', " ");
    let operation = match text("access_type") {
        Some(access) => format!("{name} ({access})"),
        None => name,
    };
    (operation.into(), text("table_name"))
}

/// 자세한 값에서 아는 이름의 수를 칸으로 옮긴다.
fn figures(draft: &mut Draft) {
    let mut take = |names: &[&str]| {
        let details = &mut draft.node.details;
        let (at, number) = names.iter().find_map(|name| {
            let at = details.iter().position(|detail| *detail.name == **name)?;
            let number: f64 = details[at].value.parse().ok()?;
            number.is_finite().then_some((at, number))
        })?;
        details.remove(at);
        Some(number)
    };
    let loops = take(&["r_loops", "actual_loops"]);
    let rows = take(&["rows", "estimated_rows", "rows_examined_per_scan"]);
    let actual_rows = take(&["r_rows", "actual_rows"]);
    // `MariaDB`의 `cost`는 테이블에서는 그 테이블의 것이고 `query_block`에서는 안의 합계다.
    let cost = take(&["query_cost", "prefix_cost", "estimated_total_cost", "cost"]);
    let total_time = take(&["r_total_time_ms"]);
    // `MariaDB`의 테이블은 읽은 시간과 조건을 본 시간을 나눠 준다.
    let table_time = take(&["r_table_time_ms"]);
    let other_time = take(&["r_other_time_ms"]);
    let last_row = take(&["actual_last_row_ms"]);
    draft.node.loops = loops;
    draft.node.rows = rows;
    draft.node.actual_rows = actual_rows;
    draft.set_cost(cost.map_or(Spent::Unknown, Spent::Total));
    draft.set_time(match (total_time, table_time, last_row, loops) {
        (Some(total), ..) => Spent::Total(total),
        (None, Some(table), ..) => Spent::Own(table + other_time.unwrap_or(0.0)),
        (None, None, Some(last), Some(loops)) => Spent::Total(last * loops),
        _ => Spent::Unknown,
    });
}
