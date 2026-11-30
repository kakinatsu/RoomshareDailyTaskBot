//! 訂正と取消に共通の規則。理由の確かめ方と、残高の変わり方。

use crate::ledger::RecordFamily;
use crate::{ExactAmount, MemberId};
use std::collections::BTreeMap;

/// 理由の本文の上限（文字数）。
pub const REASON_MAX_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeIntent {
    Correct,
    Cancel,
}

/// 取消の理由の選択肢。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReasonPreset {
    Mistake,
    /// 全額が返金された。立替だけで選べる。
    FullRefund,
    NoCharge,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReasonError;

/// 訂正・取消の理由（検証済み）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeReason {
    preset: Option<ReasonPreset>,
    text: String,
}

impl ChangeReason {
    /// 理由を確かめる。
    /// - 本文は 200 文字まで。
    /// - 訂正では選択肢を選ばない。本文は空でもよい。
    /// - 取消では選択肢を選び、本文も書く。
    /// - 残高調整では「全額返金」を選べない。
    pub fn parse(
        family: RecordFamily,
        intent: ChangeIntent,
        preset: Option<ReasonPreset>,
        text: &str,
    ) -> Result<Self, ReasonError> {
        Self::parse_for(family, intent, preset, text, false)
    }

    pub fn parse_for(
        family: RecordFamily,
        intent: ChangeIntent,
        preset: Option<ReasonPreset>,
        text: &str,
        recurring: bool,
    ) -> Result<Self, ReasonError> {
        if preset == Some(ReasonPreset::NoCharge) && (!recurring || family != RecordFamily::Expense)
        {
            return Err(ReasonError);
        }
        let refund_allowed = match family {
            RecordFamily::Expense => true,
            RecordFamily::Adjustment => preset != Some(ReasonPreset::FullRefund),
        };
        let fits = match intent {
            ChangeIntent::Correct => preset.is_none(),
            ChangeIntent::Cancel => preset.is_some() && !text.trim().is_empty(),
        };
        if !refund_allowed || !fits || text.chars().count() > REASON_MAX_CHARS {
            return Err(ReasonError);
        }
        Ok(Self {
            preset,
            text: text.into(),
        })
    }

    pub fn preset(&self) -> Option<ReasonPreset> {
        self.preset
    }
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// 訂正・取消のあと、記録がどうなるか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After<I> {
    /// 訂正された。中身は訂正後の一人ずつの残高の増減。
    Corrected(I),
    Cancelled,
}

/// 訂正・取消で、残高がどれだけ変わるか。訂正前の増減を戻し、訂正後の増減を足す。
/// 取消では、訂正前の増減を戻すだけになる。
/// 訂正で外れた人も、増減 0 の人も、結果に含める（受領に一人ずつ残すため）。
/// 同じ人が何度出てきても足し合わせる。
pub fn change_delta<'a, I>(
    before: impl IntoIterator<Item = (&'a MemberId, &'a ExactAmount)>,
    after: After<I>,
) -> BTreeMap<MemberId, ExactAmount>
where
    I: IntoIterator<Item = (&'a MemberId, &'a ExactAmount)>,
{
    let mut values: BTreeMap<MemberId, ExactAmount> = BTreeMap::new();
    let mut add = |member: &MemberId, value: ExactAmount| {
        let entry = values
            .entry(member.clone())
            .or_insert_with(ExactAmount::zero);
        *entry = entry.plus(&value);
    };
    for (member, delta) in before {
        add(member, ExactAmount::zero().minus(delta));
    }
    match after {
        After::Corrected(rows) => {
            for (member, delta) in rows {
                add(member, delta.clone());
            }
        }
        After::Cancelled => {}
    }
    values
}

#[cfg(test)]
mod tests;
