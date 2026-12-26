//! 외래 키로 이어진 행을 여는 문장(#158)을 실제 DB에서 실행해 본다. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use std::sync::Arc;

use dadb_core::{
    ChunkLimit, Connection, Execution, FixedOffset, LinkDirection, ObjectGroup, ObjectScope,
    ResultRows, SqlDialect, linked_relation, relation_links,
};

async fn read(conn: &mut dyn Connection, sql: &str) -> ResultRows {
    let Execution::Rows(mut stream) = conn
        .execute(sql)
        .await
        .unwrap_or_else(|err| panic!("실행되어야 한다: {err:?}\n{sql}"))
    else {
        panic!("열이 있는 결과여야 한다: {sql}");
    };
    let mut rows = ResultRows::new(Arc::clone(stream.columns()));
    let limit = ChunkLimit {
        rows: 1_000,
        bytes: usize::MAX,
    };
    while let Some(chunk) = stream
        .next_chunk(limit)
        .await
        .unwrap_or_else(|err| panic!("행을 받아야 한다: {err:?}\n{sql}"))
    {
        rows.push_chunk(chunk).expect("열 수가 같다");
    }
    rows
}

/// `sql` 결과의 첫 행, `col`열의 셀에서 이어진 행을 모두 연다. `→ 테이블: 첫 열의 값들`(가리키는 행)과
/// `← 테이블: …`(참조하는 행)을 목록 차례대로 돌려준다.
pub async fn linked_rows(
    conn: &mut dyn Connection,
    dialect: SqlDialect,
    sql: &str,
    col: usize,
) -> Vec<String> {
    let zone = FixedOffset::from_seconds(9 * 3600);
    let rows = read(conn, sql).await;
    let origins = conn
        .column_origins(rows.columns())
        .await
        .expect("열의 출처를 읽어야 한다");
    let table = linked_relation(&origins, col).expect("테이블에서 온 셀이다");
    let (schema, relation) = (&table.relation.schema, &table.relation.relation);
    let constraints = conn
        .objects(
            ObjectScope::Relation { schema, relation },
            ObjectGroup::Constraints,
        )
        .await
        .expect("제약을 읽어야 한다");
    let referencing = conn
        .referencing_keys(schema, relation)
        .await
        .expect("참조하는 외래 키를 읽어야 한다");

    let mut opened = Vec::new();
    for link in relation_links(&table, col, &constraints, &referencing, dialect) {
        let values = link
            .values(&table.columns, col, dialect, |col| rows.cell(0, col))
            .unwrap_or_else(|gap| panic!("열 수 있어야 한다: {gap:?} {link:?}"));
        let found = read(conn, &link.select_sql(&values, dialect, &zone)).await;
        let firsts: Vec<String> = (0..found.row_count())
            .filter_map(|row| found.cell(row, 0))
            .map(|value| {
                let mut text = String::new();
                value.write_plain(&mut text, &zone);
                text
            })
            .collect();
        let arrow = match link.direction {
            LinkDirection::Target => "→",
            LinkDirection::Referencing => "←",
        };
        opened.push(format!(
            "{arrow} {}: {}",
            link.relation.relation,
            firsts.join(", ")
        ));
    }
    opened
}
