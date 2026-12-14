//! 배열, 범위, 다중 범위, 복합 타입(`record` 포함)의 바이너리 해석.
//!
//! 형식은 PostgreSQL 함수 `array_send`, `range_send`, `multirange_send`, `record_send`다. 길이 칸을 믿고
//! 미리 메모리를 잡지 않는다. 남은 바이트로 담을 수 있는 수보다 크면 할당하기 전에 거절한다.

use dadb_core::{Array, ArrayDim, Range, RangeBound, Value};
use tokio_postgres::types::Type;

use super::{DecodeError, Decoder, MAX_NESTING, decoder_for};

/// PostgreSQL 배열의 최대 차원 수(`MAXDIM`).
const MAX_ARRAY_DIMS: i32 = 6;

/// 범위 플래그(`rangetypes.h`).
const RANGE_EMPTY: u8 = 0x01;
const RANGE_LB_INC: u8 = 0x02;
const RANGE_UB_INC: u8 = 0x04;
const RANGE_LB_INF: u8 = 0x08;
const RANGE_UB_INF: u8 = 0x10;
const RANGE_LB_NULL: u8 = 0x20;
const RANGE_UB_NULL: u8 = 0x40;

/// 길이 칸(i32)의 바이트 수. 원소마다 적어도 이만큼 있다.
const LENGTH_FIELD: usize = 4;

/// 바이트를 앞에서부터 읽는다. 모자라면 그 타입의 `Malformed`다.
struct Reader<'a> {
    raw: &'a [u8],
    type_name: &'static str,
}

impl<'a> Reader<'a> {
    const fn new(raw: &'a [u8], type_name: &'static str) -> Self {
        Self { raw, type_name }
    }

    const fn malformed(&self) -> DecodeError {
        DecodeError::Malformed {
            type_name: self.type_name,
        }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let (head, rest) = self.raw.split_first_chunk::<N>().ok_or(self.malformed())?;
        self.raw = rest;
        Ok(*head)
    }

    fn i32(&mut self) -> Result<i32, DecodeError> {
        self.take().map(i32::from_be_bytes)
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        self.take().map(u32::from_be_bytes)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        self.take::<1>().map(|[byte]| byte)
    }

    /// 0 이상의 수(원소 수, 필드 수).
    fn count(&mut self) -> Result<usize, DecodeError> {
        let count = self.i32()?;
        usize::try_from(count).map_err(|_| self.malformed())
    }

    /// 길이(i32, −1은 NULL)와 그만큼의 바이트.
    fn item(&mut self) -> Result<Option<&'a [u8]>, DecodeError> {
        let len = self.i32()?;
        if len == -1 {
            return Ok(None);
        }
        let len = usize::try_from(len).map_err(|_| self.malformed())?;
        let (item, rest) = self.raw.split_at_checked(len).ok_or(self.malformed())?;
        self.raw = rest;
        Ok(Some(item))
    }

    /// `count`개를 담으려면 적어도 `count × per_item`바이트가 남아 있어야 한다.
    fn ensure_room(&self, count: usize, per_item: usize) -> Result<(), DecodeError> {
        match count.checked_mul(per_item) {
            Some(need) if need <= self.raw.len() => Ok(()),
            _ => Err(self.malformed()),
        }
    }

    /// 남은 바이트가 없어야 한다.
    fn finish(&self) -> Result<(), DecodeError> {
        if self.raw.is_empty() {
            Ok(())
        } else {
            Err(self.malformed())
        }
    }
}

/// 담는 값 안의 깊이. `depth`는 담는 값 자신을 담은 바깥 값의 수다.
fn inner(depth: u8) -> Result<u8, DecodeError> {
    if depth >= MAX_NESTING {
        Err(DecodeError::TooDeep)
    } else {
        Ok(depth + 1)
    }
}

/// 배열: 차원 수, NULL 있음, 원소 OID, 차원마다 길이와 하한, 원소마다 길이와 바이트.
pub(super) fn array(element: &Decoder, raw: &[u8], depth: u8) -> Result<Value, DecodeError> {
    let depth = inner(depth)?;
    let mut reader = Reader::new(raw, "array");
    let ndim = reader.i32()?;
    if !(0..=MAX_ARRAY_DIMS).contains(&ndim) {
        return Err(reader.malformed());
    }
    let _has_null = reader.i32()?;
    let _element_oid = reader.u32()?;
    let mut dims = Vec::new();
    for _ in 0..ndim {
        let len = reader.count()?;
        let lower = reader.i32()?;
        dims.push(ArrayDim { lower, len });
    }
    // 길이 0인 차원이 있으면 원소가 없다. 안쪽 차원의 곱은 넘칠 수 있어 세지 않는다(#75).
    let count = if dims.is_empty() || dims.iter().any(|dim| dim.len == 0) {
        0
    } else {
        dims.iter()
            .try_fold(1_usize, |count, dim| count.checked_mul(dim.len))
            .ok_or(reader.malformed())?
    };
    reader.ensure_room(count, LENGTH_FIELD)?;
    let mut elements = Vec::with_capacity(count);
    for _ in 0..count {
        elements.push(element.decode_in(reader.item()?, depth)?);
    }
    reader.finish()?;
    Array::new(dims, elements)
        .map(|array| Value::Array(Box::new(array)))
        .ok_or(reader.malformed())
}

/// 범위: 플래그 1바이트, 있는 경계마다 길이와 바이트.
pub(super) fn range(bound: &Decoder, raw: &[u8], depth: u8) -> Result<Range, DecodeError> {
    let depth = inner(depth)?;
    let mut reader = Reader::new(raw, "range");
    let flags = reader.u8()?;
    if flags & RANGE_EMPTY != 0 {
        reader.finish()?;
        return Ok(Range::Empty);
    }
    let lower = range_bound(
        &mut reader,
        bound,
        flags & (RANGE_LB_INF | RANGE_LB_NULL) == 0,
        flags & RANGE_LB_INC != 0,
        depth,
    )?;
    let upper = range_bound(
        &mut reader,
        bound,
        flags & (RANGE_UB_INF | RANGE_UB_NULL) == 0,
        flags & RANGE_UB_INC != 0,
        depth,
    )?;
    reader.finish()?;
    Ok(Range::Bounded { lower, upper })
}

fn range_bound(
    reader: &mut Reader<'_>,
    decoder: &Decoder,
    present: bool,
    inclusive: bool,
    depth: u8,
) -> Result<RangeBound, DecodeError> {
    if !present {
        return Ok(RangeBound::Unbounded);
    }
    let raw = reader.item()?.ok_or(reader.malformed())?;
    let value = decoder.decode_in(Some(raw), depth)?;
    Ok(if inclusive {
        RangeBound::Inclusive(value)
    } else {
        RangeBound::Exclusive(value)
    })
}

/// 다중 범위: 범위 수, 범위마다 길이와 범위 바이트.
pub(super) fn multirange(bound: &Decoder, raw: &[u8], depth: u8) -> Result<Value, DecodeError> {
    let depth = inner(depth)?;
    let mut reader = Reader::new(raw, "multirange");
    let count = reader.count()?;
    reader.ensure_room(count, LENGTH_FIELD)?;
    let mut ranges = Vec::with_capacity(count);
    for _ in 0..count {
        let raw = reader.item()?.ok_or(reader.malformed())?;
        ranges.push(range(bound, raw, depth)?);
    }
    reader.finish()?;
    Ok(Value::Multirange(ranges.into()))
}

/// 이름 있는 복합 타입: 필드 수, 필드마다 OID와 길이와 바이트. 필드 타입은 실행 전에 안다.
///
/// `tokio-postgres`는 복합 타입의 필드를 연결 내내 캐시한다. 같은 연결에서 `ALTER TYPE`·`ALTER TABLE`로
/// 필드가 바뀌면 서버가 보낸 필드 수나 OID가 `fields`와 다르다. 그때는 [`record`]처럼 값마다 오는 OID로
/// 읽는다. 캐시대로 읽으면 결과 전체가 실패하거나 다른 타입의 바이트를 잘못 보인다.
pub(super) fn composite(
    fields: &[(u32, Decoder)],
    raw: &[u8],
    depth: u8,
) -> Result<Value, DecodeError> {
    let mut reader = Reader::new(raw, "composite");
    if reader.count()? != fields.len() {
        return record(raw, depth);
    }
    let inside = inner(depth)?;
    let mut values = Vec::with_capacity(fields.len());
    for (expected, decoder) in fields {
        if reader.u32()? != *expected {
            return record(raw, depth);
        }
        values.push(decoder.decode_in(reader.item()?, inside)?);
    }
    reader.finish()?;
    Ok(Value::Composite(values.into()))
}

/// 익명 `record`(`ROW(1, 'a')`). 필드 타입을 실행 전에 알 수 없어 값마다 오는 OID로 해석한다.
///
/// 내장 타입이 아닌 필드(사용자 정의 타입)나 money(소수 자리를 물을 수 없다)가 있으면 셀을 `(record)`로
/// 둔다. 결과 전체를 실패로 두지 않는다.
pub(super) fn record(raw: &[u8], depth: u8) -> Result<Value, DecodeError> {
    let depth = inner(depth)?;
    let mut reader = Reader::new(raw, "record");
    let count = reader.count()?;
    // 필드마다 OID(4바이트)와 길이 칸이 있다.
    reader.ensure_room(count, 4 + LENGTH_FIELD)?;
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let oid = reader.u32()?;
        let raw = reader.item()?;
        let decoder = Type::from_oid(oid).map(|ty| decoder_for(&ty, None));
        match decoder {
            Some(decoder) if !matches!(decoder, Decoder::Unsupported(_)) => {
                values.push(decoder.decode_in(raw, depth)?);
            }
            _ => return Ok(Value::Other("(record)".into())),
        }
    }
    reader.finish()?;
    Ok(Value::Composite(values.into()))
}

#[cfg(test)]
mod tests {
    use dadb_core::{Array, ArrayDim, ColumnKind, FixedOffset, Range, RangeBound, Value};
    use tokio_postgres::types::{Field, Kind, Type};

    use crate::decode::{DecodeError, Decoder, decoder_for};

    /// 길이(i32, `None`이면 −1)와 바이트.
    fn item(raw: Option<&[u8]>) -> Vec<u8> {
        match raw {
            Some(bytes) => {
                let mut out = i32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
                out.extend(bytes);
                out
            }
            None => (-1_i32).to_be_bytes().to_vec(),
        }
    }

    fn int4(value: i32) -> Vec<u8> {
        value.to_be_bytes().to_vec()
    }

    fn int_array(dims: &[(i32, i32)], elements: &[Option<i32>]) -> Vec<u8> {
        let mut raw = Vec::new();
        raw.extend(i32::try_from(dims.len()).unwrap().to_be_bytes());
        raw.extend(i32::from(elements.iter().any(Option::is_none)).to_be_bytes());
        raw.extend(Type::INT4.oid().to_be_bytes());
        for &(len, lower) in dims {
            raw.extend(len.to_be_bytes());
            raw.extend(lower.to_be_bytes());
        }
        for element in elements {
            raw.extend(item(element.map(int4).as_deref()));
        }
        raw
    }

    fn int_range(flags: u8, lower: Option<i32>, upper: Option<i32>) -> Vec<u8> {
        let mut raw = vec![flags];
        for bound in [lower, upper].into_iter().flatten() {
            raw.extend(item(Some(&int4(bound))));
        }
        raw
    }

    fn record(fields: &[(u32, Option<&[u8]>)]) -> Vec<u8> {
        let mut raw = i32::try_from(fields.len()).unwrap().to_be_bytes().to_vec();
        for &(oid, value) in fields {
            raw.extend(oid.to_be_bytes());
            raw.extend(item(value));
        }
        raw
    }

    #[test]
    fn array_bytes_are_read() {
        let decoder = decoder_for(&Type::INT4_ARRAY, None);

        assert_eq!(decoder.kind(), ColumnKind::Array);
        assert_eq!(
            decoder.decode(Some(&int_array(&[(3, 1)], &[Some(1), None, Some(3)]))),
            Ok(Value::Array(Box::new(
                Array::new(
                    vec![ArrayDim { lower: 1, len: 3 }],
                    vec![Value::Int(1), Value::Null, Value::Int(3)]
                )
                .unwrap()
            )))
        );
        assert_eq!(
            decoder.decode(Some(&int_array(&[(2, 0), (1, 1)], &[Some(1), Some(2)]))),
            Ok(Value::Array(Box::new(
                Array::new(
                    vec![ArrayDim { lower: 0, len: 2 }, ArrayDim { lower: 1, len: 1 }],
                    vec![Value::Int(1), Value::Int(2)]
                )
                .unwrap()
            )))
        );
        assert_eq!(
            decoder.decode(Some(&int_array(&[], &[]))),
            Ok(Value::Array(Box::new(Array::new(vec![], vec![]).unwrap())))
        );
    }

    #[test]
    fn malformed_array_is_an_error_without_huge_allocation() {
        let decoder = decoder_for(&Type::INT4_ARRAY, None);
        let malformed = Err(DecodeError::Malformed { type_name: "array" });

        // 차원 길이가 i32::MAX인데 원소 바이트가 없다. 원소 수만큼 미리 잡지 않고 에러여야 한다.
        assert_eq!(
            decoder.decode(Some(&int_array(&[(i32::MAX, 1)], &[]))),
            malformed
        );
        assert_eq!(decoder.decode(Some(&int_array(&[(-1, 1)], &[]))), malformed);
        let mut too_many_dims = int_array(&[(1, 1)], &[Some(1)]);
        too_many_dims[..4].copy_from_slice(&7_i32.to_be_bytes());
        assert_eq!(decoder.decode(Some(&too_many_dims)), malformed);
        let mut trailing = int_array(&[(1, 1)], &[Some(1)]);
        trailing.push(0);
        assert_eq!(decoder.decode(Some(&trailing)), malformed);
    }

    /// 앞 차원이 0이면 원소 수는 0이지만 안쪽 차원 길이의 곱은 넘친다. `PostgreSQL`은 빈 배열을 차원 0개로
    /// 보내므로 빈 배열로 읽는다(#75, 21-3).
    #[test]
    fn zero_length_dimension_is_empty_array() {
        let decoder = decoder_for(&Type::INT4_ARRAY, None);
        let huge = (i32::MAX, 1);
        let empty = decoder
            .decode(Some(&int_array(&[(0, 1), huge, huge, huge], &[])))
            .unwrap();

        assert_eq!(
            empty,
            Value::Array(Box::new(Array::new(vec![], vec![]).unwrap()))
        );
        assert_eq!(empty.display_text(100, &FixedOffset::UTC), "{}");
        assert_eq!(
            decoder.decode(Some(&int_array(&[(2, 1), (0, 1)], &[]))),
            Ok(empty.clone())
        );
        // 0 길이 차원이 뒤에 있어도 앞 차원의 곱을 세다 넘치지 않는다.
        assert_eq!(
            decoder.decode(Some(&int_array(&[huge, huge, huge, (0, 1)], &[]))),
            Ok(empty)
        );
    }

    /// 익명 `record` 안 `record`는 값마다 오는 OID로 읽어 깊이에 끝이 없다. 32겹까지 읽고 넘으면 에러다(#75, 21-4).
    #[test]
    fn nesting_deeper_than_limit_is_an_error() {
        let nested = |depth: usize| {
            let mut raw = record(&[(Type::INT4.oid(), Some(&int4(1)))]);
            for _ in 1..depth {
                raw = record(&[(Type::RECORD.oid(), Some(&raw))]);
            }
            raw
        };
        let decoder = decoder_for(&Type::RECORD, None);

        assert!(decoder.decode(Some(&nested(32))).is_ok());
        assert_eq!(decoder.decode(Some(&nested(33))), Err(DecodeError::TooDeep));
        // 이름 있는 복합 타입도 한 겹으로 센다.
        let composite_decoder = (0..33).fold(Decoder::Int4, |inner, _| {
            Decoder::Composite(Box::new([(Type::INT4.oid(), inner)]))
        });
        let composite = |depth: usize| {
            let mut raw = int4(1);
            for _ in 0..depth {
                raw = record(&[(Type::INT4.oid(), Some(&raw))]);
            }
            raw
        };
        assert_eq!(
            composite_decoder.decode(Some(&composite(33))),
            Err(DecodeError::TooDeep)
        );
        // 배열도 한 겹으로 센다. `record` 31겹 안의 배열은 읽히고 32겹 안은 에러다.
        let around_array = |records: usize| {
            let mut raw = int_array(&[(1, 1)], &[Some(1)]);
            raw = record(&[(Type::INT4_ARRAY.oid(), Some(&raw))]);
            for _ in 1..records {
                raw = record(&[(Type::RECORD.oid(), Some(&raw))]);
            }
            raw
        };
        assert!(decoder.decode(Some(&around_array(31))).is_ok());
        assert_eq!(
            decoder.decode(Some(&around_array(32))),
            Err(DecodeError::TooDeep)
        );
    }

    #[test]
    fn range_bytes_are_read() {
        let decoder = decoder_for(&Type::INT4_RANGE, None);
        let bounded = |lower, upper| Ok(Value::Range(Box::new(Range::Bounded { lower, upper })));

        assert_eq!(decoder.kind(), ColumnKind::Range);
        assert_eq!(
            decoder.decode(Some(&int_range(0x02, Some(1), Some(5)))),
            bounded(
                RangeBound::Inclusive(Value::Int(1)),
                RangeBound::Exclusive(Value::Int(5))
            )
        );
        assert_eq!(
            decoder.decode(Some(&int_range(0x08 | 0x04, None, Some(5)))),
            bounded(RangeBound::Unbounded, RangeBound::Inclusive(Value::Int(5)))
        );
        assert_eq!(
            decoder.decode(Some(&[0x01])),
            Ok(Value::Range(Box::new(Range::Empty)))
        );
        assert_eq!(
            decoder.decode(Some(&int_range(0x02, Some(1), None))),
            Err(DecodeError::Malformed { type_name: "range" })
        );
    }

    #[test]
    fn multirange_bytes_are_read() {
        let decoder = decoder_for(&Type::INT4MULTI_RANGE, None);
        let mut raw = 2_i32.to_be_bytes().to_vec();
        raw.extend(item(Some(&int_range(0x02, Some(1), Some(3)))));
        raw.extend(item(Some(&int_range(0x02, Some(5), Some(7)))));
        let range = |lower, upper| Range::Bounded {
            lower: RangeBound::Inclusive(Value::Int(lower)),
            upper: RangeBound::Exclusive(Value::Int(upper)),
        };

        assert_eq!(decoder.kind(), ColumnKind::Multirange);
        assert_eq!(
            decoder.decode(Some(&raw)),
            Ok(Value::Multirange(Box::new([range(1, 3), range(5, 7)])))
        );
    }

    #[test]
    fn composite_bytes_are_read() {
        let pair = Type::new(
            "pair".into(),
            99_994,
            Kind::Composite(vec![
                Field::new("a".into(), Type::INT4),
                Field::new("b".into(), Type::TEXT),
            ]),
            "public".into(),
        );
        let decoder = decoder_for(&pair, None);
        let raw = record(&[(23, Some(&int4(1))), (25, Some(b"x"))]);

        assert_eq!(decoder.kind(), ColumnKind::Composite);
        assert_eq!(
            decoder.decode(Some(&raw)),
            Ok(Value::Composite(Box::new([
                Value::Int(1),
                Value::Text("x".into())
            ])))
        );
    }

    /// tokio-postgres는 복합 타입의 필드를 연결 내내 캐시한다. 같은 연결에서 `ALTER TYPE`·`ALTER TABLE`로
    /// 필드가 바뀌면 서버가 보낸 필드 수나 OID가 캐시와 다르다. 그때는 값마다 오는 OID로 읽는다.
    #[test]
    fn composite_with_changed_fields_follows_wire_oids() {
        let pair = Type::new(
            "pair".into(),
            99_993,
            Kind::Composite(vec![
                Field::new("a".into(), Type::INT4),
                Field::new("b".into(), Type::TEXT),
            ]),
            "public".into(),
        );
        let decoder = decoder_for(&pair, None);

        // 필드 b가 int4로 바뀌었다. 캐시대로 text로 읽으면 [0, 0, 0, 2]가 글자로 보인다.
        assert_eq!(
            decoder.decode(Some(&record(&[(23, Some(&int4(1))), (23, Some(&int4(2)))]))),
            Ok(Value::Composite(Box::new([Value::Int(1), Value::Int(2)])))
        );
        // 필드가 하나 늘었다.
        assert_eq!(
            decoder.decode(Some(&record(&[
                (23, Some(&int4(1))),
                (25, Some(b"x")),
                (23, Some(&int4(3)))
            ]))),
            Ok(Value::Composite(Box::new([
                Value::Int(1),
                Value::Text("x".into()),
                Value::Int(3)
            ])))
        );
        // 필드가 하나 줄었다.
        assert_eq!(
            decoder.decode(Some(&record(&[(23, Some(&int4(1)))]))),
            Ok(Value::Composite(Box::new([Value::Int(1)])))
        );
    }

    #[test]
    fn record_reads_builtin_fields_by_oid() {
        let decoder = decoder_for(&Type::RECORD, None);

        assert_eq!(decoder.kind(), ColumnKind::Composite);
        assert_eq!(
            decoder.decode(Some(&record(&[(23, Some(&int4(1))), (25, None)]))),
            Ok(Value::Composite(Box::new([Value::Int(1), Value::Null])))
        );
        // 모르는 OID(사용자 정의 타입)와 money(소수 자리를 물을 수 없다)는 셀을 타입 이름으로 둔다.
        let record_name = Ok(Value::Other("(record)".into()));
        assert_eq!(
            decoder.decode(Some(&record(&[(99_999, Some(b"happy"))]))),
            record_name
        );
        assert_eq!(
            decoder.decode(Some(&record(&[(Type::MONEY.oid(), Some(&[0; 8]))]))),
            record_name
        );
    }

    #[test]
    fn unsupported_element_makes_container_unsupported() {
        assert_eq!(
            decoder_for(&Type::TSQUERY_ARRAY, None),
            Decoder::Unsupported("(_tsquery)".into())
        );
        assert_eq!(
            decoder_for(&Type::MONEY_ARRAY, None),
            Decoder::Unsupported("(_money)".into())
        );
        assert_eq!(
            decoder_for(&Type::MONEY_ARRAY, Some(2)).kind(),
            ColumnKind::Array
        );
    }
}
