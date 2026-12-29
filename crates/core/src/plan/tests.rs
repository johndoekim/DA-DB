//! 서버가 실제로 준 계획을 줄인 글로, 읽은 단계와 비중을 확인한다. 서버와 맞는지는 드라이버의 통합 테스트가 본다.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::result::{ColumnInfo, ColumnKind, ResultChunk};

fn rows(columns: &[&str], values: Vec<Value>) -> ResultRows {
    let infos: Arc<[ColumnInfo]> = columns
        .iter()
        .map(|name| ColumnInfo::new(*name, "", ColumnKind::Text))
        .collect();
    let mut rows = ResultRows::new(infos);
    rows.push_chunk(ResultChunk::new(columns.len(), values).unwrap())
        .unwrap();
    rows
}

/// 줄마다 행 하나인 글.
fn lines(text: &str) -> ResultRows {
    rows(
        &["QUERY PLAN"],
        text.lines().map(|line| Value::Text(line.into())).collect(),
    )
}

fn read(text: &str, dialect: SqlDialect) -> QueryPlan {
    QueryPlan::read(&lines(text), dialect).expect("읽어야 한다")
}

/// `깊이 하는 일 [대상]`.
fn steps(plan: &QueryPlan) -> Vec<String> {
    plan.nodes
        .iter()
        .map(|node| {
            let mut line = format!("{} {}", node.depth, node.operation);
            if let Some(target) = &node.target {
                write!(line, " [{target}]").unwrap();
            }
            line
        })
        .collect()
}

/// 비중(반올림한 퍼센트).
fn percents(plan: &QueryPlan) -> Vec<i64> {
    plan.nodes
        .iter()
        .map(|node| {
            let percent = node.share.expect("비중이 있어야 한다") * 100.0;
            #[expect(clippy::cast_possible_truncation, reason = "0~100이다")]
            let percent = percent.round() as i64;
            percent
        })
        .collect()
}

fn detail<'a>(node: &'a PlanNode, name: &str) -> Option<&'a str> {
    node.details
        .iter()
        .find(|detail| &*detail.name == name)
        .map(|detail| &*detail.value)
}

const POSTGRES: &str = r#"[
  {
    "Plan": {
      "Node Type": "Sort",
      "Parallel Aware": false,
      "Async Capable": false,
      "Startup Cost": 90.0,
      "Total Cost": 100.0,
      "Plan Rows": 10,
      "Plan Width": 40,
      "Actual Startup Time": 1.9,
      "Actual Total Time": 2.0,
      "Actual Rows": 8,
      "Actual Loops": 1,
      "Output": ["o.id", "(count(*))"],
      "Sort Key": ["o.id", "(count(*)) DESC"],
      "Sort Method": "quicksort",
      "Shared Hit Blocks": 4,
      "Shared Read Blocks": 0,
      "Plans": [
        {
          "Node Type": "Aggregate",
          "Strategy": "Hashed",
          "Partial Mode": "Simple",
          "Parent Relationship": "Outer",
          "Parallel Aware": false,
          "Total Cost": 80.0,
          "Plan Rows": 10,
          "Actual Total Time": 1.8,
          "Actual Rows": 8,
          "Actual Loops": 1,
          "Plans": [
            {
              "Node Type": "Hash Join",
              "Parent Relationship": "Outer",
              "Parallel Aware": false,
              "Join Type": "Left",
              "Total Cost": 60.0,
              "Plan Rows": 100,
              "Actual Total Time": 1.0,
              "Actual Rows": 90,
              "Actual Loops": 1,
              "Hash Cond": "(o.id = i.order_id)",
              "Plans": [
                {
                  "Node Type": "Seq Scan",
                  "Parallel Aware": false,
                  "Relation Name": "orders",
                  "Schema": "public",
                  "Alias": "o",
                  "Total Cost": 20.0,
                  "Plan Rows": 50,
                  "Actual Total Time": 0.2,
                  "Actual Rows": 50,
                  "Actual Loops": 1
                },
                {
                  "Node Type": "Index Scan",
                  "Parallel Aware": false,
                  "Scan Direction": "Backward",
                  "Index Name": "items_pk",
                  "Relation Name": "items",
                  "Schema": "shop",
                  "Alias": "items",
                  "Total Cost": 5.0,
                  "Plan Rows": 1,
                  "Actual Total Time": 0.01,
                  "Actual Rows": 2,
                  "Actual Loops": 50
                }
              ]
            }
          ]
        }
      ]
    },
    "Planning": {"Shared Hit Blocks": 7, "Shared Read Blocks": 0},
    "Planning Time": 0.25,
    "Triggers": [],
    "Execution Time": 2.4
  }
]"#;

#[test]
fn postgres_steps_have_names_targets_and_figures() {
    let plan = read(POSTGRES, SqlDialect::Postgres);
    assert_eq!(
        steps(&plan),
        [
            "0 Sort",
            "1 HashAggregate",
            "2 Hash Left Join",
            "3 Seq Scan [orders o]",
            "3 Index Scan Backward [shop.items (items_pk)]",
        ]
    );
    let index = &plan.nodes[4];
    assert_eq!(index.rows, Some(1.0));
    assert_eq!(index.actual_rows, Some(2.0));
    assert_eq!(index.loops, Some(50.0));
    // 서버의 시간은 한 번의 평균이다. 모든 횟수를 합친 시간을 보인다.
    assert_eq!(index.time_ms, Some(0.5));
    assert_eq!(
        detail(&plan.nodes[0], "Sort Key"),
        Some("o.id, (count(*)) DESC")
    );
    assert_eq!(
        detail(&plan.nodes[2], "Hash Cond"),
        Some("(o.id = i.order_id)")
    );
    // 칸으로 보인 값과 `false`는 되풀이하지 않는다.
    assert_eq!(detail(&plan.nodes[0], "Total Cost"), None);
    assert_eq!(detail(&plan.nodes[0], "Async Capable"), None);
    // `EXPLAIN`의 글 형식처럼 0인 블록 수는 보이지 않는다.
    assert_eq!(detail(&plan.nodes[0], "Shared Hit Blocks"), Some("4"));
    assert_eq!(detail(&plan.nodes[0], "Shared Read Blocks"), None);
    assert_eq!(
        plan.facts,
        [
            PlanDetail::new("Planning Shared Hit Blocks", "7"),
            PlanDetail::new("Planning Time", "0.25"),
            PlanDetail::new("Execution Time", "2.4")
        ]
    );
}

#[test]
fn share_is_what_each_step_spent_itself() {
    // 2.0 ms 가운데: 정렬 0.2, 집계 0.8, 조인 1.0-0.2-0.5=0.3, 스캔 0.2, 인덱스 0.5.
    let plan = read(POSTGRES, SqlDialect::Postgres);
    assert_eq!(plan.share_of, Some(ShareOf::Time));
    assert_eq!(percents(&plan), [10, 40, 15, 10, 25]);

    // 실행하지 않은 계획은 비용으로 센다.
    let estimate = POSTGRES
        .split_inclusive('\n')
        .filter(|line| !line.contains("Actual"))
        .collect::<String>();
    // 칸을 지워 남은 마지막 쉼표를 없앤다.
    let estimate = estimate.replace("\"Plan Rows\": 50,\n", "\"Plan Rows\": 50\n");
    let estimate = estimate.replace("\"Plan Rows\": 1,\n", "\"Plan Rows\": 1\n");
    let plan = read(&estimate, SqlDialect::Postgres);
    assert_eq!(plan.share_of, Some(ShareOf::Cost));
    assert_eq!(percents(&plan), [20, 20, 35, 20, 5]);
    assert_eq!(plan.nodes[0].actual_rows, None);
}

#[test]
fn share_never_leaves_the_range_when_below_exceeds_above() {
    // `LIMIT`은 아래를 다 읽지 않아 비용이 아래보다 작다.
    let plan = read(
        "-> Limit: 1 row(s)  (cost=2 rows=1)\n    -> Sort: t.a  (cost=100 rows=9)\n        -> Table scan on t  (cost=60 rows=9)",
        SqlDialect::MySql,
    );
    assert_eq!(percents(&plan), [0, 0, 100]);
}

#[test]
fn postgres_names_match_what_explain_prints() {
    let cases = [
        (
            r#""Node Type":"Nested Loop","Join Type":"Inner""#,
            "Nested Loop",
        ),
        (
            r#""Node Type":"Nested Loop","Join Type":"Left""#,
            "Nested Loop Left Join",
        ),
        (
            r#""Node Type":"Hash Join","Join Type":"Inner""#,
            "Hash Join",
        ),
        (
            r#""Node Type":"Merge Join","Join Type":"Full""#,
            "Merge Full Join",
        ),
        (
            r#""Node Type":"Hash Join","Join Type":"Anti""#,
            "Hash Anti Join",
        ),
        (r#""Node Type":"Aggregate","Strategy":"Plain""#, "Aggregate"),
        (
            r#""Node Type":"Aggregate","Strategy":"Sorted","Partial Mode":"Finalize""#,
            "Finalize GroupAggregate",
        ),
        (
            r#""Node Type":"Aggregate","Strategy":"Hashed","Partial Mode":"Partial""#,
            "Partial HashAggregate",
        ),
        (
            r#""Node Type":"Seq Scan","Parallel Aware":true,"Relation Name":"t","Alias":"t""#,
            "Parallel Seq Scan",
        ),
        (
            r#""Node Type":"SetOp","Strategy":"Hashed","Command":"Except""#,
            "HashSetOp Except",
        ),
        (
            r#""Node Type":"ModifyTable","Operation":"Delete""#,
            "Delete",
        ),
        (
            r#""Node Type":"Result","Subplan Name":"InitPlan 1""#,
            "InitPlan 1: Result",
        ),
        // 모르는 단계도 이름 그대로 보인다.
        (r#""Node Type":"Brand New Scan""#, "Brand New Scan"),
    ];
    for (fields, expected) in cases {
        let plan = read(
            &format!("[{{\"Plan\":{{{fields}}}}}]"),
            SqlDialect::Postgres,
        );
        assert_eq!(&*plan.nodes[0].operation, expected);
        assert_eq!(plan.share_of, None, "비용도 시간도 없다");
    }
}

const TREE: &str = "\
-> Sort: o.id  (actual time=1.8..2 rows=3 loops=1)
    -> Stream results  (cost=9 rows=6) (actual time=0.2..1.6 rows=3 loops=1)
        -> Nested loop inner join  (cost=8 rows=6) (actual time=0.1..1.5 rows=3 loops=1)
            -> Filter: (o.note = 'a
b')  (cost=2 rows=2) (actual time=0.05..0.5 rows=2 loops=1)
                -> Table scan on o  (cost=1 rows=9) (actual time=0.05..0.4 rows=9 loops=1)
            -> Index lookup on i using fk (order_id=o.id)  (cost=0.5 rows=3) (actual time=0.1..0.4 rows=1.5 loops=2)
        -> Select #2 (subquery in projection; run only once)
            -> Rows fetched before execution  (cost=0..0 rows=1) (never executed)";

#[test]
fn mysql_tree_is_read_with_wrapped_lines_and_unexecuted_steps() {
    let plan = read(TREE, SqlDialect::MySql);
    assert_eq!(
        steps(&plan),
        [
            "0 Sort: o.id",
            "1 Stream results",
            "2 Nested loop inner join",
            "3 Filter: (o.note = 'a b')",
            "4 Table scan on o",
            "3 Index lookup on i using fk (order_id=o.id)",
            "2 Select #2 (subquery in projection; run only once)",
            "3 Rows fetched before execution",
        ]
    );
    let lookup = &plan.nodes[5];
    assert_eq!(
        (
            lookup.cost,
            lookup.rows,
            lookup.actual_rows,
            lookup.loops,
            lookup.time_ms
        ),
        (Some(0.5), Some(3.0), Some(1.5), Some(2.0), Some(0.8))
    );
    assert_eq!(plan.nodes[0].cost, None);
    assert_eq!(plan.nodes[7].loops, Some(0.0));
    assert_eq!(plan.nodes[7].time_ms, None);
    // 2.0 가운데: 0.4, 0.1, 0.2, 0.1, 0.4, 0.8, 0, 0.
    assert_eq!(percents(&plan), [20, 5, 10, 5, 20, 40, 0, 0]);
}

const MARIADB: &str = r#"{
  "query_optimization": {"r_total_time_ms": 0.1},
  "query_block": {
    "select_id": 1,
    "cost": 0.04,
    "r_loops": 1,
    "r_total_time_ms": 2.0,
    "filesort": {
      "sort_key": "o.`id`",
      "r_loops": 1,
      "r_total_time_ms": 0.5,
      "temporary_table": {
        "nested_loop": [
          {
            "table": {
              "table_name": "o",
              "access_type": "ALL",
              "possible_keys": ["PRIMARY", "ix_o"],
              "loops": 1,
              "r_loops": 1,
              "rows": 9,
              "r_rows": 8,
              "cost": 0.01,
              "r_table_time_ms": 0.6,
              "r_other_time_ms": 0.2,
              "r_engine_stats": {"pages_accessed": 3},
              "attached_condition": "o.a > 1"
            }
          },
          {
            "table": {
              "table_name": "i",
              "access_type": "ref",
              "key": "fk",
              "r_loops": 8,
              "rows": 2,
              "r_rows": 1.5,
              "cost": 0.02,
              "r_table_time_ms": 0.3
            }
          }
        ]
      }
    }
  }
}"#;

#[test]
fn mariadb_blocks_become_steps() {
    let plan = read(MARIADB, SqlDialect::MySql);
    assert_eq!(
        steps(&plan),
        [
            "0 query block",
            "1 filesort",
            "2 temporary table",
            "3 table (ALL) [o]",
            "3 table (ref) [i]",
        ]
    );
    assert_eq!(
        plan.facts,
        [PlanDetail::new("query_optimization r_total_time_ms", "0.1")]
    );
    let table = &plan.nodes[3];
    assert_eq!(
        (table.rows, table.actual_rows, table.loops, table.time_ms),
        (Some(9.0), Some(8.0), Some(1.0), Some(0.8))
    );
    // 2.0 ms 가운데 정렬 0.5, 테이블 0.8과 0.3, 나머지 0.4. 정렬의 시간에는 임시 테이블을 채운 시간이 없다.
    assert_eq!(percents(&plan), [20, 25, 0, 40, 15]);
    assert_eq!(detail(table, "possible_keys"), Some("PRIMARY, ix_o"));
    assert_eq!(detail(table, "pages_accessed"), Some("3"));
    assert_eq!(detail(table, "attached_condition"), Some("o.a > 1"));
}

#[test]
fn mysql_json_of_a_write_is_read() {
    let plan = read(
        r#"{"query_block": {"select_id": 1, "table": {"update": true, "table_name": "t",
            "access_type": "range", "key": "PRIMARY", "rows_examined_per_scan": 3, "filtered": "100.00",
            "cost_info": {"prefix_cost": "1.35"}, "attached_condition": "(`t`.`id` < 4)"}}}"#,
        SqlDialect::MySql,
    );
    assert_eq!(steps(&plan), ["0 query block", "1 table (range) [t]"]);
    assert_eq!(plan.nodes[1].rows, Some(3.0));
    assert_eq!(plan.nodes[1].cost, Some(1.35));
    assert_eq!(detail(&plan.nodes[1], "key"), Some("PRIMARY"));
}

#[test]
fn sqlite_rows_follow_their_parent() {
    let int = Value::Int;
    let text = |text: &str| Value::Text(text.into());
    let plan = QueryPlan::read(
        &rows(
            &["id", "parent", "notused", "detail"],
            vec![
                int(4),
                int(0),
                int(216),
                text("SCAN o"),
                int(9),
                int(0),
                int(45),
                text("SEARCH i USING INDEX fk (order_id=?)"),
                int(14),
                int(0),
                int(0),
                text("CORRELATED SCALAR SUBQUERY 1"),
                int(19),
                int(14),
                int(53),
                text("SEARCH u USING INTEGER PRIMARY KEY (rowid=?)"),
                int(40),
                int(0),
                int(0),
                text("USE TEMP B-TREE FOR ORDER BY"),
            ],
        ),
        SqlDialect::Sqlite,
    )
    .unwrap();
    assert_eq!(
        steps(&plan),
        [
            "0 SCAN o",
            "0 SEARCH i USING INDEX fk (order_id=?)",
            "0 CORRELATED SCALAR SUBQUERY 1",
            "1 SEARCH u USING INTEGER PRIMARY KEY (rowid=?)",
            "0 USE TEMP B-TREE FOR ORDER BY",
        ]
    );
    assert_eq!(plan.share_of, None);
    assert_eq!(plan.nodes[0].share, None);
}

/// 실행한 계획의 시간은 단계만의 초이고, 재느라 덧붙은 단계는 보이지 않는다(#186).
#[test]
fn duckdb_plans_are_read() {
    let answer = |kind: &str, text: &str| {
        let plan = rows(
            &["explain_key", "explain_value"],
            vec![Value::Text(kind.into()), Value::Text(text.into())],
        );
        QueryPlan::read(&plan, SqlDialect::DuckDb)
    };
    let plan = answer(
        "physical_plan",
        r#"[{"name": "HASH_JOIN", "children": [
            {"name": "SEQ_SCAN", "children": [], "extra_info": {"Table": "shop.main.o", "Projections": ["cid", "amt"], "Filters": "(amt > 10)", "Estimated Cardinality": "1000"}},
            {"name": "SEQ_SCAN", "children": [], "extra_info": {"Table": "shop.main.c", "Estimated Cardinality": "100"}}],
            "extra_info": {"Join Type": "INNER", "Estimated Cardinality": "1020"}}]"#,
    )
    .expect("읽어야 한다");
    assert_eq!(
        steps(&plan),
        [
            "0 HASH_JOIN",
            "1 SEQ_SCAN [shop.main.o]",
            "1 SEQ_SCAN [shop.main.c]"
        ]
    );
    assert_eq!(plan.nodes[1].rows, Some(1000.0));
    assert_eq!(plan.nodes[1].actual_rows, None);
    assert_eq!(detail(&plan.nodes[1], "Projections"), Some("cid, amt"));
    assert_eq!(detail(&plan.nodes[1], "Table"), None, "대상으로 보인다");
    assert_eq!(plan.share_of, None);

    let plan = answer(
        "analyzed_plan",
        r#"{"io": {"total_bytes_read": 0}, "operator": [{"extra_info": {}, "intermediate_rows": 0, "name": "RESULT_COLLECTOR", "timing": 0.0, "children": [
            {"extra_info": {}, "intermediate_rows": 0, "name": "EXECUTE", "timing": 0.0, "children": [
            {"extra_info": {}, "intermediate_rows": 0, "name": "EXPLAIN_ANALYZE", "timing": 2e-7, "children": [
            {"extra_info": {"Estimated Cardinality": "5"}, "intermediate_rows": 5, "name": "TOP_N", "timing": 0.001, "children": [
            {"extra_info": {"Table": "shop.main.o"}, "intermediate_rows": 4989, "name": "SEQ_SCAN", "timing": 0.003, "children": []}]}]}]}]}],
            "query": {"cpu_time": 0.004, "total_time": 0.0105, "total_rows_scanned": 5000}}"#,
    )
    .expect("읽어야 한다");
    assert_eq!(steps(&plan), ["0 TOP_N", "1 SEQ_SCAN [shop.main.o]"]);
    assert_eq!(plan.nodes[1].actual_rows, Some(4989.0));
    assert_eq!(percents(&plan), [25, 75]);
    let facts: Vec<(&str, &str)> = plan
        .facts
        .iter()
        .map(|fact| (&*fact.name, &*fact.value))
        .collect();
    assert_eq!(
        facts,
        [
            ("Total Time", "10.500 ms"),
            ("CPU Time", "4.000 ms"),
            ("Rows Scanned", "5000"),
        ]
    );
    for broken in ["", "3", "{}", r#"{"operator": 1}"#, "상자 그림"] {
        assert!(answer("physical_plan", broken).is_none(), "{broken}");
    }
}

/// SQL Server의 행. 쓰지 않는 열은 뺐다.
fn sqlserver() -> ResultRows {
    let int = Value::Int;
    let float = Value::Float;
    let text = |text: &str| Value::Text(text.into());
    let null = || Value::Null;
    rows(
        &[
            "Rows",
            "Executes",
            "StmtText",
            "StmtId",
            "NodeId",
            "Parent",
            "PhysicalOp",
            "LogicalOp",
            "Argument",
            "DefinedValues",
            "EstimateRows",
            "EstimateIO",
            "TotalSubtreeCost",
            "Type",
            "Parallel",
        ],
        vec![
            int(4),
            int(1),
            text("select *\n from o join i on 1=1"),
            int(1),
            int(1),
            int(0),
            null(),
            null(),
            null(),
            null(),
            float(3.0),
            null(),
            float(0.5),
            text("SELECT"),
            Value::Bool(false),
            int(4),
            int(1),
            text("  |--Nested Loops(Inner Join)"),
            int(1),
            int(2),
            int(1),
            text("Nested Loops"),
            text("Inner Join"),
            text("OUTER REFERENCES:([o].[id])"),
            null(),
            float(3.0),
            float(0.0),
            float(0.5),
            text("PLAN_ROW"),
            Value::Bool(false),
            int(2),
            int(1),
            text("       |--Clustered Index Scan"),
            int(1),
            int(3),
            int(2),
            text("Clustered Index Scan"),
            text("Clustered Index Scan"),
            text("OBJECT:([my db].[dbo].[orders].[PK_orders] AS [o]), WHERE:([o].[a]>(1))"),
            text("[o].[id]"),
            float(2.0),
            float(0.25),
            float(0.1),
            text("PLAN_ROW"),
            Value::Bool(true),
            int(4),
            int(2),
            text("       |--Table Scan"),
            int(1),
            int(4),
            int(2),
            text("Table Scan"),
            text("Table Scan"),
            text("OBJECT:([my db].[sales].[items])"),
            null(),
            float(1.5),
            float(0.25),
            float(0.3),
            text("PLAN_ROW"),
            Value::Null,
            int(0),
            int(0),
            text("       |--Compute Scalar"),
            int(1),
            int(5),
            int(2),
            text("Compute Scalar"),
            text("Compute Scalar"),
            null(),
            null(),
            float(3.0),
            null(),
            float(0.0),
            text("PLAN_ROW"),
            Value::Null,
        ],
    )
}

#[test]
fn sqlserver_rows_have_objects_and_rows_per_run() {
    let plan = QueryPlan::read(&sqlserver(), SqlDialect::SqlServer).unwrap();
    assert_eq!(
        steps(&plan),
        [
            "0 select *",
            "1 Nested Loops (Inner Join)",
            "2 Clustered Index Scan [orders o (PK_orders)]",
            "2 Table Scan [items]",
            "2 Compute Scalar",
        ]
    );
    // 서버는 두 번 돌아 나온 4행을 합쳐 알려 준다.
    assert_eq!(plan.nodes[3].actual_rows, Some(2.0));
    assert_eq!(plan.nodes[3].loops, Some(2.0));
    assert_eq!(detail(&plan.nodes[2], "EstimateIO"), Some("0.25"));
    assert_eq!(detail(&plan.nodes[1], "DefinedValues"), None);
    assert_eq!(detail(&plan.nodes[1], "Parallel"), None);
    assert_eq!(detail(&plan.nodes[2], "Parallel"), Some("true"));
    assert_eq!(plan.share_of, Some(ShareOf::Cost));
    assert_eq!(percents(&plan), [0, 20, 20, 60, 0]);
    // 서버가 셈을 미룬 단계는 돌았어도 0번으로 온다. 돌지 않은 것으로 보이지 않게 모르는 것으로 둔다.
    assert_eq!(
        (plan.nodes[4].loops, plan.nodes[4].actual_rows),
        (None, None)
    );
}

#[test]
fn broken_or_unknown_answers_are_not_read_and_do_not_panic() {
    for (text, dialect) in [
        (POSTGRES, SqlDialect::Postgres),
        (TREE, SqlDialect::MySql),
        (MARIADB, SqlDialect::MySql),
    ] {
        for (at, _) in text.char_indices() {
            let _ = QueryPlan::read(&lines(&text[..at]), dialect);
            let _ = QueryPlan::read(&lines(&text[at..]), dialect);
        }
    }
    let unknown = [
        ("", SqlDialect::Postgres),
        ("[]", SqlDialect::Postgres),
        ("[{}]", SqlDialect::Postgres),
        ("Seq Scan on t", SqlDialect::Postgres),
        ("{}", SqlDialect::MySql),
        ("<not executable by iterator executor>", SqlDialect::MySql),
        ("no such columns", SqlDialect::Sqlite),
        ("no such columns", SqlDialect::SqlServer),
    ];
    for (text, dialect) in unknown {
        assert_eq!(QueryPlan::read(&lines(text), dialect), None, "{text}");
    }
    // 행이 하나도 없는 답.
    for dialect in [
        SqlDialect::Postgres,
        SqlDialect::MySql,
        SqlDialect::Sqlite,
        SqlDialect::SqlServer,
    ] {
        assert_eq!(QueryPlan::read(&rows(&["a"], Vec::new()), dialect), None);
    }
    // 너무 깊은 답.
    let deep = format!(
        "[{{\"Plan\":{}{}}}]",
        "{\"Node Type\":\"Result\",\"Plans\":[".repeat(50_000),
        "]}".repeat(50_000)
    );
    assert_eq!(QueryPlan::read(&lines(&deep), SqlDialect::Postgres), None);
}

#[test]
fn a_plan_with_too_many_steps_is_left_as_rows() {
    let tree = |steps: usize| {
        let mut text = String::from("-> Append  (cost=1 rows=1)");
        for _ in 1..steps {
            text.push_str("\n    -> Table scan on t  (cost=1 rows=1)");
        }
        text
    };
    assert_eq!(
        read(&tree(MOST_NODES), SqlDialect::MySql).nodes.len(),
        MOST_NODES
    );
    assert_eq!(
        QueryPlan::read(&lines(&tree(MOST_NODES + 1)), SqlDialect::MySql),
        None
    );
}

/// 가장 큰 계획을 읽는 시간. `cargo test --release … -- --ignored --nocapture`.
#[test]
#[ignore = "시간을 재는 시험이다"]
fn reading_the_biggest_plan_is_quick() {
    let scan = r#"{"Node Type":"Seq Scan","Relation Name":"t","Alias":"t","Total Cost":1.5,"Plan Rows":10,"Filter":"(a = 1)"}"#;
    let text = format!(
        r#"[{{"Plan":{{"Node Type":"Append","Total Cost":20000,"Plans":[{}]}}}}]"#,
        vec![scan; MOST_NODES - 1].join(",\n")
    );
    let rows = lines(&text);
    let start = Instant::now();
    let plan = QueryPlan::read(&rows, SqlDialect::Postgres).unwrap();
    println!("{}단계: {:?}", plan.nodes.len(), start.elapsed());
}

#[test]
fn gaps_say_why_a_plan_cannot_be_asked() {
    use PlanMode::{Estimate, Measure};
    let pg = SqlDialect::Postgres;
    let cases = [
        ("", pg, Estimate, Some(PlanGap::Empty)),
        ("-- 주석만", pg, Estimate, Some(PlanGap::Empty)),
        ("select 1; select 2", pg, Estimate, Some(PlanGap::Several)),
        ("select 1;", pg, Estimate, None),
        ("/* a */ (select 1) union (select 2)", pg, Estimate, None),
        ("explain select 1", pg, Estimate, Some(PlanGap::AlreadyPlan)),
        (
            "desc t",
            SqlDialect::MySql,
            Estimate,
            Some(PlanGap::AlreadyPlan),
        ),
        (
            "create table t (a int)",
            pg,
            Estimate,
            Some(PlanGap::NoPlan),
        ),
        ("set a = 1", pg, Estimate, Some(PlanGap::NoPlan)),
        // 예상 계획은 실행하지 않아 쓰기 문장도 된다.
        ("delete from t", pg, Estimate, None),
        ("delete from t", pg, Measure, Some(PlanGap::Writes)),
        (
            "with d as (delete from t returning *) select * from d",
            pg,
            Measure,
            Some(PlanGap::Writes),
        ),
        (
            "select * into copy from t",
            SqlDialect::SqlServer,
            Measure,
            Some(PlanGap::Writes),
        ),
        ("select 1", pg, Measure, None),
        ("with a as (select 1) select * from a", pg, Measure, None),
        ("select 1", SqlDialect::Sqlite, Estimate, None),
        ("from t", SqlDialect::DuckDb, Measure, None),
        ("pivot t on a", SqlDialect::DuckDb, Estimate, None),
        ("delete from t", SqlDialect::DuckDb, Estimate, None),
        (
            "delete from t",
            SqlDialect::DuckDb,
            Measure,
            Some(PlanGap::Writes),
        ),
        ("from t", pg, Estimate, Some(PlanGap::NoPlan)),
        // ClickHouse는 조회의 계획만 준다.
        ("from t select a", SqlDialect::ClickHouse, Estimate, None),
        ("select 1", SqlDialect::ClickHouse, Measure, None),
        (
            "insert into t select 1",
            SqlDialect::ClickHouse,
            Estimate,
            Some(PlanGap::NoPlan),
        ),
        (
            "select 1",
            SqlDialect::Sqlite,
            Measure,
            Some(PlanGap::CannotMeasure),
        ),
    ];
    for (sql, dialect, mode, expected) in cases {
        assert_eq!(plan_gap(sql, dialect, mode), expected, "{sql}");
    }
}
