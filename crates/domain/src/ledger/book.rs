//! 金額を含む台帳のイベントと、それを順に再生して台帳の不変条件を確かめる規則。
//! 差分の合計が 0 であること、配分との一致、メンバーの参照、通し番号などを確かめる。

use crate::revision::EventSeq;
use crate::settlement::{calculate, check_carry, transfer_delta, CURRENT_RULES};
use crate::time::Timestamp;
use crate::value::{member_rows, Amounts};
use crate::{
    AccountingError, Actor, BookId, ExactAmount, ExpenseTerms, MemberId, OperationId, PositiveYen,
    RecordId, SettlementCheckpoint, SettlementDetails, SettlementId, SettlementPlan,
    SettlementReceipt, SettlementTarget,
};
use num_rational::BigRational;
use num_traits::Zero;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalancedDelta(Amounts);

impl BalancedDelta {
    pub fn new(rows: Vec<(MemberId, ExactAmount)>) -> Result<Self, AccountingError> {
        let rows = member_rows(rows)?;
        if !rows
            .values()
            .map(ExactAmount::as_rational)
            .sum::<BigRational>()
            .is_zero()
        {
            return Err(AccountingError::UnbalancedDelta);
        }
        Ok(Self::sparse(rows))
    }

    pub fn amounts(&self) -> &BTreeMap<MemberId, ExactAmount> {
        &self.0
    }

    fn sparse(mut amounts: Amounts) -> Self {
        amounts.retain(|_, amount| !amount.is_zero());
        Self(amounts)
    }

    fn expense(terms: &ExpenseTerms) -> Self {
        let mut amounts: Amounts = terms
            .shares()
            .iter()
            .map(|(member, share)| (member.clone(), ExactAmount(-&share.0)))
            .collect();
        amounts
            .entry(terms.payer().clone())
            .or_insert_with(ExactAmount::zero)
            .0 += terms.amount().as_integer();
        Self::sparse(amounts)
    }

    fn subtract(self, other: &Self) -> Self {
        let mut amounts = self.0;
        for (member, amount) in &other.0 {
            amounts
                .entry(member.clone())
                .or_insert_with(ExactAmount::zero)
                .0 -= &amount.0;
        }
        Self::sparse(amounts)
    }

    fn reversed(&self) -> Self {
        Self(
            self.0
                .iter()
                .map(|(member, amount)| (member.clone(), ExactAmount(-&amount.0)))
                .collect(),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualBalanceAdjustment {
    increase: MemberId,
    decrease: MemberId,
    amount: PositiveYen,
}

impl ManualBalanceAdjustment {
    pub fn new(
        increase: MemberId,
        decrease: MemberId,
        amount: PositiveYen,
    ) -> Result<Self, AccountingError> {
        if increase == decrease {
            return Err(AccountingError::DuplicateMember);
        }
        Ok(Self {
            increase,
            decrease,
            amount,
        })
    }

    pub fn increase(&self) -> &MemberId {
        &self.increase
    }

    pub fn decrease(&self) -> &MemberId {
        &self.decrease
    }

    pub fn amount(&self) -> &PositiveYen {
        &self.amount
    }

    fn effect(&self) -> BalancedDelta {
        let amount = self.amount.as_integer();
        BalancedDelta(BTreeMap::from([
            (
                self.increase.clone(),
                ExactAmount::from_integer(amount.clone()),
            ),
            (self.decrease.clone(), ExactAmount::from_integer(-amount)),
        ]))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    preset: Option<crate::change::ReasonPreset>,
    text: String,
}

impl Reason {
    /// Corrections permit an omitted reason. Cancellation uses `new`.
    pub fn omitted() -> Self {
        Self {
            preset: None,
            text: String::new(),
        }
    }

    pub fn new(
        preset: Option<crate::change::ReasonPreset>,
        text: String,
    ) -> Result<Self, AccountingError> {
        if text.trim().is_empty() {
            return Err(AccountingError::InvalidReason);
        }
        Ok(Self { preset, text })
    }

    pub fn preset(&self) -> Option<crate::change::ReasonPreset> {
        self.preset
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventMeta {
    pub book_id: BookId,
    pub sequence: EventSeq,
    pub record_id: RecordId,
    /// Identifies the business operation. Several records can belong to it.
    pub operation_id: OperationId,
    pub actor: Actor,
    pub recorded_at: Timestamp,
    pub occurred_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdjustmentReference {
    /// A prior business event in the same book. Closing events use `Settlement`.
    Record(RecordId),
    /// A prior confirmed settlement in the same book, resolved by `BookState`.
    Settlement(SettlementId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    ExpenseRegistered {
        terms: ExpenseTerms,
    },
    ExpenseCorrected {
        original: RecordId,
        previous: RecordId,
        terms: ExpenseTerms,
        reason: Reason,
    },
    ExpenseCancelled {
        original: RecordId,
        previous: RecordId,
        reason: Reason,
    },
    BalanceAdjusted {
        adjustment: ManualBalanceAdjustment,
        reference: Option<AdjustmentReference>,
        reason: Reason,
    },
    /// The original identity and expected active head are both immutable.
    AdjustmentCorrected {
        original: RecordId,
        previous: RecordId,
        adjustment: ManualBalanceAdjustment,
        reason: Reason,
    },
    AdjustmentVoided {
        original: RecordId,
        previous: RecordId,
        reason: Reason,
    },
    /// 前の版を指さない取消で、訂正していない記録にだけ当てられる。取消は [`EventKind::AdjustmentVoided`] で作る。
    AdjustmentCancelled {
        adjustment: RecordId,
        reason: Reason,
    },
    SettlementConfirmed {
        id: SettlementId,
        details: Box<SettlementDetails>,
    },
}

/// Boundary data. The supplied delta is untrusted until replay validates the event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedEvent {
    pub meta: EventMeta,
    pub kind: EventKind,
    pub delta: Vec<(MemberId, ExactAmount)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerEvent {
    meta: EventMeta,
    kind: EventKind,
    delta: BalancedDelta,
}

impl LedgerEvent {
    pub fn meta(&self) -> &EventMeta {
        &self.meta
    }

    pub fn kind(&self) -> &EventKind {
        &self.kind
    }

    pub fn delta(&self) -> &BalancedDelta {
        &self.delta
    }

    pub fn settlement(&self) -> Option<SettlementReceipt<'_>> {
        match &self.kind {
            EventKind::SettlementConfirmed { id, details } => Some(SettlementReceipt {
                id,
                meta: &self.meta,
                details,
                delta: &self.delta,
            }),
            EventKind::ExpenseRegistered { .. }
            | EventKind::ExpenseCorrected { .. }
            | EventKind::ExpenseCancelled { .. }
            | EventKind::BalanceAdjusted { .. }
            | EventKind::AdjustmentCorrected { .. }
            | EventKind::AdjustmentVoided { .. }
            | EventKind::AdjustmentCancelled { .. } => None,
        }
    }
}

impl From<&LedgerEvent> for RecordedEvent {
    fn from(event: &LedgerEvent) -> Self {
        Self {
            meta: event.meta.clone(),
            kind: event.kind.clone(),
            delta: event
                .delta
                .0
                .iter()
                .map(|(id, amount)| (id.clone(), amount.clone()))
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpenseStatus {
    Active(RecordId),
    Cancelled(RecordId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookState {
    book_id: BookId,
    balances: Amounts,
    events: Vec<LedgerEvent>,
    records: BTreeMap<RecordId, usize>,
    expenses: BTreeMap<RecordId, ExpenseStatus>,
    cancelled_adjustments: BTreeSet<RecordId>,
    adjustment_heads: BTreeMap<RecordId, RecordId>,
    settlements: BTreeMap<SettlementId, usize>,
    assigned: BTreeMap<RecordId, SettlementId>,
    latest_settlement: Option<usize>,
}

impl BookState {
    /// Pass all registered members of the book, including inactive members.
    pub fn new(book_id: BookId, members: Vec<MemberId>) -> Result<Self, AccountingError> {
        let balances = member_rows(
            members
                .into_iter()
                .map(|member| (member, ExactAmount::zero())),
        )?;
        Ok(Self {
            book_id,
            balances,
            events: Vec::new(),
            records: BTreeMap::new(),
            expenses: BTreeMap::new(),
            cancelled_adjustments: BTreeSet::new(),
            adjustment_heads: BTreeMap::new(),
            settlements: BTreeMap::new(),
            assigned: BTreeMap::new(),
            latest_settlement: None,
        })
    }

    pub fn replay(
        book_id: BookId,
        members: Vec<MemberId>,
        events: impl IntoIterator<Item = RecordedEvent>,
    ) -> Result<Self, AccountingError> {
        let mut state = Self::new(book_id, members)?;
        for event in events {
            state.apply(event)?;
        }
        Ok(state)
    }

    pub fn book_id(&self) -> &BookId {
        &self.book_id
    }

    pub fn balances(&self) -> &BTreeMap<MemberId, ExactAmount> {
        &self.balances
    }

    pub fn events(&self) -> &[LedgerEvent] {
        &self.events
    }

    pub fn last_sequence(&self) -> Option<EventSeq> {
        self.events.last().map(|event| event.meta.sequence)
    }

    pub fn expense_status(&self, original: &RecordId) -> Option<&ExpenseStatus> {
        self.expenses.get(original)
    }

    pub fn record(&self, id: &RecordId) -> Option<&LedgerEvent> {
        self.records
            .get(id)
            .and_then(|&index| self.events.get(index))
    }

    pub fn settlement(&self, id: &SettlementId) -> Option<SettlementReceipt<'_>> {
        self.settlements
            .get(id)
            .and_then(|&index| self.events.get(index))
            .and_then(LedgerEvent::settlement)
    }

    pub fn assigned_settlement(&self, record: &RecordId) -> Option<&SettlementId> {
        self.assigned.get(record)
    }

    pub fn plan_settlement(&self) -> Result<SettlementPlan, AccountingError> {
        let before = nonzero_amounts(&self.balances);
        let unsettled = self.unsettled_events();
        if unsettled.is_empty() {
            return Ok(SettlementPlan::CarryOnly(before));
        }
        let (transfers, carry) = calculate(&before)?;
        Ok(SettlementPlan::Ready(SettlementDetails {
            book_id: self.book_id.clone(),
            previous: self.previous_settlement(),
            through: self
                .last_sequence()
                .ok_or(AccountingError::InvalidSequence)?,
            target_count: unsettled.len(),
            targets: unsettled
                .iter()
                .map(|event| SettlementTarget {
                    book_id: self.book_id.clone(),
                    record_id: event.meta.record_id.clone(),
                })
                .collect(),
            before: before.into_iter().collect(),
            transfers,
            carry: carry.into_iter().collect(),
            calculation_rule_version: CURRENT_RULES,
        }))
    }

    pub fn confirm_settlement(
        &mut self,
        meta: EventMeta,
        id: SettlementId,
        plan: &SettlementPlan,
    ) -> Result<(), AccountingError> {
        let SettlementPlan::Ready(details) = plan else {
            return Err(AccountingError::NoSettlementTargets);
        };
        self.append(
            meta,
            EventKind::SettlementConfirmed {
                id,
                details: Box::new(details.clone()),
            },
        )
    }

    /// Checks a saved plan against the ledger at its recorded upper bound,
    /// using the saved transfers and carry without applying a new event.
    pub fn validate_stored_settlement(
        &self,
        id: &SettlementId,
        details: &SettlementDetails,
    ) -> Result<(), AccountingError> {
        self.settlement_effect(id, details).map(|_| ())
    }

    pub fn latest_checkpoint(&self) -> Option<SettlementCheckpoint> {
        let receipt = self.latest_settlement()?;
        Some(SettlementCheckpoint {
            book_id: self.book_id.clone(),
            settlement_id: receipt.id.clone(),
            through: receipt.meta.sequence,
            balances: receipt.details.carry.clone(),
        })
    }

    /// Resume from a verified state ending at the closing event, retaining its
    /// history and indexes for references from the suffix.
    pub fn resume_from_checkpoint(
        mut self,
        checkpoint: &SettlementCheckpoint,
        events: impl IntoIterator<Item = RecordedEvent>,
    ) -> Result<Self, AccountingError> {
        if self.last_sequence() != Some(checkpoint.through) {
            return Err(AccountingError::InvalidCheckpoint);
        }
        let carry = self.check_checkpoint(checkpoint)?;
        if carry != nonzero_amounts(&self.balances) {
            return Err(AccountingError::InvalidCheckpoint);
        }
        self.balances
            .values_mut()
            .for_each(|amount| *amount = ExactAmount::zero());
        self.balances.extend(carry);
        for event in events {
            self.apply(event)?;
        }
        Ok(self)
    }

    /// Verify the entire history and one checkpoint per closing, in sequence.
    pub fn audit(
        book_id: BookId,
        members: Vec<MemberId>,
        events: impl IntoIterator<Item = RecordedEvent>,
        checkpoints: impl IntoIterator<Item = SettlementCheckpoint>,
    ) -> Result<Self, AccountingError> {
        let mut state = Self::new(book_id, members)?;
        let mut from_checkpoint = Amounts::new();
        let mut checkpoints = checkpoints.into_iter();
        for event in events {
            state.apply(event)?;
            let latest = state
                .events
                .last()
                .ok_or(AccountingError::InvalidSequence)?;
            for (member, amount) in latest.delta.amounts() {
                from_checkpoint
                    .entry(member.clone())
                    .or_insert_with(ExactAmount::zero)
                    .0 += &amount.0;
            }
            if latest.settlement().is_some() {
                let checkpoint = checkpoints
                    .next()
                    .ok_or(AccountingError::InvalidCheckpoint)?;
                let carry = state.check_checkpoint(&checkpoint)?;
                if nonzero_amounts(&from_checkpoint) != carry
                    || nonzero_amounts(&state.balances) != carry
                {
                    return Err(AccountingError::InvalidCheckpoint);
                }
                from_checkpoint = carry;
            }
        }
        if checkpoints.next().is_some()
            || nonzero_amounts(&from_checkpoint) != nonzero_amounts(&state.balances)
        {
            return Err(AccountingError::InvalidCheckpoint);
        }
        Ok(state)
    }

    pub fn append(&mut self, meta: EventMeta, kind: EventKind) -> Result<(), AccountingError> {
        if let EventKind::SettlementConfirmed { details, .. } = &kind {
            if meta.book_id != self.book_id || details.book_id != self.book_id {
                return Err(AccountingError::WrongBook);
            }
            match self.plan_settlement()? {
                SettlementPlan::Ready(current) if &current == details.as_ref() => {}
                SettlementPlan::Ready(_) => return Err(AccountingError::StaleSettlementPlan),
                SettlementPlan::CarryOnly(_) => return Err(AccountingError::NoSettlementTargets),
            }
        }
        let delta = self.validate(&meta, &kind)?;
        self.commit(LedgerEvent { meta, kind, delta })?;
        Ok(())
    }

    pub fn apply(&mut self, event: RecordedEvent) -> Result<(), AccountingError> {
        let RecordedEvent { meta, kind, delta } = event;
        let expected = self.validate(&meta, &kind)?;
        // Check even zero-valued rows before reducing the delta to its sparse form.
        for (member, _) in &delta {
            self.check_member(member)?;
        }
        let delta = BalancedDelta::new(delta)?;
        if delta != expected {
            return Err(AccountingError::SavedDeltaMismatch);
        }
        self.commit(LedgerEvent { meta, kind, delta })?;
        Ok(())
    }

    fn check_member(&self, member: &MemberId) -> Result<(), AccountingError> {
        if !self.balances.contains_key(member) {
            return Err(AccountingError::UnknownMember);
        }
        Ok(())
    }

    fn latest_settlement(&self) -> Option<SettlementReceipt<'_>> {
        self.latest_settlement
            .and_then(|index| self.events.get(index))
            .and_then(LedgerEvent::settlement)
    }

    fn previous_settlement(&self) -> Option<(SettlementId, EventSeq)> {
        self.latest_settlement()
            .map(|receipt| (receipt.id.clone(), receipt.meta.sequence))
    }

    fn unsettled_events(&self) -> &[LedgerEvent] {
        let start = self
            .latest_settlement
            .map_or(0, |index| index.saturating_add(1));
        self.events.get(start..).unwrap_or_default()
    }

    fn check_balance_rows(
        &self,
        rows: &[(MemberId, ExactAmount)],
    ) -> Result<Amounts, AccountingError> {
        for (member, _) in rows {
            self.check_member(member)?;
        }
        let mut amounts = member_rows(rows.iter().cloned())?;
        amounts.retain(|_, amount| !amount.is_zero());
        Ok(amounts)
    }

    fn check_checkpoint(
        &self,
        checkpoint: &SettlementCheckpoint,
    ) -> Result<Amounts, AccountingError> {
        let receipt = self
            .latest_settlement()
            .ok_or(AccountingError::InvalidCheckpoint)?;
        if checkpoint.book_id != self.book_id
            || &checkpoint.settlement_id != receipt.id
            || checkpoint.through != receipt.meta.sequence
        {
            return Err(AccountingError::InvalidCheckpoint);
        }
        let carry = self
            .check_balance_rows(&checkpoint.balances)
            .map_err(|_| AccountingError::InvalidCheckpoint)?;
        if carry != self.check_balance_rows(&receipt.details.carry)? {
            return Err(AccountingError::InvalidCheckpoint);
        }
        Ok(carry)
    }

    fn settlement_effect(
        &self,
        id: &SettlementId,
        details: &SettlementDetails,
    ) -> Result<BalancedDelta, AccountingError> {
        if details.book_id != self.book_id {
            return Err(AccountingError::WrongBook);
        }
        if self.settlements.contains_key(id) {
            return Err(AccountingError::DuplicateSettlement);
        }
        if Some(details.through) != self.last_sequence()
            || details.previous != self.previous_settlement()
        {
            return Err(AccountingError::InvalidSettlementRange);
        }
        let unsettled = self.unsettled_events();
        if unsettled.is_empty() {
            return Err(AccountingError::NoSettlementTargets);
        }
        let targets = details
            .targets
            .iter()
            .map(|target| {
                if target.book_id != self.book_id {
                    return Err(AccountingError::WrongBook);
                }
                Ok(&target.record_id)
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        if details.target_count != details.targets.len()
            || targets.len() != details.target_count
            || targets.len() != unsettled.len()
            || unsettled
                .iter()
                .any(|event| !targets.contains(&event.meta.record_id))
        {
            return Err(AccountingError::InvalidSettlementTargets);
        }

        let mut before = self.check_balance_rows(&details.before)?;
        if before != nonzero_amounts(&self.balances) {
            return Err(AccountingError::InvalidSettlementBalances);
        }
        let carry = self.check_balance_rows(&details.carry)?;
        check_carry(&carry)?;
        for transfer in &details.transfers {
            self.check_member(transfer.sender())?;
            self.check_member(transfer.receiver())?;
        }
        let delta = transfer_delta(&details.transfers)?;
        for (member, amount) in delta.amounts() {
            before
                .entry(member.clone())
                .or_insert_with(ExactAmount::zero)
                .0 += &amount.0;
        }
        before.retain(|_, amount| !amount.is_zero());
        if before != carry {
            return Err(AccountingError::InvalidSettlementBalances);
        }
        Ok(delta)
    }

    fn expense_effect(&self, terms: &ExpenseTerms) -> Result<BalancedDelta, AccountingError> {
        self.check_member(terms.payer())?;
        for member in terms.shares().keys() {
            self.check_member(member)?;
        }
        Ok(BalancedDelta::expense(terms))
    }

    fn active_expense(
        &self,
        original: &RecordId,
        previous: &RecordId,
    ) -> Result<&ExpenseTerms, AccountingError> {
        match self.expenses.get(original) {
            Some(ExpenseStatus::Cancelled(_)) => return Err(AccountingError::AlreadyCancelled),
            Some(ExpenseStatus::Active(head)) if head != previous => {
                return Err(AccountingError::StaleExpense);
            }
            Some(ExpenseStatus::Active(_)) => {}
            None if self.records.contains_key(original) => {
                return Err(AccountingError::WrongRecordKind)
            }
            None => return Err(AccountingError::UnknownRecord),
        }
        match &self
            .record(previous)
            .ok_or(AccountingError::UnknownRecord)?
            .kind
        {
            EventKind::ExpenseRegistered { terms } | EventKind::ExpenseCorrected { terms, .. } => {
                Ok(terms)
            }
            // 有効な版の先頭は、いつも立替の登録か訂正である。
            EventKind::ExpenseCancelled { .. }
            | EventKind::BalanceAdjusted { .. }
            | EventKind::AdjustmentCorrected { .. }
            | EventKind::AdjustmentVoided { .. }
            | EventKind::AdjustmentCancelled { .. }
            | EventKind::SettlementConfirmed { .. } => Err(AccountingError::WrongRecordKind),
        }
    }

    fn active_adjustment(
        &self,
        original: &RecordId,
        previous: &RecordId,
    ) -> Result<&ManualBalanceAdjustment, AccountingError> {
        if self.cancelled_adjustments.contains(original) {
            return Err(AccountingError::AlreadyCancelled);
        }
        let head = self
            .adjustment_heads
            .get(original)
            .ok_or(AccountingError::UnknownRecord)?;
        if head != previous {
            return Err(AccountingError::StaleExpense);
        }
        match &self
            .record(head)
            .ok_or(AccountingError::UnknownRecord)?
            .kind
        {
            EventKind::BalanceAdjusted { adjustment, .. }
            | EventKind::AdjustmentCorrected { adjustment, .. } => Ok(adjustment),
            EventKind::ExpenseRegistered { .. }
            | EventKind::ExpenseCorrected { .. }
            | EventKind::ExpenseCancelled { .. }
            | EventKind::AdjustmentVoided { .. }
            | EventKind::AdjustmentCancelled { .. }
            | EventKind::SettlementConfirmed { .. } => Err(AccountingError::WrongRecordKind),
        }
    }

    fn validate(
        &self,
        meta: &EventMeta,
        kind: &EventKind,
    ) -> Result<BalancedDelta, AccountingError> {
        if meta.book_id != self.book_id {
            return Err(AccountingError::WrongBook);
        }
        if EventSeq::after(self.last_sequence()) != Some(meta.sequence) {
            return Err(AccountingError::InvalidSequence);
        }
        if self.records.contains_key(&meta.record_id) {
            return Err(AccountingError::DuplicateRecord);
        }
        self.event_effect(kind)
    }

    pub(crate) fn event_effect(&self, kind: &EventKind) -> Result<BalancedDelta, AccountingError> {
        match kind {
            EventKind::ExpenseRegistered { terms } => self.expense_effect(terms),
            EventKind::ExpenseCorrected {
                original,
                previous,
                terms,
                ..
            } => {
                let old = self.active_expense(original, previous)?;
                Ok(self
                    .expense_effect(terms)?
                    .subtract(&BalancedDelta::expense(old)))
            }
            EventKind::ExpenseCancelled {
                original, previous, ..
            } => {
                let old = self.active_expense(original, previous)?;
                Ok(BalancedDelta::expense(old).reversed())
            }
            EventKind::BalanceAdjusted {
                adjustment,
                reference,
                ..
            } => {
                self.check_member(adjustment.increase())?;
                self.check_member(adjustment.decrease())?;
                match reference {
                    Some(AdjustmentReference::Record(id)) => {
                        let event = self.record(id).ok_or(AccountingError::UnknownRecord)?;
                        if matches!(event.kind, EventKind::SettlementConfirmed { .. }) {
                            return Err(AccountingError::WrongRecordKind);
                        }
                    }
                    Some(AdjustmentReference::Settlement(id)) => {
                        self.settlement(id)
                            .ok_or(AccountingError::UnknownSettlement)?;
                    }
                    None => {}
                }
                Ok(adjustment.effect())
            }
            EventKind::AdjustmentCorrected {
                original,
                previous,
                adjustment,
                ..
            } => {
                let old = self.active_adjustment(original, previous)?;
                if old.increase() != adjustment.increase()
                    || old.decrease() != adjustment.decrease()
                {
                    return Err(AccountingError::WrongRecordKind);
                }
                Ok(adjustment.effect().subtract(&old.effect()))
            }
            EventKind::AdjustmentVoided {
                original, previous, ..
            } => Ok(self
                .active_adjustment(original, previous)?
                .effect()
                .reversed()),
            EventKind::AdjustmentCancelled { adjustment, .. } => {
                let target = self
                    .record(adjustment)
                    .ok_or(AccountingError::UnknownRecord)?;
                if !matches!(target.kind, EventKind::BalanceAdjusted { .. }) {
                    return Err(AccountingError::WrongRecordKind);
                }
                if self.cancelled_adjustments.contains(adjustment) {
                    return Err(AccountingError::AlreadyCancelled);
                }
                // `AdjustmentCancelled` has no expected head, so it only applies to an uncorrected record.
                if self.adjustment_heads.get(adjustment) != Some(adjustment) {
                    return Err(AccountingError::StaleExpense);
                }
                Ok(target.delta.reversed())
            }
            EventKind::SettlementConfirmed { id, details } => self.settlement_effect(id, details),
        }
    }

    /// 確かめ終えたイベントを台帳に加える。
    /// 増減の人がみな残高の行を持つことを、状態を変える前に確かめ直す（確かめる段で
    /// `UnknownMember` にしてあるので、ここで断ることはない）。途中で状態が半端になることもない。
    fn commit(&mut self, event: LedgerEvent) -> Result<(), AccountingError> {
        if event
            .delta
            .0
            .keys()
            .any(|member| !self.balances.contains_key(member))
        {
            return Err(AccountingError::UnknownMember);
        }
        let id = &event.meta.record_id;
        match &event.kind {
            EventKind::ExpenseRegistered { .. } => {
                self.expenses
                    .insert(id.clone(), ExpenseStatus::Active(id.clone()));
            }
            EventKind::ExpenseCorrected { original, .. } => {
                self.expenses
                    .insert(original.clone(), ExpenseStatus::Active(id.clone()));
            }
            EventKind::ExpenseCancelled { original, .. } => {
                self.expenses
                    .insert(original.clone(), ExpenseStatus::Cancelled(id.clone()));
            }
            EventKind::AdjustmentCancelled { adjustment, .. } => {
                self.cancelled_adjustments.insert(adjustment.clone());
            }
            EventKind::BalanceAdjusted { .. } => {
                self.adjustment_heads.insert(id.clone(), id.clone());
            }
            EventKind::AdjustmentCorrected { original, .. } => {
                self.adjustment_heads.insert(original.clone(), id.clone());
            }
            EventKind::AdjustmentVoided { original, .. } => {
                self.cancelled_adjustments.insert(original.clone());
            }
            EventKind::SettlementConfirmed { id, details } => {
                let index = self.events.len();
                self.settlements.insert(id.clone(), index);
                self.latest_settlement = Some(index);
                for target in &details.targets {
                    self.assigned.insert(target.record_id.clone(), id.clone());
                }
            }
        }
        for (member, amount) in &event.delta.0 {
            if let Some(balance) = self.balances.get_mut(member) {
                balance.0 += &amount.0;
            }
        }
        self.records.insert(id.clone(), self.events.len());
        self.events.push(event);
        Ok(())
    }
}

fn nonzero_amounts(amounts: &Amounts) -> Amounts {
    amounts
        .iter()
        .filter(|(_, amount)| !amount.is_zero())
        .map(|(member, amount)| (member.clone(), amount.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
