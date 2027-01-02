//! 台帳を、立替と残高調整は1件につき1行（今の内容）にして、日付の新しい順に並べる。

use crate::billing::BillingSkip;
use crate::error::invalid_data;
use crate::ledger::{EventBody, LedgerEvent};
use crate::record::{AppResult, Deltas, Preview, Receipt, ReceiptKind};
use crate::settlement::Settlement;
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo};
use roomshare_domain::expense::ExpenseDate;
use roomshare_domain::ledger::{RecordKey, RecordStep};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, ExactAmount, MemberId, SettlementId};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// 記録（立替か残高調整）の1つの版。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub seq: EventSeq,
    pub actor: Actor,
    pub receipt: Receipt,
    /// この版の増減が入った精算。
    pub settled_in: Option<SettlementId>,
}

impl Version {
    fn deltas(&self) -> Deltas {
        match &self.receipt.kind {
            ReceiptKind::Registered { .. } => self.receipt.preview.deltas(),
            ReceiptKind::Changed { delta, .. } => delta.clone(),
        }
    }
}

/// 記録の精算の状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    Open,
    Settled(SettlementId),
    /// 精算した後に額が変わり、差額が次の精算に入る。
    DifferenceOpen(SettlementId),
}

/// 立替か残高調整の1件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    first: Version,
    later: Vec<Version>,
    /// 最初に登録した日。
    registered: ExpenseDate,
}

impl Record {
    fn new(first: Version, later: Vec<Version>) -> AppResult<Self> {
        Ok(Self {
            registered: ExpenseDate::day_of(first.receipt.at).ok_or_else(invalid_data)?,
            first,
            later,
        })
    }

    fn head(&self) -> &Version {
        self.later.last().unwrap_or(&self.first)
    }

    pub fn latest(&self) -> &Receipt {
        &self.head().receipt
    }

    /// 今の版のイベント。
    pub fn latest_seq(&self) -> EventSeq {
        self.head().seq
    }

    /// 登録から今まで、古い順。
    pub fn versions(&self) -> impl Iterator<Item = &Version> {
        std::iter::once(&self.first).chain(&self.later)
    }

    /// 立替なら立替日、残高調整なら登録した日。
    pub fn day(&self) -> ExpenseDate {
        self.day_of(&self.latest().preview)
    }

    /// `preview` の内容だったときの日付。立替日の指定がなければ、最初に登録した日とみなす。
    pub fn day_of(&self, preview: &Preview) -> ExpenseDate {
        preview.expense_date().unwrap_or(self.registered)
    }

    pub fn is_cancelled(&self) -> bool {
        self.latest().step() == RecordStep::Cancelled
    }

    pub fn standing(&self) -> Standing {
        let mut open: BTreeMap<MemberId, ExactAmount> = BTreeMap::new();
        for version in self.versions().filter(|v| v.settled_in.is_none()) {
            for (member, amount) in version.deltas() {
                let sum = open.entry(member).or_insert_with(ExactAmount::zero);
                *sum = sum.plus(&amount);
            }
        }
        // 額が動かない訂正も精算の対象になるので、額が動いた版の精算を選ぶ。
        let moved = |v: &&Version| v.deltas().iter().any(|(_, amount)| !amount.is_zero());
        let settled = || self.versions().filter(|v| v.settled_in.is_some());
        let settlement = settled()
            .filter(moved)
            .last()
            .or_else(|| settled().next())
            .and_then(|v| v.settled_in.as_ref());
        match settlement {
            None => Standing::Open,
            Some(id) if open.values().all(ExactAmount::is_zero) => Standing::Settled(id.clone()),
            Some(id) => Standing::DifferenceOpen(id.clone()),
        }
    }

    /// 取り消していない立替の総額。残高調整と、取り消した立替では `None`。
    pub fn valid_expense(&self) -> Option<ExactAmount> {
        match &self.latest().preview {
            Preview::Expense { expense, .. } if !self.is_cancelled() => {
                Some(ExactAmount::from_yen(expense.terms().amount()))
            }
            Preview::Expense { .. } | Preview::Adjustment { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Record(Box<Record>),
    Settlement(Box<Settlement>),
    Skip(BillingSkip),
}

/// 台帳の一覧の1行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub day: ExpenseDate,
    pub item: Item,
}

impl Row {
    fn new(item: Item) -> AppResult<Self> {
        let day_of = |at: Timestamp| ExpenseDate::day_of(at).ok_or_else(invalid_data);
        let day = match &item {
            Item::Record(record) => record.day(),
            Item::Settlement(settlement) => day_of(settlement.at)?,
            Item::Skip(skip) => day_of(skip.at)?,
        };
        Ok(Self { day, item })
    }

    /// 同じ日の中の、記録した順。
    fn order(&self) -> (u64, u8, u64) {
        match &self.item {
            Item::Record(record) => (record.first.seq.get(), 0, 0),
            Item::Settlement(settlement) => (settlement.seq.get(), 0, 0),
            Item::Skip(skip) => (skip.after.map_or(0, EventSeq::get), 1, skip.order),
        }
    }

    pub fn valid_expense(&self) -> Option<ExactAmount> {
        match &self.item {
            Item::Record(record) => record.valid_expense(),
            Item::Settlement(_) | Item::Skip(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 定期支払いの立替と、請求なし。
    Recurring,
    OtherExpense,
    SettlementOrAdjustment,
}

/// 台帳の探し方。決めた条件をすべて満たす行を出す。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Search {
    /// 件名に含まれる文字。大文字と小文字は区別しない。
    pub title: Option<String>,
    pub kind: Option<Kind>,
    pub payer: Option<MemberId>,
    pub from: Option<ExpenseDate>,
    pub to: Option<ExpenseDate>,
}

impl Search {
    pub fn matches(&self, row: &Row) -> bool {
        let (kind, title, payer) = match &row.item {
            Item::Settlement(_) => (Kind::SettlementOrAdjustment, None, None),
            Item::Skip(skip) => (Kind::Recurring, Some(skip.title.as_str()), None),
            Item::Record(record) => match &record.latest().preview {
                Preview::Adjustment { .. } => (Kind::SettlementOrAdjustment, None, None),
                Preview::Expense { expense, .. } => (
                    if record.latest().recurring.is_some() {
                        Kind::Recurring
                    } else {
                        Kind::OtherExpense
                    },
                    Some(expense.title()),
                    Some(expense.terms().payer()),
                ),
            },
        };
        self.kind.is_none_or(|wanted| wanted == kind)
            && self
                .payer
                .as_ref()
                .is_none_or(|wanted| payer == Some(wanted))
            && self.from.is_none_or(|from| from <= row.day)
            && self.to.is_none_or(|to| row.day <= to)
            && self.title.as_ref().is_none_or(|wanted| {
                title.is_some_and(|title| title.to_lowercase().contains(&wanted.to_lowercase()))
            })
    }
}

/// 定期支払いの、ある回の立替。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastOccurrence<'a> {
    pub occurrence: BillingOccurrence,
    pub record: &'a RecordKey,
    pub amount: ExactAmount,
}

/// 台帳の全体。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    /// 日付の新しい順。同じ日の中では、記録の新しい順。
    rows: Vec<Row>,
}

impl Overview {
    pub fn new(events: Vec<LedgerEvent>, skips: Vec<BillingSkip>) -> AppResult<Self> {
        let settled: BTreeMap<EventSeq, SettlementId> = events
            .iter()
            .filter_map(LedgerEvent::settled)
            .flat_map(|s| s.plan.targets.iter().map(|seq| (*seq, s.id.clone())))
            .collect();
        let mut records: BTreeMap<RecordKey, (Version, Vec<Version>)> = BTreeMap::new();
        let mut items: Vec<Item> = skips.into_iter().map(Item::Skip).collect();
        for event in events {
            let (seq, actor) = (event.seq(), event.actor());
            match event.into_body() {
                EventBody::Settlement(settlement) => items.push(Item::Settlement(settlement)),
                EventBody::Record(receipt) => {
                    let key = receipt.record().clone();
                    let version = Version {
                        seq,
                        actor,
                        receipt: *receipt,
                        settled_in: settled.get(&seq).cloned(),
                    };
                    if let Some((_, later)) = records.get_mut(&key) {
                        later.push(version);
                    } else {
                        records.insert(key, (version, vec![]));
                    }
                }
            }
        }
        for (first, later) in records.into_values() {
            items.push(Item::Record(Box::new(Record::new(first, later)?)));
        }
        let mut rows = items
            .into_iter()
            .map(Row::new)
            .collect::<AppResult<Vec<_>>>()?;
        rows.sort_by_key(|row| Reverse((row.day, row.order())));
        Ok(Self { rows })
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn record(&self, key: &RecordKey) -> Option<&Record> {
        self.records().find(|r| r.latest().record() == key)
    }

    pub fn settlement(&self, id: &SettlementId) -> Option<&Settlement> {
        self.rows.iter().find_map(|row| match &row.item {
            Item::Settlement(settlement) if settlement.id == *id => Some(&**settlement),
            Item::Settlement(_) | Item::Record(_) | Item::Skip(_) => None,
        })
    }

    /// 精算に入った版と、その版の内容での日付。日付の新しい順。
    pub fn settled_in(&self, id: &SettlementId) -> Vec<(ExpenseDate, &Version)> {
        let mut versions: Vec<_> = self
            .records()
            .flat_map(|record| {
                record
                    .versions()
                    .map(|v| (record.day_of(&v.receipt.preview), v))
            })
            .filter(|(_, version)| version.settled_in.as_ref() == Some(id))
            .collect();
        versions.sort_by_key(|(day, version)| Reverse((*day, version.seq)));
        versions
    }

    /// `seq` のイベントで登録した記録か、確定した精算の行。
    pub fn started_at(&self, seq: EventSeq) -> Option<&Row> {
        self.rows.iter().find(|row| match &row.item {
            Item::Record(record) => record.first.seq == seq,
            Item::Settlement(settlement) => settlement.seq == seq,
            Item::Skip(_) => false,
        })
    }

    /// 同じ定期支払いの、取り消していない立替。請求月の新しい順。
    pub fn occurrences(&self, rule: BillingRuleNo) -> Vec<PastOccurrence<'_>> {
        let mut past: Vec<_> = self
            .records()
            .filter_map(|record| {
                Some(PastOccurrence {
                    occurrence: record.latest().recurring.filter(|o| o.rule == rule)?,
                    record: record.latest().record(),
                    amount: record.valid_expense()?,
                })
            })
            .collect();
        past.sort_by_key(|p| Reverse(p.occurrence.month));
        past
    }

    /// 請求回の立替。取り消して登録し直していれば、新しいほう。
    pub fn occurrence(&self, rule: BillingRuleNo, month: BillingMonth) -> Option<&Record> {
        self.records()
            .filter(|record| {
                record
                    .latest()
                    .recurring
                    .is_some_and(|o| o.rule == rule && o.month == month)
            })
            .max_by_key(|record| record.first.seq)
    }

    /// 請求回を請求なしにした、いちばん新しい操作。
    pub fn skip(&self, rule: BillingRuleNo, month: BillingMonth) -> Option<&BillingSkip> {
        self.rows
            .iter()
            .filter_map(|row| match &row.item {
                Item::Skip(skip)
                    if skip.occurrence.rule == rule && skip.occurrence.month == month =>
                {
                    Some(skip)
                }
                Item::Skip(_) | Item::Record(_) | Item::Settlement(_) => None,
            })
            .max_by_key(|skip| skip.order)
    }

    fn records(&self) -> impl Iterator<Item = &Record> {
        self.rows.iter().filter_map(|row| match &row.item {
            Item::Record(record) => Some(&**record),
            Item::Settlement(_) | Item::Skip(_) => None,
        })
    }
}

/// 有効な立替の件数と合計。
pub fn total<'a>(rows: impl IntoIterator<Item = &'a Row>) -> (usize, ExactAmount) {
    rows.into_iter()
        .filter_map(Row::valid_expense)
        .fold((0, ExactAmount::zero()), |(count, sum), amount| {
            (count.saturating_add(1), sum.plus(&amount))
        })
}

#[cfg(test)]
mod tests;
