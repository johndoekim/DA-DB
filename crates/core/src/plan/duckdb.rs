//! `DuckDB`의 `EXPLAIN (FORMAT json)`과 `EXPLAIN (ANALYZE, FORMAT json)`(#186).
//!
//! 실행하지 않은 계획은 단계의 목록이고, 실행한 계획은 단계의 목록(`operator`)이 든 묶음이다. 단계의 시간은 아래 단계의 것을 뺀
//! 초이고, 여러 스레드가 쓴 시간을 더한 것이다.

use super::json::Json;
use super::{Draft, PlanDetail, Spent};

/// 칸으로 따로 보이는 값.
const SHOWN: [&str; 2] = ["Table", "Estimated Cardinality"];

/// 문장이 아니라 계획을 재느라 엔진이 덧붙인 단계. `EXECUTE`는 준비한 문장으로 실행하면 붙는다.
const WRAPPERS: [&str; 3] = ["RESULT_COLLECTOR", "EXECUTE", "EXPLAIN_ANALYZE"];

/// 실행한 계획 전체에 대한 값의 단위.
#[derive(Clone, Copy)]
enum Unit {
    Seconds,
    Count,
}

/// 실행한 계획 전체에 대한 값: 묶음, 이름, 보일 이름. 나머지는 최적화 단계마다의 시간처럼 엔진 안의 값이다.
const FACTS: [(&str, &str, &str, Unit); 5] = [
    ("query", "total_time", "Total Time", Unit::Seconds),
    ("query", "cpu_time", "CPU Time", Unit::Seconds),
    ("query", "total_rows_scanned", "Rows Scanned", Unit::Count),
    ("io", "total_bytes_read", "Bytes Read", Unit::Count),
    (
        "system",
        "total_bytes_spilled",
        "Bytes Spilled",
        Unit::Count,
    ),
];

type Fields = [(Box<str>, Json)];

pub(super) fn read(text: &str) -> Option<(Vec<Draft>, Vec<PlanDetail>)> {
    let mut drafts = Vec::new();
    let mut facts = Vec::new();
    match Json::parse(text)? {
        Json::List(nodes) => all(&nodes, 0, &mut drafts),
        Json::Object(fields) => {
            let Json::List(nodes) = get(&fields, "operator")? else {
                return None;
            };
            all(nodes, 0, &mut drafts);
            facts.extend(FACTS.iter().filter_map(|(group, field, shown, unit)| {
                let Json::Object(group) = get(&fields, group)? else {
                    return None;
                };
                let value = get(group, field)?;
                let number = value.number().filter(|number| *number > 0.0)?;
                let text = match unit {
                    Unit::Seconds => format!("{:.3} ms", number * 1_000.0),
                    Unit::Count => value.line(),
                };
                Some(PlanDetail::new(*shown, text))
            }));
        }
        Json::Scalar(_) => return None,
    }
    Some((drafts, facts))
}

fn all(plans: &[Json], depth: usize, drafts: &mut Vec<Draft>) {
    for plan in plans {
        node(plan, depth, drafts);
    }
}

fn node(plan: &Json, depth: usize, drafts: &mut Vec<Draft>) {
    let Json::Object(fields) = plan else {
        return;
    };
    let name = get(fields, "name").map_or_else(String::new, Json::line);
    let wrapper = WRAPPERS.contains(&&*name);
    if !wrapper {
        drafts.push(draft(name, fields, depth));
    }
    if let Some(Json::List(children)) = get(fields, "children") {
        all(children, depth + usize::from(!wrapper), drafts);
    }
}

fn draft(name: String, fields: &Fields, depth: usize) -> Draft {
    let about: &Fields = match get(fields, "extra_info") {
        Some(Json::Object(about)) => about,
        _ => &[],
    };
    let mut draft = Draft::default();
    draft.node.depth = depth;
    draft.node.operation = name.into();
    draft.node.target = get(about, "Table").map(|table| table.line().into());
    draft.node.rows = get(about, "Estimated Cardinality").and_then(Json::number);
    draft.node.actual_rows = get(fields, "intermediate_rows").and_then(Json::number);
    if let Some(seconds) = get(fields, "timing").and_then(Json::number) {
        draft.set_time(Spent::Own(seconds * 1_000.0));
    }
    draft.node.details = about
        .iter()
        .filter(|(name, _)| !SHOWN.contains(&&**name))
        .map(|(name, value)| PlanDetail::new(name.clone(), value.line()))
        .collect();
    draft
}

fn get<'a>(fields: &'a Fields, name: &str) -> Option<&'a Json> {
    fields
        .iter()
        .find(|(field, _)| &**field == name)
        .map(|(_, value)| value)
}
