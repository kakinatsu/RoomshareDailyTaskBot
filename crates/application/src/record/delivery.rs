use super::AppResult;
use crate::draft::ConfirmationId;
use crate::ids::MessageId;
use crate::post::{Claim, PostState, UnsentPost};
use roomshare_domain::{ledger::RecordKey, revision::EventSeq, time::Timestamp};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicPost {
    pub confirmation: ConfirmationId,
    pub event_seq: EventSeq,
    pub state: PostState,
    pub message_id: Option<MessageId>,
}

/// 公開投稿の送信結果。応答がなく届いたか分からない場合は作らず、保存は配送中のまま残す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostOutcome {
    Sent { message_id: Option<MessageId> },
    Failed,
}

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait RecordPostStore {
    /// 記録の公開投稿を台帳順で読む。
    async fn deliveries(&self, record: &RecordKey) -> AppResult<Vec<PublicPost>>;
    /// `since` 以降の記録と精算の、まだ送れていない投稿を台帳順で読む。
    async fn unsent_posts(&self, since: Timestamp) -> AppResult<Vec<UnsentPost>>;
    /// 先行する投稿がすべて配送済みで未配送の対象を確保できたときにだけ true を返す。
    async fn claim_event(
        &self,
        id: &ConfirmationId,
        record: &RecordKey,
        claim: &Claim,
    ) -> AppResult<bool>;
    async fn event_delivered(&self, id: &ConfirmationId, outcome: PostOutcome) -> AppResult<()>;
}
