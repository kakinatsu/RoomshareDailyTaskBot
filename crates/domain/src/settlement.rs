//! 出した精算の確認を確定できるかの規則と、最後の精算の繰越から今の残高を求める規則。

mod plan;

pub(crate) use plan::{calculate, check_carry, transfer_delta, CURRENT_RULES};
pub use plan::{
    SettlementCheckpoint, SettlementDetails, SettlementPlan, SettlementReceipt, SettlementTarget,
    SettlementTransfer,
};

use crate::member::DiscordUserId;
use crate::time::Timestamp;
use crate::{ExactAmount, MemberId};
use std::collections::BTreeMap;

/// 精算の確認の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementStatus {
    /// 確定を待っている。
    Pending,
    /// 取りやめた（計算し直した場合も含む）。
    Discarded,
    Committed,
}

/// 出した精算の確認。だれが出したか、どの状態か、いつまで使えるか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettlementConfirmation {
    owner: DiscordUserId,
    status: SettlementStatus,
    expires: Timestamp,
}

/// 確定の前に、精算の内容について確かめたこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanCheck {
    /// 確認を出したときの内容が、今の台帳から計算し直した内容と同じか。
    pub current: bool,
    /// 精算の対象になる記録があるか。
    pub has_targets: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementConfirmError {
    /// 確認が保留中でないか、期限切れ。
    Unavailable,
    /// 確認を出したあとに台帳が変わった。
    Stale,
    /// 精算の対象がない。
    Empty,
}

/// 保留中で期限内だと確かめた確認。内容を確かめて（[`OpenSettlement::confirm`]）確定に進む。
/// 内容を確かめるには台帳を読み直すので、先に状態と期限を確かめる。
#[derive(Debug)]
#[must_use = "内容を確かめるなら confirm を呼ぶ"]
pub struct OpenSettlement(());

impl OpenSettlement {
    /// 内容を確かめる。確かめる順は、今の台帳と同じか → 対象があるか。
    pub fn confirm(self, plan: PlanCheck) -> Result<(), SettlementConfirmError> {
        if !plan.current {
            return Err(SettlementConfirmError::Stale);
        }
        if !plan.has_targets {
            return Err(SettlementConfirmError::Empty);
        }
        Ok(())
    }
}

impl SettlementConfirmation {
    /// 保存されていた確認を読み戻す。
    pub fn restore(owner: DiscordUserId, status: SettlementStatus, expires: Timestamp) -> Self {
        Self {
            owner,
            status,
            expires,
        }
    }

    pub fn owner(&self) -> DiscordUserId {
        self.owner
    }
    pub fn status(&self) -> SettlementStatus {
        self.status
    }

    /// 保留中で、期限内か。
    fn is_pending(&self, now: Timestamp) -> bool {
        match self.status {
            SettlementStatus::Pending => now < self.expires,
            SettlementStatus::Discarded | SettlementStatus::Committed => false,
        }
    }

    /// `actor` が、この確認の画面を開けるか。出した本人で、保留中で、期限内のとき。
    pub fn is_open_for(&self, actor: DiscordUserId, now: Timestamp) -> bool {
        self.owner == actor && self.is_pending(now)
    }

    /// 確定の一段目。保留中で期限内なら、内容を確かめに進める。
    pub fn open(&self, now: Timestamp) -> Result<OpenSettlement, SettlementConfirmError> {
        if self.is_pending(now) {
            Ok(OpenSettlement(()))
        } else {
            Err(SettlementConfirmError::Unavailable)
        }
    }
}

/// 最後の精算の繰越 `carry` に、そのあとの記録の増減 `deltas` を足した、今の残高。
/// 繰越にも増減にも出てこない人は含めない。足して 0 になった人も残す。
pub fn balances_after(
    carry: impl IntoIterator<Item = (MemberId, ExactAmount)>,
    deltas: impl IntoIterator<Item = (MemberId, ExactAmount)>,
) -> BTreeMap<MemberId, ExactAmount> {
    let mut balances: BTreeMap<MemberId, ExactAmount> = carry.into_iter().collect();
    for (member, delta) in deltas {
        let entry = balances.entry(member).or_insert_with(ExactAmount::zero);
        *entry = entry.plus(&delta);
    }
    balances
}

#[cfg(test)]
mod tests;
