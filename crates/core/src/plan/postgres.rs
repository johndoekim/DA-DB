//! `PostgreSQL`의 `EXPLAIN (FORMAT JSON)`.

use super::json::Json;
use super::{Draft, PlanDetail, Spent};

/// 칸이나 이름으로 따로 보이는 값.
const SHOWN: [&str; 20] = [
    "Node Type",
    "Join Type",
    "Strategy",
    "Partial Mode",
    "Operation",
    "Command",
    "Parallel Aware",
    "Scan Direction",
    "Subplan Name",
    "Parent Relationship",
    "Schema",
    "Relation Name",
    "Alias",
    "Index Name",
    "Total Cost",
    "Plan Rows",
    "Actual Total Time",
    "Actual Rows",
    "Actual Loops",
    "Plans",
];

type Fields = [(Box<str>, Json)];

pub(super) fn read(text: &str) -> Option<(Vec<Draft>, Vec<PlanDetail>)> {
    let Json::List(statements) = Json::parse(text)? else {
        return None;
    };
    let mut drafts = Vec::new();
    let mut facts = Vec::new();
    // 규칙(`CREATE RULE`)이 문장을 여럿으로 바꾸면 계획도 여럿이다.
    for statement in &statements {
        let Json::Object(fields) = statement else {
            return None;
        };
        for (name, value) in fields {
            match value {
                Json::Object(plan) if &**name == "Plan" => node(plan, 0, &mut drafts),
                // `Planning`처럼 값을 모은 묶음. 안의 값마다 하나로 편다.
                Json::Object(values) => facts.extend(
                    values
                        .iter()
                        .filter(|(inner, value)| tells(inner, value))
                        .map(|(inner, value)| {
                            PlanDetail::new(format!("{name} {inner}"), value.line())
                        }),
                ),
                value if tells(name, value) => {
                    facts.push(PlanDetail::new(name.clone(), value.line()));
                }
                _ => {}
            }
        }
    }
    Some((drafts, facts))
}

fn node(fields: &Fields, depth: usize, drafts: &mut Vec<Draft>) {
    let number = |name| get(fields, name).and_then(Json::number);
    let loops = number("Actual Loops");
    let mut draft = Draft::default();
    draft.node.depth = depth;
    draft.node.operation = operation(fields).into();
    draft.node.target = target(fields).map(Into::into);
    draft.node.rows = number("Plan Rows");
    draft.node.actual_rows = number("Actual Rows");
    draft.node.loops = loops;
    if let Some(cost) = number("Total Cost") {
        draft.set_cost(Spent::Total(cost));
    }
    if let (Some(time), Some(loops)) = (number("Actual Total Time"), loops) {
        draft.set_time(Spent::Total(time * loops));
    }
    draft.node.details = fields
        .iter()
        .filter(|(name, value)| !SHOWN.contains(&&**name) && tells(name, value))
        .map(|(name, value)| PlanDetail::new(name.clone(), value.line()))
        .collect();
    drafts.push(draft);
    if let Some(Json::List(plans)) = get(fields, "Plans") {
        for plan in plans {
            if let Json::Object(plan) = plan {
                node(plan, depth + 1, drafts);
            }
        }
    }
}

/// 보일 만한 값인지. `EXPLAIN`의 글 형식처럼 거의 모든 단계에 있는 `false`, 빈 목록, 0인 블록 수와 버린 행 수는 뺀다.
fn tells(name: &str, value: &Json) -> bool {
    match value {
        Json::Scalar(text) => match &**text {
            "false" => false,
            "0" => !(name.ends_with(" Blocks") || name.starts_with("Rows Removed")),
            _ => true,
        },
        Json::List(items) => !items.is_empty(),
        Json::Object(_) => true,
    }
}

fn get<'a>(fields: &'a Fields, name: &str) -> Option<&'a Json> {
    fields
        .iter()
        .find(|(field, _)| &**field == name)
        .map(|(_, value)| value)
}

fn text<'a>(fields: &'a Fields, name: &str) -> Option<&'a str> {
    match get(fields, name)? {
        Json::Scalar(text) => Some(text),
        Json::List(_) | Json::Object(_) => None,
    }
}

/// `psql`의 `EXPLAIN`이 쓰는 이름(`Parallel Hash Left Join`, `Partial HashAggregate`).
fn operation(fields: &Fields) -> String {
    let kind = text(fields, "Node Type").unwrap_or("?");
    let mut name = String::new();
    if let Some(subplan) = text(fields, "Subplan Name") {
        name.push_str(subplan);
        name.push_str(": ");
    }
    if let Some(mode @ ("Partial" | "Finalize")) = text(fields, "Partial Mode") {
        name.push_str(mode);
        name.push(' ');
    }
    if text(fields, "Parallel Aware") == Some("true") {
        name.push_str("Parallel ");
    }
    match (kind, text(fields, "Strategy")) {
        ("Aggregate", Some("Hashed")) => name.push_str("HashAggregate"),
        ("Aggregate", Some("Sorted")) => name.push_str("GroupAggregate"),
        ("Aggregate", Some("Mixed")) => name.push_str("MixedAggregate"),
        ("SetOp", Some("Hashed")) => name.push_str("HashSetOp"),
        ("ModifyTable", _) => name.push_str(text(fields, "Operation").unwrap_or(kind)),
        _ => match text(fields, "Join Type").filter(|join| *join != "Inner") {
            // `Hash Join`은 `Hash Left Join`, `Nested Loop`는 `Nested Loop Left Join`이 된다.
            Some(join) => {
                name.push_str(kind.strip_suffix(" Join").unwrap_or(kind));
                name.push(' ');
                name.push_str(join);
                name.push_str(" Join");
            }
            None => name.push_str(kind),
        },
    }
    if let Some(command) = text(fields, "Command") {
        name.push(' ');
        name.push_str(command);
    }
    if text(fields, "Scan Direction") == Some("Backward") {
        name.push_str(" Backward");
    }
    name
}

/// `schema.table alias (index)`. 흔한 `public`은 적지 않는다.
fn target(fields: &Fields) -> Option<String> {
    let index = text(fields, "Index Name");
    let relation = text(fields, "Relation Name");
    let mut out = String::new();
    if let Some(relation) = relation {
        if let Some(schema) = text(fields, "Schema").filter(|schema| *schema != "public") {
            out.push_str(schema);
            out.push('.');
        }
        out.push_str(relation);
    }
    if let Some(alias) = text(fields, "Alias").filter(|alias| Some(*alias) != relation) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(alias);
    }
    match index {
        Some(index) if out.is_empty() => out.push_str(index),
        Some(index) => {
            out.push_str(" (");
            out.push_str(index);
            out.push(')');
        }
        None => {}
    }
    (!out.is_empty()).then_some(out)
}
