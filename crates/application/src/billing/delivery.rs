use super::{BillingEndingPost, BillingRequest};
use crate::ids::MessageId;
use crate::record::{delivery::PostOutcome, AppResult, Member};
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo, OccurrenceState};
use roomshare_domain::ledger::RecordKey;

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait BillingPostStore {
    async fn pending_billing_posts(&self) -> AppResult<Vec<BillingRuleNo>>;
    async fn pending_recurring_records(&self) -> AppResult<Vec<RecordKey>>;
    async fn claim_billing_post(&self, no: BillingRuleNo) -> AppResult<bool>;
    async fn billing_post_delivered(
        &self,
        no: BillingRuleNo,
        outcome: PostOutcome,
        message: Option<MessageId>,
    ) -> AppResult<()>;
    async fn pending_billing_ending_posts(&self) -> AppResult<Vec<BillingEndingPost>>;
    async fn claim_billing_ending_post(&self, no: BillingRuleNo) -> AppResult<bool>;
    async fn billing_ending_post_delivered(
        &self,
        no: BillingRuleNo,
        outcome: PostOutcome,
        message: Option<MessageId>,
    ) -> AppResult<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingRequestPhase {
    Publish,
    UpdateResult,
}

/// 送信した画面が請求なしだったか。保存時に台帳の今の状態と照合する。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingResultView {
    NoCharge,
    PendingOrRegistered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingRequestOutcome {
    Published(PostOutcome, Option<MessageId>),
    ResultUpdated(PostOutcome, BillingResultView),
}

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait BillingRequestStore {
    async fn billing_requests(&self) -> AppResult<Vec<BillingRequest>>;
    async fn request_members(&self) -> AppResult<Vec<Member>>;
    async fn request_state(
        &self,
        rule: BillingRuleNo,
        month: BillingMonth,
    ) -> AppResult<(OccurrenceState, Option<RecordKey>)>;
    async fn claim_billing_request(
        &self,
        occurrence: BillingOccurrence,
        phase: BillingRequestPhase,
    ) -> AppResult<bool>;
    async fn billing_request_sent(
        &self,
        occurrence: BillingOccurrence,
        outcome: BillingRequestOutcome,
    ) -> AppResult<()>;
}
