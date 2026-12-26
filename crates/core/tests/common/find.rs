//! 서버 전체에서 찾기(#168)를 실제 DB에서 돌려 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use std::fmt::Write as _;
use std::time::Instant;

use dadb_core::{
    ChunkLimit, ColumnInfo, Connection, Execution, FoundKind, FoundName, FoundRows, GroupParent,
    NameQuery, ObjectDetail, ObjectGroup, ObjectScope, SqlDialect, VALUE_ROWS, Value, ValueSearch,
    columns_probe_sql,
};

/// 이름 찾기에 걸린 시간을 적은 글(기록용 측정). `one`은 이름 하나에만 든 글이다. `id`는 테이블마다 든 열이라 서버가
/// `limit`개까지만 보낸다.
pub async fn name_times(conn: &mut dyn Connection, one: &str) -> String {
    let mut report = String::new();
    for (text, found) in [(one, 1), ("id", 501)] {
        let mut times = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            assert_eq!(find(conn, text, 501).await.len(), found);
            times.push(started.elapsed());
        }
        let first = times[0];
        times.sort();
        let _ = writeln!(
            report,
            "이름 찾기 `{text}`({found}개): 처음 {first:?}, 중앙값 {:?}",
            times[2]
        );
    }
    report
}

async fn find(conn: &mut dyn Connection, text: &str, limit: usize) -> Vec<FoundName> {
    conn.find_names(NameQuery { text, limit })
        .await
        .unwrap_or_else(|err| panic!("이름을 찾아야 한다: {err:?} {text}"))
}

/// `스키마.이름`(관계), `스키마.이름()`(함수), `스키마.관계/열 타입`. 드라이버가 준 차례다.
pub async fn names(conn: &mut dyn Connection, text: &str, limit: usize) -> Vec<String> {
    find(conn, text, limit).await.iter().map(shown).collect()
}

fn shown(found: &FoundName) -> String {
    let FoundName { schema, name, kind } = found;
    match kind {
        FoundKind::Relation(_) => format!("{schema}.{name}"),
        FoundKind::Routine { arguments, .. } => {
            format!("{schema}.{name}({})", arguments.as_deref().unwrap_or("?"))
        }
        FoundKind::Column {
            relation,
            type_name,
            ..
        } => format!("{schema}.{relation}/{name} {type_name}"),
    }
}

/// `text`로 찾은 것이 트리를 모두 펼쳐 이름을 견준 것과 같은지 본다. 이름, 종류, 타입까지 견준다. 찾은 개수를 돌려준다.
pub async fn agrees_with_tree(conn: &mut dyn Connection, text: &str) -> usize {
    let lower = text.to_lowercase();
    let matches = |name: &str| name.to_lowercase().contains(&lower);
    let mut expected = Vec::new();
    let routine_groups: Vec<ObjectGroup> = conn
        .object_groups(GroupParent::Schema)
        .iter()
        .copied()
        .filter(|group| matches!(group, ObjectGroup::Functions | ObjectGroup::Procedures))
        .collect();
    for schema in conn.schemas().await.expect("스키마를 읽어야 한다") {
        let schema = schema.name;
        let relations = conn.relations(&schema).await.expect("관계를 읽어야 한다");
        for relation in relations {
            // 깨진 뷰는 열을 읽지 못하는 DB가 있다. 트리에도 열이 보이지 않는다.
            let columns = conn
                .columns(&schema, &relation.name)
                .await
                .unwrap_or_default();
            expected.extend(
                columns
                    .into_iter()
                    .filter(|column| matches(&column.name))
                    .map(|column| FoundName {
                        schema: schema.clone(),
                        name: column.name,
                        kind: FoundKind::Column {
                            relation: relation.name.clone(),
                            relation_kind: relation.kind,
                            type_name: column.type_name,
                        },
                    }),
            );
            if matches(&relation.name) {
                expected.push(FoundName {
                    schema: schema.clone(),
                    name: relation.name,
                    kind: FoundKind::Relation(relation.kind),
                });
            }
        }
        let mut routines = Vec::new();
        for group in &routine_groups {
            let listed = conn.objects(ObjectScope::Schema(&schema), *group).await;
            routines.extend(listed.expect("함수를 읽어야 한다"));
        }
        expected.extend(routines.into_iter().filter_map(|routine| {
            let ObjectDetail::Routine { kind, arguments } = routine.detail else {
                panic!("함수 묶음에는 함수만 있다");
            };
            let name = routine.name.filter(|name| matches(name))?;
            Some(FoundName {
                schema: schema.clone(),
                name,
                kind: FoundKind::Routine {
                    kind,
                    arguments: Some(arguments),
                },
            })
        }));
    }

    let mut found = find(conn, text, usize::from(u16::MAX)).await;
    let count = found.len();
    // 겹쳐 정의할 수 없는 DB는 인자를 주지 않는다.
    let without_arguments = found.iter().any(|found| {
        matches!(
            found.kind,
            FoundKind::Routine {
                arguments: None,
                ..
            }
        )
    });
    if without_arguments {
        for routine in &mut expected {
            if let FoundKind::Routine { arguments, .. } = &mut routine.kind {
                *arguments = None;
            }
        }
    }
    let key = |found: &FoundName| format!("{found:?}");
    expected.sort_by_key(key);
    found.sort_by_key(key);
    assert_eq!(found, expected, "`{text}`로 찾은 것이 트리와 같아야 한다");
    count
}

/// 어떤 타입의 열에 넣어도 오류가 나지 않아야 하는 글.
const ODD_TEXTS: [&str; 14] = [
    "7",
    "-7.50",
    "0.1",
    "99999999999999999999999",
    "1e400",
    "NaN",
    "0x1F",
    "%",
    "_",
    "'",
    "\\",
    "\"`]",
    "2026-12-27",
    "김",
];

/// `sql`의 결과 열과 행들.
async fn read(conn: &mut dyn Connection, sql: &str) -> (Vec<ColumnInfo>, Vec<Vec<Value>>) {
    let limit = ChunkLimit {
        rows: 1000,
        bytes: usize::MAX,
    };
    let execution = conn.execute(sql).await;
    let Execution::Rows(mut rows) = execution.unwrap_or_else(|err| panic!("{err:?}: {sql}")) else {
        panic!("행을 내는 문장이어야 한다: {sql}");
    };
    let mut read = Vec::new();
    while let Some(chunk) = rows
        .next_chunk(limit)
        .await
        .unwrap_or_else(|err| panic!("{err:?}: {sql}"))
    {
        read.extend((0..).map_while(|row| chunk.row(row).map(<[Value]>::to_vec)));
    }
    (rows.columns().to_vec(), read)
}

/// 앱처럼 `table`에서 `text`를 찾는다. 여는 문장이 센 것과 같은 수의 행을 주는지도 본다. 찾아볼 열이 없으면 `None`이다.
async fn find_rows(
    conn: &mut dyn Connection,
    (schema, table): (&str, &str),
    text: &str,
    dialect: SqlDialect,
) -> Option<FoundRows> {
    let (columns, rows) = read(conn, &columns_probe_sql(schema, table, dialect)).await;
    assert_eq!(rows.len(), 0, "열만 물어야 한다");
    let search = ValueSearch::new((schema, table), &columns, text, dialect)?;
    let (_, rows) = read(conn, &search.count_sql()).await;
    let counts: Vec<u64> = rows[0]
        .iter()
        .map(|value| match value {
            Value::Int(count) => u64::try_from(*count).expect("행 수는 0보다 작지 않다"),
            other => panic!("행 수는 정수여야 한다: {other:?}"),
        })
        .collect();
    let found = search.found(&counts).expect("열마다 수가 있어야 한다");
    if found.rows > 0 {
        let (_, opened) = read(conn, found.open_sql.trim_end_matches(';')).await;
        let opened = opened.len() as u64;
        if found.capped {
            assert!(opened >= found.rows, "{text}: {opened} {found:?}");
        } else {
            assert_eq!(opened, found.rows, "{text}: {found:?}");
        }
    }
    Some(found)
}

/// `table`에서 `text`를 찾은 결과: `행 수: 열, 열`. 상한에서 멈췄으면 수 뒤에 `+`가 붙는다. 찾아볼 열이 없으면 `-`다.
pub async fn values(
    conn: &mut dyn Connection,
    table: (&str, &str),
    text: &str,
    dialect: SqlDialect,
) -> String {
    let Some(found) = find_rows(conn, table, text, dialect).await else {
        return "-".to_owned();
    };
    let columns: Vec<&str> = found.columns.iter().map(|(name, _)| &**name).collect();
    let more = if found.capped { "+" } else { "" };
    format!("{}{more}: {}", found.rows, columns.join(", "))
}

/// 타입이 여럿인 `table`에 어떤 글을 넣어 찾아도 서버가 거절하지 않는지 본다.
pub async fn odd_texts_are_accepted(
    conn: &mut dyn Connection,
    table: (&str, &str),
    dialect: SqlDialect,
) {
    for text in ODD_TEXTS {
        let _ = find_rows(conn, table, text, dialect).await;
    }
}

/// 행이 많은 테이블 `table`에서 값 찾기에 걸린 시간을 적은 글(기록용 측정). `absent`는 어디에도 없는 글, `common`은
/// 모든 행에 든 글이다.
pub async fn value_times(
    conn: &mut dyn Connection,
    table: (&str, &str),
    (absent, common): (&str, &str),
    dialect: SqlDialect,
) -> String {
    let (columns, _) = read(conn, &columns_probe_sql(table.0, table.1, dialect)).await;
    let mut report = String::new();
    for (text, expected) in [(absent, 0), (common, u64::from(VALUE_ROWS))] {
        let search = ValueSearch::new(table, &columns, text, dialect).expect("찾아볼 열이 있다");
        let sql = search.count_sql();
        let mut times = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            let (_, rows) = read(conn, &sql).await;
            times.push(started.elapsed());
            assert_eq!(
                rows[0][0],
                Value::Int(i64::try_from(expected).expect("작다"))
            );
        }
        times.sort();
        let _ = writeln!(
            report,
            "값 찾기 `{text}`({expected}행): 중앙값 {:?}",
            times[2]
        );
    }
    report
}
