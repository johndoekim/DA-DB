use super::{FormatEdit, FormatGap, FormatOutcome, format_sql};
use crate::complete::KeywordCase;
use crate::sql_check::SqlDialect;

const ALL: [SqlDialect; 6] = [
    SqlDialect::Postgres,
    SqlDialect::MySql,
    SqlDialect::Sqlite,
    SqlDialect::SqlServer,
    SqlDialect::ClickHouse,
    SqlDialect::DuckDb,
];

/// 글 전체를 골라 정리한 글. 바꿀 것이 없으면 그대로다.
#[track_caller]
fn formatted(sql: &str, dialect: SqlDialect) -> String {
    match format_sql(sql, 0..sql.len(), Some(dialect), None) {
        FormatOutcome::Changed(edit) => apply(sql, &edit),
        FormatOutcome::Unchanged => sql.to_owned(),
        FormatOutcome::Skipped(gap) => panic!("{gap:?}: {sql}"),
    }
}

fn apply(sql: &str, edit: &FormatEdit) -> String {
    let mut text = sql.to_owned();
    text.replace_range(edit.range.clone(), &edit.text);
    text
}

/// 정리하면 `after`가 되고, 한 번 더 해도 그대로다. `after`의 첫 줄바꿈은 뺀다.
#[track_caller]
fn check_in(dialect: SqlDialect, before: &str, after: &str) {
    let after = after.strip_prefix('\n').unwrap_or(after);
    assert_eq!(formatted(before, dialect), after);
    assert_eq!(formatted(after, dialect), after, "한 번 더");
}

#[track_caller]
fn check(before: &str, after: &str) {
    check_in(SqlDialect::Postgres, before, after);
}

#[track_caller]
fn check_all(before: &str, after: &str) {
    for dialect in ALL {
        check_in(dialect, before, after);
    }
}

#[test]
fn clauses_start_lines() {
    check_all(
        "select a,b , c from t where id=1 and x<>'a' or (y>=2 and z is null) order by a desc,b",
        "
select a, b, c
from t
where id = 1
  and x <> 'a'
  or (y >= 2 and z is null)
order by a desc, b",
    );
    check_all("SELECT 1", "SELECT 1");
    check_all("SELECT   *\n\n  FROM\n t", "SELECT *\nFROM t");
}

#[test]
fn long_lists_take_a_line_per_item() {
    check_all(
        "SELECT o.identifier, o.created_at, u.display_name, COUNT(DISTINCT o.item_id) AS items FROM o",
        "
SELECT
  o.identifier,
  o.created_at,
  u.display_name,
  COUNT(DISTINCT o.item_id) AS items
FROM o",
    );
}

#[test]
fn joins_keep_their_condition() {
    check_all(
        "SELECT * FROM orders o LEFT OUTER JOIN users u ON u.id=o.user_id AND u.live=1 \
         JOIN items i ON i.order_id=o.id AND i.kind IN ('a','b') AND i.deleted_at IS NULL AND i.x=1 \
         CROSS JOIN z",
        "
SELECT *
FROM orders o
LEFT OUTER JOIN users u ON u.id = o.user_id AND u.live = 1
JOIN items i ON i.order_id = o.id
  AND i.kind IN ('a', 'b')
  AND i.deleted_at IS NULL
  AND i.x = 1
CROSS JOIN z",
    );
    // 함수 이름인 `LEFT`는 조인이 아니다.
    check_in(
        SqlDialect::MySql,
        "SELECT * FROM t WHERE LEFT(a,1)='x'",
        "SELECT *\nFROM t\nWHERE LEFT(a, 1) = 'x'",
    );
}

#[test]
fn between_keeps_its_and() {
    check_all(
        "SELECT a FROM t WHERE a BETWEEN 1 AND 2 AND b NOT BETWEEN 3 AND 4",
        "SELECT a\nFROM t\nWHERE a BETWEEN 1 AND 2\n  AND b NOT BETWEEN 3 AND 4",
    );
}

#[test]
fn subqueries_fold_when_they_fit() {
    check_all(
        "SELECT a FROM t WHERE EXISTS(SELECT 1 FROM r WHERE r.id=t.id AND r.x=1) AND b IN (SELECT b FROM s)",
        "
SELECT a
FROM t
WHERE EXISTS (SELECT 1 FROM r WHERE r.id = t.id AND r.x = 1)
  AND b IN (SELECT b FROM s)",
    );
    check_all(
        "SELECT x.a FROM (SELECT customer_name, SUM(amount) total FROM payments WHERE paid_at > '2026-01-01' \
         AND status = 'done' GROUP BY customer_name) x WHERE x.total > 10",
        "
SELECT x.a
FROM (
  SELECT customer_name, SUM(amount) total
  FROM payments
  WHERE paid_at > '2026-01-01'
    AND status = 'done'
  GROUP BY customer_name
) x
WHERE x.total > 10",
    );
}

#[test]
fn with_puts_each_query_on_its_own() {
    check_all(
        "WITH a AS (SELECT 1 AS x), b(y) AS (SELECT customer_name FROM payments WHERE paid_at > '2026-01-01' AND ok=1) \
         SELECT * FROM a,b",
        "
WITH a AS (SELECT 1 AS x),
b(y) AS (
  SELECT customer_name
  FROM payments
  WHERE paid_at > '2026-01-01'
    AND ok = 1
)
SELECT *
FROM a, b",
    );
}

#[test]
fn set_operators_stand_alone() {
    check_all(
        "SELECT a FROM t UNION ALL SELECT b FROM u EXCEPT SELECT 1",
        "SELECT a\nFROM t\nUNION ALL\nSELECT b\nFROM u\nEXCEPT\nSELECT 1",
    );
}

#[test]
fn case_breaks_at_each_branch() {
    check_all(
        "SELECT CASE WHEN a=1 THEN 'x' ELSE 'y' END AS k FROM t",
        "SELECT CASE WHEN a = 1 THEN 'x' ELSE 'y' END AS k\nFROM t",
    );
    check_all(
        "SELECT id, CASE status WHEN 'paid' THEN 'finished' WHEN 'open' THEN 'waiting for payment' ELSE 'unknown' END AS label FROM t",
        "
SELECT
  id,
  CASE status
    WHEN 'paid' THEN 'finished'
    WHEN 'open' THEN 'waiting for payment'
    ELSE 'unknown'
  END AS label
FROM t",
    );
}

/// 하나뿐인 괄호는 넘쳐도 풀지 않는다.
#[test]
fn parens_with_one_item_stay_closed() {
    check_all(
        "CREATE TABLE t (user_identifier INT, CONSTRAINT fk_orders_users FOREIGN KEY (user_identifier) REFERENCES users (id) ON DELETE CASCADE)",
        "
CREATE TABLE t (
  user_identifier INT,
  CONSTRAINT fk_orders_users FOREIGN KEY (user_identifier) REFERENCES users (id) ON DELETE CASCADE
)",
    );
}

#[test]
fn filter_conditions_line_up() {
    check(
        "SELECT SUM(amount) FILTER (WHERE status = 'paid' AND paid_at >= '2026-01-01' AND region_code = 'KR') FROM t",
        "
SELECT
  SUM(amount) FILTER (
    WHERE status = 'paid'
      AND paid_at >= '2026-01-01'
      AND region_code = 'KR'
  )
FROM t",
    );
}

#[test]
fn window_clauses_break_together() {
    check_all(
        "SELECT ROW_NUMBER() OVER(PARTITION BY a ORDER BY b DESC) n FROM t",
        "SELECT ROW_NUMBER() OVER(PARTITION BY a ORDER BY b DESC) n\nFROM t",
    );
    check_all(
        "SELECT SUM(amount) OVER (PARTITION BY customer_id, region ORDER BY paid_at ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) FROM t",
        "
SELECT
  SUM(amount) OVER (
    PARTITION BY customer_id, region
    ORDER BY paid_at
    ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW
  )
FROM t",
    );
}

#[test]
fn literal_lists_fill_lines() {
    let ids: Vec<String> = (100..130).map(|id| id.to_string()).collect();
    check_all(
        &format!("SELECT a FROM t WHERE id IN ({})", ids.join(",")),
        "
SELECT a
FROM t
WHERE id IN (
    100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114,
    115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129
  )",
    );
}

#[test]
fn changes_put_each_part_on_a_line() {
    check_all(
        "INSERT INTO t(a,b) VALUES (1,'x'),(2,'y')",
        "INSERT INTO t(a, b)\nVALUES (1, 'x'), (2, 'y')",
    );
    check_all(
        "INSERT INTO t (a) SELECT b FROM u",
        "INSERT INTO t (a)\nSELECT b\nFROM u",
    );
    check(
        "INSERT INTO t DEFAULT VALUES RETURNING a",
        "INSERT INTO t DEFAULT VALUES\nRETURNING a",
    );
    check_all(
        "UPDATE t SET a=1,b=b+1 WHERE id=3",
        "UPDATE t\nSET a = 1, b = b+1\nWHERE id = 3",
    );
    check_all("DELETE FROM t WHERE id=3", "DELETE FROM t\nWHERE id = 3");
    check(
        "INSERT INTO t (a, b) VALUES (1, 2) ON CONFLICT (a) DO UPDATE SET b=excluded.b, c=now() WHERE t.b<1 RETURNING a",
        "
INSERT INTO t (a, b)
VALUES (1, 2)
ON CONFLICT (a) DO UPDATE SET b = excluded.b, c = now()
WHERE t.b < 1
RETURNING a",
    );
    check_in(
        SqlDialect::MySql,
        "INSERT INTO t SET a=1 ON DUPLICATE KEY UPDATE a=VALUES(a), b=2",
        "INSERT INTO t\nSET a = 1\nON DUPLICATE KEY UPDATE a = VALUES(a), b = 2",
    );
}

#[test]
fn merge_lists_its_actions() {
    check_in(
        SqlDialect::SqlServer,
        "MERGE INTO t USING s ON s.id=t.id AND s.x=1 WHEN MATCHED THEN UPDATE SET t.a=s.a, t.b=s.b \
         WHEN NOT MATCHED THEN INSERT (id, a) VALUES (s.id, s.a);",
        "
MERGE INTO t
USING s ON s.id = t.id AND s.x = 1
WHEN MATCHED THEN UPDATE SET t.a = s.a, t.b = s.b
WHEN NOT MATCHED THEN INSERT (id, a) VALUES (s.id, s.a);",
    );
}

#[test]
fn definitions_list_their_columns() {
    check_all(
        "CREATE TABLE t(id INT NOT NULL,price DECIMAL(10,2) DEFAULT 0, PRIMARY KEY (id))",
        "
CREATE TABLE t (
  id INT NOT NULL,
  price DECIMAL(10, 2) DEFAULT 0,
  PRIMARY KEY (id)
)",
    );
    check_all(
        "CREATE VIEW v AS SELECT a FROM t WHERE b=1",
        "CREATE VIEW v AS\nSELECT a\nFROM t\nWHERE b = 1",
    );
    check(
        "CREATE TABLE t AS SELECT a FROM u",
        "CREATE TABLE t AS\nSELECT a\nFROM u",
    );
}

#[test]
fn row_limits_and_locks() {
    check(
        "SELECT a FROM t ORDER BY a LIMIT 10 OFFSET 20 FOR UPDATE SKIP LOCKED",
        "SELECT a\nFROM t\nORDER BY a\nLIMIT 10 OFFSET 20\nFOR UPDATE SKIP LOCKED",
    );
    check_in(
        SqlDialect::SqlServer,
        "SELECT TOP (5) WITH TIES a FROM t WITH (NOLOCK) ORDER BY a OFFSET 0 ROWS FETCH NEXT 5 ROWS ONLY OPTION (RECOMPILE)",
        "
SELECT TOP (5) WITH TIES a
FROM t WITH (NOLOCK)
ORDER BY a
OFFSET 0 ROWS FETCH NEXT 5 ROWS ONLY
OPTION (RECOMPILE)",
    );
    // 이름으로 쓴 단어는 절이 아니다.
    check_all(
        "SELECT offset, t.limit FROM t",
        "SELECT offset, t.limit\nFROM t",
    );
}

/// 매개변수의 이름이 예약어여도 이름 그대로다(#165).
#[test]
fn parameters_keep_their_names() {
    check_all(
        "select * from t where a=:order and b in(:from,:select) order by :limit",
        "select *
from t
where a = :order
  and b in (:from, :select)
order by :limit",
    );
    check("select :a::int, a[1:2]", "select :a::int, a[1:2]");
}

#[test]
fn comments_stay_where_they_are() {
    check_all(
        "SELECT a, -- first\n b /* second */, c\n-- before from\nFROM t -- the table\nWHERE a=1 -- one\n -- two\n AND b=2",
        "
SELECT
  a, -- first
  b /* second */,
  c
-- before from
FROM t -- the table
WHERE a = 1 -- one
  -- two
  AND b = 2",
    );
    check_all(
        "SELECT /*+ hint */ a, b FROM t",
        "SELECT /*+ hint */ a, b\nFROM t",
    );
    check_all(
        "SELECT a -- first\n, b -- second\nFROM t",
        "SELECT\n  a -- first\n  , b -- second\nFROM t",
    );
}

/// 한 글자라도 바뀌면 뜻이 달라지는 곳은 그대로다.
#[test]
fn literals_and_quoted_names_stay_verbatim() {
    check(
        "select  'a  from  b' ,\"X  y\",$q$ select  1 ,2 $q$ from t",
        "select 'a  from  b', \"X  y\", $q$ select  1 ,2 $q$\nfrom t",
    );
    check_in(
        SqlDialect::MySql,
        "select `a  b`,\"it's  from\" /*!50001 ,c */ from t # end  here",
        "select `a  b`, \"it's  from\" /*!50001, c */\nfrom t # end  here",
    );
    check_in(
        SqlDialect::SqlServer,
        "select [a  from]  ,N'x  y' from [dbo].[t  1]",
        "select [a  from], N'x  y'\nfrom [dbo].[t  1]",
    );
}

/// `PostgreSQL`은 줄바꿈을 사이에 둔 두 문자열만 잇는다. 같은 줄이면 문법 오류다.
#[test]
fn split_strings_keep_their_newline() {
    check(
        "SELECT 'a'\n   'b' AS x, 1",
        "SELECT\n  'a'\n  'b' AS x,\n  1",
    );
}

/// 붙여 써야 하는 글자 사이를 띄우지 않는다.
#[test]
fn tight_tokens_stay_tight() {
    check(
        "SELECT 1.5e-3,a->>'b',a::int,-1,a[1:2],ARRAY[1,2],x@>y,a||-1,E'\\n',b'1' FROM t WHERE a=-1 AND b!=-2 AND c<-3 AND d=$1",
        "
SELECT
  1.5e-3,
  a->>'b',
  a::int,
  -1,
  a[1:2],
  ARRAY[1, 2],
  x@>y,
  a||-1,
  E'\\n',
  b'1'
FROM t
WHERE a = -1
  AND b!=-2
  AND c < -3
  AND d = $1",
    );
    check_in(
        SqlDialect::MySql,
        "SELECT COUNT(*),COUNT (a),@x:=1,a<=>b FROM t WHERE a=@y AND b!=-1 AND c=?",
        "
SELECT COUNT(*), COUNT (a), @x := 1, a <=> b
FROM t
WHERE a = @y
  AND b != -1
  AND c = ?",
    );
    check_in(
        SqlDialect::SqlServer,
        "SELECT @a=1,@b+=2,x=y FROM t WHERE a=@p",
        "SELECT @a = 1, @b+=2, x = y\nFROM t\nWHERE a = @p",
    );
}

/// `GO`와 `DELIMITER` 줄, 정리하지 않는 문장은 그대로 남는다.
#[test]
fn separators_and_other_statements_stay() {
    check_in(
        SqlDialect::SqlServer,
        "select 1 as a\nGO\nexec  sp_who\nGO 2\nselect a from t",
        "select 1 as a\nGO\nexec  sp_who\nGO 2\nselect a\nfrom t",
    );
    check_in(
        SqlDialect::MySql,
        "DELIMITER $$\nselect a from t$$\nDELIMITER ;\nselect b from u;",
        "DELIMITER $$\nselect a\nfrom t$$\nDELIMITER ;\nselect b\nfrom u;",
    );
    check(
        "SET  x = 1; select a from t; select b from u;",
        "SET  x = 1; select a\nfrom t;\nselect b\nfrom u;",
    );
}

/// T-SQL은 `;` 없이 이어 쓴 문장과 블록 안의 문장도 저마다 정리한다.
#[test]
fn tsql_blocks_format_inside() {
    check_in(
        SqlDialect::SqlServer,
        "DECLARE @id INT = 1\nIF @id > 0\nBEGIN\n    SELECT a FROM t WHERE id=@id\n    UPDATE t SET a=1 WHERE id=@id;\nEND\nELSE\n    SELECT CASE WHEN 1=1 THEN 2 END",
        "
DECLARE @id INT = 1
IF @id > 0
BEGIN
    SELECT a
    FROM t
    WHERE id = @id
    UPDATE t
    SET a = 1
    WHERE id = @id;
END
ELSE
    SELECT CASE WHEN 1 = 1 THEN 2 END",
    );
}

/// 연결이 없으면 네 방언 모두의 예약어와 자리로 보아 분명한 단어만 바꾼다. `user`는 `MySQL`에서 테이블 이름일 수 있다.
#[test]
fn unknown_dialect_keeps_words_that_may_be_names() {
    let sql = "select a, true from user where a is null order by a limit 1 offset 2";
    let FormatOutcome::Changed(edit) = format_sql(sql, 0..0, None, Some(KeywordCase::Upper)) else {
        panic!("정리한다");
    };
    assert_eq!(
        apply(sql, &edit),
        "SELECT a, true\nFROM user\nWHERE a IS NULL\nORDER BY a\nLIMIT 1 OFFSET 2"
    );
}

#[test]
fn keyword_case_follows_the_setting() {
    let upper = |sql: &str, dialect| match format_sql(
        sql,
        0..sql.len(),
        Some(dialect),
        Some(KeywordCase::Upper),
    ) {
        FormatOutcome::Changed(edit) => apply(sql, &edit),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        upper(
            "select t.order, name, case when a then 1 end from t order by a nulls last limit 1 offset 2",
            SqlDialect::Postgres
        ),
        "SELECT t.order, name, CASE WHEN a THEN 1 END\nFROM t\nORDER BY a NULLS LAST\nLIMIT 1 offset 2"
            .replace("offset", "OFFSET")
    );
    // 예약어가 아니면 이름일 수 있어 그대로 둔다. MySQL의 테이블 이름은 대소문자를 가린다.
    assert_eq!(
        upper("select rows_, first from first", SqlDialect::MySql),
        "SELECT rows_, first\nFROM first"
    );
}

#[test]
fn cursor_picks_one_statement_and_stays_on_its_word() {
    let sql = "select 1;\nselect a from users where id=1;\nselect 2";
    let at = sql.find("sers").unwrap();
    let FormatOutcome::Changed(edit) = format_sql(sql, at..at, Some(SqlDialect::Postgres), None)
    else {
        panic!("바뀌어야 한다");
    };
    let text = apply(sql, &edit);
    assert_eq!(
        text,
        "select 1;\nselect a\nfrom users\nwhere id = 1;\nselect 2"
    );
    assert!(text[edit.selection.start..].starts_with("sers"));
    assert_eq!(edit.selection.start, edit.selection.end);
}

#[test]
fn selection_keeps_covering_what_it_did() {
    let sql = "select a from t; -- end";
    let FormatOutcome::Changed(edit) =
        format_sql(sql, 0..sql.len(), Some(SqlDialect::Postgres), None)
    else {
        panic!("바뀌어야 한다");
    };
    let text = apply(sql, &edit);
    assert_eq!(&text[edit.selection.clone()], text);
    // 낱말의 중간에서 끝난 선택은 그 낱말까지다. 문자열 안에서 끝나도 문자열을 자르지 않는다.
    let sql = "select a, 'x  y' from t";
    let FormatOutcome::Changed(edit) = format_sql(sql, 0..13, Some(SqlDialect::Postgres), None)
    else {
        return;
    };
    assert_eq!(apply(sql, &edit), sql);
}

/// 서브쿼리만 골라도 정리한다. 이어지는 줄은 그 줄의 들여쓰기를 따른다.
#[test]
fn part_of_a_statement() {
    let sql = "select *\nfrom (\n    select a from t where b=1\n) x";
    let start = sql.find("select a").unwrap();
    let end = sql.find("\n) x").unwrap();
    let FormatOutcome::Changed(edit) =
        format_sql(sql, start..end, Some(SqlDialect::Postgres), None)
    else {
        panic!("바뀌어야 한다");
    };
    assert_eq!(
        apply(sql, &edit),
        "select *\nfrom (\n    select a\n    from t\n    where b = 1\n) x"
    );
}

#[test]
fn unreadable_text_is_left_alone() {
    let gap = |sql: &str, dialect| match format_sql(sql, 0..sql.len(), dialect, None) {
        FormatOutcome::Skipped(gap) => gap,
        other => panic!("{other:?}: {sql}"),
    };
    let postgres = Some(SqlDialect::Postgres);
    assert_eq!(gap("", postgres), FormatGap::Empty);
    assert_eq!(gap(" -- only\n", postgres), FormatGap::Empty);
    assert_eq!(gap("GRANT a TO b", postgres), FormatGap::Unsupported);
    assert_eq!(gap("from t where a=1", postgres), FormatGap::Unsupported);
    assert_eq!(
        gap("CREATE INDEX i ON t (a)", postgres),
        FormatGap::Unsupported
    );
    assert_eq!(gap("select (a from t", postgres), FormatGap::Unreadable);
    assert_eq!(gap("select a) from t", postgres), FormatGap::Unreadable);
    let deep = format!("select {}1{}", "(".repeat(5000), ")".repeat(5000));
    assert_eq!(gap(&deep, postgres), FormatGap::Unreadable);
    // 연결이 없으면 방언을 모른다. 백틱 이름의 `from`은 MySQL에서 이름의 일부다.
    assert_eq!(gap("select `a from b` from t", None), FormatGap::Unsafe);
    assert_eq!(
        format_sql("select a", 100..100, postgres, None),
        FormatOutcome::Skipped(FormatGap::Empty)
    );
}

#[test]
fn windows_newlines_are_kept() {
    assert_eq!(
        formatted("select 1;\r\nselect a from t", SqlDialect::Postgres),
        "select 1;\r\nselect a\r\nfrom t"
    );
}

/// 문법에 맞지 않거나 드문 글에서도 멈추지 않고, 한 번 더 정리해도 같다. 뜻이 같은지는 `format_sql`이 스스로 본다
/// ([`FormatGap::Unsafe`]가 나오면 여기서 걸린다).
#[test]
fn odd_texts_settle_in_one_pass() {
    let samples = [
        "select from where and or order by",
        "select a,,b,(,),() from",
        "select distinct on (a, b) a from t",
        "select a is distinct from b from t",
        "select extract(year from d), substring(a from 1 for 2), trim(both ' ' from x) from t",
        "select string_agg(x, ',' order by y) filter (where z) within from t",
        "select count(*) filter(where a and b between 1 and 2) from t group by rollup(a,b) having count(*)>1",
        "with recursive a as (select 1 union all select n+1 from a where n<5) select * from a",
        "with x as materialized (select 1) insert into t select * from x returning *",
        "with d as (delete from t where a=1 returning *) select * from d",
        "(select 1) union (select 2) order by 1",
        "((select 1) union (select 2))",
        "select ((select 1)+2) from t",
        "values (1,2),(3,4)",
        "explain (analyze, buffers) select a from t",
        "explain query plan select a from t",
        "update a set b=c.d from c where a.id=c.id returning a.*",
        "delete from a using b where a.id=b.id",
        "replace into t values (1)",
        "insert or replace into t(a) values (1)",
        "insert into t default values",
        "select a into b from t",
        "select case when a then b",
        "select a end from t",
        "select case case when 1 then 2 end when 2 then 3 end",
        "select a /* x */ /* y\n z */ , b -- q\n from t",
        "select ( -- c\n a, b) from t",
        "select ( /* c */ ) from t",
        "select a from t -- x\n;",
        "select\n-- c\na from t",
        "select a from t where -- c\n a=1",
        "select a from t where a=1 -- c\n and b=2 or c",
        "select a from (\n-- c\nselect b from u -- d\n) x",
        "select a from t tablesample system (10) natural left join u using (a) where a like '%x' escape '\\'",
        "select a from t cross apply f(t.a) outer apply g(1) x",
        "select a from t window w as (partition by a), v as (order by b)",
        "select f(a => 1, b := 2), interval '1 day', date '2026-01-01', 1 . a, a . b",
        "select a from t where (a, b) in ((1,2),(3,4)) and not(a) and exists(select 1)",
        "select a from t where a = any(array[1,2]) and b[1] = 2 and c <@ d and e ? 'f'",
        "select '한글 문자열', 이름 from 테이블 where 나이>=20 and 도시='서울' and 아주긴열이름입니다 is not null",
        "create table a (b int, c text default 'x') partition by range (b)",
        "create or replace view v(a, b) as with x as (select 1) select * from x",
        "create table x (like y including all)",
        "select 'never closed from t",
        "select /* never closed",
        "select a from t;;select b from u;",
        "merge t using (select 1 a) s on s.a=t.a when matched and t.b>1 then delete when not matched by source then delete;",
        "insert t output inserted.id values (1)",
        "delete top (5) t from t join u on t.a=u.a",
        "select a from t for json path, root('x')",
        "select a from t for no key update of t nowait",
        "select a from t lock in share mode",
        "select sql_no_cache a from t force index (i) group by a with rollup",
    ];
    for sql in samples {
        for dialect in ALL {
            let first = match format_sql(sql, 0..sql.len(), Some(dialect), None) {
                FormatOutcome::Changed(edit) => apply(sql, &edit),
                FormatOutcome::Unchanged => sql.to_owned(),
                FormatOutcome::Skipped(gap) => {
                    assert_ne!(gap, FormatGap::Unsafe, "{dialect:?}: {sql}");
                    continue;
                }
            };
            assert_eq!(formatted(&first, dialect), first, "{dialect:?}: {sql}");
            assert!(
                first.lines().all(|line| !line.ends_with(' ')),
                "{dialect:?}: {first}"
            );
        }
    }
}

/// 원래 붙어 있던 두 토큰 사이에 공백이 생기거나, 떨어져 있던 것이 붙는 곳은 정해 둔 곳뿐이다. 토큰이 같아도 서버는 공백으로
/// 연산자(`< =`, `!=-`)와 함수(`COUNT (*)`)를 가른다.
#[test]
fn spacing_changes_only_where_it_is_harmless() {
    use crate::sql_check::lexer::{TokenKind, lex};
    let symbols = [
        "<", ">", "=", "!", "|", "-", "+", "*", "/", "%", "&", "^", "~", "@", "#", "?", ":",
    ];
    for dialect in ALL {
        for a in symbols {
            for b in symbols {
                for text in [
                    format!("select x{a}{b}y"),
                    format!("select x {a} {b} y"),
                    format!("select x{a}{b}1"),
                ] {
                    let FormatOutcome::Changed(edit) = format_sql(&text, 0..0, Some(dialect), None)
                    else {
                        continue;
                    };
                    let after = apply(&text, &edit);
                    let gaps = |sql: &str| -> Vec<bool> {
                        let tokens = lex(sql, dialect).tokens;
                        tokens
                            .windows(2)
                            .filter(|pair| {
                                pair.iter().all(|token| {
                                    token.kind == TokenKind::Other
                                        && !sql[token.span.clone()]
                                            .starts_with(|ch: char| ch.is_ascii_digit())
                                })
                            })
                            .map(|pair| pair[0].span.end < pair[1].span.start)
                            .collect()
                    };
                    let (old, new) = (gaps(&text), gaps(&after));
                    let signed = matches!(b, "-" | "+" | ":" | "@" | "?");
                    assert!(
                        old == new || (signed && matches!(a, "=" | "<" | ">")),
                        "{dialect:?}: {text} → {after}"
                    );
                }
            }
        }
    }
}

/// 1 MB 글을 정리하는 시간. `cargo test --release -p dadb-core large_format_time -- --ignored --nocapture`
#[test]
#[ignore = "시간을 재는 시험이다"]
fn large_format_time() {
    let one = "SELECT o.id, o.created_at, CASE WHEN a=1 THEN 'x' ELSE 'y' END FROM orders o JOIN users u ON u.id=o.user_id WHERE o.status='paid' AND o.id IN (1,2,3);\n";
    let many = one.repeat(1_000_000 / one.len());
    let rows: Vec<String> = (0..40_000)
        .map(|id| format!("({id},'name {id}')"))
        .collect();
    let insert = format!("INSERT INTO t (a,b) VALUES {}", rows.join(","));
    for (name, sql) in [("문장 여럿", many), ("INSERT 하나", insert)] {
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let outcome = format_sql(&sql, 0..sql.len(), Some(SqlDialect::Postgres), None);
            println!("{name} {} KB: {:?}", sql.len() / 1000, started.elapsed());
            assert!(matches!(outcome, FormatOutcome::Changed(_)));
        }
    }
}

/// `ClickHouse`의 절도 저마다 한 줄이다.
#[test]
fn clickhouse_clauses() {
    let check = |before, after| check_in(SqlDialect::ClickHouse, before, after);
    check(
        "select a,count() from db.t final prewhere d='x' and a>1 where b=2 group by a with totals having count()>1 order by a limit 3 by a limit 10 settings max_threads=1,final=1 format JSONEachRow",
        "
select a, count()
from db.t final
prewhere d = 'x'
  and a > 1
where b = 2
group by a with totals
having count() > 1
order by a
limit 3 by a
limit 10
settings max_threads = 1, final = 1
format JSONEachRow",
    );
    check(
        "from t select a where b=1",
        "
from t
select a
where b = 1",
    );
    check(
        "select x from t array join xs as x global any left join u on t.a=u.a asof join w using (a)",
        "
select x
from t
array join xs as x
global any left join u on t.a = u.a
asof join w using (a)",
    );
    check(
        "select d from t order by d with fill from 1 to 9 step 2",
        "
select d
from t
order by d with fill from 1 to 9 step 2",
    );
    // 절의 이름은 열과 함수의 이름으로도 쓴다.
    check(
        "select format, settings, format('{}', a), map('a', 1), {'a':1,'b':2} from t where format=1",
        "
select format, settings, format('{}', a), map('a', 1), {'a':1, 'b':2}
from t
where format = 1",
    );
    check(
        "select arrayMap(x->x+1,[1,2]), a?1:2 from t where id={id:UInt32} limit {n:UInt32}",
        "
select arrayMap(x->x+1, [1, 2]), a?1:2
from t
where id = {id:UInt32}
limit {n:UInt32}",
    );
}

/// 문장 뒤에 붙은 자료에서는 줄바꿈도 값이다.
#[test]
fn clickhouse_inline_data_is_left_alone() {
    let run = |sql: &str| {
        let dialect = Some(SqlDialect::ClickHouse);
        format_sql(sql, 0..sql.len(), dialect, None)
    };
    let data = "insert into t format CSV\n1,2\n3,4";
    assert_eq!(run(data), FormatOutcome::Skipped(FormatGap::Unsupported));
    assert_eq!(
        formatted(
            "insert into t (a,b) select a,b from u",
            SqlDialect::ClickHouse
        ),
        "insert into t (a, b)\nselect a, b\nfrom u"
    );
}

/// `DuckDB`의 절과, 떼면 뜻이 달라지는 연산자.
#[test]
fn duckdb_clauses() {
    let check = |before, after| check_in(SqlDialect::DuckDb, before, after);
    check(
        "from t select a,b::int where a=1",
        "
from t
select a, b::int
where a = 1",
    );
    check(
        "select *,row_number() over(partition by a order by b) r from t where a>1 qualify r=1 order by b",
        "
select *, row_number() over(partition by a order by b) r
from t
where a > 1
qualify r = 1
order by b",
    );
    check(
        "select a.b[1], {'x':1}, [1,2], x->'$.a' from t",
        "
select a.b[1], {'x':1}, [1, 2], x->'$.a'
from t",
    );
}
