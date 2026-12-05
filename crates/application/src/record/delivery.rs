use super::{AppResult, Delivery};

pub struct PublicPost {
    pub confirmation: String,
    pub event_seq: u64,
    pub delivery: Delivery,
    pub message_id: Option<String>,
}

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait RecordPostStore {
    /// 記録の公開投稿を台帳順で読む。
    async fn deliveries(&self, record: &str) -> AppResult<Vec<PublicPost>>;
    /// 先行する投稿がすべて配送済みで未配送の対象を確保できたときにだけ true を返す。
    async fn claim_event(&self, id: &str, record: &str) -> AppResult<bool>;
    async fn event_delivered(&self, id: &str, sent: bool, message: Option<&str>) -> AppResult<()>;
}
