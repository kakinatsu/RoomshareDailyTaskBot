use super::{AppResult, Delivery};
use crate::draft::ConfirmationId;
use crate::ids::MessageId;
use roomshare_domain::{ledger::RecordKey, revision::EventSeq};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicPost {
    pub confirmation: ConfirmationId,
    pub event_seq: EventSeq,
    pub delivery: Delivery,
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
    /// 先行する投稿がすべて配送済みで未配送の対象を確保できたときにだけ true を返す。
    async fn claim_event(&self, id: &ConfirmationId, record: &RecordKey) -> AppResult<bool>;
    async fn event_delivered(&self, id: &ConfirmationId, outcome: PostOutcome) -> AppResult<()>;
}
