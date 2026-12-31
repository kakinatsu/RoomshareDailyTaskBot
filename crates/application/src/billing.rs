pub mod delivery;
pub mod flow;

use crate::draft::{ConfirmationId, DraftGuard};
use crate::error::invalid_data;
use crate::ids::{ChannelId, GuildId, SessionId};
use crate::ledger::{Journal, LedgerEvent};
use crate::record::{self, AppResult, Delivery, Member, Preview, Receipt, ReceiptKind, RecordForm};
use roomshare_domain::billing::*;
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;
use roomshare_domain::Actor;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BillingKind {
    #[default]
    Fixed,
    Variable,
}

impl BillingKind {
    pub fn allowed_splits(self) -> Vec<SplitMethod> {
        let shares = ShareSplit::ALL.into_iter().map(SplitMethod::Share);
        match self {
            Self::Fixed => shares.chain([SplitMethod::Amounts]).collect(),
            Self::Variable => shares.collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BillingInput {
    pub kind: BillingKind,
    pub expense: ExpenseForm,
    pub interval: String,
    pub first_month: String,
    pub first_run: String,
}
impl BillingInput {
    pub fn schedule(&self) -> Result<BillingSchedule, BillingError> {
        Ok(BillingSchedule {
            interval: IntervalMonths::new(
                self.interval.parse().map_err(|_| BillingError::Interval)?,
            )?,
            first_month: BillingMonth::parse(&self.first_month)?,
            first_run: FirstRunDate::parse(&self.first_run)?,
        })
    }
    /// `now` に作成したら、すでに予定日時を過ぎている回。
    pub fn overdue(&self, now: Timestamp) -> Result<Vec<ScheduledOccurrence>, BillingError> {
        self.schedule()?.due(now, None, &[])
    }
    pub fn validate(&self, members: &[Member]) -> AppResult<BillingTerms> {
        let schedule = self.schedule().map_err(|_| invalid_data())?;
        match self.kind {
            BillingKind::Fixed => {
                let preview =
                    record::calculate(&RecordForm::Expense(self.expense.clone()), members)?;
                Ok(BillingTerms::Fixed(FixedTerms::new(schedule, preview)?))
            }
            BillingKind::Variable => Ok(BillingTerms::Variable(VariableTerms::new(
                schedule,
                self.expense.clone(),
                members,
            )?)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedTerms {
    schedule: BillingSchedule,
    expense: roomshare_domain::expense::Expense,
    payer: roomshare_domain::member::DisplayName,
    people: Vec<crate::record::Person>,
}
impl FixedTerms {
    pub fn new(schedule: BillingSchedule, preview: Preview) -> AppResult<Self> {
        match preview {
            Preview::Expense {
                expense,
                payer,
                people,
            } => Ok(Self {
                schedule,
                expense,
                payer,
                people,
            }),
            Preview::Adjustment { .. } => Err(invalid_data()),
        }
    }
    pub fn schedule(&self) -> BillingSchedule {
        self.schedule
    }
    /// `count` 回分の立替の合計額。
    pub fn total(&self, count: usize) -> num_bigint::BigInt {
        self.expense.terms().amount().as_integer() * num_bigint::BigInt::from(count)
    }
    pub fn preview(&self) -> Preview {
        Preview::Expense {
            expense: self.expense.clone(),
            payer: self.payer.clone(),
            people: self.people.clone(),
        }
    }
    pub fn plans(&self, count: usize) -> Result<Vec<ScheduledOccurrence>, BillingError> {
        let mut month = self.schedule.first_month;
        let mut result = vec![];
        for _ in 0..count {
            result.push(self.schedule.occurrence(month)?);
            month = self.schedule.next(month)?;
        }
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableTerms {
    schedule: BillingSchedule,
    title: String,
    description: String,
    payer: String,
    participants: Vec<String>,
    split: ShareSplit,
    ratios: BTreeMap<String, String>,
    people: Vec<crate::record::Person>,
}
impl VariableTerms {
    pub fn new(
        schedule: BillingSchedule,
        form: ExpenseForm,
        members: &[Member],
    ) -> AppResult<Self> {
        let split =
            form.validate_recurring(&members.iter().map(|m| m.id().clone()).collect::<Vec<_>>())?;
        let people = members
            .iter()
            .filter(|m| {
                m.id().as_str() == form.payer
                    || form.participants.iter().any(|id| id == m.id().as_str())
            })
            .map(|m| crate::record::Person::new(m.id().clone(), m.name().clone()))
            .collect();
        Ok(Self {
            schedule,
            title: form.title,
            description: form.description,
            payer: form.payer,
            participants: form.participants,
            split,
            ratios: form.ratios,
            people,
        })
    }
    pub fn form(&self) -> ExpenseForm {
        ExpenseForm {
            title: self.title.clone(),
            description: self.description.clone(),
            payer: self.payer.clone(),
            participants: self.participants.clone(),
            split: Some(SplitMethod::Share(self.split)),
            ratios: self.ratios.clone(),
            ..ExpenseForm::default()
        }
    }
    pub fn people(&self) -> &[crate::record::Person] {
        &self.people
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BillingTerms {
    Fixed(FixedTerms),
    Variable(VariableTerms),
}
impl BillingTerms {
    pub fn kind(&self) -> BillingKind {
        match self {
            Self::Fixed(_) => BillingKind::Fixed,
            Self::Variable(_) => BillingKind::Variable,
        }
    }
    pub fn schedule(&self) -> BillingSchedule {
        match self {
            Self::Fixed(t) => t.schedule(),
            Self::Variable(t) => t.schedule,
        }
    }
    pub fn input(&self) -> RecordForm {
        match self {
            Self::Fixed(t) => t.preview().input(),
            Self::Variable(t) => RecordForm::Expense(t.form()),
        }
    }
    pub fn form(&self) -> ExpenseForm {
        match self {
            Self::Fixed(t) => t.expense.to_form(),
            Self::Variable(t) => t.form(),
        }
    }
    pub fn plans(&self, count: usize) -> Result<Vec<ScheduledOccurrence>, BillingError> {
        let schedule = self.schedule();
        let mut month = schedule.first_month;
        let mut result = vec![];
        for _ in 0..count {
            result.push(schedule.occurrence(month)?);
            month = schedule.next(month)?;
        }
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BillingRule {
    pub no: BillingRuleNo,
    pub terms: BillingTerms,
    pub ending: Option<BillingMonth>,
}
impl BillingRule {
    pub fn end(&self, last: BillingMonth) -> Result<BillingMonth, BillingError> {
        if self.ending.is_some() {
            return Err(BillingError::Ended);
        }
        self.terms.schedule().occurrence(last)?;
        Ok(last)
    }
    pub fn automatic_event(
        &self,
        month: BillingMonth,
        now: Timestamp,
        history: &[LedgerEvent],
        members: &[Member],
    ) -> AppResult<LedgerEvent> {
        if self.terms.kind() != BillingKind::Fixed {
            return Err(invalid_data());
        }
        let scheduled = self
            .terms
            .schedule()
            .occurrence(month)
            .map_err(|_| invalid_data())?;
        if scheduled.at > now || self.ending.is_some_and(|last| month > last) {
            return Err(invalid_data());
        }
        let key = format!("billing:{}:{month}", self.no.get());
        // 設定には計算済みの負担額を保存せず、回を記録するたびに通常立替と同じ計算を通す。
        let preview = record::calculate(&self.terms.input(), members)?;
        Journal::new(history).record(
            Actor::Recurring,
            Receipt {
                recurring: Some(BillingOccurrence {
                    rule: self.no,
                    month,
                    interval: self.terms.schedule().interval,
                }),
                kind: ReceiptKind::Registered {
                    record: RecordKey::parse(&format!("billing_{}_{}", self.no.get(), month))
                        .ok_or_else(invalid_data)?,
                    no: None,
                },
                confirmation: ConfirmationId::restore(&key).ok_or_else(invalid_data)?,
                guard: None,
                preview,
                at: now,
                delivery: Delivery::Pending,
            },
        )
    }
    pub fn next(
        &self,
        existing: &[BillingMonth],
    ) -> Result<Option<ScheduledOccurrence>, BillingError> {
        let mut month = self.terms.schedule().first_month;
        while existing.contains(&month) {
            month = self.terms.schedule().next(month)?;
        }
        if self.ending.is_some_and(|last| month > last) {
            return Ok(None);
        }
        self.terms.schedule().occurrence(month).map(Some)
    }
}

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

pub fn occurrence_state(
    events: &[LedgerEvent],
    record: &RecordKey,
    skipped: bool,
) -> Option<OccurrenceState> {
    let r = events
        .iter()
        .rev()
        .filter_map(LedgerEvent::receipt)
        .find(|r| r.record() == record)?;
    match r.change().map(|c| c.intent) {
        Some(roomshare_domain::change::ChangeIntent::Cancel) => {
            Some(OccurrenceState::from_records(
                false,
                skipped,
                Some(r.change().and_then(|c| c.reason.preset)),
            ))
        }
        Some(roomshare_domain::change::ChangeIntent::Correct) | None => {
            Some(OccurrenceState::from_records(true, skipped, None))
        }
    }
}

#[expect(
    async_fn_in_trait,
    reason = "D1 の Future は単一スレッドで実行され Send を要求しない"
)]
pub trait BillingStore {
    async fn rules(&self) -> AppResult<Vec<BillingRule>>;
    async fn occurrence_months(&self, rule: BillingRuleNo) -> AppResult<Vec<BillingMonth>>;
    async fn occurrences(&self, rule: BillingRuleNo) -> AppResult<Vec<(BillingMonth, RecordKey)>>;
    async fn record_due(
        &self,
        rule: BillingRuleNo,
        month: BillingMonth,
        now: Timestamp,
    ) -> AppResult<()>;
}

pub async fn run_due(store: &impl BillingStore, now: Timestamp) -> AppResult<()> {
    for rule in store.rules().await? {
        run_rule_due(store, &rule, now).await?;
    }
    Ok(())
}

pub async fn run_rule_due(
    store: &impl BillingStore,
    rule: &BillingRule,
    now: Timestamp,
) -> AppResult<()> {
    let existing = store.occurrence_months(rule.no).await?;
    for occurrence in rule
        .terms
        .schedule()
        .due(now, rule.ending, &existing)
        .map_err(|_| invalid_data())?
    {
        store.record_due(rule.no, occurrence.month, now).await?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BillingSkip {
    pub after: Option<roomshare_domain::revision::EventSeq>,
    pub order: u64,
    pub occurrence: BillingOccurrence,
    pub title: String,
    pub actor: DiscordUserId,
    pub at: Timestamp,
}
impl BillingRule {
    pub fn occurrence(&self, month: BillingMonth) -> Result<BillingOccurrence, BillingError> {
        self.terms.schedule().occurrence(month)?;
        Ok(BillingOccurrence {
            rule: self.no,
            month,
            interval: self.terms.schedule().interval,
        })
    }
    pub fn registration(
        &self,
        month: BillingMonth,
        state: OccurrenceState,
    ) -> Result<RecordForm, BillingError> {
        if self.ending.is_some_and(|last| month > last) {
            return Err(BillingError::Ended);
        }
        if self.terms.kind() != BillingKind::Variable || state != OccurrenceState::Pending {
            return Err(BillingError::Unavailable);
        }
        Ok(RecordForm::Recurring(
            self.occurrence(month)?,
            self.terms.form(),
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BillingRequest {
    pub occurrence: BillingOccurrence,
    pub post: BillingRequestPost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingRequestPost {
    Unpublished(crate::post::PostState),
    Published {
        message_id: Option<crate::ids::MessageId>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BillingEndingPost {
    pub rule: BillingRuleNo,
    pub last_month: BillingMonth,
    pub actor: DiscordUserId,
    pub at: Timestamp,
    pub parent_message_id: Option<crate::ids::MessageId>,
}

#[cfg(test)]
mod tests;
