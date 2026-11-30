//! 残高調整は、二人の残高を同じ額だけ動かす記録である。一人の残高を増やし、もう一人を減らす。
//! 負担額はないので持たない。

use crate::{ExactAmount, ManualBalanceAdjustment, MemberId, PositiveYen};

/// 調整の理由の上限（文字数）。
pub const REASON_MAX_CHARS: usize = 200;

/// 残高調整の入力のどこが規則に合わないか。最初に見つかった1つを返す。
/// 確かめる順は、理由 → 増やす人 → 減らす人 → 金額 → 二人が別の人か。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjustmentInputError {
    /// 理由が空か空白だけか、長すぎる。
    Reason,
    /// 人の ID の形が誤っている。
    Member,
    /// 金額が正の整数でないか、100 文字を超える。
    Total,
    /// 増やす人と減らす人が同じ。
    SameMember,
}

/// 残高調整のフォームに打たれたままの値（未検証の入力）。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AdjustmentForm {
    /// 残高を増やす人。
    pub increase: String,
    /// 残高を減らす人。
    pub decrease: String,
    /// 動かす額（円）。
    pub amount: String,
    pub reason: String,
}

/// 検証済みの残高調整。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adjustment {
    terms: ManualBalanceAdjustment,
    reason: String,
}

/// 一人分の残高の増減。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdjustmentLine {
    member: MemberId,
    delta: ExactAmount,
}

impl AdjustmentLine {
    pub fn member(&self) -> &MemberId {
        &self.member
    }
    /// 残高の増減。増やす人は ＋金額、減らす人は −金額。
    pub fn delta(&self) -> &ExactAmount {
        &self.delta
    }
}

impl AdjustmentForm {
    /// 理由・人・金額を確かめる。人が名簿にいるかは確かめない（呼ぶ側が確かめる）。
    pub fn validate(&self) -> Result<Adjustment, AdjustmentInputError> {
        if self.reason.trim().is_empty() || self.reason.chars().count() > REASON_MAX_CHARS {
            return Err(AdjustmentInputError::Reason);
        }
        let member = |id: &str| MemberId::parse(id).map_err(|_| AdjustmentInputError::Member);
        let increase = member(&self.increase)?;
        let decrease = member(&self.decrease)?;
        let amount =
            PositiveYen::parse_input(&self.amount).map_err(|_| AdjustmentInputError::Total)?;
        let terms = ManualBalanceAdjustment::new(increase, decrease, amount)
            .map_err(|_| AdjustmentInputError::SameMember)?;
        Ok(Adjustment {
            terms,
            reason: self.reason.clone(),
        })
    }

    /// 訂正で、増やす人と減らす人を変えていないか。人を替えるときは、取り消して登録し直す。
    /// 打たれたままの文字列で比べる（`M-01` と `M-1` は別の人とみなす）。
    /// 参照元を変えていないかは確かめない（呼ぶ側が確かめる）。
    pub fn keeps_people_of(&self, before: &Self) -> bool {
        self.increase == before.increase && self.decrease == before.decrease
    }
}

impl Adjustment {
    pub fn to_form(&self) -> AdjustmentForm {
        AdjustmentForm {
            increase: self.terms.increase().as_str().into(),
            decrease: self.terms.decrease().as_str().into(),
            amount: self.terms.amount().as_integer().to_string(),
            reason: self.reason.clone(),
        }
    }

    pub fn terms(&self) -> &ManualBalanceAdjustment {
        &self.terms
    }
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// 訂正の内容が、元の記録と同じか。人・金額と理由を比べる。
    /// 金額は読んだあとの値で比べるので、「0100」と「100」は同じとみなす。
    pub fn is_unchanged_from(&self, before: &Self) -> bool {
        self == before
    }

    /// 増やす人、減らす人の順の、一人ずつの増減。足すと 0 になる。
    pub fn lines(&self) -> [AdjustmentLine; 2] {
        let amount = ExactAmount::from_yen(self.terms.amount());
        [
            AdjustmentLine {
                member: self.terms.increase().clone(),
                delta: amount.clone(),
            },
            AdjustmentLine {
                member: self.terms.decrease().clone(),
                delta: ExactAmount::zero().minus(&amount),
            },
        ]
    }
}

#[cfg(test)]
mod tests;
