//! 画面へ渡す、共通の値の形。画面は計算をしないので、額は表示する部分ごとの文字で渡す。

use num_bigint::{BigInt, Sign as IntegerSign};
use roomshare_application::billing::BillingSkip;
use roomshare_application::record::{Member, Person};
use roomshare_domain::billing::BillingOccurrence;
use roomshare_domain::expense::ExpenseDate;
use roomshare_domain::member::DisplayName;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, ExactAmount, PositiveYen};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Sign {
    Plus,
    Zero,
    Minus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Fraction {
    pub numerator: String,
    pub denominator: String,
}

/// 正確な額。`whole` は整数の部分、`fraction` は1円未満の端数。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Amount {
    pub sign: Sign,
    pub whole: String,
    pub fraction: Option<Fraction>,
}

impl From<&ExactAmount> for Amount {
    fn from(value: &ExactAmount) -> Self {
        let value = value.as_rational();
        let sign = match value.numer().sign() {
            IntegerSign::Plus => Sign::Plus,
            IntegerSign::NoSign => Sign::Zero,
            IntegerSign::Minus => Sign::Minus,
        };
        let rest = value.fract();
        Self {
            sign,
            whole: value.to_integer().magnitude().to_string(),
            fraction: (!value.is_integer()).then(|| Fraction {
                numerator: rest.numer().magnitude().to_string(),
                denominator: rest.denom().to_string(),
            }),
        }
    }
}

impl From<&PositiveYen> for Amount {
    fn from(value: &PositiveYen) -> Self {
        (&ExactAmount::from_yen(value)).into()
    }
}

/// `most` を100とした割合（切り捨て）。棒の長さにだけ使う。
pub(crate) fn percent(value: &ExactAmount, most: &ExactAmount) -> u8 {
    if most.is_zero() {
        return 0;
    }
    let ratio = value.as_rational() / most.as_rational() * BigInt::from(100);
    u8::try_from(ratio.to_integer()).unwrap_or(0)
}

/// 日本時間の日付（`YYYY-MM-DD`）と時刻（`HH:MM`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Moment {
    pub day: String,
    pub time: String,
}

impl Moment {
    pub(crate) fn of(at: Timestamp) -> Option<Self> {
        let jst = at.jst_datetime()?;
        Some(Self {
            day: ExpenseDate::day_of(at)?.to_string(),
            time: format!("{:02}:{:02}", jst.hour, jst.minute),
        })
    }
}

/// 請求の対象の月（`YYYY-MM`）。1か月ごとなら `first` と `last` は同じ。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Months {
    pub first: String,
    pub last: String,
}

impl Months {
    pub(crate) fn of(occurrence: BillingOccurrence) -> Option<Self> {
        let last = occurrence
            .month
            .advance(occurrence.interval.get().checked_sub(1)?)
            .ok()?;
        Some(Self {
            first: occurrence.month.to_string(),
            last: last.to_string(),
        })
    }
}

/// 操作した人。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Who {
    Named { name: String },
    Recurring,
    Unknown,
}

/// 操作した人の名前を、会計メンバーから引く。
pub(crate) struct Names<'a>(pub &'a [Member]);

impl Names<'_> {
    pub fn of(&self, actor: Actor) -> Who {
        match actor {
            Actor::Recurring => Who::Recurring,
            Actor::Member(id) => {
                self.0
                    .iter()
                    .find(|m| m.discord() == Some(id))
                    .map_or(Who::Unknown, |m| Who::Named {
                        name: text(m.name()),
                    })
            }
        }
    }

    pub fn of_skip(&self, skip: &BillingSkip) -> Who {
        self.of(Actor::Member(skip.actor))
    }
}

pub(crate) fn text(name: &DisplayName) -> String {
    name.as_str().into()
}

pub(crate) fn person(person: &Person) -> String {
    text(person.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(numerator: i64, denominator: i64) -> ExactAmount {
        ExactAmount::new(numerator.into(), denominator.into()).unwrap()
    }

    #[test]
    fn 額は符号と整数と端数に分け_丸めずに渡す() {
        for (n, d, sign, whole, fraction) in [
            (0, 1, Sign::Zero, "0", None),
            (1500, 1, Sign::Plus, "1500", None),
            (-1500, 1, Sign::Minus, "1500", None),
            (3201, 2, Sign::Plus, "1600", Some(("1", "2"))),
            (-3202, 3, Sign::Minus, "1067", Some(("1", "3"))),
            (-1, 3, Sign::Minus, "0", Some(("1", "3"))),
        ] {
            assert_eq!(
                Amount::from(&amount(n, d)),
                Amount {
                    sign,
                    whole: whole.into(),
                    fraction: fraction.map(|(n, d)| Fraction {
                        numerator: n.into(),
                        denominator: d.into()
                    }),
                },
                "{n}/{d}"
            );
        }
    }

    #[test]
    fn 棒の長さはいちばん多い額を100にする() {
        for (value, most, expected) in
            [(6130, 6130, 100), (5260, 6130, 85), (1, 6130, 0), (0, 0, 0)]
        {
            assert_eq!(percent(&amount(value, 1), &amount(most, 1)), expected);
        }
    }

    #[test]
    fn 操作した人は会計メンバーの今の名前で出し_いなければ不明とする() {
        let id = |n: &str| roomshare_domain::member::DiscordUserId::parse(n).unwrap();
        let members = [Member::new(
            roomshare_domain::MemberId::parse("M-1").unwrap(),
            DisplayName::parse("あおい").unwrap(),
            Some(id("1")),
            roomshare_domain::member::Participation::Inactive,
        )];
        for (actor, expected) in [
            (
                Actor::Member(id("1")),
                Who::Named {
                    name: "あおい".into(),
                },
            ),
            (Actor::Member(id("2")), Who::Unknown),
            (Actor::Recurring, Who::Recurring),
        ] {
            assert_eq!(Names(&members).of(actor), expected);
        }
    }
}
