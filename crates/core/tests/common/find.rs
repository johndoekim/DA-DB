//! 서버 전체에서 찾기(#168)를 실제 DB에서 돌려 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use std::fmt::Write as _;
use std::time::Instant;

use dadb_core::{
    Connection, FoundKind, FoundName, GroupParent, NameQuery, ObjectDetail, ObjectGroup,
    ObjectScope,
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
