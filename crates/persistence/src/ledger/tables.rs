use crate::ledger::{entry_kind, kind_name};
use crate::record::tables::{
    intent, AdjustmentRow, ChangeRow, ConfirmationRow, ExpenseRow, PersonRow, ShareRow,
};
use crate::record::{delivery, invalid, read, time};
use crate::settlement::tables::{BalanceRow, PlanRow, SettlementRow, TargetRow, TransferRow};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::{self, AppResult, Confirmation, Receipt, ReceiptKind};
use roomshare_application::settlement::Settlement;
use roomshare_domain::expense::ExpenseDate;
use roomshare_domain::ledger::{EntryKind, RecordKey, RecordNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::SettlementId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventRow {
    pub seq: u64,
    pub kind: String,
    pub actor: String,
    pub at: u64,
    pub confirmation: String,
    pub record: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_rule: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_month: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_interval: Option<u32>,
    pub record: String,
    pub family: String,
    pub no: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PostRow {
    pub seq: u64,
    pub status: String,
    pub message_id: Option<String>,
}
#[derive(Default)]
pub struct Tables {
    pub events: Vec<EventRow>,
    pub records: Vec<RecordRow>,
    pub confirmations: Vec<ConfirmationRow>,
    pub expenses: Vec<ExpenseRow>,
    pub people: Vec<PersonRow>,
    pub shares: Vec<ShareRow>,
    pub adjustments: Vec<AdjustmentRow>,
    pub changes: Vec<ChangeRow>,
    pub plans: Vec<PlanRow>,
    pub balances: Vec<BalanceRow>,
    pub transfers: Vec<TransferRow>,
    pub targets: Vec<TargetRow>,
    pub settlements: Vec<SettlementRow>,
    pub posts: Vec<PostRow>,
}
impl Tables {
    pub fn confirmation(&self, id: &str, events: &[LedgerEvent]) -> AppResult<Confirmation> {
        let c = read(self.confirmations.iter().find(|c| c.id == id))?;
        let p = match crate::record::tables::family(&c.family)? {
            roomshare_domain::ledger::RecordFamily::Expense => {
                read(self.expenses.iter().find(|e| e.confirmation == id))?
                    .decode(&self.people, &self.shares)?
            }
            roomshare_domain::ledger::RecordFamily::Adjustment => {
                read(self.adjustments.iter().find(|a| a.confirmation == id))?.decode(events)?
            }
        };
        let ch = self
            .changes
            .iter()
            .find(|ch| ch.confirmation == id)
            .map(|ch| ch.decode(intent(&c.kind)?, events))
            .transpose()?;
        // 立替日の列が空の版は、元の記録の立替日を引き継ぐ。
        let p = match &ch {
            Some(ch) => p.or_dated(ch.before.expense_date()),
            None => p,
        };
        c.decode(p, ch)
    }
    pub fn plan(&self, id: &str) -> AppResult<roomshare_application::settlement::flow::SavedPlan> {
        read(self.plans.iter().find(|p| p.id == id))?.decode(
            &self.balances,
            &self.transfers,
            &self.targets,
            &self.settlements,
        )
    }
    pub fn settlement(&self, row: &EventRow) -> AppResult<Settlement> {
        let s = read(self.settlements.iter().find(|s| s.seq == row.seq))?;
        let p = read(self.plans.iter().find(|p| p.id == s.plan))?;
        if row.record.is_some()
            || s.plan != row.confirmation
            || p.actor != row.actor
            || p.status != "committed"
            || p.committed_at != Some(row.at)
        {
            return Err(invalid());
        }
        Ok(Settlement {
            id: SettlementId::parse(&format!("S-{}", s.no)).map_err(|_| invalid())?,
            confirmation: self.plan(&s.plan)?.id,
            actor: read(DiscordUserId::parse(&row.actor))?,
            at: time(row.at)?,
            seq: read(EventSeq::new(row.seq))?,
            plan: self.plan(&s.plan)?.plan,
        })
    }
    pub fn decode(&self) -> AppResult<Vec<LedgerEvent>> {
        let mut events = Vec::with_capacity(self.events.len());
        for row in &self.events {
            let seq = read(EventSeq::new(row.seq))?;
            let event = match read(entry_kind(&row.kind))? {
                EntryKind::SettlementConfirmed => {
                    LedgerEvent::of_settlement(seq, self.settlement(row)?)?
                }
                EntryKind::Record(..) => {
                    let record = read(row.record.as_deref())?;
                    let header = read(self.records.iter().find(|r| r.record == record))?;
                    let recurring = if let (Some(rule), Some(month), Some(interval)) = (
                        header.billing_rule,
                        header.billing_month.as_ref(),
                        header.billing_interval,
                    ) {
                        Some(
                            crate::billing::OccurrenceBody {
                                rule,
                                month: month.clone(),
                                interval,
                            }
                            .decode()?,
                        )
                    } else if header.billing_rule.is_none()
                        && header.billing_month.is_none()
                        && header.billing_interval.is_none()
                    {
                        None
                    } else {
                        return Err(invalid());
                    };
                    if row.actor == "recurring" {
                        let occurrence = read(recurring)?;
                        let key = format!("billing:{}:{}", occurrence.rule.get(), occurrence.month);
                        if row.kind != "expense_registered"
                            || row.confirmation != key
                            || header.family != "expense"
                        {
                            return Err(invalid());
                        }
                        let preview = read(self.expenses.iter().find(|e| e.confirmation == key))?
                            .decode(&self.people, &self.shares)?
                            .or_dated(ExpenseDate::day_of(time(row.at)?));
                        events.push(LedgerEvent::of_record(
                            seq,
                            roomshare_domain::Actor::Recurring,
                            Receipt {
                                recurring: Some(occurrence),
                                kind: ReceiptKind::Registered {
                                    record: read(RecordKey::parse(record))?,
                                    no: Some(read(RecordNo::new(header.no))?),
                                },
                                confirmation: read(
                                    roomshare_application::draft::ConfirmationId::restore(&key),
                                )?,
                                guard: None,
                                preview,
                                at: time(row.at)?,
                                delivery: delivery(
                                    &read(self.posts.iter().find(|p| p.seq == row.seq))?.status,
                                )?,
                            },
                        )?);
                        continue;
                    }
                    let c = self.confirmation(&row.confirmation, &events)?;
                    let meta = read(self.confirmations.iter().find(|c| c.id == row.confirmation))?;
                    let record = read(row.record.as_deref())?;
                    let r = read(self.records.iter().find(|r| r.record == record))?;
                    if meta.status != "committed"
                        || meta.actor != row.actor
                        || meta.record_key.as_deref() != Some(record)
                        || crate::record::tables::family(&r.family)? != c.preview().family()
                    {
                        return Err(invalid());
                    }
                    let kind = match c.target() {
                        Some(ch) => {
                            if ch.record.as_str() != record || ch.no.get() != r.no {
                                return Err(invalid());
                            }
                            ReceiptKind::Changed {
                                target: Box::new(ch.clone()),
                                delta: record::change_delta(&ch.before, c.preview(), ch.intent),
                            }
                        }
                        None => ReceiptKind::Registered {
                            record: read(RecordKey::parse(record))?,
                            no: Some(read(RecordNo::new(r.no))?),
                        },
                    };
                    let receipt = Receipt {
                        recurring,
                        kind,
                        confirmation: c.id().clone(),
                        guard: Some(c.guard().clone()),
                        preview: c
                            .preview()
                            .clone()
                            .or_dated(ExpenseDate::day_of(time(row.at)?)),
                        at: time(row.at)?,
                        delivery: delivery(
                            &read(self.posts.iter().find(|p| p.seq == row.seq))?.status,
                        )?,
                    };
                    let event = LedgerEvent::of_record(
                        seq,
                        read(DiscordUserId::parse(&row.actor))?,
                        receipt,
                    )?;
                    if kind_name(event.kind()) != row.kind {
                        return Err(invalid());
                    }
                    event
                }
            };
            events.push(event);
        }
        Ok(events)
    }
}
