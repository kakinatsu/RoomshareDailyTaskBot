//! 期限は JST（UTC+9）の日時として打たれ、瞬間（[`Timestamp`]）として持つ。
//! 打てる形は `月/日`・`年/月/日` と、続けて任意の `時:分`。全角の数字と `／`・`：` も受ける。
//! 年を省いたときは、今日（JST）以降で最も近い年にする。時刻を省いたときは 23:59 にする。

use super::InputError;
use crate::time::Timestamp;
use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};

/// ある瞬間（日付だけでなく時刻まで持つ）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Due(Timestamp);

/// 年を省いたときに探す年の幅。2月29日が次に来る年まで届くように、8年先まで見る。
const YEARS_AHEAD: i32 = 8;
/// 時刻を省いたときの時と分。
const END_OF_DAY: (u32, u32) = (23, 59);
/// 打てる年。
const YEAR_RANGE: std::ops::RangeInclusive<u32> = 1..=9999;

fn jst() -> Option<FixedOffset> {
    FixedOffset::east_opt(32_400)
}

/// 全角の数字と区切りを半角にする。ほかの文字はそのまま残し、誤った形は検証で落とす。
fn normalize(c: char) -> char {
    match c {
        '０'..='９' => u32::from(c)
            .checked_sub(u32::from('０'))
            .and_then(|d| char::from_digit(d, 10))
            .unwrap_or(c),
        '／' => '/',
        '：' => ':',
        _ => c,
    }
}

/// 空でなく、半角の数字だけの欄を、数にする。
fn number(part: &str) -> Option<u32> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

impl Due {
    /// 保存されていた期限を読み戻す。
    pub fn from_timestamp(at: Timestamp) -> Self {
        Self(at)
    }

    pub fn at(self) -> Timestamp {
        self.0
    }

    /// 時刻を省いて打ったときと同じ、その日の終わりか（JST）。
    pub fn is_end_of_day(self) -> bool {
        self.0
            .jst_datetime()
            .is_some_and(|at| (at.hour, at.minute) == END_OF_DAY)
    }

    /// 打たれた期限を読む。空（空白だけを含む）なら期限なし（`Ok(None)`）。
    pub fn parse(text: &str, now: Timestamp) -> Result<Option<Self>, InputError> {
        let normalized: String = text.chars().map(normalize).collect();
        let text = normalized.trim();
        if text.is_empty() {
            return Ok(None);
        }
        Self::parse_present(text, now)
            .map(Some)
            .ok_or(InputError::Deadline)
    }

    fn parse_present(text: &str, now: Timestamp) -> Option<Self> {
        let parts: Vec<&str> = text.split_whitespace().collect();
        let (date, time) = match parts.as_slice() {
            [date] => (*date, None),
            [date, time] => (*date, Some(*time)),
            _ => return None,
        };
        let date_parts: Vec<&str> = date.split('/').collect();
        let (year, month, day) = match date_parts.as_slice() {
            [month, day] => (None, number(month)?, number(day)?),
            [year, month, day] => (Some(number(year)?), number(month)?, number(day)?),
            _ => return None,
        };
        let (hour, minute) = match time {
            None => END_OF_DAY,
            Some(time) => match time.split(':').collect::<Vec<_>>().as_slice() {
                [hour, minute] => (number(hour)?, number(minute)?),
                _ => return None,
            },
        };
        let jst = jst()?;
        let today = jst
            .timestamp_millis_opt(now.as_signed_unix_millis())
            .single()?
            .date_naive();
        let date = match year {
            Some(year) => {
                if !YEAR_RANGE.contains(&year) {
                    return None;
                }
                NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day)?
            }
            None => {
                let last = today.year().checked_add(YEARS_AHEAD)?;
                (today.year()..=last)
                    .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
                    .find(|d| d >= &today)?
            }
        };
        let local = date.and_hms_opt(hour, minute, 0)?;
        let at = jst.from_local_datetime(&local).single()?;
        Some(Self(Timestamp::from_signed_unix_millis(
            at.timestamp_millis(),
        )))
    }

    /// 編集フォームに戻すときの形（JST の `YYYY/MM/DD HH:MM`）。
    /// [`Due::parse`] が作った期限なら、打ち直すと同じ期限になる。
    pub fn to_input(self) -> String {
        jst()
            .and_then(|jst| {
                jst.timestamp_millis_opt(self.0.as_signed_unix_millis())
                    .single()
            })
            .map(|at| at.format("%Y/%m/%d %H:%M").to_string())
            .unwrap_or_default()
    }
}
