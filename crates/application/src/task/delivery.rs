use super::StoreError;
use crate::ids::{ChannelId, MessageId, SessionId};
use roomshare_domain::revision::Revision;
use roomshare_domain::task::TaskId;
use roomshare_domain::time::Timestamp;

/// 公開投稿の今の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostState {
    /// 投稿した（しようとした）チャンネル。まだなければ `None`。
    pub channel: Option<ChannelId>,
    /// 投稿のメッセージ。まだないか、消したなら `None`。
    pub message: Option<MessageId>,
    /// 投稿に出ているタスクの版。まだなければ `None`。
    pub published: Option<Revision>,
    /// 出し直しが要る。
    pub dirty: bool,
    /// 投稿を送ったが、応答（メッセージの ID）を保存できたか分からない。
    pub uncertain: bool,
}

#[expect(async_fn_in_trait, reason = "保存先の非同期処理に Send を要求しない")]
pub trait TaskPostStore {
    /// このタスクの公開投稿の状態がまだなければ `None`。
    async fn post(&self, task: &TaskId) -> Result<Option<PostState>, StoreError>;
    /// 公開投稿の鍵を取る。ほかの整理が持っていれば `false`。
    async fn claim(
        &self,
        task: &TaskId,
        token: &SessionId,
        now: Timestamp,
    ) -> Result<bool, StoreError>;
    /// 鍵の期限を延ばす。もう持っていなければ `Ok(false)`。
    async fn renew(
        &self,
        task: &TaskId,
        token: &SessionId,
        now: Timestamp,
    ) -> Result<bool, StoreError>;
    async fn release(&self, task: &TaskId, token: &SessionId) -> Result<(), StoreError>;
    /// 投稿した応答で受け取ったか、応答を失って探し直したメッセージを記録する。
    async fn record_message(
        &self,
        task: &TaskId,
        token: &SessionId,
        message: MessageId,
    ) -> Result<(), StoreError>;
    /// 削除の結果、投稿がないと確認できたら、メッセージと公開済みの版を忘れる。
    async fn forget_deleted(&self, task: &TaskId, token: &SessionId) -> Result<(), StoreError>;
    /// 投稿が見当たらなければメッセージを忘れる。公開済みの版は残す。
    async fn forget_missing(&self, task: &TaskId, token: &SessionId) -> Result<(), StoreError>;
    /// 送る前に試行を保存し、応答を失ったときも投稿を探し直せるようにする。
    async fn begin_post(
        &self,
        task: &TaskId,
        token: &SessionId,
        attempt: &SessionId,
        channel: ChannelId,
        now: Timestamp,
    ) -> Result<(), StoreError>;
    /// 投稿が断られて届いていないと分かったときだけ、不明の状態を解く。
    async fn post_refused(&self, task: &TaskId, token: &SessionId) -> Result<(), StoreError>;
    /// 投稿後にタスクが変わっていれば、整理待ちのまま残す。
    async fn published(
        &self,
        task: &TaskId,
        token: &SessionId,
        revision: Revision,
    ) -> Result<(), StoreError>;
}
