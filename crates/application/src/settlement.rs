//! 案は、確認を出したときの台帳から作り、確定のときに今の台帳から作り直した案と比べる。
//! 保存する行との変換は保存層が持つ。
use crate::error::invalid_data;
use crate::ids::SessionId;
use crate::ledger::{self, LedgerEvent};
use crate::record::{AppResult, Member};
use num_bigint::BigInt;
use roomshare_domain::ledger::{EntryKind, RecordFamily, RecordStep};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{
    BookId, EventKind, ExactAmount, MemberId, RecordedEvent, SettlementDetails, SettlementId,
    SettlementPlan, SettlementTarget, SettlementTransfer,
};
use std::collections::BTreeMap;
use std::num::NonZeroU32;

pub mod flow;

/// 精算の計算の規則の版。
const RULES: NonZeroU32 = NonZeroU32::MIN;

/// 精算の案。確認を出したときの台帳の内容を写す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub rule_version: NonZeroU32,
    /// 前の精算と、その確定のイベント。
    pub previous: Option<(SettlementId, EventSeq)>,
    /// 案を作ったときの最後のイベント。空の台帳なら `None`。
    pub through: Option<EventSeq>,
    /// 精算する記録（まだ精算していない記録のイベント）。
    pub targets: Vec<EventSeq>,
    /// 精算の前の残高。
    pub before: Vec<(MemberId, ExactAmount)>,
    /// 支払い（円単位）。
    pub transfers: Vec<SettlementTransfer>,
    /// 次へ繰り越す、1円に満たない端数。
    pub carry: Vec<(MemberId, ExactAmount)>,
    /// 案を作ったときの会計メンバー。
    pub members: Vec<Member>,
    pub previous_at: Option<Timestamp>,
    /// 精算する立替の、いちばん新しい登録の時刻。
    pub latest_expense_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settlement {
    /// 精算の番号（S-n）。
    pub id: SettlementId,
    /// 確定した確認の名前。
    pub confirmation: SessionId,
    /// 確定した人。
    pub actor: DiscordUserId,
    pub at: Timestamp,
    /// 確定のイベント。
    pub seq: EventSeq,
    pub plan: Plan,
}

impl Plan {
    /// 今の台帳から、精算の案を作る。
    pub fn new(book: &BookId, members: &[Member], events: &[LedgerEvent]) -> AppResult<Self> {
        let state = ledger::replay(book, members, events)?;
        let mut p = Self {
            rule_version: RULES,
            previous: None,
            through: state.last_sequence(),
            targets: vec![],
            before: vec![],
            transfers: vec![],
            carry: vec![],
            members: members.to_vec(),
            previous_at: None,
            latest_expense_at: None,
        };
        match state.plan_settlement().map_err(|_| invalid_data())? {
            SettlementPlan::CarryOnly(carry) => {
                p.carry = carry.into_iter().collect();
                p.before = p.carry.clone();
            }
            SettlementPlan::Ready(d) => {
                p.previous = d.previous;
                p.targets = events
                    .iter()
                    .filter(|e| {
                        d.targets
                            .iter()
                            .any(|t| t.record_id.as_str() == format!("E-{}", e.seq().get()))
                    })
                    .map(LedgerEvent::seq)
                    .collect();
                p.before = d.before;
                p.carry = d.carry;
                p.transfers = d.transfers;
            }
        }
        p.previous_at = events
            .iter()
            .rev()
            .find(|e| e.is_settlement())
            .map(LedgerEvent::recorded_at);
        p.latest_expense_at = events
            .iter()
            .filter(|e| {
                p.targets.contains(&e.seq())
                    && e.kind() == EntryKind::Record(RecordFamily::Expense, RecordStep::Registered)
            })
            .map(LedgerEvent::recorded_at)
            .max();
        Ok(p)
    }

    /// 計算の規則の版が今の規則と違えば、保存内容が規則に合わない（[`invalid_data`]）。
    pub fn details(&self, book: &BookId) -> AppResult<SettlementDetails> {
        if self.rule_version != RULES {
            return Err(invalid_data());
        }
        Ok(SettlementDetails {
            book_id: book.clone(),
            previous: self.previous.clone(),
            through: self.through.ok_or_else(invalid_data)?,
            target_count: self.targets.len(),
            targets: self
                .targets
                .iter()
                .map(|seq| {
                    Ok(SettlementTarget {
                        book_id: book.clone(),
                        record_id: ledger::record(seq.get())?,
                    })
                })
                .collect::<AppResult<_>>()?,
            before: self.before.clone(),
            carry: self.carry.clone(),
            transfers: self.transfers.clone(),
            calculation_rule_version: self.rule_version,
        })
    }
}

/// 精算の確定を、ドメイン層の確定したイベントにする。支払った人の残高が増え、受け取った人の残高が減る。
pub(crate) fn restore(
    book: &BookId,
    event: &LedgerEvent,
    s: &Settlement,
) -> AppResult<RecordedEvent> {
    let mut delta = BTreeMap::<MemberId, BigInt>::new();
    for t in &s.plan.transfers {
        *delta.entry(t.sender().clone()).or_default() += t.amount().as_integer();
        *delta.entry(t.receiver().clone()).or_default() -= t.amount().as_integer();
    }
    Ok(RecordedEvent {
        meta: event.meta(book)?,
        kind: EventKind::SettlementConfirmed {
            id: s.id.clone(),
            details: Box::new(s.plan.details(book)?),
        },
        delta: delta
            .into_iter()
            .map(|(id, a)| {
                ExactAmount::new(a, 1.into())
                    .map(|a| (id, a))
                    .map_err(|_| invalid_data())
            })
            .collect::<AppResult<_>>()?,
    })
}

/// 繰越 `carry` に、`through` より後の記録の増減を足した今の残高。
fn balances_after(
    book: &BookId,
    events: &[LedgerEvent],
    through: Option<EventSeq>,
    carry: &[(MemberId, ExactAmount)],
) -> AppResult<BTreeMap<MemberId, ExactAmount>> {
    let mut deltas = vec![];
    for e in events
        .iter()
        .filter(|e| through.is_none_or(|through| e.seq() > through))
    {
        deltas.extend(e.restore(book)?.delta);
    }
    Ok(roomshare_domain::settlement::balances_after(
        carry.to_vec(),
        deltas,
    ))
}

/// 残高を、最後の精算の繰越と、そのあとの記録の増減から求める。
pub fn checkpoint_balances(
    book: &BookId,
    events: &[LedgerEvent],
) -> AppResult<BTreeMap<MemberId, ExactAmount>> {
    match events.iter().rev().find_map(LedgerEvent::settled) {
        Some(s) => balances_after(book, events, Some(s.seq), &s.plan.carry),
        None => balances_after(book, events, None, &[]),
    }
}

/// 保存されていた区切り（`through` までの繰越 `carry`）から残高を求める。
/// 区切りは、最後の精算と同じでなければならない。
pub fn balances_from_checkpoint(
    book: &BookId,
    events: &[LedgerEvent],
    through: EventSeq,
    carry: &[(MemberId, ExactAmount)],
) -> AppResult<BTreeMap<MemberId, ExactAmount>> {
    let s = events
        .iter()
        .rev()
        .find_map(LedgerEvent::settled)
        .ok_or_else(invalid_data)?;
    if s.seq != through || s.plan.carry != carry {
        return Err(invalid_data());
    }
    balances_after(book, events, Some(through), carry)
}
