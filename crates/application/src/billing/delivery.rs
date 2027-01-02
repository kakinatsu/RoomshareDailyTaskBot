use super::{BillingEndingPost, BillingRequest};
use crate::ids::{FailureResponseId, MessageId};
use crate::post::{Claim, PostState};
use crate::record::{delivery::PostOutcome, AppResult, Member};
use roomshare_domain::billing::{BillingOccurrence, BillingRuleNo};

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait BillingPostStore {
    async fn unsent_billing_posts(&self) -> AppResult<Vec<(BillingRuleNo, PostState)>>;
    async fn claim_billing_post(&self, no: BillingRuleNo, claim: &Claim) -> AppResult<bool>;
    async fn billing_post_delivered(
        &self,
        no: BillingRuleNo,
        outcome: BillingPostOutcome,
    ) -> AppResult<()>;
    async fn unsent_billing_ending_posts(&self) -> AppResult<Vec<(BillingEndingPost, PostState)>>;
    async fn claim_billing_ending_post(&self, no: BillingRuleNo, claim: &Claim) -> AppResult<bool>;
    async fn billing_ending_post_delivered(
        &self,
        no: BillingRuleNo,
        outcome: PostOutcome,
    ) -> AppResult<()>;
}

/// 未公開の登録依頼と、公開済みの依頼の結果表示は別々に配送する。
#[derive(Debug, PartialEq, Eq)]
pub enum BillingRequestClaim {
    /// 登録依頼の投稿を新しく作る。すでに結果が出ていれば最初から表示してよい。
    Publish(Claim),
    /// ある投稿に登録済み・請求なしなどの結果を反映する。
    UpdateResult,
}

/// 定期支払いの登録通知・登録依頼の公開先から応答が返ったときの結果。
/// 成功以外の応答の ID を残しても、成功した投稿としては扱わない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingPostOutcome {
    Sent {
        message_id: Option<MessageId>,
    },
    Failed {
        response_id: Option<FailureResponseId>,
    },
}

/// 送信した画面が請求なしだったか。保存時に台帳の今の状態と照合する。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingResultView {
    NoCharge,
    PendingOrRegistered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingResultDelivery {
    Updated,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingRequestOutcome {
    Publish(BillingPostOutcome),
    UpdateResult {
        delivery: BillingResultDelivery,
        view: BillingResultView,
    },
}

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait BillingRequestStore {
    async fn billing_requests(&self) -> AppResult<Vec<BillingRequest>>;
    async fn request_members(&self) -> AppResult<Vec<Member>>;
    async fn claim_billing_request(
        &self,
        occurrence: BillingOccurrence,
        phase: &BillingRequestClaim,
    ) -> AppResult<bool>;
    async fn billing_request_sent(
        &self,
        occurrence: BillingOccurrence,
        outcome: BillingRequestOutcome,
    ) -> AppResult<()>;
}

/// 出してある登録依頼の投稿に、今の結果を反映する。
#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait BillingRequestPublisher {
    async fn update_requests(&self) -> AppResult<()>;
}

/// 定期支払いを作ったことと終了したことを公開する。
#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait BillingRulePublisher {
    async fn publish_rules(&self) -> AppResult<()>;
    async fn publish_endings(&self) -> AppResult<()>;
}
