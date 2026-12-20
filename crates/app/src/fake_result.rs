//! P0 동안 쓰는 가짜 결과. 행 번호만으로 값이 정해진다(같은 번호 → 같은 값).
//!
//! P0-4(#9)에서 실제 드라이버 결과로 바뀐다. 여러 타입, 한글, 줄바꿈, NULL, `NaN`을 섞어
//! 결과 표의 표시와 스크롤 성능을 실제에 가깝게 확인한다.

use std::sync::Arc;

use dadb_core::{
    ColumnInfo, ColumnKind, ColumnOrigin, Date, OriginName, ResultChunk, Time, Timestamp,
    TimestampTz, Value,
};

/// 가짜 결과의 행 수.
pub const FAKE_ROWS: usize = 100_000;
/// 한 번에 만들어 붙이는 행 수.
pub const FAKE_CHUNK_ROWS: usize = 1_000;

const COLUMNS: [(&str, &str, ColumnKind); 20] = [
    ("id", "int8", ColumnKind::Int),
    ("name_ko", "text", ColumnKind::Text),
    ("name_en", "text", ColumnKind::Text),
    ("email", "text", ColumnKind::Text),
    ("is_active", "bool", ColumnKind::Bool),
    ("age", "int4", ColumnKind::Int),
    ("score", "float8", ColumnKind::Float),
    ("price", "numeric", ColumnKind::Decimal),
    ("birth_date", "date", ColumnKind::Date),
    ("login_time", "time", ColumnKind::Time),
    ("created_at", "timestamp", ColumnKind::Timestamp),
    ("updated_at", "timestamptz", ColumnKind::TimestampTz),
    ("uid", "uuid", ColumnKind::Uuid),
    ("payload", "jsonb", ColumnKind::Json),
    ("avatar", "bytea", ColumnKind::Bytes),
    ("memo", "text", ColumnKind::Text),
    ("wait", "interval", ColumnKind::Other),
    ("category", "text", ColumnKind::Text),
    ("ratio", "float8", ColumnKind::Float),
    ("note_ko", "text", ColumnKind::Text),
];

const SURNAMES: [&str; 8] = ["김", "이", "박", "최", "정", "강", "조", "윤"];
const GIVEN_NAMES: [&str; 8] = [
    "민준", "서연", "도윤", "하은", "지호", "수아", "예준", "지우",
];
const CATEGORIES: [&str; 5] = ["가전", "도서", "식품", "의류", "스포츠"];
const NOTES: [&str; 4] = [
    "배송이 빨라서 만족스럽습니다. 다음에도 이용할게요.",
    "포장이 조금 아쉬웠지만 제품은 괜찮습니다.",
    "문의에 친절하게 답해 주셔서 감사합니다.",
    "가격 대비 품질이 좋아 주변에도 추천했습니다.",
];
/// 메모 열. 한글과 영어가 섞이고 줄바꿈이 있는 약 300자 문장들이다.
const MEMOS: [&str; 3] = [
    "주문 확인 후 출고 대기 중입니다. 고객 요청으로 포장을 두 겹으로 하고, 파손 주의 스티커를 붙였습니다.\n\
     Customer asked to deliver after 6 pm on weekdays. 경비실에 맡기지 말고 직접 전달해 달라는 메모가 있습니다.\n\
     재고 확인 결과 동일 모델이 두 개 남아 있어 하나는 예비로 확보해 두었습니다. Please double-check the serial number before shipping.",
    "반품 접수 건입니다. 상자 외관에 찍힘이 있어 사진을 첨부했고, 내용물은 이상이 없는 것으로 보입니다.\n\
     Refund will be processed after inspection, usually within 3 business days. 고객에게 문자로 안내를 보냈습니다.\n\
     다음 주 월요일까지 회수 기사가 방문할 예정이며, 회수 후 검수 결과를 이 메모에 이어서 적겠습니다.",
    "정기 구독 고객입니다. 매달 첫째 주에 같은 구성으로 발송하고, 이번 달부터 수량을 한 개 늘렸습니다.\n\
     Subscription renewed automatically; the card on file was updated last month. 결제 실패 시 바로 연락 주세요.\n\
     고객이 신제품 출시 소식을 받고 싶다고 하여 알림 수신에 동의한 것으로 처리했습니다. Thank you note included.",
];

/// 가짜 결과의 열 20개.
pub fn fake_columns() -> Arc<[ColumnInfo]> {
    COLUMNS
        .iter()
        .map(|&(name, db_type, kind)| ColumnInfo::new(name, db_type, kind))
        .collect()
}

/// [`fake_columns`]에 출처(`public.fake_items.<열>`)를 붙인 열(#71). `select * from fake_items …`의 열이다.
pub fn fake_item_columns() -> Arc<[ColumnInfo]> {
    COLUMNS
        .iter()
        .map(|&(name, db_type, kind)| {
            ColumnInfo::new(name, db_type, kind).with_origin(Some(ColumnOrigin::Named(
                OriginName::new("public", "fake_items", name),
            )))
        })
        .collect()
}

/// [`fake_item_columns`]와 같고 마지막 열(`note_ko`)만 출처가 없다. 테이블 열이 아닌 식 열이 든 결과다(#104).
pub fn calc_item_columns() -> Arc<[ColumnInfo]> {
    let mut columns = fake_item_columns().to_vec();
    if let Some(last) = columns.pop() {
        columns.push(last.with_origin(None));
    }
    columns.into()
}

/// 첫 열 이름만 [`fake_columns`]와 다른 열(#83 다시 실행한 결과의 열이 바뀐 경우).
pub fn renamed_fake_columns() -> Arc<[ColumnInfo]> {
    COLUMNS
        .iter()
        .enumerate()
        .map(|(index, &(name, db_type, kind))| {
            ColumnInfo::new(if index == 0 { "renamed_id" } else { name }, db_type, kind)
        })
        .collect()
}

/// `start_row`행부터 `rows`행을 만든다.
pub fn fake_chunk(start_row: usize, rows: usize) -> ResultChunk {
    let mut values = Vec::with_capacity(rows * COLUMNS.len());
    for row in start_row..start_row + rows {
        values.extend((0..COLUMNS.len()).map(|col| fake_value(row, col)));
    }
    ResultChunk::new(COLUMNS.len(), values).expect("가짜 묶음은 늘 열 20개씩 채운다")
}

/// 행이 `total`개인 결과를 `id` 내림차순으로 받을 때(서버에서 정렬, #82), `start_row`번째부터 `rows`행을 만든다.
pub fn fake_chunk_descending(total: usize, start_row: usize, rows: usize) -> ResultChunk {
    let mut values = Vec::with_capacity(rows * COLUMNS.len());
    for shown in start_row..start_row + rows {
        let row = total - 1 - shown;
        values.extend((0..COLUMNS.len()).map(|col| fake_value(row, col)));
    }
    ResultChunk::new(COLUMNS.len(), values).expect("가짜 묶음은 늘 열 20개씩 채운다")
}

/// `SplitMix64`. 행·열 번호를 고르게 섞인 64비트 값으로 바꾼다.
fn splitmix64(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// `hash % n`. 결과가 `n`보다 작으므로 `u32`에 늘 들어간다.
fn below(hash: u64, n: u32) -> u32 {
    u32::try_from(hash % u64::from(n)).unwrap_or(0)
}

/// `0..n` 범위의 배열 첨자.
fn pick(hash: u64, n: usize) -> usize {
    usize::try_from(hash % n as u64).unwrap_or(0)
}

fn days_between(from: Date, to: Date, hash: u64) -> Date {
    let span = u32::try_from(to.days() - from.days()).unwrap_or(1);
    Date::from_days(from.days() + i32::try_from(below(hash, span)).unwrap_or(0))
}

fn fake_date(year_from: i32, year_to: i32, hash: u64) -> Date {
    let from = Date::from_ymd(year_from, 1, 1).expect("1월 1일은 늘 있다");
    let to = Date::from_ymd(year_to, 12, 31).expect("12월 31일은 늘 있다");
    days_between(from, to, hash)
}

fn fake_time(hash: u64) -> Time {
    let micros = hash % 86_400_000_000;
    Time::from_micros(i64::try_from(micros).unwrap_or(0)).expect("하루 안의 마이크로초다")
}

fn fake_value(row: usize, col: usize) -> Value {
    let hash = splitmix64((row as u64) << 5 | col as u64);
    let number = row + 1;
    match col {
        0 => Value::Int(i64::try_from(number).unwrap_or(i64::MAX)),
        1 => Value::Text(
            format!(
                "{}{}",
                SURNAMES[pick(hash, SURNAMES.len())],
                GIVEN_NAMES[pick(hash >> 8, GIVEN_NAMES.len())]
            )
            .into(),
        ),
        2 => Value::Text(format!("user{number}").into()),
        3 => Value::Text(format!("user{number}@example.com").into()),
        4 => Value::Bool(hash & 1 == 0),
        5 if hash.is_multiple_of(10) => Value::Null,
        5 => Value::Int(18 + i64::from(below(hash, 60))),
        6 if row.is_multiple_of(997) => Value::Float(f64::NAN),
        6 if row.is_multiple_of(1009) => Value::Float(f64::INFINITY),
        6 => Value::Float(f64::from(below(hash, 1_000_000)) / 100.0 - 5_000.0),
        7 => {
            Value::Decimal(format!("{}.{:02}", below(hash, 100_000), below(hash >> 20, 100)).into())
        }
        8 => Value::Date(fake_date(1950, 2010, hash)),
        9 => Value::Time(fake_time(hash)),
        10 => Value::Timestamp(
            Timestamp::new(fake_date(2020, 2026, hash), fake_time(hash >> 7))
                .expect("2020~2026년은 i64 마이크로초에 들어간다"),
        ),
        11 => Value::TimestampTz(
            TimestampTz::from_utc(fake_date(2020, 2026, hash >> 3), fake_time(hash >> 11))
                .expect("2020~2026년은 i64 마이크로초에 들어간다"),
        ),
        12 => {
            let high = splitmix64(hash).to_be_bytes();
            let low = hash.to_be_bytes();
            let mut uuid = [0u8; 16];
            uuid[..8].copy_from_slice(&high);
            uuid[8..].copy_from_slice(&low);
            Value::Uuid(uuid)
        }
        13 => Value::Json(
            format!(
                r#"{{"row":{number},"tags":["a","b"],"ok":{}}}"#,
                hash & 2 == 0
            )
            .into(),
        ),
        14 => {
            let len = 8 + pick(hash, 57);
            let mut state = hash;
            let bytes: Box<[u8]> = (0..len)
                .map(|_| {
                    state = splitmix64(state);
                    state.to_be_bytes()[0]
                })
                .collect();
            Value::Bytes(bytes)
        }
        15 => Value::Text(MEMOS[pick(hash, MEMOS.len())].into()),
        16 if hash & 1 == 0 => Value::Null,
        16 => Value::Other(
            format!(
                "{} days {:02}:{:02}:{:02}",
                below(hash, 30),
                below(hash >> 8, 24),
                below(hash >> 16, 60),
                below(hash >> 24, 60)
            )
            .into(),
        ),
        17 => Value::Text(CATEGORIES[pick(hash, CATEGORIES.len())].into()),
        18 => Value::Float(f64::from(below(hash, 1_000_001)) / 1_000_000.0),
        19 if row.is_multiple_of(50) => Value::Text("".into()),
        19 => Value::Text(NOTES[pick(hash, NOTES.len())].into()),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::mem::discriminant;

    use dadb_core::Value;

    use super::{FAKE_CHUNK_ROWS, fake_chunk, fake_columns};

    fn all_values(start_row: usize, rows: usize) -> Vec<Value> {
        let chunk = fake_chunk(start_row, rows);
        (0..chunk.row_count())
            .flat_map(|row| chunk.row(row).unwrap().to_vec())
            .collect()
    }

    fn is_hangul(ch: char) -> bool {
        ('\u{AC00}'..='\u{D7A3}').contains(&ch)
    }

    #[test]
    fn fake_columns_has_twenty_named_columns() {
        let columns = fake_columns();

        assert_eq!(columns.len(), 20);
        assert_eq!((&*columns[0].name, &*columns[0].db_type), ("id", "int8"));
        assert_eq!(
            (&*columns[19].name, &*columns[19].db_type),
            ("note_ko", "text")
        );
    }

    #[test]
    fn fake_chunk_is_deterministic() {
        // NaN은 자기 자신과 같지 않으므로 값 대신 표시 문자열로 비교한다.
        let shown = |values: Vec<Value>| -> Vec<String> {
            values
                .iter()
                .map(|value| value.display_text(200, &dadb_core::FixedOffset::UTC))
                .collect()
        };

        let first = shown(all_values(500, 10));
        let second = shown(all_values(500, 10));

        assert_eq!(first.len(), 10 * 20);
        assert_eq!(first, second);
    }

    #[test]
    fn fake_rows_cover_every_value_kind() {
        let values = all_values(0, FAKE_CHUNK_ROWS);

        let kinds: HashSet<_> = values.iter().map(discriminant).collect();

        assert_eq!(kinds.len(), 14);
    }

    #[test]
    fn fake_rows_include_korean_newlines_and_nan() {
        let values = all_values(0, FAKE_CHUNK_ROWS);

        assert!(
            values
                .iter()
                .any(|v| matches!(v, Value::Text(t) if t.chars().any(is_hangul)))
        );
        assert!(
            values
                .iter()
                .any(|v| matches!(v, Value::Text(t) if t.contains('\n')))
        );
        assert!(
            values
                .iter()
                .any(|v| matches!(v, Value::Float(x) if x.is_nan()))
        );
    }

    #[test]
    fn fake_chunk_ids_follow_row_numbers() {
        let chunk = fake_chunk(99_000, 1_000);

        assert_eq!(chunk.row_count(), 1_000);
        assert_eq!(chunk.row(999).unwrap()[0], Value::Int(100_000));
    }
}
