//! 時刻は UNIX 時刻のミリ秒で持つ。Worker の時計と D1 の列の多くは `u64`、台帳のイベントやタスクの期限は `i64` で持つので、
//! 業務層ではこの型だけを使い、両者との変換は境界で行う。
//! 日付や時間帯（JST）の解釈は、それを決める業務の側で行う。

use chrono::{Datelike, FixedOffset, TimeZone, Timelike};

/// 曜日（JST 基準の日付表示に使う）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    pub(crate) fn from_chrono(day: chrono::Weekday) -> Self {
        match day {
            chrono::Weekday::Mon => Self::Mon,
            chrono::Weekday::Tue => Self::Tue,
            chrono::Weekday::Wed => Self::Wed,
            chrono::Weekday::Thu => Self::Thu,
            chrono::Weekday::Fri => Self::Fri,
            chrono::Weekday::Sat => Self::Sat,
            chrono::Weekday::Sun => Self::Sun,
        }
    }
}

/// JST の年月日と曜日。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JstDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub weekday: Weekday,
}

/// JST の年月日時分と曜日。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JstDateTime {
    pub date: JstDate,
    pub hour: u32,
    pub minute: u32,
}

/// ある瞬間。UNIX 時刻（1970-01-01T00:00:00Z）からのミリ秒。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

/// 時間の長さ。ミリ秒。負の長さは持たない。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Duration(u64);

impl Timestamp {
    /// Worker の `Date.now()` と D1 の列が持つ `u64` のミリ秒から作る。
    /// `i64` に収まらない値は、時刻として扱えないので `None`。
    pub fn from_unix_millis(ms: u64) -> Option<Self> {
        i64::try_from(ms).ok().map(Self)
    }

    /// 保存境界が持つ `i64` のミリ秒から作る。
    pub fn from_signed_unix_millis(ms: i64) -> Self {
        Self(ms)
    }

    /// 保存境界へ渡す `i64` のミリ秒。
    pub fn as_signed_unix_millis(self) -> i64 {
        self.0
    }

    /// 保存層へ渡す `u64` のミリ秒。1970 年より前の時刻は `None`。
    pub fn as_unix_millis(self) -> Option<u64> {
        u64::try_from(self.0).ok()
    }

    /// `self` から `length` だけ後の時刻。表せないほど先なら `None`。
    pub fn checked_add(self, length: Duration) -> Option<Self> {
        self.0.checked_add_unsigned(length.0).map(Self)
    }

    /// `earlier` から `self` までの長さ。`earlier` のほうが後なら `None`。
    pub fn since(self, earlier: Self) -> Option<Duration> {
        (earlier <= self).then(|| Duration(self.0.abs_diff(earlier.0)))
    }

    pub fn checked_sub(self, length: Duration) -> Option<Self> {
        self.0
            .checked_sub(i64::try_from(length.as_millis()).ok()?)
            .map(Self)
    }

    /// `start` から `length` の間（`start` を含み、終わりの瞬間は含まない）に `self` があるか。
    /// 終わりが表せないほど先なら、期限はないものとして `true`。
    pub fn is_within(self, start: Self, length: Duration) -> bool {
        start <= self && start.checked_add(length).is_none_or(|end| self < end)
    }

    /// JST（UTC+9）の年月日・時分・曜日へ変換する。
    pub fn jst_datetime(self) -> Option<JstDateTime> {
        let jst = FixedOffset::east_opt(32_400)?;
        let dt = jst.timestamp_millis_opt(self.0).single()?;
        Some(JstDateTime {
            date: JstDate {
                year: dt.year(),
                month: dt.month(),
                day: dt.day(),
                weekday: Weekday::from_chrono(dt.weekday()),
            },
            hour: dt.hour(),
            minute: dt.minute(),
        })
    }
}

impl Duration {
    pub const fn from_millis(ms: u64) -> Self {
        Self(ms)
    }

    /// 分。`u32` に絞るので、ミリ秒にしても `u64` を超えない。
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "u32::MAX * 60_000 < u64::MAX"
    )]
    pub fn from_minutes(minutes: u32) -> Self {
        Self(u64::from(minutes) * 60_000)
    }

    /// 時間。`u32` に絞るので、ミリ秒にしても `u64` を超えない。
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "u32::MAX * 3_600_000 < u64::MAX"
    )]
    pub fn from_hours(hours: u32) -> Self {
        Self(u64::from(hours) * 3_600_000)
    }

    pub const fn as_millis(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests;
