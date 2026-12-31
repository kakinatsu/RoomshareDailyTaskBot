//! 台帳の読み戻し。確定した記録と精算の並び（[`LedgerEvent`]）を、ドメイン層の台帳（つながり）と帳簿（残高）にする。
//!
//! 行の読み取りと、保存した値の食い違いの確認は保存層が持つ。ここに来るイベントは、型として読めたものだけ。
//! 表示用の文字は計算に使わない。
use crate::error::invalid_data;
use crate::record::{
    check_fixed_terms, validate_reason, AppResult, Change, Member, Person, Preview, Receipt,
    ReceiptKind, Reference, ReferenceTarget,
};
use crate::settlement::{self, Settlement};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::{
    EntryKind, Ledger, LedgerEntry, Link, RecordFamily, RecordKey, RecordRef,
};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{
    Actor, AdjustmentReference, BookId, BookState, EventKind, EventMeta, OperationId, Reason,
    RecordId, RecordedEvent,
};
use std::collections::BTreeMap;

/// 台帳の1件。立替・残高調整の記録（受領）か、精算の確定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerEvent {
    seq: EventSeq,
    actor: Actor,
    body: EventBody,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventBody {
    Record(Box<Receipt>),
    Settlement(Box<Settlement>),
}

/// 採番の判断に使う、読み出した台帳。
pub struct Journal<'a> {
    events: &'a [LedgerEvent],
}

impl<'a> Journal<'a> {
    pub fn new(events: &'a [LedgerEvent]) -> Self {
        Self { events }
    }

    pub fn next_seq(&self) -> AppResult<EventSeq> {
        self.events
            .last()
            .map_or(Some(1), |e| e.seq().get().checked_add(1))
            .and_then(EventSeq::new)
            .ok_or_else(invalid_data)
    }

    pub fn record(&self, actor: impl Into<Actor>, mut receipt: Receipt) -> AppResult<LedgerEvent> {
        if let Some(change) = receipt.change() {
            let prior = self
                .events
                .iter()
                .filter_map(LedgerEvent::receipt)
                .find(|r| r.record() == &change.record)
                .ok_or_else(invalid_data)?;
            if change.recurring != prior.recurring || receipt.recurring != prior.recurring {
                return Err(invalid_data());
            }
            let target =
                ledger(self.events)?
                    .change_target(&change.record)
                    .map_err(|e| match e {
                        roomshare_domain::ledger::ChangeError::Unknown => invalid_data(),
                        roomshare_domain::ledger::ChangeError::Cancelled => {
                            crate::error::AppError::Change(crate::error::ChangeError::Cancelled)
                        }
                    })?;
            if target.original != change.original || target.previous != change.previous {
                return Err(crate::error::AppError::Change(
                    crate::error::ChangeError::Stale,
                ));
            }
        }
        if let ReceiptKind::Registered { no, .. } = &mut receipt.kind {
            *no = Some(
                ledger(self.events)?
                    .next_no(receipt.preview.family())
                    .ok_or_else(invalid_data)?,
            );
        }
        LedgerEvent::of_record(self.next_seq()?, actor, receipt)
    }

    pub fn next_settlement_no(&self) -> AppResult<u64> {
        self.events
            .iter()
            .filter_map(LedgerEvent::settled)
            .map(|s| s.id.number().map_err(|_| invalid_data()))
            .collect::<AppResult<Vec<_>>>()?
            .into_iter()
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(invalid_data)
    }
}

impl LedgerEvent {
    /// 立替・残高調整の記録。番号が振られていて、訂正・取消なら理由と変えない項目が正しいこと。
    /// 訂正の元と直前の版の順は、台帳（[`ledger`]）が確かめる。
    pub fn of_record(seq: EventSeq, actor: impl Into<Actor>, receipt: Receipt) -> AppResult<Self> {
        receipt.no().ok_or_else(invalid_data)?;
        if let Some(ch) = receipt.change() {
            validate_reason(ch).map_err(|_| invalid_data())?;
            check_fixed_terms(ch, &receipt.preview.input()).map_err(|_| invalid_data())?;
        }
        Ok(Self {
            seq,
            actor: actor.into(),
            body: EventBody::Record(Box::new(receipt)),
        })
    }

    /// 精算の確定。精算は、案を作ったときの最後のイベントの次に入る。
    pub fn of_settlement(seq: EventSeq, settlement: Settlement) -> AppResult<Self> {
        if settlement.seq != seq || Some(seq) != EventSeq::after(settlement.plan.through) {
            return Err(invalid_data());
        }
        Ok(Self {
            seq,
            actor: Actor::Member(settlement.actor),
            body: EventBody::Settlement(Box::new(settlement)),
        })
    }

    pub fn seq(&self) -> EventSeq {
        self.seq
    }

    pub fn actor(&self) -> Actor {
        self.actor
    }

    pub fn body(&self) -> &EventBody {
        &self.body
    }

    pub fn into_body(self) -> EventBody {
        self.body
    }

    pub fn recorded_at(&self) -> Timestamp {
        match &self.body {
            EventBody::Record(r) => r.at,
            EventBody::Settlement(s) => s.at,
        }
    }

    /// 立替・残高調整の受領。精算なら `None`。
    pub fn receipt(&self) -> Option<&Receipt> {
        match &self.body {
            EventBody::Record(r) => Some(r),
            EventBody::Settlement(_) => None,
        }
    }

    /// 精算の確定。立替・残高調整なら `None`。
    pub fn settled(&self) -> Option<&Settlement> {
        match &self.body {
            EventBody::Record(_) => None,
            EventBody::Settlement(s) => Some(s),
        }
    }

    pub fn is_settlement(&self) -> bool {
        self.settled().is_some()
    }

    pub fn kind(&self) -> EntryKind {
        match &self.body {
            EventBody::Record(r) => EntryKind::Record(r.family(), r.step()),
            EventBody::Settlement(_) => EntryKind::SettlementConfirmed,
        }
    }

    /// 記録の内部の名前と番号。精算なら `None`。
    pub fn record(&self) -> Option<RecordRef> {
        let r = self.receipt()?;
        Some(RecordRef {
            key: r.record().clone(),
            no: r.no()?,
        })
    }

    /// 確定した確認の名前。
    pub fn confirmation(&self) -> &str {
        match &self.body {
            EventBody::Record(r) => r.confirmation.as_str(),
            EventBody::Settlement(s) => s.confirmation.as_str(),
        }
    }

    /// 写した人。記録なら確認の内容の人、精算なら案の人。
    pub fn members(&self) -> Vec<Member> {
        match &self.body {
            EventBody::Record(r) => r
                .preview
                .people()
                .into_iter()
                .map(Person::as_member)
                .collect(),
            EventBody::Settlement(s) => s.plan.members.clone(),
        }
    }

    /// 台帳の見出しにする。訂正の元や調整の参照先は、受領から読む。
    fn entry(&self) -> AppResult<LedgerEntry> {
        let link = match &self.body {
            EventBody::Settlement(_) => Link::None,
            EventBody::Record(r) => {
                if let Some(ch) = r.change() {
                    Link::Change {
                        original: ch.original,
                        previous: ch.previous,
                    }
                } else if let Some(reference) = reference_of(&r.preview) {
                    reference_link(reference)
                } else {
                    Link::None
                }
            }
        };
        LedgerEntry::new(self.seq, self.kind(), self.record(), link).map_err(|_| invalid_data())
    }

    pub(crate) fn meta(&self, book: &BookId) -> AppResult<EventMeta> {
        let at = self.recorded_at();
        let occurred_at = match self.receipt().map(|r| &r.preview) {
            Some(Preview::Expense { expense, .. }) => match expense.expense_date() {
                Some(on) => on.start().ok_or_else(invalid_data)?,
                None => at,
            },
            Some(Preview::Adjustment { .. }) | None => at,
        };
        Ok(EventMeta {
            book_id: book.clone(),
            sequence: self.seq,
            record_id: record(self.seq.get())?,
            operation_id: OperationId::parse(self.confirmation()).map_err(|_| invalid_data())?,
            actor: self.actor,
            recorded_at: at,
            occurred_at,
        })
    }

    /// ドメイン層の確定したイベントにする。
    pub fn restore(&self, book: &BookId) -> AppResult<RecordedEvent> {
        let r = match &self.body {
            EventBody::Settlement(s) => return settlement::restore(book, self, s),
            EventBody::Record(r) => r,
        };
        let (kind, delta) = match &r.preview {
            Preview::Expense { expense, .. } => {
                let restored = expense.terms().clone();
                match &r.kind {
                    ReceiptKind::Registered { .. } => (
                        EventKind::ExpenseRegistered { terms: restored },
                        r.preview.deltas(),
                    ),
                    ReceiptKind::Changed { target, delta } => {
                        let (original, previous) = change_records(target)?;
                        let reason = change_reason(target)?;
                        let kind = match target.intent {
                            ChangeIntent::Cancel => EventKind::ExpenseCancelled {
                                original,
                                previous,
                                reason,
                            },
                            ChangeIntent::Correct => EventKind::ExpenseCorrected {
                                original,
                                previous,
                                terms: restored,
                                reason,
                            },
                        };
                        (kind, delta.clone())
                    }
                }
            }
            Preview::Adjustment {
                adjustment,
                reference,
                ..
            } => {
                let terms = adjustment.terms().clone();
                match &r.kind {
                    ReceiptKind::Registered { .. } => {
                        let reference = reference
                            .as_ref()
                            .map(|reference| match &reference.target {
                                ReferenceTarget::Settlement(id) => {
                                    Ok(AdjustmentReference::Settlement(id.clone()))
                                }
                                ReferenceTarget::Record(..) => record(reference.original.get())
                                    .map(AdjustmentReference::Record),
                            })
                            .transpose()?;
                        (
                            EventKind::BalanceAdjusted {
                                adjustment: terms,
                                reference,
                                reason: Reason::new(None, adjustment.reason().into())
                                    .map_err(|_| invalid_data())?,
                            },
                            r.preview.deltas(),
                        )
                    }
                    ReceiptKind::Changed { target, delta } => {
                        let (original, previous) = change_records(target)?;
                        let reason = change_reason(target)?;
                        let kind = match target.intent {
                            ChangeIntent::Cancel => EventKind::AdjustmentVoided {
                                original,
                                previous,
                                reason,
                            },
                            ChangeIntent::Correct => EventKind::AdjustmentCorrected {
                                original,
                                previous,
                                adjustment: terms,
                                reason,
                            },
                        };
                        (kind, delta.clone())
                    }
                }
            }
        };
        Ok(RecordedEvent {
            meta: self.meta(book)?,
            kind,
            delta,
        })
    }
}

/// ドメイン層の記録の名前（イベントの番号から作る `E-n`）。
pub(crate) fn record(seq: u64) -> AppResult<RecordId> {
    RecordId::parse(&format!("E-{seq}")).map_err(|_| invalid_data())
}

/// 訂正・取消の、元の記録と直前の版。
fn change_records(ch: &Change) -> AppResult<(RecordId, RecordId)> {
    Ok((record(ch.original.get())?, record(ch.previous.get())?))
}

/// 訂正・取消の理由。訂正で本文がなければ「省略」。取消は選択肢が要る。
fn change_reason(ch: &Change) -> AppResult<Reason> {
    match ch.intent {
        ChangeIntent::Correct if ch.reason.text.trim().is_empty() => Ok(Reason::omitted()),
        ChangeIntent::Cancel if ch.reason.preset.is_none() => Err(invalid_data()),
        ChangeIntent::Correct | ChangeIntent::Cancel => {
            Reason::new(ch.reason.preset, ch.reason.text.clone()).map_err(|_| invalid_data())
        }
    }
}

fn reference_of(p: &Preview) -> Option<&Reference> {
    match p {
        Preview::Adjustment { reference, .. } => reference.as_ref(),
        Preview::Expense { .. } => None,
    }
}

fn reference_link(reference: &Reference) -> Link {
    let target = reference.original;
    match &reference.target {
        ReferenceTarget::Settlement(_) => Link::Settlement { target },
        ReferenceTarget::Record(family, no) => Link::Record {
            target,
            family: *family,
            no: *no,
        },
    }
}

/// 記録に写した人（後の記録の名前で上書きする）。台帳を読み戻すときの人の一覧。
pub fn recorded_members(events: &[LedgerEvent]) -> Vec<Member> {
    let mut members = BTreeMap::new();
    for event in events {
        for person in event.members() {
            members.insert(
                person.id().clone(),
                Member::new(
                    person.id().clone(),
                    person.name().clone(),
                    None,
                    roomshare_domain::member::Participation::Active,
                ),
            );
        }
    }
    members.into_values().collect()
}

/// イベントの並びを台帳にし、つながりを確かめる。
pub fn ledger(events: &[LedgerEvent]) -> AppResult<Ledger> {
    Ledger::new(
        events
            .iter()
            .map(LedgerEvent::entry)
            .collect::<AppResult<_>>()?,
    )
    .map_err(|_| invalid_data())
}

/// イベントの並びを読み戻して、帳簿（残高）にする。
pub fn replay(book: &BookId, members: &[Member], events: &[LedgerEvent]) -> AppResult<BookState> {
    // つながり（訂正の元・直前の版、調整の参照先）は台帳が確かめる。
    // ここでは、受領どうしが食い違わないことを確かめる。
    ledger(events)?;
    for e in events {
        let Some(r) = e.receipt() else {
            continue;
        };
        // 参照先が精算なら、精算の番号（S-n）が参照先の精算と合うかを確かめる。
        // 記録を参照する調整は、台帳が番号まで確かめている。
        if let Some(reference) = reference_of(&r.preview) {
            let target = events
                .iter()
                .find(|p| p.seq == reference.original)
                .ok_or_else(invalid_data)?;
            if let Some(s) = target.settled() {
                let same = match &reference.target {
                    ReferenceTarget::Settlement(id) => *id == s.id,
                    ReferenceTarget::Record(..) => false,
                };
                if !same {
                    return Err(invalid_data());
                }
            }
        }
        if let Some(ch) = r.change() {
            let prior = events
                .iter()
                .find(|p| p.seq == ch.previous)
                .ok_or_else(invalid_data)?;
            let old = prior.receipt().ok_or_else(invalid_data)?;
            let cancelled_as_shown = match ch.intent {
                ChangeIntent::Cancel => r.preview == ch.before,
                ChangeIntent::Correct => true,
            };
            if !cancelled_as_shown || old.preview != ch.before {
                return Err(invalid_data());
            }
        }
    }
    BookState::replay(
        book.clone(),
        members.iter().map(|m| m.id().clone()).collect(),
        events
            .iter()
            .map(|e| e.restore(book))
            .collect::<AppResult<Vec<_>>>()?,
    )
    .map_err(|_| invalid_data())
}

/// 残高調整を確定する前に、台帳につながるかを確かめる（下書きを使い切る前に）。
/// 保存先も、確定のときに直前のイベントを確かめる。これは、保存されていた確認の食い違いを先に見つける。
pub fn check_adjustment_append(
    book: &BookId,
    actor: DiscordUserId,
    history: &[LedgerEvent],
    receipt: &Receipt,
) -> AppResult<()> {
    if receipt.family() != RecordFamily::Adjustment {
        return Err(invalid_data());
    }
    let number = if let Some(ch) = receipt.change() {
        history
            .iter()
            .find(|e| e.seq == ch.original)
            .and_then(LedgerEvent::record)
            .map(|r| r.no)
    } else {
        ledger(history)?.next_no(RecordFamily::Adjustment)
    }
    .ok_or_else(invalid_data)?;
    let mut r = receipt.clone();
    if let ReceiptKind::Registered { no, .. } = &mut r.kind {
        *no = Some(number);
    }
    let seq = match history.last() {
        Some(e) => e.seq.get().checked_add(1),
        None => Some(1),
    }
    .and_then(EventSeq::new)
    .ok_or_else(invalid_data)?;
    let mut events = history.to_vec();
    events.push(LedgerEvent::of_record(seq, actor, r)?);
    // 確定には、写した人と名前を使う。今のメンバーは読み直さない。
    replay(book, &recorded_members(&events), &events).map(|_| ())
}

/// 記録 `key` の今の版のイベント。
pub fn head_of(events: &[LedgerEvent], key: &RecordKey) -> Option<EventSeq> {
    events
        .iter()
        .rev()
        .find(|e| e.receipt().is_some_and(|r| r.record() == key))
        .map(LedgerEvent::seq)
}
