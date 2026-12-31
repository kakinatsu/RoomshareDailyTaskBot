use crate::time::{JstDate, Timestamp, Weekday};
use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use std::fmt;

/// 扱う年。桁の打ち間違いを拒む幅にする。
const YEARS: std::ops::RangeInclusive<i32> = 1970..=2099;
/// 年を省いたときに探す、前後の年の幅。どの日からも2月29日に届く。
const YEARS_AROUND: i32 = 8;

/// 利用者が指定した立替日（JST の日付）。入力した日か、立替した日かは決めない。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExpenseDate(NaiveDate);

impl ExpenseDate {
    /// `YYYY-MM-DD` だけを読む。
    pub fn parse(text: &str) -> Option<Self> {
        let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
        let on = Self::in_range(date)?;
        (on.to_string() == text).then_some(on)
    }

    /// 打たれた `年/月/日` か `月/日` を読む。区切りは `-` でもよく、全角も受ける。
    /// 年を省いたときは、`now` の日（JST）に最も近い年にする。前後が同じ近さなら前の年にする。
    pub fn parse_input(text: &str, now: Timestamp) -> Option<Self> {
        let text: String = text.trim().chars().map(normalize).collect();
        let parts = text.split('/').map(number).collect::<Option<Vec<_>>>()?;
        let date = match parts.as_slice() {
            [year, month, day] => {
                NaiveDate::from_ymd_opt(i32::try_from(*year).ok()?, *month, *day)?
            }
            [month, day] => {
                let today = jst_day(now)?;
                let first = today.year().checked_sub(YEARS_AROUND)?;
                let last = today.year().checked_add(YEARS_AROUND)?;
                (first..=last)
                    .filter_map(|year| NaiveDate::from_ymd_opt(year, *month, *day))
                    .min_by_key(|date| date.signed_duration_since(today).num_days().abs())?
            }
            _ => return None,
        };
        Self::in_range(date)
    }

    fn in_range(date: NaiveDate) -> Option<Self> {
        YEARS.contains(&date.year()).then_some(Self(date))
    }

    /// `at` の日（JST）。
    pub fn day_of(at: Timestamp) -> Option<Self> {
        Self::in_range(jst_day(at)?)
    }

    /// `at` の日（JST）より後の日か。
    pub fn is_after_day_of(self, at: Timestamp) -> bool {
        jst_day(at).is_some_and(|day| self.0 > day)
    }

    /// その日の始まり（JST 0:00）。
    pub fn start(self) -> Option<Timestamp> {
        let midnight = self.0.and_hms_opt(0, 0, 0)?;
        let at = jst()?.from_local_datetime(&midnight).single()?;
        Some(Timestamp::from_signed_unix_millis(at.timestamp_millis()))
    }

    pub fn jst_date(self) -> JstDate {
        JstDate {
            year: self.0.year(),
            month: self.0.month(),
            day: self.0.day(),
            weekday: Weekday::from_chrono(self.0.weekday()),
        }
    }
}

/// `YYYY-MM-DD`。[`ExpenseDate::parse`] で同じ日に戻る。
impl fmt::Display for ExpenseDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%Y-%m-%d"))
    }
}

fn jst() -> Option<FixedOffset> {
    FixedOffset::east_opt(32_400)
}

fn jst_day(at: Timestamp) -> Option<NaiveDate> {
    Some(
        jst()?
            .timestamp_millis_opt(at.as_signed_unix_millis())
            .single()?
            .date_naive(),
    )
}

fn normalize(c: char) -> char {
    match c {
        '０'..='９' => u32::from(c)
            .checked_sub(u32::from('０'))
            .and_then(|d| char::from_digit(d, 10))
            .unwrap_or(c),
        '／' | '-' | '－' | '−' | 'ー' => '/',
        _ => c,
    }
}

fn number(part: &str) -> Option<u32> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

#[cfg(test)]
mod tests;
