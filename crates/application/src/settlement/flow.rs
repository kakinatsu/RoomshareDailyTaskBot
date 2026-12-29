//! 精算の手順。案を出し、確定し、公開の投稿を一度だけ送る。
//!
//! どの画面に進むかを [`SettlementScreen`] で返し、画面そのものは表示層が作る。
use super::{Plan, Settlement};
use crate::error::{AppError, SettlementError, StorageError};
use crate::ids::{IdUnavailable, SessionId};
use crate::ledger::LedgerEvent;
use crate::post::{is_late, Claim, Occasion, PostState};
use crate::record::delivery::PostOutcome;
use crate::record::{AppResult, Delivery, Member};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::settlement::{PlanCheck, SettlementConfirmation};
use roomshare_domain::time::{Duration, Timestamp};
use roomshare_domain::BookId;
use std::marker::PhantomData;

/// 精算の確認の有効期間（10分）。
pub const CONFIRMATION_LIFETIME: Duration = Duration::from_millis(600_000);

/// 保存されている精算の確認（出した人の、出した案）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedPlan {
    pub id: SessionId,
    pub rules: SettlementConfirmation,
    pub plan: Plan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanMembers {
    pub members: Vec<Member>,
    pub version: u64,
}

/// 送ってみて分かったこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendResult {
    Answered(PostOutcome),
    /// 応答がなく、届いたか分からない。
    Unknown,
}

/// 精算の保存先。すべて、この要求のサーバーと人のもの。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait SettlementStore {
    fn book(&self) -> AppResult<BookId>;
    /// 参加中と停止中の会計メンバー全員。
    async fn members(&self) -> AppResult<PlanMembers>;
    /// 台帳（読み戻して確かめたもの）。
    async fn events(&self) -> AppResult<Vec<LedgerEvent>>;
    /// この人が出した確認。
    async fn saved_plan(&self, id: &SessionId) -> AppResult<Option<SavedPlan>>;
    /// 確認を保留中として保存する。同じ名前の確認がもうあれば、何もしない。
    async fn put_plan(
        &self,
        id: &SessionId,
        plan: &Plan,
        roster_version: u64,
        expires: Timestamp,
    ) -> AppResult<()>;
    /// 確認 `id` で確定した精算。
    async fn settlement(&self, id: &SessionId) -> AppResult<Option<Settlement>>;
    /// 保留中の確認を破棄する。
    async fn discard(&self, id: &SessionId) -> AppResult<()>;
    /// 保留中の確認・台帳・割当・投稿を一緒に確定する。照合が合わなかったら `false`。
    async fn commit(&self, id: &SessionId, at: Timestamp) -> AppResult<bool>;
    async fn post_state(&self, id: &SessionId) -> AppResult<PostState>;
    /// 送る役を取る。ほかの処理が先に取っていれば `false`。
    async fn claim_post(&self, id: &SessionId, claim: &Claim) -> AppResult<bool>;
    async fn posted(&self, id: &SessionId, outcome: PostOutcome) -> AppResult<()>;
}

pub trait SettlementRuntime {
    fn now(&self) -> AppResult<Timestamp>;
    /// 新しい確認の名前。
    fn fresh_plan(&self) -> Result<SessionId, IdUnavailable>;
}

#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait SettlementPublisher {
    type Error;
    type Post;
    /// 公開する場所が使えるか（確定の前に確かめる）。
    async fn check_posting(&self) -> Result<(), Self::Error>;
    /// 投稿の中身と送り先をそろえる。送る役を取る前に行う（そろわなければ、送らないまま残す）。
    /// `late` なら、遅れた投稿だと分かるようにする。
    fn prepare(&self, settlement: &Settlement, late: bool) -> Result<Self::Post, Self::Error>;
    /// 送る。HTTP 200 と投稿 ID が揃った場合に送信済みとする。
    async fn send(&self, post: Self::Post) -> SendResult;
}

/// 次に出す画面。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettlementScreen {
    Preview {
        plan: Box<Plan>,
        id: SessionId,
        page: usize,
    },
    /// 精算する記録の一覧。
    Targets {
        plan: Box<Plan>,
        events: Vec<LedgerEvent>,
        id: SessionId,
        page: usize,
    },
    Result {
        settlement: Box<Settlement>,
        events: Vec<LedgerEvent>,
        post: Delivery,
        page: usize,
    },
    Discarded,
}

/// 案の中で見る画面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanView {
    Preview,
    Targets,
}

/// 確定した精算をまだ投稿できていなければ、投稿する。
pub async fn publish<S, D, E>(
    store: &S,
    delivery: &D,
    settlement: &Settlement,
    now: Timestamp,
    occasion: Occasion,
) -> Result<(), E>
where
    S: SettlementStore,
    D: SettlementPublisher,
    E: From<AppError> + From<D::Error>,
{
    let id = &settlement.confirmation;
    let Some(claim) = store.post_state(id).await?.claim(now, occasion) else {
        return Ok(());
    };
    let post = delivery.prepare(settlement, is_late(settlement.at, now))?;
    if store.claim_post(id, &claim).await? {
        match delivery.send(post).await {
            SendResult::Answered(outcome) => store.posted(id, outcome).await?,
            SendResult::Unknown => {}
        }
    }
    Ok(())
}

/// `E` は呼び出し側が業務・配送の失敗をどう返すかを決める型。
pub struct Settlements<'a, S, R, D, E> {
    store: &'a S,
    runtime: &'a R,
    delivery: &'a D,
    actor: DiscordUserId,
    error: PhantomData<fn() -> E>,
}

impl<'a, S, R, D, E> Settlements<'a, S, R, D, E>
where
    S: SettlementStore,
    R: SettlementRuntime,
    D: SettlementPublisher,
    E: From<AppError> + From<D::Error>,
{
    /// `actor` はこの要求の人。
    pub fn new(store: &'a S, runtime: &'a R, delivery: &'a D, actor: DiscordUserId) -> Self {
        Self {
            store,
            runtime,
            delivery,
            actor,
            error: PhantomData,
        }
    }

    /// 新しい案を出す。
    pub async fn start(&self) -> Result<SettlementScreen, E> {
        let saved = self
            .prepare(&self.runtime.fresh_plan().map_err(AppError::from)?)
            .await?;
        Ok(preview(saved, 0))
    }

    /// 確定した精算を見る（だれでも見られる）。
    pub async fn result(&self, id: &SessionId, page: usize) -> Result<SettlementScreen, E> {
        let s = self
            .store
            .settlement(id)
            .await?
            .ok_or(AppError::Storage(StorageError::ReceiptReadFailed))?;
        self.result_screen(id, s, page).await
    }

    /// 確定する。確定済みなら、同じ精算をもう一度出す。まだ投稿できていなければ投稿する。
    pub async fn confirm(&self, id: &SessionId) -> Result<SettlementScreen, E> {
        if self.store.settlement(id).await?.is_none() {
            self.delivery.check_posting().await?;
        }
        let s = self.commit(id).await?;
        let now = self.runtime.now()?;
        publish::<_, _, E>(self.store, self.delivery, &s, now, Occasion::Asked).await?;
        self.result_screen(id, s, 0).await
    }

    /// 破棄する。確定済みなら精算を出す。
    pub async fn discard(&self, id: &SessionId) -> Result<SettlementScreen, E> {
        if let Some(s) = self.close(id).await? {
            return self.result_screen(id, s, 0).await;
        }
        Ok(SettlementScreen::Discarded)
    }

    /// 破棄して、新しい案を出し直す。確定済みなら精算を出す。
    pub async fn recalculate(&self, id: &SessionId) -> Result<SettlementScreen, E> {
        if let Some(s) = self.close(id).await? {
            return self.result_screen(id, s, 0).await;
        }
        self.start().await
    }

    /// 案を見る。出した人が、期限内の保留中の案だけを見られる。
    /// 見られる案でも、知らない画面（`None`）なら `None`。
    pub async fn view(
        &self,
        id: &SessionId,
        view: Option<PlanView>,
        page: usize,
    ) -> Result<Option<SettlementScreen>, E> {
        let saved = self.saved(id).await?;
        let now = self.runtime.now()?;
        if !saved.rules.is_open_for(self.actor, now) {
            return Err(AppError::Settlement(SettlementError::Unavailable).into());
        }
        Ok(match view {
            Some(PlanView::Preview) => Some(preview(saved, page)),
            Some(PlanView::Targets) => Some(SettlementScreen::Targets {
                plan: Box::new(saved.plan),
                events: self.store.events().await?,
                id: saved.id,
                page,
            }),
            None => None,
        })
    }

    async fn saved(&self, id: &SessionId) -> AppResult<SavedPlan> {
        self.store
            .saved_plan(id)
            .await?
            .ok_or(AppError::Settlement(SettlementError::Unavailable))
    }

    /// 確認を出す。同じ名前の確認がもうあれば、それを使う。
    async fn prepare(&self, id: &SessionId) -> AppResult<SavedPlan> {
        if let Some(saved) = self.store.saved_plan(id).await? {
            return Ok(saved);
        }
        for _ in 0..8 {
            let events = self.store.events().await?;
            let roster = self.store.members().await?;
            let plan = Plan::new(&self.store.book()?, &roster.members, &events)?;
            let expires = self
                .runtime
                .now()?
                .checked_add(CONFIRMATION_LIFETIME)
                .ok_or(AppError::Storage(StorageError::InvalidData))?;
            match self
                .store
                .put_plan(id, &plan, roster.version, expires)
                .await
            {
                Ok(()) => return self.saved(id).await,
                Err(AppError::Settlement(SettlementError::Stale)) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(AppError::Storage(StorageError::Conflict))
    }

    /// 確認を閉じる（出した人の確認だけ。破棄・確定済みも含む）。確定済みなら精算。
    async fn close(&self, id: &SessionId) -> AppResult<Option<Settlement>> {
        self.saved(id).await?;
        self.store.discard(id).await?;
        self.store.settlement(id).await
    }

    /// 今の台帳から作り直した案。
    async fn current(&self) -> AppResult<Plan> {
        Plan::new(
            &self.store.book()?,
            &self.store.members().await?.members,
            &self.store.events().await?,
        )
    }

    async fn commit(&self, id: &SessionId) -> AppResult<Settlement> {
        // 確定のやり直しには、今のメンバーも元の確認の期限も使わない。
        if let Some(s) = self.store.settlement(id).await? {
            if s.actor != self.actor {
                return Err(AppError::InteractionUnavailable);
            }
            return Ok(s);
        }
        let saved = self.saved(id).await?;
        let open = saved
            .rules
            .open(self.runtime.now()?)
            .map_err(AppError::from)?;
        let current = self.current().await?;
        open.confirm(PlanCheck {
            current: saved.plan == current,
            has_targets: !saved.plan.targets.is_empty(),
        })
        .map_err(AppError::from)?;
        let written = self.store.commit(id, self.runtime.now()?).await?;
        if let Some(s) = self.store.settlement(id).await? {
            return Ok(s);
        }
        if !written {
            // 台帳が変わっていれば、やり直せる食い違い。ほかの失敗は、書けたかどうかわからない。
            if self.current().await? != saved.plan {
                return Err(AppError::Settlement(SettlementError::Stale));
            }
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        Err(AppError::Storage(StorageError::ReceiptReadFailed))
    }

    async fn result_screen(
        &self,
        id: &SessionId,
        settlement: Settlement,
        page: usize,
    ) -> Result<SettlementScreen, E> {
        let events = self.store.events().await?;
        let post = self.store.post_state(id).await?.delivery;
        Ok(SettlementScreen::Result {
            settlement: Box::new(settlement),
            events,
            post,
            page,
        })
    }
}

fn preview(saved: SavedPlan, page: usize) -> SettlementScreen {
    SettlementScreen::Preview {
        plan: Box::new(saved.plan),
        id: saved.id,
        page,
    }
}

#[cfg(test)]
mod tests;
