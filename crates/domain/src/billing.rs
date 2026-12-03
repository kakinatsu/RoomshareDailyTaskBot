use crate::expense::SplitMethod;
use crate::time::Timestamp;
use chrono::{Datelike, FixedOffset, Months, NaiveDate, TimeZone};
use std::fmt;
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableSplit {
    Equal,
    Ratio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableSplitError {
    Amounts,
}

impl VariableSplit {
    pub const ALL: [Self; 2] = [Self::Equal, Self::Ratio];
}

impl TryFrom<SplitMethod> for VariableSplit {
    type Error = VariableSplitError;

    fn try_from(value: SplitMethod) -> Result<Self, Self::Error> {
        match value {
            SplitMethod::Equal => Ok(Self::Equal),
            SplitMethod::Ratio => Ok(Self::Ratio),
            SplitMethod::Amounts => Err(VariableSplitError::Amounts),
        }
    }
}

impl From<VariableSplit> for SplitMethod {
    fn from(value: VariableSplit) -> Self {
        match value {
            VariableSplit::Equal => Self::Equal,
            VariableSplit::Ratio => Self::Ratio,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingError {
    Month,
    Interval,
    Date,
    Range,
    Ended,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BillingMonth(NaiveDate);

impl BillingMonth {
    pub fn parse(text: &str) -> Result<Self, BillingError> {
        let (year, month) = text.split_once('-').ok_or(BillingError::Month)?;
        if year.len() != 4 || !(1..=2).contains(&month.len()) {
            return Err(BillingError::Month);
        }
        let year = digits(year).ok_or(BillingError::Month)?;
        let month = digits(month).ok_or(BillingError::Month)?;
        Self::new(year, month)
    }

    fn new(year: u32, month: u32) -> Result<Self, BillingError> {
        if !(1..=9999).contains(&year) {
            return Err(BillingError::Month);
        }
        NaiveDate::from_ymd_opt(
            i32::try_from(year).map_err(|_| BillingError::Month)?,
            month,
            1,
        )
        .map(Self)
        .ok_or(BillingError::Month)
    }

    pub fn year(self) -> i32 {
        self.0.year()
    }
    pub fn month(self) -> u32 {
        self.0.month()
    }

    pub fn advance(self, months: u32) -> Result<Self, BillingError> {
        let date = self
            .0
            .checked_add_months(Months::new(months))
            .ok_or(BillingError::Range)?;
        if date.year() > 9999 {
            return Err(BillingError::Range);
        }
        Ok(Self(date))
    }

    fn distance(self, later: Self) -> Option<u32> {
        let years = later.year().checked_sub(self.year())?;
        let months = years
            .checked_mul(12)?
            .checked_add(i32::try_from(later.month()).ok()?)?
            .checked_sub(i32::try_from(self.month()).ok()?)?;
        u32::try_from(months).ok()
    }
}

impl fmt::Display for BillingMonth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year(), self.month())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntervalMonths(u32);
impl IntervalMonths {
    pub fn new(value: u32) -> Result<Self, BillingError> {
        if (1..=12).contains(&value) {
            Ok(Self(value))
        } else {
            Err(BillingError::Interval)
        }
    }
    pub fn get(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BillingRuleNo(NonZeroU64);
impl BillingRuleNo {
    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }
    pub fn get(self) -> u64 {
        self.0.get()
    }
    pub fn next(self) -> Option<Self> {
        self.get().checked_add(1).and_then(Self::new)
    }
}
impl fmt::Display for BillingRuleNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "R-{}", self.get())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstRunDate(NaiveDate);
impl FirstRunDate {
    pub fn parse(text: &str) -> Result<Self, BillingError> {
        let parts = text.split('-').collect::<Vec<_>>();
        let [year, month, day] = parts.as_slice() else {
            return Err(BillingError::Date);
        };
        if year.len() != 4 || month.len() != 2 || day.len() != 2 {
            return Err(BillingError::Date);
        }
        let month =
            BillingMonth::parse(&format!("{year}-{month}")).map_err(|_| BillingError::Date)?;
        NaiveDate::from_ymd_opt(
            month.year(),
            month.month(),
            digits(day).ok_or(BillingError::Date)?,
        )
        .map(Self)
        .ok_or(BillingError::Date)
    }
    pub fn is_previous_month(self, now: Timestamp) -> Result<bool, BillingError> {
        let now = jst()?
            .timestamp_millis_opt(now.as_signed_unix_millis())
            .single()
            .ok_or(BillingError::Range)?;
        Ok((self.0.year(), self.0.month()) < (now.year(), now.month()))
    }
    pub fn jst_date(self) -> crate::time::JstDate {
        crate::time::JstDate {
            year: self.0.year(),
            month: self.0.month(),
            day: self.0.day(),
            weekday: crate::time::Weekday::from_chrono(self.0.weekday()),
        }
    }
    fn at(self, months: u32) -> Result<Timestamp, BillingError> {
        let date = self
            .0
            .checked_add_months(Months::new(months))
            .ok_or(BillingError::Range)?;
        if date.year() > 9999 {
            return Err(BillingError::Range);
        }
        let local = date.and_hms_opt(18, 0, 0).ok_or(BillingError::Range)?;
        let at = jst()?
            .from_local_datetime(&local)
            .single()
            .ok_or(BillingError::Range)?;
        Ok(Timestamp::from_signed_unix_millis(at.timestamp_millis()))
    }
}
impl fmt::Display for FirstRunDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%Y-%m-%d"))
    }
}

fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}
fn jst() -> Result<FixedOffset, BillingError> {
    FixedOffset::east_opt(32_400).ok_or(BillingError::Range)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BillingSchedule {
    pub first_month: BillingMonth,
    pub first_run: FirstRunDate,
    pub interval: IntervalMonths,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduledOccurrence {
    pub month: BillingMonth,
    pub last_month: BillingMonth,
    pub at: Timestamp,
}

impl BillingSchedule {
    pub fn occurrence(self, month: BillingMonth) -> Result<ScheduledOccurrence, BillingError> {
        let distance = self
            .first_month
            .distance(month)
            .ok_or(BillingError::Month)?;
        if distance.checked_rem(self.interval.get()) != Some(0) {
            return Err(BillingError::Month);
        }
        Ok(ScheduledOccurrence {
            month,
            last_month: month.advance(
                self.interval
                    .get()
                    .checked_sub(1)
                    .ok_or(BillingError::Range)?,
            )?,
            at: self.first_run.at(distance)?,
        })
    }
    pub fn next(self, month: BillingMonth) -> Result<BillingMonth, BillingError> {
        month.advance(self.interval.get())
    }

    /// 未作成の回だけを返す。取消済みの回も `existing` に含める。
    pub fn due(
        self,
        now: Timestamp,
        ending: Option<BillingMonth>,
        existing: &[BillingMonth],
    ) -> Result<Vec<ScheduledOccurrence>, BillingError> {
        let mut result = Vec::new();
        let mut month = self.first_month;
        loop {
            if ending.is_some_and(|last| month > last) {
                break;
            }
            let occurrence = self.occurrence(month)?;
            if occurrence.at > now {
                break;
            }
            if !existing.contains(&month) {
                result.push(occurrence);
            }
            month = self.next(month)?;
        }
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BillingOccurrence {
    pub rule: BillingRuleNo,
    pub month: BillingMonth,
    pub interval: IntervalMonths,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OccurrenceState {
    Pending,
    Registered,
    NoCharge,
    Cancelled,
}

impl OccurrenceState {
    pub fn from_records(
        registered: bool,
        skipped: bool,
        cancellation: Option<Option<crate::change::ReasonPreset>>,
    ) -> Self {
        if registered {
            return Self::Registered;
        }
        if skipped {
            return Self::NoCharge;
        }
        match cancellation {
            Some(Some(crate::change::ReasonPreset::NoCharge)) => Self::NoCharge,
            Some(
                Some(
                    crate::change::ReasonPreset::Mistake
                    | crate::change::ReasonPreset::FullRefund
                    | crate::change::ReasonPreset::Other,
                )
                | None,
            ) => Self::Cancelled,
            None => Self::Pending,
        }
    }

    pub fn allows_skip(self) -> bool {
        match self {
            Self::Pending | Self::Cancelled => true,
            Self::Registered | Self::NoCharge => false,
        }
    }
}

#[cfg(test)]
mod tests;
