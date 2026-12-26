//! 정리한 SQL(#162)이 처음 글과 같은 결과를 내는지 서버로 견줄 문장들. 드라이버 통합 테스트들이 `#[path]`로 함께 쓴다.

use dadb_core::{FormatOutcome, KeywordCase, SqlDialect, format_sql};

/// [`pairs`]의 문장이 읽는 테이블을 만든다.
pub const SETUP: [&str; 4] = [
    "CREATE TABLE fmt_t (id INT, name VARCHAR(20), amount DECIMAL(10,2), day VARCHAR(10))",
    "CREATE TABLE fmt_u (t_id INT, kind VARCHAR(10))",
    "INSERT INTO fmt_t VALUES (1,'a  from b',10.5,'2026-01-01'),(2,'it''s -- x',-1,'2026-01-02'),\
     (3,NULL,0.25,'2026-02-01'),(-4,'a',NULL,NULL)",
    "INSERT INTO fmt_u VALUES (1,'x'),(1,'y'),(3,'x'),(-4,NULL)",
];

/// 네 DB가 모두 읽는 문장. 붙여 쓴 연산자, 주석, 여러 줄, 서브쿼리를 섞었다.
const COMMON: [&str; 7] = [
    "select t.id,t.name from fmt_t t where t.id=-4 or t.id>=1 and t.id<>2 and t.amount<=10.5 order by t.id",
    "select t.id,u.kind,case when u.kind='x'then 1 when u.kind is null then -1 else 0 end as k from fmt_t t \
     left join fmt_u u on u.t_id=t.id and u.kind<>'y' where t.name like'a%' or t.name is null order by t.id",
    "select /* hint? */ name -- select 1\n , count(*) as n,sum(amount) as s from fmt_t\n-- where 1=0\n\
     where name is not null group by name having count(*)>0 order by name",
    "select x.id from (select id,amount*2 as double_amount,amount-1 as less from fmt_t where amount between -1 and 5 \
     and day>='2026-01-01') x where x.double_amount>-5 order by x.id",
    "with a as (select id from fmt_t where id>0),b as (select t_id from fmt_u where kind in('x','y')) \
     select a.id from a where exists(select 1 from b where b.t_id=a.id) union all select 100 order by 1",
    "select id,row_number()over(partition by day order by id desc) as r,sum(amount) over (order by id rows between \
     unbounded preceding and current row) as running_total_of_amounts from fmt_t order by id",
    "select id from fmt_t where id in (1,2,3,-4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29) \
     and not(id=2) order by id",
];

/// 처음 글과 정리한 글. 정리할 때 예약어도 대문자로 바꾼다. `extra`는 그 DB에만 있는 문법이다.
pub fn pairs(dialect: SqlDialect, extra: &[&str]) -> Vec<(String, String)> {
    COMMON
        .iter()
        .chain(extra)
        .map(|sql| {
            let outcome = format_sql(sql, 0..sql.len(), Some(dialect), Some(KeywordCase::Upper));
            let FormatOutcome::Changed(edit) = outcome else {
                panic!("바뀌어야 한다: {outcome:?}\n{sql}");
            };
            let mut after = (*sql).to_owned();
            after.replace_range(edit.range, &edit.text);
            ((*sql).to_owned(), after)
        })
        .collect()
}
