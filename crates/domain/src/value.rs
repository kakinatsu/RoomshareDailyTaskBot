//! 会計で使う値の型。正確な金額（有理数）、正の円、各種の ID。

use crate::AccountingError;
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, Zero};
use std::collections::BTreeMap;

const INPUT_DIGITS: usize = 100;

pub(crate) type Amounts = BTreeMap<MemberId, ExactAmount>;

fn opaque_id(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic())
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

macro_rules! id_type {
    ($name:ident, $valid:expr) => {
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            pub fn parse(value: &str) -> Result<Self, AccountingError> {
                if !($valid)(value) {
                    return Err(AccountingError::InvalidId);
                }
                Ok(Self(value.into()))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

id_type!(BookId, opaque_id);
id_type!(OperationId, opaque_id);
id_type!(MemberId, |value: &str| value
    .strip_prefix("M-")
    .is_some_and(digits));
impl MemberId {
    /// 番号 n（1 以上）から `M-n` を作る。`MemberId::parse` が受け付ける形なので、常に正しい ID になる。
    pub fn from_number(number: std::num::NonZeroU64) -> Self {
        Self(format!("M-{number}"))
    }
}

id_type!(RecordId, |value: &str| value
    .strip_prefix("E-")
    .is_some_and(digits));
id_type!(SettlementId, |value: &str| value
    .strip_prefix("S-")
    .is_some_and(digits));

impl SettlementId {
    /// 番号が u64 に収まらない場合は `InvalidId` を返す。
    pub fn number(&self) -> Result<u64, AccountingError> {
        self.0
            .strip_prefix("S-")
            .and_then(|n| n.parse().ok())
            .ok_or(AccountingError::InvalidId)
    }
}

#[cfg(test)]
mod settlement_id_tests {
    use super::*;

    #[test]
    fn 精算idの番号は数値で取得でき_u64に収まらなければ拒否する() {
        for (id, expected) in [
            ("S-1", Ok(1)),
            ("S-012", Ok(12)),
            ("S-18446744073709551615", Ok(u64::MAX)),
            ("S-18446744073709551616", Err(AccountingError::InvalidId)),
        ] {
            assert_eq!(SettlementId::parse(id).unwrap().number(), expected, "{id}");
        }
    }
}

pub(crate) fn member_rows<T>(
    rows: impl IntoIterator<Item = (MemberId, T)>,
) -> Result<BTreeMap<MemberId, T>, AccountingError> {
    let mut result = BTreeMap::new();
    for (member, value) in rows {
        if result.insert(member, value).is_some() {
            return Err(AccountingError::DuplicateMember);
        }
    }
    Ok(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    Member(crate::member::DiscordUserId),
    Recurring,
}
impl From<crate::member::DiscordUserId> for Actor {
    fn from(id: crate::member::DiscordUserId) -> Self {
        Self::Member(id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositiveYen(BigInt);

impl PositiveYen {
    pub fn new(value: BigInt) -> Result<Self, AccountingError> {
        if !value.is_positive() {
            return Err(AccountingError::NonPositive);
        }
        Ok(Self(value))
    }

    pub fn parse_input(value: &str) -> Result<Self, AccountingError> {
        Self::new(parse_yen_input(value)?)
    }

    pub fn as_integer(&self) -> &BigInt {
        &self.0
    }
}

pub(crate) fn parse_yen_input(value: &str) -> Result<BigInt, AccountingError> {
    if value.len() > INPUT_DIGITS {
        return Err(AccountingError::InvalidNumber);
    }
    parse_integer(value, false)
}

fn parse_integer(value: &str, signed: bool) -> Result<BigInt, AccountingError> {
    let magnitude = if signed {
        value.strip_prefix('-').unwrap_or(value)
    } else {
        value
    };
    if !digits(magnitude) {
        return Err(AccountingError::InvalidNumber);
    }
    value.parse().map_err(|_| AccountingError::InvalidNumber)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExactAmount(pub(crate) BigRational);

impl ExactAmount {
    /// 有限小数なら末尾の 0 を省いた小数、それ以外は分数にする。
    pub fn decimal_or_fraction(&self) -> String {
        let mut denominator = self.0.denom().clone();
        for factor in [2u8, 5] {
            while (&denominator % factor).is_zero() {
                denominator /= factor;
            }
        }
        if !denominator.is_one() {
            return self.0.to_string();
        }
        let value = self.0.abs();
        let mut text = value.to_integer().to_string();
        let mut remainder = value.numer() % value.denom();
        if !remainder.is_zero() {
            text.push('.');
            while !remainder.is_zero() {
                remainder *= 10u8;
                text.push_str(&(&remainder / value.denom()).to_string());
                remainder %= value.denom();
            }
        }
        if self.0.is_negative() {
            text.insert(0, '-');
        }
        text
    }

    pub fn new(numerator: BigInt, denominator: BigInt) -> Result<Self, AccountingError> {
        if !denominator.is_positive() {
            return Err(AccountingError::InvalidDenominator);
        }
        Ok(Self(BigRational::new(numerator, denominator)))
    }

    pub fn parse_ratio_input(value: &str) -> Result<Self, AccountingError> {
        let (whole, fraction) = match value.split_once('.') {
            Some((whole, fraction)) if digits(fraction) => (whole, fraction),
            Some(_) => return Err(AccountingError::InvalidNumber),
            None => (value, ""),
        };
        if !digits(whole) || whole.len().saturating_add(fraction.len()) > INPUT_DIGITS {
            return Err(AccountingError::InvalidNumber);
        }
        let numerator = parse_integer(&format!("{whole}{fraction}"), false)?;
        if numerator.is_zero() {
            return Err(AccountingError::NonPositive);
        }
        let places = u32::try_from(fraction.len()).map_err(|_| AccountingError::InvalidNumber)?;
        Self::new(numerator, BigInt::from(10).pow(places))
    }

    pub fn as_rational(&self) -> &BigRational {
        &self.0
    }

    /// 0 円。
    pub fn zero() -> Self {
        Self(BigRational::zero())
    }

    /// 円の整数額を、そのまま正確な額にする。
    pub fn from_yen(value: &PositiveYen) -> Self {
        Self::from_integer(value.as_integer().clone())
    }

    /// 足し算。有理数なので溢れも丸めもない。
    pub fn plus(&self, other: &Self) -> Self {
        Self(&self.0 + &other.0)
    }

    /// 引き算。有理数なので溢れも丸めもない。
    pub fn minus(&self, other: &Self) -> Self {
        Self(&self.0 - &other.0)
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    pub fn into_rational(self) -> BigRational {
        self.0
    }

    pub(crate) fn from_integer(value: BigInt) -> Self {
        Self(BigRational::from_integer(value))
    }

    pub(crate) fn is_positive_finite_decimal(&self) -> bool {
        if !self.0.is_positive() {
            return false;
        }
        let mut denominator = self.0.denom().clone();
        for factor in [2u8, 5] {
            while (&denominator % factor).is_zero() {
                denominator /= factor;
            }
        }
        denominator.is_one()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(n: i64, d: i64) -> ExactAmount {
        ExactAmount::new(BigInt::from(n), BigInt::from(d)).unwrap()
    }

    #[test]
    fn 比率は分母が2と5だけなら小数で_ほかは分数で表示する() {
        for (n, d, expected) in [
            (1, 1, "1"),
            (1, 2, "0.5"),
            (1, 4, "0.25"),
            (1, 3, "1/3"),
            (5, 2, "2.5"),
            (1, 5, "0.2"),
            (1, 40, "0.025"),
            (0, 1, "0"),
            (-1, 2, "-0.5"),
            (-1, 3, "-1/3"),
        ] {
            assert_eq!(amount(n, d).decimal_or_fraction(), expected, "{n}/{d}");
        }
    }

    #[test]
    fn exact_amount_arithmetic_keeps_fractions_exact() {
        assert_eq!(amount(1, 3).plus(&amount(1, 6)), amount(1, 2));
        assert_eq!(amount(1, 3).minus(&amount(1, 2)), amount(-1, 6));
        assert_eq!(amount(1, 3).minus(&amount(1, 3)), ExactAmount::zero());
        assert!(ExactAmount::zero().is_zero());
        assert!(!amount(1, 3).is_zero());
    }

    #[test]
    fn exact_amount_from_yen_is_the_integer() {
        let yen = PositiveYen::parse_input("1200").unwrap();
        assert_eq!(ExactAmount::from_yen(&yen), amount(1200, 1));
    }
}
