use super::{BillingEndingPost, BillingRequest};
use crate::record::{AppResult, Member};
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo, OccurrenceState};
use roomshare_domain::ledger::RecordKey;

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait BillingPostStore {
    async fn pending_billing_posts(&self) -> AppResult<Vec<BillingRuleNo>>;
    async fn pending_recurring_records(&self) -> AppResult<Vec<String>>;
    async fn claim_billing_post(&self, no: BillingRuleNo) -> AppResult<bool>;
    async fn billing_post_delivered(
        &self,
        no: BillingRuleNo,
        sent: bool,
        message: Option<&str>,
    ) -> AppResult<()>;
    async fn pending_billing_ending_posts(&self) -> AppResult<Vec<BillingEndingPost>>;
    async fn claim_billing_ending_post(&self, no: BillingRuleNo) -> AppResult<bool>;
    async fn billing_ending_post_delivered(
        &self,
        no: BillingRuleNo,
        sent: bool,
        message: Option<&str>,
    ) -> AppResult<()>;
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
        result: bool,
    ) -> AppResult<bool>;
    async fn billing_request_sent(
        &self,
        occurrence: BillingOccurrence,
        result: bool,
        sent: bool,
        message: Option<&str>,
        skipped: bool,
    ) -> AppResult<()>;
}
