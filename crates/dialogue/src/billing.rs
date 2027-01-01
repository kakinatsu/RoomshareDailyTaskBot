//! 定期支払いの対話。作成と終了の入力の段と、その下書き。

use crate::draft::DraftGuard;
use roomshare_application::billing::BillingInput;
use roomshare_application::ids::{ChannelId, GuildId, SessionId};
use roomshare_application::record::Member;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;

pub mod flow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BillingDraft {
    pub guard: DraftGuard,
    pub edited_at: Timestamp,
    pub input: BillingInput,
}
impl BillingDraft {
    pub fn usable(&self, now: Timestamp) -> bool {
        self.edited_at
            .checked_add(crate::draft::DRAFT_LIFETIME)
            .is_some_and(|until| now < until)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingStage {
    Schedule,
    People,
    Ratio,
    Amounts,
    Confirm,
    End(BillingRuleNo),
    EndConfirm(BillingRuleNo, BillingMonth),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BillingSession {
    pub id: SessionId,
    pub guild: GuildId,
    pub actor: DiscordUserId,
    pub channel: ChannelId,
    pub expires: Timestamp,
    pub guard: Option<DraftGuard>,
    pub input: BillingInput,
    pub members: Vec<Member>,
    pub stage: BillingStage,
    pub roster_version: u64,
}
