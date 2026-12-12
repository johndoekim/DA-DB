use std::sync::Arc;

use super::{FilterError, FilterOp, FilterScratch, RowFilter, filter_order, row_matches};
use crate::result::{ColumnInfo, ColumnKind, ResultChunk, ResultRows, SortDirection};
use crate::value::{Array, ArrayDim, Date, FixedOffset, Time, TimestampTz, UtcOffsetSource, Value};

const KST: FixedOffset = FixedOffset::from_seconds(9 * 3600);

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn dec(text: &str) -> Value {
    Value::Decimal(text.into())
}

fn filter(op: FilterOp, operand: &str) -> RowFilter {
    RowFilter::new(0, op, operand, ColumnKind::Other).unwrap()
}

/// `value`가 `op operand` 조건에 맞는지(PC 시간대는 서울).
fn passes(value: &Value, op: FilterOp, operand: &str) -> bool {
    passes_in(value, op, operand, &KST)
}

fn passes_in(value: &Value, op: FilterOp, operand: &str, zone: &dyn UtcOffsetSource) -> bool {
    filter(op, operand).matches(value, &mut FilterScratch::default(), zone)
}

#[test]
fn equal_compares_shown_text_exactly() {
    assert!(passes(&text("김민준"), FilterOp::Equal, "김민준"));
    assert!(!passes(&text("김민준"), FilterOp::Equal, "김민"));
    // `=`는 대소문자를 가린다.
    assert!(!passes(&text("Seoul"), FilterOp::Equal, "seoul"));
    assert!(passes(&text("Seoul"), FilterOp::NotEqual, "seoul"));
    // 앞뒤 공백도 값의 일부다.
    assert!(!passes(&text("a "), FilterOp::Equal, "a"));
    assert!(passes(&Value::Bool(true), FilterOp::Equal, "true"));
}

#[test]
fn contains_ignores_case() {
    assert!(passes(&text("Hello World"), FilterOp::Contains, "WORLD"));
    assert!(passes(
        &text("서울특별시 강남구"),
        FilterOp::Contains,
        "강남"
    ));
    assert!(!passes(&text("서울특별시"), FilterOp::Contains, "부산"));
    assert!(passes(&text("서울특별시"), FilterOp::NotContains, "부산"));
    assert!(!passes(&text("ÄRGER"), FilterOp::NotContains, "ärg"));
    // JSON·바이트도 보이는 글자에서 찾는다.
    assert!(passes(
        &Value::Json(r#"{"Name": "x"}"#.into()),
        FilterOp::Contains,
        "\"name\""
    ));
    assert!(passes(
        &Value::Bytes(vec![0xde, 0xad].into()),
        FilterOp::Contains,
        "DEAD"
    ));
}

/// ASCII 구간을 한꺼번에 바꾸는 소문자 바꾸기가 글자마다 바꾼 것과 같다.
#[test]
fn fold_matches_char_lowercase() {
    for text in [
        "",
        "ABC",
        "AbC 가나 ÄÖ İ ΣΑΣ x",
        "가",
        "Ä",
        "Memo 1 메모입니다. The QUICK",
    ] {
        let mut out = String::from("앞 내용");
        super::fold_into(&mut out, text);
        let expected: String = text.chars().flat_map(char::to_lowercase).collect();
        assert_eq!(out, expected, "{text}");
    }
}

#[test]
fn null_matches_only_null_conditions() {
    let null = Value::Null;
    assert!(passes(&null, FilterOp::IsNull, ""));
    assert!(!passes(&null, FilterOp::IsNotNull, ""));
    for op in [
        FilterOp::Equal,
        FilterOp::NotEqual,
        FilterOp::Contains,
        FilterOp::NotContains,
        FilterOp::Less,
        FilterOp::LessOrEqual,
        FilterOp::Greater,
        FilterOp::GreaterOrEqual,
    ] {
        assert!(!passes(&null, op, "x"), "{op:?}");
    }
    assert!(!passes(&text(""), FilterOp::IsNull, ""));
    assert!(passes(&text(""), FilterOp::IsNotNull, ""));
}

#[test]
fn numbers_compare_as_numbers() {
    assert!(passes(&Value::Int(10), FilterOp::Greater, "9"));
    assert!(passes(&Value::Int(10), FilterOp::Equal, "10.00"));
    assert!(passes(&Value::Int(-3), FilterOp::Less, "-2.5"));
    assert!(passes(&dec("1.10"), FilterOp::Equal, "1.1"));
    assert!(passes(
        &dec("12345678901234567890.5"),
        FilterOp::Greater,
        "12345678901234567890"
    ));
    assert!(passes(&Value::Float(0.1), FilterOp::Equal, "0.1"));
    assert!(passes(&Value::Float(2.5), FilterOp::GreaterOrEqual, "2.5"));
    assert!(passes(&Value::Float(2.5), FilterOp::LessOrEqual, " 2.5 "));
    // 2^53 + 1은 실수로 바꾸면 2^53과 같아진다. 수 글자로 비교해야 가른다.
    assert!(!passes(
        &Value::Int(9_007_199_254_740_993),
        FilterOp::Equal,
        "9007199254740992"
    ));
    assert!(passes(
        &Value::Int(9_007_199_254_740_993),
        FilterOp::Equal,
        "+9007199254740993"
    ));
    // 수로 읽히지 않는 값(`NaN`)은 어느 수보다 크다(정렬과 같다).
    assert!(passes(&dec("NaN"), FilterOp::Greater, "1000"));
}

#[test]
fn text_compares_by_code_point() {
    assert!(passes(&text("b"), FilterOp::Greater, "a"));
    assert!(passes(&text("가"), FilterOp::Greater, "Z"));
    // 수 열이 아니면 수처럼 보이는 글자도 글자로 비교한다.
    assert!(passes(&text("10"), FilterOp::Less, "9"));
}

#[test]
fn dates_compare_by_prefix() {
    let day = Value::Date(Date::from_ymd(2026, 12, 1).unwrap());
    assert!(passes(&day, FilterOp::GreaterOrEqual, "2026-12-01"));
    assert!(passes(&day, FilterOp::Less, "2026-12-02"));
    let at = Value::TimestampTz(
        TimestampTz::from_utc(
            Date::from_ymd(2026, 12, 1).unwrap(),
            Time::from_hms_micro(15, 30, 0, 0).unwrap(),
        )
        .unwrap(),
    );
    // 서울로는 12월 2일 0시 30분이다. 보이는 글자로 거른다.
    assert!(passes(&at, FilterOp::GreaterOrEqual, "2026-12-02"));
    assert!(passes(&at, FilterOp::Contains, "+09"));
    assert!(!passes_in(
        &at,
        FilterOp::GreaterOrEqual,
        "2026-12-02",
        &FixedOffset::UTC
    ));
}

#[test]
fn arrays_filter_by_shown_text() {
    let array = Value::Array(Box::new(
        Array::new(
            vec![ArrayDim { lower: 1, len: 2 }],
            vec![text("사과"), text("배 맛")],
        )
        .unwrap(),
    ));
    assert!(passes(&array, FilterOp::Equal, r#"{사과,"배 맛"}"#));
    assert!(passes(&array, FilterOp::Contains, "사과"));
}

#[test]
fn new_rejects_missing_or_wrong_operand() {
    assert_eq!(
        RowFilter::new(0, FilterOp::Contains, "", ColumnKind::Text),
        Err(FilterError::Empty)
    );
    assert_eq!(
        RowFilter::new(0, FilterOp::Greater, "열", ColumnKind::Int),
        Err(FilterError::NotNumber)
    );
    assert_eq!(
        RowFilter::new(0, FilterOp::Less, "1e5", ColumnKind::Decimal),
        Err(FilterError::NotNumber)
    );
    // 같다·포함은 수 열에도 아무 글자나 받는다(SQLite는 수 열에 글자를 담기도 한다).
    assert!(RowFilter::new(0, FilterOp::Equal, "없음", ColumnKind::Int).is_ok());
    assert!(RowFilter::new(0, FilterOp::Greater, "열", ColumnKind::Text).is_ok());
    assert_eq!(
        RowFilter::new(0, FilterOp::Less, "", ColumnKind::Text),
        Err(FilterError::Empty)
    );
    // NULL 조건은 값이 없어도 되고, 넣었어도 버린다.
    let null = RowFilter::new(3, FilterOp::IsNull, "무시", ColumnKind::Int).unwrap();
    assert_eq!(null.operand(), "");
    assert_eq!(null.col(), 3);
    assert_eq!(null.op(), FilterOp::IsNull);
}

#[test]
fn equal_compares_with_empty_text() {
    let empty = text("");
    let filled = text("a");
    assert!(passes(&empty, FilterOp::Equal, ""));
    assert!(!passes(&filled, FilterOp::Equal, ""));
    assert!(passes(&filled, FilterOp::NotEqual, ""));
    assert!(!passes(&empty, FilterOp::NotEqual, ""));
    // NULL은 빈 글자가 아니다.
    assert!(!passes(&Value::Null, FilterOp::Equal, ""));
    assert!(!passes(&Value::Null, FilterOp::NotEqual, ""));
}

fn rows(values: &[(i64, Option<&str>)]) -> ResultRows {
    let columns: Arc<[ColumnInfo]> = Arc::from([
        ColumnInfo::new("id", "int8", ColumnKind::Int),
        ColumnInfo::new("name", "text", ColumnKind::Text),
    ]);
    let mut rows = ResultRows::new(columns);
    // 묶음 둘로 나눠 묶음 경계를 넘는지도 본다.
    let (first, second) = values.split_at(values.len() / 2);
    for part in [first, second] {
        let flat = part
            .iter()
            .flat_map(|&(id, name)| [Value::Int(id), name.map_or(Value::Null, text)])
            .collect();
        rows.push_chunk(ResultChunk::new(2, flat).unwrap()).unwrap();
    }
    rows
}

fn sample() -> ResultRows {
    rows(&[
        (3, Some("김민준")),
        (1, Some("이서연")),
        (5, None),
        (2, Some("김하은")),
        (4, Some("박도윤")),
        (6, Some("김지우")),
    ])
}

#[test]
fn filter_order_keeps_matching_rows_in_given_order() {
    let rows = sample();
    let kim = RowFilter::new(1, FilterOp::Contains, "김", ColumnKind::Text).unwrap();

    assert_eq!(
        filter_order(&rows, std::slice::from_ref(&kim), None, &KST),
        vec![0, 3, 5]
    );

    let by_id = rows.sorted_order(0, SortDirection::Descending);
    assert_eq!(
        filter_order(&rows, std::slice::from_ref(&kim), Some(&by_id), &KST),
        vec![5, 0, 3]
    );

    // 여러 조건은 모두 맞아야 한다.
    let small = RowFilter::new(0, FilterOp::LessOrEqual, "3", ColumnKind::Int).unwrap();
    assert_eq!(filter_order(&rows, &[kim, small], None, &KST), vec![0, 3]);
}

#[test]
fn filter_order_without_filters_returns_order() {
    let rows = sample();
    assert_eq!(filter_order(&rows, &[], None, &KST), vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(filter_order(&rows, &[], Some(&[2, 0]), &KST), vec![2, 0]);
}

#[test]
fn filter_on_missing_column_keeps_nothing() {
    let rows = sample();
    let missing = RowFilter::new(9, FilterOp::IsNull, "", ColumnKind::Text).unwrap();
    assert_eq!(
        filter_order(&rows, &[missing], None, &KST),
        Vec::<u32>::new()
    );
}

#[test]
fn row_matches_checks_one_row() {
    let filters = [
        RowFilter::new(1, FilterOp::IsNotNull, "", ColumnKind::Text).unwrap(),
        RowFilter::new(0, FilterOp::Greater, "1", ColumnKind::Int).unwrap(),
    ];
    let mut scratch = FilterScratch::default();
    assert!(row_matches(
        &filters,
        &[Value::Int(2), text("a")],
        &mut scratch,
        &KST
    ));
    assert!(!row_matches(
        &filters,
        &[Value::Int(2), Value::Null],
        &mut scratch,
        &KST
    ));
    assert!(!row_matches(
        &filters,
        &[Value::Int(1), text("a")],
        &mut scratch,
        &KST
    ));
    assert!(row_matches(&[], &[Value::Null], &mut scratch, &KST));
}

#[test]
fn op_labels_and_operands() {
    assert_eq!(FilterOp::ALL.len(), 10);
    assert_eq!(FilterOp::Contains.label(), "포함");
    assert!(FilterOp::Equal.needs_operand());
    assert!(!FilterOp::IsNotNull.needs_operand());
}

/// 10만 행(1,000행 묶음 100개)을 조건 종류마다 거르는 시간. 수행계획서 3.4절: 늘 백그라운드에서 하지만 시간을
/// 적는다. `cargo test -p dadb-core --release -- --ignored filter_100k_rows_time --nocapture`
#[test]
#[ignore = "측정용: 10만 행 거르기 시간(release로 돌린다)"]
fn filter_100k_rows_time() {
    use std::time::Instant;

    const NAMES: [&str; 8] = [
        "김민준",
        "이서연",
        "박도윤",
        "최하은",
        "정지호",
        "강수아",
        "조예준",
        "윤지우",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let columns: Arc<[ColumnInfo]> = Arc::from([
        ColumnInfo::new("id", "int8", ColumnKind::Int),
        ColumnInfo::new("name", "text", ColumnKind::Text),
        ColumnInfo::new("price", "numeric", ColumnKind::Decimal),
        ColumnInfo::new("memo", "text", ColumnKind::Text),
    ]);
    let mut rows = ResultRows::new(columns);
    for _ in 0..100 {
        let mut values = Vec::with_capacity(4_000);
        for _ in 0..1_000 {
            let n = next();
            values.push(Value::Int(i64::try_from(n % 1_000_000).unwrap()));
            values.push(text(&format!(
                "{}{}",
                NAMES[usize::try_from(n % 8).unwrap()],
                n % 10_000
            )));
            values.push(dec(&format!("{}.{:02}", n % 100_000, (n >> 20) % 100)));
            values.push(text(&format!(
                "Memo {n} 메모입니다. The quick brown fox jumps over the lazy dog {}",
                n % 977
            )));
        }
        rows.push_chunk(ResultChunk::new(4, values).unwrap())
            .unwrap();
    }

    let sorted = rows.sorted_order(0, SortDirection::Ascending);
    let cases = [
        (
            "정수 >",
            RowFilter::new(0, FilterOp::Greater, "500000", ColumnKind::Int),
            None,
        ),
        (
            "글자 =",
            RowFilter::new(1, FilterOp::Equal, "박도윤42", ColumnKind::Text),
            None,
        ),
        (
            "글자 포함(이름)",
            RowFilter::new(1, FilterOp::Contains, "민준", ColumnKind::Text),
            None,
        ),
        (
            "글자 포함(긴 메모)",
            RowFilter::new(3, FilterOp::Contains, "LAZY DOG 97", ColumnKind::Text),
            None,
        ),
        (
            "numeric ≥",
            RowFilter::new(2, FilterOp::GreaterOrEqual, "50000.5", ColumnKind::Decimal),
            None,
        ),
        (
            "정렬 순서 + 글자 포함",
            RowFilter::new(1, FilterOp::Contains, "민준", ColumnKind::Text),
            Some(&sorted[..]),
        ),
    ];
    for (name, filter, order) in cases {
        let filter = [filter.unwrap()];
        let mut times = Vec::new();
        let mut kept = 0;
        for _ in 0..5 {
            let start = Instant::now();
            kept = filter_order(&rows, &filter, order, &KST).len();
            times.push(start.elapsed());
        }
        times.sort();
        println!(
            "{name}: 맞는 행 {kept}, 중앙값 {:?}, 최대 {:?}",
            times[2], times[4]
        );
    }
}
