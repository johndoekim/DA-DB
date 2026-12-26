//! 십진수를 자릿수를 잃지 않고 더한다.
//!
//! 소수점을 기준으로 9자리씩 나눈 칸에 더한다. 칸은 올림을 미루고(`i64`에 10억 미만인 수를 90억 번 더할 수 있다) 끝에
//! 한 번만 정리한다. 값마다 큰 수를 새로 만들지 않아 셀이 많아도 빠르다.

use std::fmt::Write as _;

/// 칸 하나에 담는 자릿수.
const DIGITS: i64 = 9;
/// 칸 하나의 크기(10^9).
const BASE: i64 = 1_000_000_000;
/// 10의 거듭제곱(칸 안의 자리).
const POWERS: [i64; 9] = [
    1,
    10,
    100,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
];

/// 정확한 합.
#[derive(Debug, Default, Clone)]
pub(super) struct ExactSum {
    /// 정수 부분. 앞이 일의 자리 쪽이다.
    int: Vec<i64>,
    /// 소수 부분. 앞이 소수점 쪽이다.
    frac: Vec<i64>,
    /// 64비트 정수는 따로 더해 두었다가 끝에 합친다.
    ints: i128,
}

impl ExactSum {
    pub(super) fn add_int(&mut self, value: i64) {
        self.ints += i128::from(value);
    }

    /// 십진수 글자(`-12.50`, `.5`, `1.5e+20`)를 더한다. 십진수가 아니면 더하지 않고 `false`를 돌려준다.
    pub(super) fn add_text(&mut self, text: &str) -> bool {
        let Some(number) = Decimal::parse(text) else {
            return false;
        };
        let sign = if number.negative { -1 } else { 1 };
        let mut power = i64::try_from(number.int.len()).unwrap_or(i64::MAX) - 1 + number.exponent;
        for digit in number.int.bytes().chain(number.frac.bytes()) {
            if digit != b'0' {
                self.add_digit(power, sign * i64::from(digit - b'0'));
            }
            power -= 1;
        }
        true
    }

    /// `digit × 10^power`를 더한다.
    fn add_digit(&mut self, power: i64, digit: i64) {
        let place = usize::try_from(power.rem_euclid(DIGITS)).unwrap_or_default();
        let group = power.div_euclid(DIGITS);
        // 소수 부분의 첫 칸은 -1이다.
        let (cells, index) = if group >= 0 {
            (&mut self.int, group)
        } else {
            (&mut self.frac, -1 - group)
        };
        let index = usize::try_from(index).unwrap_or(usize::MAX);
        if cells.len() <= index {
            cells.resize(index + 1, 0);
        }
        cells[index] += digit * POWERS[place];
    }

    /// 합의 글자. 소수점 아래 `scale`자리까지 쓰고 그 아래는 반올림한다(절댓값 기준, 0.5는 올린다). 자릿수가 모자라면
    /// 0을 채운다.
    pub(super) fn text(&self, scale: usize) -> String {
        self.quotient_text(1, scale)
    }

    /// 합을 `count`로 나눈 글자. 소수점 아래는 [`Self::text`]와 같다. `count`는 0이 아니어야 한다.
    pub(super) fn quotient_text(&self, count: u64, scale: usize) -> String {
        let (negative, int, mut frac) = self.normalized();
        // 반올림할 자리 하나를 더 구한다.
        let cells = (scale + 1).div_ceil(POWERS.len());
        frac.resize(frac.len().max(cells), 0);
        let mut rest: u128 = 0;
        let divisor = u128::from(count.max(1));
        let mut digits = String::with_capacity((int.len() + frac.len()) * POWERS.len());
        for cell in int.iter().rev().chain(&frac) {
            let value = rest * u128::from(BASE.unsigned_abs()) + u128::from(cell.unsigned_abs());
            // String에 쓰기는 실패하지 않는다.
            let _ = write!(digits, "{:09}", value / divisor);
            rest = value % divisor;
        }
        rounded(&digits, int.len() * POWERS.len(), scale, negative)
    }

    /// 올림을 정리한 칸(모두 0 이상 [`BASE`] 미만)과 부호.
    fn normalized(&self) -> (bool, Vec<i64>, Vec<i64>) {
        let mut sum = self.clone();
        sum.ints = 0;
        // `i128`의 합을 칸에 넣는다. 글자를 거치므로 넘칠 일이 없다.
        sum.add_text(&self.ints.to_string());
        if sum.carry() < 0 {
            // 음수였다. 부호를 뒤집어 다시 정리한다.
            let mut flipped = self.clone();
            flipped.ints = 0;
            flipped.add_text(&self.ints.to_string());
            for cell in flipped.int.iter_mut().chain(&mut flipped.frac) {
                *cell = -*cell;
            }
            flipped.carry();
            return (true, flipped.int, flipped.frac);
        }
        (false, sum.int, sum.frac)
    }

    /// 칸마다 올림을 윗칸으로 넘긴다. 음수인 합이면 맨 위에 음수가 남고 그 값을 돌려준다. 아니면 0이다.
    fn carry(&mut self) -> i64 {
        let mut carry = 0;
        for cell in self.frac.iter_mut().rev().chain(&mut self.int) {
            let value = *cell + carry;
            *cell = value.rem_euclid(BASE);
            carry = value.div_euclid(BASE);
        }
        while carry > 0 {
            self.int.push(carry % BASE);
            carry /= BASE;
        }
        carry
    }
}

/// `digits`(정수 부분이 `int`자리)를 소수점 아래 `scale`자리로 반올림해 쓴다.
fn rounded(digits: &str, int: usize, scale: usize, negative: bool) -> String {
    let keep = int + scale;
    let mut kept: Vec<u8> = digits.as_bytes()[..keep].to_vec();
    if digits.as_bytes()[keep] >= b'5' {
        let mut index = keep;
        loop {
            if index == 0 {
                kept.insert(0, b'1');
                break;
            }
            index -= 1;
            if kept[index] == b'9' {
                kept[index] = b'0';
            } else {
                kept[index] += 1;
                break;
            }
        }
    }
    let point = kept.len() - scale;
    let (int, frac) = kept.split_at(point);
    let text = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|&byte| char::from(byte))
            .collect::<String>()
    };
    let int = text(int);
    let int = int.trim_start_matches('0');
    let zero = int.is_empty() && frac.iter().all(|&byte| byte == b'0');
    let mut out = String::with_capacity(kept.len() + 2);
    if negative && !zero {
        out.push('-');
    }
    out.push_str(if int.is_empty() { "0" } else { int });
    if scale > 0 {
        out.push('.');
        out.push_str(&text(frac));
    }
    out
}

/// 읽은 십진수.
pub(super) struct Decimal<'a> {
    negative: bool,
    int: &'a str,
    frac: &'a str,
    exponent: i64,
}

impl<'a> Decimal<'a> {
    pub(super) fn parse(text: &'a str) -> Option<Self> {
        let (negative, rest) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        let (digits, exponent) = match rest.split_once(['e', 'E']) {
            // 실수의 지수는 세 자리다. 더 크면 수로 보지 않아 칸이 한없이 늘지 않는다.
            Some((digits, exponent)) if exponent.len() <= 5 => (digits, exponent.parse().ok()?),
            Some(_) => return None,
            None => (rest, 0),
        };
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        let all_digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
        (!(int.is_empty() && frac.is_empty()) && all_digits(int) && all_digits(frac)).then_some(
            Self {
                negative,
                int,
                frac,
                exponent,
            },
        )
    }

    /// 소수점 아래 자릿수(지수를 푼 뒤).
    pub(super) fn scale(&self) -> usize {
        let frac = i64::try_from(self.frac.len()).unwrap_or(i64::MAX);
        usize::try_from(frac - self.exponent).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Decimal, ExactSum};

    fn sum(texts: &[&str], scale: usize) -> String {
        let mut sum = ExactSum::default();
        for text in texts {
            assert!(sum.add_text(text), "{text}");
        }
        sum.text(scale)
    }

    #[test]
    fn decimals_add_without_losing_digits() {
        assert_eq!(sum(&["0.1", "0.2"], 1), "0.3");
        assert_eq!(sum(&["1.50", "2.50"], 2), "4.00");
        assert_eq!(
            sum(
                &[
                    "99999999999999999999999999999999999999",
                    "0.00000000000000000001",
                    "1"
                ],
                20
            ),
            "100000000000000000000000000000000000000.00000000000000000001"
        );
        assert_eq!(
            sum(&["1e+20", "-1", "2.5e-3"], 4),
            "99999999999999999999.0025"
        );
        assert_eq!(sum(&[".5", "+3."], 1), "3.5");
    }

    #[test]
    fn signs_cancel_across_groups() {
        assert_eq!(
            sum(&["1000000000", "-0.000000001"], 9),
            "999999999.999999999"
        );
        assert_eq!(
            sum(&["-1000000000", "0.000000001"], 9),
            "-999999999.999999999"
        );
        assert_eq!(sum(&["5.25", "-5.25"], 2), "0.00");
        assert_eq!(sum(&["-0.4"], 0), "0", "반올림해 0이면 부호를 떼다");
    }

    #[test]
    fn integers_do_not_overflow() {
        let mut sum = ExactSum::default();
        sum.add_int(i64::MAX);
        sum.add_int(i64::MAX);
        assert_eq!(sum.text(0), "18446744073709551614");
        for _ in 0..3 {
            sum.add_int(i64::MIN);
        }
        assert_eq!(sum.text(0), "-9223372036854775810");
        sum.add_text("0.5");
        assert_eq!(sum.text(1), "-9223372036854775809.5");
    }

    #[test]
    fn quotients_round_half_away_from_zero() {
        let quotient = |texts: &[&str], count, scale| {
            let mut sum = ExactSum::default();
            for text in texts {
                sum.add_text(text);
            }
            sum.quotient_text(count, scale)
        };
        assert_eq!(quotient(&["1"], 3, 6), "0.333333");
        assert_eq!(quotient(&["2"], 3, 6), "0.666667");
        assert_eq!(quotient(&["-1"], 8, 2), "-0.13");
        assert_eq!(quotient(&["7"], 2, 6), "3.500000");
        assert_eq!(quotient(&["2.999"], 1, 2), "3.00");
        assert_eq!(quotient(&["9999999999.6"], 1, 0), "10000000000");
        assert_eq!(
            quotient(&["1000000000000000000000"], 7, 3),
            "142857142857142857142.857"
        );
    }

    /// 무작위 값의 합과 몫이 `i128` 셈과 같다.
    #[test]
    fn random_sums_match_integer_arithmetic() {
        // 선형 합동 수열이면 충분하다.
        let mut seed: u64 = 0x2026_1226;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            seed
        };
        for round in 0..200 {
            let mut exact = ExactSum::default();
            let mut expected: i128 = 0;
            let count = next() % 40 + 1;
            for _ in 0..count {
                // 소수 넷째 자리까지의 값. 크기를 고루 섞는다.
                let shift = next() % 60;
                let unit = i64::try_from(next() >> (shift + 1)).unwrap();
                let unit = if next() % 2 == 0 { unit } else { -unit };
                expected += i128::from(unit);
                let sign = if unit < 0 { "-" } else { "" };
                let digits = unit.unsigned_abs();
                assert!(exact.add_text(&format!(
                    "{sign}{}.{:04}",
                    digits / 10_000,
                    digits % 10_000
                )));
            }
            let text = |value: i128| {
                let sign = if value < 0 { "-" } else { "" };
                let digits = value.unsigned_abs();
                format!("{sign}{}.{:04}", digits / 10_000, digits % 10_000)
            };
            assert_eq!(exact.text(4), text(expected), "{round}");
            let half = i128::from(count);
            let magnitude = (expected.abs() * 2 + half) / (half * 2);
            assert_eq!(
                exact.quotient_text(count, 4),
                text(if expected < 0 { -magnitude } else { magnitude }),
                "{round}"
            );
        }
    }

    #[test]
    fn unreadable_text_is_not_added() {
        for text in [
            "", "-", ".", "NaN", "1,000", "$5", "1e", "1e999999", "0x10", " 1",
        ] {
            assert!(!ExactSum::default().add_text(text), "{text}");
            assert!(Decimal::parse(text).is_none(), "{text}");
        }
        assert_eq!(
            Decimal::parse("1.250").map(|number| number.scale()),
            Some(3)
        );
        assert_eq!(
            Decimal::parse("1.5e+20").map(|number| number.scale()),
            Some(0)
        );
        assert_eq!(
            Decimal::parse("1.5e-7").map(|number| number.scale()),
            Some(8)
        );
    }
}
