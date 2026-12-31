//! 定期支払いの画面手順と業務操作。
//!
//! 保存先（[`BillingFlowStore`]）には検証済みの要求と期待する版だけを渡し、
//! 画面の段階・期限・業務条件の判定をここに集める。

use super::{
    occurrence_state, run_rule_due, BillingDraft, BillingInput, BillingKind, BillingRule,
    BillingSession, BillingSkip, BillingStage, BillingStore, BillingTerms,
};
use crate::draft::{DraftGuard, RequestKey, CONFIRMATION_LIFETIME, DRAFT_LIFETIME};
use crate::error::{invalid_data, AppError, BillingFlowError, DraftError, FormError, StorageError};
use crate::ids::{ChannelId, GuildId, IdUnavailable, SessionId};
use crate::ledger::LedgerEvent;
use crate::record::{
    AppResult, Definition, Delivery, FormSession, Member, Receipt, RecordForm, Stage,
};
use roomshare_domain::billing::{
    BillingError, BillingMonth, BillingOccurrence, BillingRuleNo, OccurrenceState,
    ScheduledOccurrence, VariableSplitError,
};
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BillingScope {
    pub guild: GuildId,
    pub actor: DiscordUserId,
    pub channel: ChannelId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingSessionKind {
    Session,
    Amount,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipSource {
    Request,
    Detail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftEditTarget {
    Schedule,
    People,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleInput {
    pub title: String,
    pub amount: String,
    pub interval: String,
    pub first_month: String,
    pub first_run: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BillingRoster {
    pub version: u64,
    pub members: Vec<Member>,
}

/// 共通下書き枠の現在状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftSlot {
    pub version: u64,
    pub billing: Option<BillingDraft>,
    /// 定期支払い以外（通常立替など）の下書きの最終編集時刻。
    pub other_edited_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkipConfirmation {
    pub id: SessionId,
    pub channel: ChannelId,
    pub rule: BillingRuleNo,
    pub month: BillingMonth,
    pub expires: Timestamp,
    pub source: SkipSource,
}

/// 下書きの保存要求。版・競合の判定を終えた状態で保存層へ渡す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveBillingDraftRequest {
    session: SessionId,
    expected_slot_version: u64,
    expected_roster_version: u64,
    guard: DraftGuard,
    input: BillingInput,
    edited_at: Timestamp,
}

impl SaveBillingDraftRequest {
    pub fn session(&self) -> &SessionId {
        &self.session
    }
    pub fn expected_slot_version(&self) -> u64 {
        self.expected_slot_version
    }
    pub fn expected_roster_version(&self) -> u64 {
        self.expected_roster_version
    }
    pub fn guard(&self) -> &DraftGuard {
        &self.guard
    }
    pub fn input(&self) -> &BillingInput {
        &self.input
    }
    pub fn edited_at(&self) -> Timestamp {
        self.edited_at
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveDraftOutcome {
    Saved,
    Conflict,
}

/// 下書きの破棄要求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscardBillingRequest {
    guard: DraftGuard,
    request: SessionId,
    now: Timestamp,
}

impl DiscardBillingRequest {
    pub fn guard(&self) -> &DraftGuard {
        &self.guard
    }
    pub fn request(&self) -> &SessionId {
        &self.request
    }
    pub fn now(&self) -> Timestamp {
        self.now
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscardOutcome {
    Discarded,
    Conflict,
}

/// 定期設定の作成要求。入力検証・下書き一致・名簿版の照合を経て作る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateBillingRequest {
    request: SessionId,
    terms: BillingTerms,
    guard: DraftGuard,
    expected_roster_version: u64,
    members: Vec<Member>,
    now: Timestamp,
}

impl CreateBillingRequest {
    pub fn request(&self) -> &SessionId {
        &self.request
    }
    pub fn terms(&self) -> &BillingTerms {
        &self.terms
    }
    pub fn guard(&self) -> &DraftGuard {
        &self.guard
    }
    pub fn expected_roster_version(&self) -> u64 {
        self.expected_roster_version
    }
    pub fn members(&self) -> &[Member] {
        &self.members
    }
    pub fn now(&self) -> Timestamp {
        self.now
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateRuleOutcome {
    Created(BillingRuleNo),
    Retry,
}

/// 定期設定の終了要求。終了境界の検証を経て作る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndBillingRequest {
    request: SessionId,
    rule: BillingRuleNo,
    last_month: BillingMonth,
    now: Timestamp,
}

impl EndBillingRequest {
    pub fn request(&self) -> &SessionId {
        &self.request
    }
    pub fn rule(&self) -> BillingRuleNo {
        self.rule
    }
    pub fn last_month(&self) -> BillingMonth {
        self.last_month
    }
    pub fn now(&self) -> Timestamp {
        self.now
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndRuleOutcome {
    Ended,
    Conflict,
}

/// 請求なし確認の保存要求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrepareSkipRequest {
    id: SessionId,
    channel: ChannelId,
    occurrence: BillingOccurrence,
    expires: Timestamp,
    source: SkipSource,
}

impl PrepareSkipRequest {
    pub fn id(&self) -> &SessionId {
        &self.id
    }
    pub fn channel(&self) -> ChannelId {
        self.channel
    }
    pub fn occurrence(&self) -> BillingOccurrence {
        self.occurrence
    }
    pub fn expires(&self) -> Timestamp {
        self.expires
    }
    pub fn source(&self) -> SkipSource {
        self.source
    }
}

/// 請求なしの確定要求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmSkipRequest {
    confirmation: SessionId,
    channel: ChannelId,
    occurrence: BillingOccurrence,
    title: String,
    now: Timestamp,
}

impl ConfirmSkipRequest {
    pub fn confirmation(&self) -> &SessionId {
        &self.confirmation
    }
    pub fn channel(&self) -> ChannelId {
        self.channel
    }
    pub fn occurrence(&self) -> BillingOccurrence {
        self.occurrence
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn now(&self) -> Timestamp {
        self.now
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmSkipOutcome {
    Skipped,
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OccurrenceBlock {
    AlreadyRegistered {
        record: RecordKey,
    },
    Cancelled {
        occurrence: BillingOccurrence,
    },
    NoCharge {
        rule: BillingRuleNo,
    },
    Ended {
        occurrence: BillingOccurrence,
        last: BillingMonth,
    },
}

#[expect(
    clippy::large_enum_variant,
    reason = "1 回の依頼で一つ作ってすぐ使い終わる画面遷移の値"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AmountOpening {
    Modal(FormSession),
    Blocked(OccurrenceBlock),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AmountSubmission {
    Ready(RecordForm),
    Blocked(OccurrenceBlock),
}

#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "1 回の依頼で一つ作ってすぐ使い終わる画面遷移の値"
    )
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BillingScreen {
    List {
        rules: Vec<(BillingRule, Option<ScheduledOccurrence>)>,
        page: usize,
    },
    ChooseKind,
    DraftChoice {
        session: BillingSession,
    },
    OtherDraftExists,
    Ready(BillingSession),
    Confirmation {
        session: BillingSession,
        now: Timestamp,
        page: usize,
    },
    Created {
        rule: BillingRuleNo,
    },
    Detail {
        rule: BillingRule,
        next: Option<ScheduledOccurrence>,
        recent: Vec<(BillingMonth, Receipt, OccurrenceState)>,
        waiting: Vec<(BillingMonth, OccurrenceState)>,
        delivery: Delivery,
        page: usize,
    },
    EndConfirmation {
        session: BillingSession,
        after: Vec<BillingMonth>,
        page: usize,
    },
    Ended,
    Discarded,
    Occurrences {
        rule: BillingRuleNo,
        title: String,
        rows: Vec<(BillingOccurrence, OccurrenceState)>,
        total: usize,
        page: usize,
    },
    OccurrenceDetail {
        rule: BillingRule,
        occurrence: BillingOccurrence,
        state: OccurrenceState,
        record: Option<RecordKey>,
        page: usize,
    },
    AmountReady {
        session: FormSession,
        rule_title: String,
        occurrence: BillingOccurrence,
    },
    SkipConfirmation {
        rule: BillingRule,
        occurrence: BillingOccurrence,
        confirmation: SessionId,
        source: SkipSource,
    },
    SkipResult {
        rule: BillingRuleNo,
    },
    QuitSkip,
    Blocked(OccurrenceBlock),
}

/// 定期支払い操作の保存先。すべて、この要求のサーバーと操作者のもの。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait BillingFlowStore {
    async fn roster(&self) -> AppResult<BillingRoster>;
    async fn rules(&self) -> AppResult<Vec<BillingRule>>;
    async fn rule_post_status(&self, rule: BillingRuleNo) -> AppResult<Delivery>;
    async fn occurrence_months(&self, rule: BillingRuleNo) -> AppResult<Vec<BillingMonth>>;
    async fn occurrence_records(
        &self,
        rule: BillingRuleNo,
    ) -> AppResult<Vec<(BillingMonth, RecordKey)>>;
    async fn events(&self) -> AppResult<Vec<LedgerEvent>>;
    async fn skips(&self) -> AppResult<Vec<BillingSkip>>;
    async fn is_skipped(&self, rule: BillingRuleNo, month: BillingMonth) -> AppResult<bool>;
    async fn session(&self, id: &SessionId) -> AppResult<BillingSession>;
    async fn put_session(&self, session: &BillingSession) -> AppResult<()>;
    async fn record_session(&self, id: &SessionId) -> AppResult<FormSession>;
    async fn put_record_session(&self, session: &FormSession) -> AppResult<()>;
    async fn draft_slot(&self) -> AppResult<DraftSlot>;
    async fn submitted_draft(&self, session: &SessionId) -> AppResult<Option<BillingDraft>>;
    async fn save_draft(&self, request: &SaveBillingDraftRequest) -> AppResult<SaveDraftOutcome>;
    async fn discarded_guard(&self, request: &SessionId) -> AppResult<Option<DraftGuard>>;
    async fn discard_draft(&self, request: &DiscardBillingRequest) -> AppResult<DiscardOutcome>;
    async fn created_rule(&self, request: &SessionId) -> AppResult<Option<BillingRuleNo>>;
    async fn create_rule(&self, request: &CreateBillingRequest) -> AppResult<CreateRuleOutcome>;
    async fn ended_rule(&self, request: &SessionId) -> AppResult<Option<BillingRuleNo>>;
    async fn end_rule(&self, request: &EndBillingRequest) -> AppResult<EndRuleOutcome>;
    async fn put_skip_confirmation(&self, request: &PrepareSkipRequest) -> AppResult<()>;
    async fn skip_confirmation(
        &self,
        id: &SessionId,
        channel: ChannelId,
    ) -> AppResult<Option<SkipConfirmation>>;
    async fn skip_confirmation_for(
        &self,
        occurrence: BillingOccurrence,
    ) -> AppResult<Option<SessionId>>;
    async fn confirm_skip(&self, request: &ConfirmSkipRequest) -> AppResult<ConfirmSkipOutcome>;
}

pub trait BillingRuntime {
    fn now(&self) -> AppResult<Timestamp>;
    fn fresh_session(&self, kind: BillingSessionKind) -> Result<SessionId, IdUnavailable>;
}

pub trait BillingFrontend {
    type Error: From<AppError>;

    /// 準備した画面やフォームが表示先の制限に収まるか確かめる。
    fn check_session(&self, session: &BillingSession, now: Timestamp) -> Result<(), Self::Error>;
    /// 変動型の金額入力フォームが収まるか確かめる。
    fn check_amount_form(&self, session: &FormSession) -> Result<(), Self::Error>;
    /// 作成の直後の処理がエラーで止まり、過ぎた回の残りを定時処理に任せたことを運用の記録に残す。
    fn catch_up_postponed(&self, error: Self::Error);
}

#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait BillingPublisher {
    type Error;

    /// 公開先へ投稿できるか確かめる（作成確定の前）。
    async fn check_posting(&self) -> Result<(), Self::Error>;
    /// 未配送の設定作成投稿を送る。
    async fn deliver_rules(&self) -> Result<(), Self::Error>;
    /// 未配送の設定終了投稿を送る。
    async fn deliver_endings(&self) -> Result<(), Self::Error>;
    /// 未整理の変動型登録依頼を送信・更新する。
    async fn deliver_requests(&self) -> Result<(), Self::Error>;
    /// まだ送れていない記録の投稿を、定時処理と同じ条件と件数で送る。
    async fn deliver_unsent(&self) -> Result<(), Self::Error>;
}

fn unavailable() -> AppError {
    AppError::Draft(DraftError::Unavailable)
}

pub struct Billings<'a, S, R, F, D> {
    pub store: &'a S,
    pub runtime: &'a R,
    pub frontend: &'a F,
    pub delivery: &'a D,
    pub scope: BillingScope,
}

impl<S, R, F, D> Billings<'_, S, R, F, D>
where
    S: BillingFlowStore,
    R: BillingRuntime,
    F: BillingFrontend,
    D: BillingPublisher,
    F::Error: From<D::Error>,
{
    /// 他の会計入力を始めるときに、有効な定期支払いの下書きがあれば選択画面を返す。
    pub async fn intercept_draft(&self) -> Result<Option<BillingScreen>, F::Error> {
        let now = self.runtime.now()?;
        if self
            .store
            .draft_slot()
            .await?
            .billing
            .is_some_and(|d| d.usable(now))
        {
            return self.draft_choice(now).await;
        }
        Ok(None)
    }

    pub async fn list(&self, page: usize) -> Result<BillingScreen, F::Error> {
        let mut rows = vec![];
        for rule in self.store.rules().await? {
            let months = self.store.occurrence_months(rule.no).await?;
            let next = rule.next(&months).map_err(|_| unavailable())?;
            rows.push((rule, next));
        }
        Ok(BillingScreen::List { rules: rows, page })
    }

    pub async fn new_rule(&self) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        Ok(self
            .draft_choice(now)
            .await?
            .unwrap_or(BillingScreen::ChooseKind))
    }

    pub async fn start_kind(&self, kind: BillingKind) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        if let Some(choice) = self.draft_choice(now).await? {
            return Ok(choice);
        }
        let roster = self.store.roster().await?;
        let RecordForm::Expense(expense) =
            RecordForm::new_expense(&roster.members, self.scope.actor)
        else {
            return Err(unavailable().into());
        };
        let session = self
            .prepare(
                None,
                BillingInput {
                    kind,
                    expense,
                    interval: "1".into(),
                    ..BillingInput::default()
                },
                BillingStage::Schedule,
                now,
            )
            .await?;
        Ok(BillingScreen::Ready(session))
    }

    pub async fn detail(&self, no: BillingRuleNo, page: usize) -> Result<BillingScreen, F::Error> {
        let rule = self.find_rule(no).await?;
        let occurrences = self.store.occurrence_records(no).await?;
        let events = self.store.events().await?;
        let skips = self.store.skips().await?;
        let mut recent = vec![];
        for (month, key) in &occurrences {
            let receipt = events
                .iter()
                .rev()
                .filter_map(LedgerEvent::receipt)
                .find(|r| r.record() == key)
                .ok_or_else(unavailable)?;
            let skipped = skips
                .iter()
                .any(|s| s.occurrence.rule == no && s.occurrence.month == *month);
            let state = occurrence_state(&events, key, skipped).ok_or_else(unavailable)?;
            recent.push((*month, receipt.clone(), state));
        }
        let months = self.store.occurrence_months(no).await?;
        let mut waiting = vec![];
        for month in &months {
            if !occurrences.iter().any(|(m, _)| m == month) {
                let skipped = skips
                    .iter()
                    .any(|s| s.occurrence.rule == no && s.occurrence.month == *month);
                waiting.push((*month, OccurrenceState::from_records(false, skipped, None)));
            }
        }
        let next = rule.next(&months).map_err(|_| unavailable())?;
        let delivery = self.store.rule_post_status(no).await?;
        Ok(BillingScreen::Detail {
            rule,
            next,
            recent,
            waiting,
            delivery,
            page,
        })
    }

    pub async fn occurrences(
        &self,
        no: BillingRuleNo,
        page: usize,
    ) -> Result<BillingScreen, F::Error> {
        let months = self.store.occurrence_months(no).await?;
        let page = page.min(months.len().saturating_sub(1).checked_div(5).unwrap_or(0));
        let rule = self.find_rule(no).await?;
        let records = self.store.occurrence_records(no).await?;
        let events = self.store.events().await?;
        let skips = self.store.skips().await?;
        let mut rows = vec![];
        for month in months.iter().rev().skip(page.saturating_mul(5)).take(5) {
            let occurrence = rule.occurrence(*month).map_err(|_| unavailable())?;
            let state = compute_state(no, *month, &records, &events, &skips)?.0;
            rows.push((occurrence, state));
        }
        Ok(BillingScreen::Occurrences {
            rule: no,
            title: rule.terms.form().title,
            rows,
            total: months.len(),
            page,
        })
    }

    pub async fn occurrence_detail(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
        page: usize,
    ) -> Result<BillingScreen, F::Error> {
        let (rule, occurrence) = self.existing_variable_occurrence(no, month).await?;
        let (state, record) = self.occurrence_state(no, month).await?;
        Ok(BillingScreen::OccurrenceDetail {
            rule,
            occurrence,
            state,
            record,
            page,
        })
    }

    pub async fn start_end(&self, no: BillingRuleNo) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let rule = self.find_rule(no).await?;
        if rule.ending.is_some() {
            return Err(unavailable().into());
        }
        let mut input = BillingInput {
            kind: rule.terms.kind(),
            first_month: rule.terms.schedule().first_month.to_string(),
            ..BillingInput::default()
        };
        input.expense.title = rule.terms.form().title;
        let session = self
            .prepare(None, input, BillingStage::End(no), now)
            .await?;
        Ok(BillingScreen::Ready(session))
    }

    /// フォームを開くための準備セッションを読み、チャンネルと期限を確かめる。
    pub async fn open_session(&self, id: &SessionId) -> Result<BillingSession, F::Error> {
        let now = self.runtime.now()?;
        let session = self.channel_session(id).await?;
        if session.expires <= now {
            return Err(unavailable().into());
        }
        Ok(session)
    }

    pub async fn preview_page(
        &self,
        id: &SessionId,
        page: usize,
    ) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let session = self.channel_session(id).await?;
        Ok(BillingScreen::Confirmation { session, now, page })
    }

    pub async fn end_page(&self, id: &SessionId, page: usize) -> Result<BillingScreen, F::Error> {
        let session = self.channel_session(id).await?;
        self.end_confirmation_screen(session, page).await
    }

    pub async fn resume_draft(
        &self,
        id: &SessionId,
        target: DraftEditTarget,
    ) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let session = self.channel_session(id).await?;
        let draft = self
            .store
            .draft_slot()
            .await?
            .billing
            .filter(|d| d.usable(now) && Some(&d.guard) == session.guard.as_ref())
            .ok_or_else(unavailable)?;
        let stage = match target {
            DraftEditTarget::Schedule => BillingStage::Schedule,
            DraftEditTarget::People => BillingStage::People,
        };
        let next = self
            .prepare(Some(draft.guard), draft.input, stage, now)
            .await?;
        Ok(BillingScreen::Ready(next))
    }

    pub async fn discard(&self, id: &SessionId) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let session = self.channel_session(id).await?;
        if session.expires <= now {
            return Err(unavailable().into());
        }
        let guard = session.guard.ok_or_else(unavailable)?;
        if let Some(prior) = self.store.discarded_guard(&session.id).await? {
            return if prior == guard {
                Ok(BillingScreen::Discarded)
            } else {
                Err(unavailable().into())
            };
        }
        let active = self
            .store
            .draft_slot()
            .await?
            .billing
            .filter(|d| d.usable(now) && d.guard == guard);
        if active.is_none() {
            return if self.store.discarded_guard(&session.id).await? == Some(guard) {
                Ok(BillingScreen::Discarded)
            } else {
                Err(unavailable().into())
            };
        }
        let request = DiscardBillingRequest {
            guard: guard.clone(),
            request: session.id.clone(),
            now,
        };
        match self.store.discard_draft(&request).await {
            Ok(DiscardOutcome::Discarded) => Ok(BillingScreen::Discarded),
            Ok(DiscardOutcome::Conflict) => {
                if self.store.discarded_guard(&session.id).await? == Some(guard) {
                    Ok(BillingScreen::Discarded)
                } else {
                    Err(unavailable().into())
                }
            }
            Err(err) => {
                if err == AppError::Storage(StorageError::WriteUnknown)
                    && self.store.discarded_guard(&session.id).await.ok().flatten() == Some(guard)
                {
                    return Ok(BillingScreen::Discarded);
                }
                Err(err.into())
            }
        }
    }

    pub async fn submit_schedule(
        &self,
        id: &SessionId,
        values: ScheduleInput,
    ) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let session = self.open_session(id).await?;
        if session.stage != BillingStage::Schedule {
            return Err(unavailable().into());
        }
        let mut input = session.input.clone();
        input.expense.title = values.title;
        input.expense.amount = values.amount;
        input.interval = values.interval;
        input.first_month = values.first_month;
        input.first_run = values.first_run;
        input
            .schedule()
            .map_err(|_| AppError::Billing(BillingFlowError::InvalidSchedule))?;
        let draft = self.save_draft(&session, &input, now).await?;
        let next = self
            .prepare(Some(draft.guard), input, BillingStage::People, now)
            .await?;
        Ok(BillingScreen::Ready(next))
    }

    pub async fn submit_people(
        &self,
        id: &SessionId,
        form: ExpenseForm,
    ) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let session = self.open_session(id).await?;
        match session.stage {
            BillingStage::People | BillingStage::Ratio | BillingStage::Amounts => {}
            BillingStage::Schedule
            | BillingStage::Confirm
            | BillingStage::End(_)
            | BillingStage::EndConfirm(..) => return Err(unavailable().into()),
        }
        let mut input = session.input.clone();
        input.expense = form;
        match (input.kind, input.expense.split) {
            (BillingKind::Variable, Some(SplitMethod::Amounts)) => {
                return Err(AppError::from(VariableSplitError::Amounts).into());
            }
            (
                BillingKind::Variable,
                Some(SplitMethod::Share(ShareSplit::Equal | ShareSplit::Ratio)) | None,
            )
            | (
                BillingKind::Fixed,
                Some(
                    SplitMethod::Share(ShareSplit::Equal | ShareSplit::Ratio)
                    | SplitMethod::Amounts,
                )
                | None,
            ) => {}
        }
        let stage = match RecordForm::Expense(input.expense.clone()).numbers_stage() {
            Stage::Ratio if session.stage == BillingStage::People => BillingStage::Ratio,
            Stage::Amounts if session.stage == BillingStage::People => BillingStage::Amounts,
            Stage::Basic
            | Stage::Conditions
            | Stage::Details
            | Stage::Reason
            | Stage::CancelOther
            | Stage::Replace
            | Stage::Ratio
            | Stage::Amounts => {
                input.validate(&session.members)?;
                BillingStage::Confirm
            }
        };
        let draft = self.save_draft(&session, &input, now).await?;
        let next = self.prepare(Some(draft.guard), input, stage, now).await?;
        if stage == BillingStage::Confirm {
            Ok(BillingScreen::Confirmation {
                session: next,
                now,
                page: 0,
            })
        } else {
            Ok(BillingScreen::Ready(next))
        }
    }

    pub async fn submit_end_month(
        &self,
        id: &SessionId,
        last_month: &str,
    ) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let session = self.open_session(id).await?;
        let BillingStage::End(no) = session.stage else {
            return Err(unavailable().into());
        };
        let last = BillingMonth::parse(last_month)
            .map_err(|_| AppError::Billing(BillingFlowError::InvalidSchedule))?;
        let rule = self.find_rule(no).await?;
        rule.end(last).map_err(|e| {
            AppError::Billing(match e {
                BillingError::Ended => BillingFlowError::AlreadyEnded,
                BillingError::Unavailable
                | BillingError::Month
                | BillingError::Interval
                | BillingError::Date
                | BillingError::Range => BillingFlowError::InvalidEnding,
            })
        })?;
        let next = self
            .prepare(None, session.input, BillingStage::EndConfirm(no, last), now)
            .await?;
        self.end_confirmation_screen(next, 0).await
    }

    pub async fn create(&self, id: &SessionId) -> Result<BillingScreen, F::Error>
    where
        S: BillingStore,
    {
        let now = self.runtime.now()?;
        let session = self.channel_session(id).await?;
        if session.stage != BillingStage::Confirm {
            return Err(unavailable().into());
        }
        if self.store.created_rule(&session.id).await?.is_none() {
            self.delivery.check_posting().await?;
            let schedule = session.input.schedule().map_err(|_| unavailable())?;
            let prepared = session
                .expires
                .checked_sub(CONFIRMATION_LIFETIME)
                .ok_or_else(unavailable)?;
            if !schedule
                .first_run
                .is_previous_month(prepared)
                .map_err(|_| unavailable())?
                && schedule
                    .first_run
                    .is_previous_month(now)
                    .map_err(|_| unavailable())?
            {
                let next = self
                    .prepare(session.guard, session.input, BillingStage::Confirm, now)
                    .await?;
                return Ok(BillingScreen::Confirmation {
                    session: next,
                    now,
                    page: 0,
                });
            }
        }
        let no = self.commit_create(&session, now).await?;
        self.delivery.deliver_rules().await?;
        if let Err(error) = self.catch_up(no, now).await {
            self.frontend.catch_up_postponed(error);
        }
        Ok(BillingScreen::Created { rule: no })
    }

    /// 作成した設定に予定日時を過ぎた回があれば、定時処理を待たずに処理する。
    async fn catch_up(&self, no: BillingRuleNo, now: Timestamp) -> Result<(), F::Error>
    where
        S: BillingStore,
    {
        let rule = self.find_rule(no).await?;
        let recorded = run_rule_due(self.store, &rule, now).await;
        // 途中の回で止まっても、保存できた回は投稿する。
        let delivered = match rule.terms.kind() {
            BillingKind::Fixed => self.delivery.deliver_unsent().await,
            BillingKind::Variable => self.delivery.deliver_requests().await,
        };
        recorded?;
        Ok(delivered?)
    }

    pub async fn confirm_end(&self, id: &SessionId) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let session = self.channel_session(id).await?;
        let BillingStage::EndConfirm(no, month) = session.stage else {
            return Err(unavailable().into());
        };
        if self.store.ended_rule(&session.id).await? == Some(no) {
            self.delivery.deliver_endings().await?;
            return Ok(BillingScreen::Ended);
        }
        if session.expires <= now {
            return Err(unavailable().into());
        }
        let rule = self
            .store
            .rules()
            .await?
            .into_iter()
            .find(|r| r.no == no)
            .ok_or_else(invalid_data)?;
        if rule.end(month).is_err() {
            return if self.store.ended_rule(&session.id).await? == Some(no) {
                self.delivery.deliver_endings().await?;
                Ok(BillingScreen::Ended)
            } else {
                Err(unavailable().into())
            };
        }
        let request = EndBillingRequest {
            request: session.id.clone(),
            rule: no,
            last_month: month,
            now,
        };
        match self.store.end_rule(&request).await {
            Ok(EndRuleOutcome::Ended) => {
                self.delivery.deliver_endings().await?;
                Ok(BillingScreen::Ended)
            }
            Ok(EndRuleOutcome::Conflict) => {
                if self.store.ended_rule(&session.id).await? == Some(no) {
                    self.delivery.deliver_endings().await?;
                    Ok(BillingScreen::Ended)
                } else {
                    Err(unavailable().into())
                }
            }
            Err(err) => {
                if err == AppError::Storage(StorageError::WriteUnknown)
                    && self.store.ended_rule(&session.id).await.ok().flatten() == Some(no)
                {
                    self.delivery.deliver_endings().await?;
                    return Ok(BillingScreen::Ended);
                }
                Err(err.into())
            }
        }
    }

    pub async fn start_registration(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
    ) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let (rule, occurrence) = self.existing_variable_occurrence(no, month).await?;
        if let Some(block) = self.registration_blocked(&rule, occurrence).await? {
            return Ok(BillingScreen::Blocked(block));
        }
        if let Some(choice) = self.draft_choice(now).await? {
            return Ok(choice);
        }
        let (state, _) = self.occurrence_state(no, month).await?;
        let input = rule.registration(month, state).map_err(|_| unavailable())?;
        let session = FormSession {
            id: self
                .runtime
                .fresh_session(BillingSessionKind::Amount)
                .map_err(|_| unavailable())?,
            guild: self.scope.guild,
            actor: self.scope.actor,
            channel: self.scope.channel,
            expires: now
                .checked_add(CONFIRMATION_LIFETIME)
                .ok_or_else(unavailable)?,
            guard: None,
            members: self.store.roster().await?.members,
            input,
            definition: Definition::V2,
            stage: Stage::Basic,
            allowed_splits: vec![
                SplitMethod::Share(ShareSplit::Equal),
                SplitMethod::Share(ShareSplit::Ratio),
                SplitMethod::Amounts,
            ],
            change: None,
        };
        self.frontend.check_amount_form(&session)?;
        self.store.put_record_session(&session).await?;
        Ok(BillingScreen::AmountReady {
            session,
            rule_title: rule.terms.form().title,
            occurrence,
        })
    }

    pub async fn open_amount(&self, id: &SessionId) -> Result<AmountOpening, F::Error> {
        let now = self.runtime.now()?;
        let form = self.store.record_session(id).await?;
        if form.channel != self.scope.channel || form.expires <= now {
            return Err(unavailable().into());
        }
        let occurrence = form.input.recurring().ok_or_else(unavailable)?;
        let rule = self.find_rule(occurrence.rule).await?;
        if let Some(block) = self.registration_blocked(&rule, occurrence).await? {
            return Ok(AmountOpening::Blocked(block));
        }
        Ok(AmountOpening::Modal(form))
    }

    pub async fn prepare_amount_submit(
        &self,
        id: &SessionId,
        amount: String,
    ) -> Result<AmountSubmission, F::Error> {
        let form = self.store.record_session(id).await?;
        let occurrence = form.input.recurring().ok_or_else(unavailable)?;
        let rule = self.find_rule(occurrence.rule).await?;
        if let Some(block) = self.registration_blocked(&rule, occurrence).await? {
            return Ok(AmountSubmission::Blocked(block));
        }
        let mut expense = match &form.input {
            RecordForm::Recurring(_, f) => f.clone(),
            RecordForm::Expense(_) | RecordForm::Adjustment(_) => return Err(unavailable().into()),
        };
        expense.amount = amount;
        Ok(AmountSubmission::Ready(form.input.with_expense(expense)))
    }

    pub async fn start_skip(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
        source: SkipSource,
    ) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let (rule, occurrence) = self.existing_variable_occurrence(no, month).await?;
        let (state, record) = self.occurrence_state(no, month).await?;
        if !state.allows_skip() {
            if let Some(block) = resolved_block(occurrence, state, record)? {
                return Ok(BillingScreen::Blocked(block));
            }
            return Err(unavailable().into());
        }
        let confirmation = self
            .runtime
            .fresh_session(BillingSessionKind::Skip)
            .map_err(|_| unavailable())?;
        let expires = now
            .checked_add(CONFIRMATION_LIFETIME)
            .ok_or_else(invalid_data)?;
        self.store
            .put_skip_confirmation(&PrepareSkipRequest {
                id: confirmation.clone(),
                channel: self.scope.channel,
                occurrence,
                expires,
                source,
            })
            .await?;
        Ok(BillingScreen::SkipConfirmation {
            rule,
            occurrence,
            confirmation,
            source,
        })
    }

    pub async fn confirm_skip(&self, id: &SessionId) -> Result<BillingScreen, F::Error> {
        let now = self.runtime.now()?;
        let confirmation = self
            .store
            .skip_confirmation(id, self.scope.channel)
            .await?
            .ok_or_else(unavailable)?;
        let (rule, occurrence) = self
            .existing_variable_occurrence(confirmation.rule, confirmation.month)
            .await?;
        if self.store.skip_confirmation_for(occurrence).await?.as_ref() == Some(id) {
            self.delivery.deliver_requests().await?;
            return Ok(BillingScreen::SkipResult {
                rule: occurrence.rule,
            });
        }
        let (state, record) = self
            .occurrence_state(occurrence.rule, occurrence.month)
            .await?;
        if now >= confirmation.expires || !state.allows_skip() {
            if let Some(block) = resolved_block(occurrence, state, record)? {
                return Ok(BillingScreen::Blocked(block));
            }
            return Err(unavailable().into());
        }
        let request = ConfirmSkipRequest {
            confirmation: id.clone(),
            channel: self.scope.channel,
            occurrence,
            title: rule.terms.form().title,
            now,
        };
        match self.store.confirm_skip(&request).await {
            Ok(ConfirmSkipOutcome::Skipped) => {
                self.delivery.deliver_requests().await?;
                Ok(BillingScreen::SkipResult {
                    rule: occurrence.rule,
                })
            }
            Ok(ConfirmSkipOutcome::Conflict) => {
                if self.store.skip_confirmation_for(occurrence).await?.as_ref() == Some(id) {
                    self.delivery.deliver_requests().await?;
                    return Ok(BillingScreen::SkipResult {
                        rule: occurrence.rule,
                    });
                }
                let (state, record) = self
                    .occurrence_state(occurrence.rule, occurrence.month)
                    .await?;
                if let Some(block) = resolved_block(occurrence, state, record)? {
                    return Ok(BillingScreen::Blocked(block));
                }
                Err(unavailable().into())
            }
            Err(err) => {
                if err == AppError::Storage(StorageError::WriteUnknown)
                    && self
                        .store
                        .skip_confirmation_for(occurrence)
                        .await
                        .ok()
                        .flatten()
                        .as_ref()
                        == Some(id)
                {
                    self.delivery.deliver_requests().await?;
                    return Ok(BillingScreen::SkipResult {
                        rule: occurrence.rule,
                    });
                }
                Err(err.into())
            }
        }
    }

    async fn channel_session(&self, id: &SessionId) -> Result<BillingSession, F::Error> {
        let session = self.store.session(id).await?;
        if session.channel != self.scope.channel {
            return Err(unavailable().into());
        }
        Ok(session)
    }

    async fn find_rule(&self, no: BillingRuleNo) -> Result<BillingRule, F::Error> {
        self.store
            .rules()
            .await?
            .into_iter()
            .find(|r| r.no == no)
            .ok_or_else(|| unavailable().into())
    }

    async fn existing_variable_occurrence(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
    ) -> Result<(BillingRule, BillingOccurrence), F::Error> {
        let rule = self.find_rule(no).await?;
        if rule.terms.kind() != BillingKind::Variable
            || !self.store.occurrence_months(no).await?.contains(&month)
        {
            return Err(unavailable().into());
        }
        let occurrence = rule.occurrence(month).map_err(|_| unavailable())?;
        Ok((rule, occurrence))
    }

    async fn occurrence_state(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
    ) -> AppResult<(OccurrenceState, Option<RecordKey>)> {
        let key = self
            .store
            .occurrence_records(no)
            .await?
            .into_iter()
            .find(|(m, _)| *m == month)
            .map(|(_, k)| k);
        let skipped = self.store.is_skipped(no, month).await?;
        let state = match &key {
            Some(key) => occurrence_state(&self.store.events().await?, key, skipped)
                .ok_or_else(invalid_data)?,
            None => OccurrenceState::from_records(false, skipped, None),
        };
        Ok((state, key))
    }

    async fn registration_blocked(
        &self,
        rule: &BillingRule,
        occurrence: BillingOccurrence,
    ) -> Result<Option<OccurrenceBlock>, F::Error> {
        let (state, record) = self
            .occurrence_state(occurrence.rule, occurrence.month)
            .await?;
        if let Some(block) = resolved_block(occurrence, state, record)? {
            return Ok(Some(block));
        }
        match rule.registration(occurrence.month, state) {
            Ok(_) => Ok(None),
            Err(BillingError::Ended) => {
                let last = rule.ending.ok_or_else(unavailable)?;
                Ok(Some(OccurrenceBlock::Ended { occurrence, last }))
            }
            Err(
                BillingError::Month
                | BillingError::Interval
                | BillingError::Date
                | BillingError::Range
                | BillingError::Unavailable,
            ) => Err(unavailable().into()),
        }
    }

    async fn prepare(
        &self,
        guard: Option<DraftGuard>,
        input: BillingInput,
        stage: BillingStage,
        now: Timestamp,
    ) -> Result<BillingSession, F::Error> {
        let roster = self.store.roster().await?;
        let session = BillingSession {
            id: self
                .runtime
                .fresh_session(BillingSessionKind::Session)
                .map_err(|_| unavailable())?,
            guild: self.scope.guild,
            actor: self.scope.actor,
            channel: self.scope.channel,
            expires: now
                .checked_add(CONFIRMATION_LIFETIME)
                .ok_or_else(unavailable)?,
            guard,
            input,
            members: roster.members,
            stage,
            roster_version: roster.version,
        };
        self.frontend.check_session(&session, now)?;
        self.store.put_session(&session).await?;
        Ok(session)
    }

    async fn draft_choice(&self, now: Timestamp) -> Result<Option<BillingScreen>, F::Error> {
        let slot = self.store.draft_slot().await?;
        if let Some(draft) = slot.billing.filter(|d| d.usable(now)) {
            let session = self
                .prepare(Some(draft.guard), draft.input, BillingStage::People, now)
                .await?;
            return Ok(Some(BillingScreen::DraftChoice { session }));
        }
        if slot
            .other_edited_at
            .and_then(|t| t.checked_add(DRAFT_LIFETIME))
            .is_some_and(|until| now < until)
        {
            return Ok(Some(BillingScreen::OtherDraftExists));
        }
        Ok(None)
    }

    async fn save_draft(
        &self,
        session: &BillingSession,
        input: &BillingInput,
        now: Timestamp,
    ) -> Result<BillingDraft, F::Error> {
        if let Some(prior) = self.store.submitted_draft(&session.id).await? {
            return if prior.input == *input {
                Ok(prior)
            } else {
                Err(unavailable().into())
            };
        }
        if session.expires <= now {
            return Err(unavailable().into());
        }
        let slot = self.store.draft_slot().await?;
        let current = slot.billing.filter(|d| d.usable(now));
        let guard = match (&session.guard, current) {
            (Some(expected), Some(current)) if expected == &current.guard => DraftGuard::new(
                expected.draft().clone(),
                expected.revision().next().ok_or_else(invalid_data)?,
            ),
            (None, None) => {
                if slot
                    .other_edited_at
                    .and_then(|t| t.checked_add(DRAFT_LIFETIME))
                    .is_some_and(|until| now < until)
                {
                    return Err(AppError::Draft(DraftError::AlreadyExists).into());
                }
                DraftGuard::first(RequestKey::from(&session.id))
            }
            (Some(_), Some(_) | None) | (None, Some(_)) => return Err(unavailable().into()),
        };
        let request = SaveBillingDraftRequest {
            session: session.id.clone(),
            expected_slot_version: slot.version,
            expected_roster_version: session.roster_version,
            guard: guard.clone(),
            input: input.clone(),
            edited_at: now,
        };
        match self.store.save_draft(&request).await {
            Ok(SaveDraftOutcome::Saved) => Ok(BillingDraft {
                guard,
                edited_at: now,
                input: input.clone(),
            }),
            Ok(SaveDraftOutcome::Conflict) => {
                if let Some(prior) = self.store.submitted_draft(&session.id).await? {
                    if prior.input == *input {
                        return Ok(prior);
                    }
                }
                Err(unavailable().into())
            }
            Err(err) => {
                if err == AppError::Storage(StorageError::WriteUnknown) {
                    if let Ok(Some(prior)) = self.store.submitted_draft(&session.id).await {
                        return if prior.input == *input {
                            Ok(prior)
                        } else {
                            Err(unavailable().into())
                        };
                    }
                }
                Err(err.into())
            }
        }
    }

    async fn commit_create(
        &self,
        session: &BillingSession,
        now: Timestamp,
    ) -> Result<BillingRuleNo, F::Error> {
        for _ in 0..8 {
            if let Some(no) = self.store.created_rule(&session.id).await? {
                return Ok(no);
            }
            if session.expires <= now {
                return Err(unavailable().into());
            }
            if self.store.roster().await?.version != session.roster_version {
                return Err(AppError::Form(FormError::CandidatesChanged).into());
            }
            let draft = self
                .store
                .draft_slot()
                .await?
                .billing
                .filter(|d| {
                    d.usable(now)
                        && session.guard.as_ref() == Some(&d.guard)
                        && d.input == session.input
                })
                .ok_or_else(unavailable)?;
            let terms = session.input.validate(&session.members)?;
            let request = CreateBillingRequest {
                request: session.id.clone(),
                terms,
                guard: draft.guard,
                expected_roster_version: session.roster_version,
                members: session.members.clone(),
                now,
            };
            match self.store.create_rule(&request).await {
                Ok(CreateRuleOutcome::Created(no)) => return Ok(no),
                Ok(CreateRuleOutcome::Retry) => continue,
                Err(err) => {
                    if err == AppError::Storage(StorageError::WriteUnknown) {
                        if let Ok(Some(no)) = self.store.created_rule(&session.id).await {
                            return Ok(no);
                        }
                    }
                    return Err(err.into());
                }
            }
        }
        Err(AppError::Storage(StorageError::Conflict).into())
    }

    async fn end_confirmation_screen(
        &self,
        session: BillingSession,
        page: usize,
    ) -> Result<BillingScreen, F::Error> {
        let BillingStage::EndConfirm(no, last) = session.stage else {
            return Err(unavailable().into());
        };
        let after = self
            .store
            .occurrence_records(no)
            .await?
            .into_iter()
            .filter(|(m, _)| *m > last)
            .map(|(m, _)| m)
            .collect();
        Ok(BillingScreen::EndConfirmation {
            session,
            after,
            page,
        })
    }
}

fn compute_state(
    no: BillingRuleNo,
    month: BillingMonth,
    records: &[(BillingMonth, RecordKey)],
    events: &[LedgerEvent],
    skips: &[BillingSkip],
) -> AppResult<(OccurrenceState, Option<RecordKey>)> {
    let key = records
        .iter()
        .find(|(m, _)| *m == month)
        .map(|(_, k)| k.clone());
    let skipped = skips
        .iter()
        .any(|s| s.occurrence.rule == no && s.occurrence.month == month);
    let state = match &key {
        Some(key) => occurrence_state(events, key, skipped).ok_or_else(invalid_data)?,
        None => OccurrenceState::from_records(false, skipped, None),
    };
    Ok((state, key))
}

fn resolved_block(
    occurrence: BillingOccurrence,
    state: OccurrenceState,
    record: Option<RecordKey>,
) -> AppResult<Option<OccurrenceBlock>> {
    match (state, record) {
        (OccurrenceState::Pending, _) => Ok(None),
        (OccurrenceState::Registered, Some(record)) => {
            Ok(Some(OccurrenceBlock::AlreadyRegistered { record }))
        }
        (OccurrenceState::Registered, None) => Err(unavailable()),
        (OccurrenceState::Cancelled, _) => Ok(Some(OccurrenceBlock::Cancelled { occurrence })),
        (OccurrenceState::NoCharge, _) => Ok(Some(OccurrenceBlock::NoCharge {
            rule: occurrence.rule,
        })),
    }
}

#[cfg(test)]
mod tests;
