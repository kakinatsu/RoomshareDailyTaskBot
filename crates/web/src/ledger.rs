//! 台帳の一覧と、1件の中身。

use crate::recurring::WaitingBill;
use crate::value::{percent, Amount, Moment, Months, Names, People, Who};
use roomshare_application::error::invalid_data;
use roomshare_application::record::overview::{
    total, Item, Kind, Overview, Record, Row, Search, Standing, Version,
};
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::{AppResult, Preview, Receipt};
use roomshare_application::settlement::Settlement;
use roomshare_domain::billing::BillingRuleNo;
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::{ExpenseDate, ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordStep;
use roomshare_domain::member::DisplayName;
use roomshare_domain::{Actor, ExactAmount, MemberId, SettlementId, SettlementTransfer};
use serde::{Deserialize, Serialize};

/// 会計メンバーの、今の貸し借り。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Balance {
    pub member: String,
    /// 停止中の人には、その状態を添えた名前。
    pub name: String,
    pub active: bool,
    pub amount: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Ledger {
    pub balances: Vec<Balance>,
    /// 金額を待っている定期支払い。
    pub waiting: Vec<WaitingBill>,
    /// 新しい月の順。
    pub months: Vec<Month>,
    /// 探したときだけ、当てはまる有効な立替の件数と合計。
    pub found: Option<Found>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Found {
    pub count: usize,
    pub total: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Month {
    /// `YYYY-MM`。
    pub month: String,
    /// その月の有効な立替の合計。探したときは `null`。
    pub total: Option<Amount>,
    pub rows: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Line {
    /// `YYYY-MM-DD`。
    pub day: String,
    pub item: LineItem,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LineItem {
    Expense {
        record: String,
        title: String,
        months: Option<Months>,
        payer: String,
        amount: Amount,
        cancelled: bool,
    },
    Adjustment {
        record: String,
        raised: String,
        lowered: String,
        amount: Amount,
        cancelled: bool,
    },
    Settlement {
        settlement: String,
        transfers: Vec<Transfer>,
    },
    Skip {
        rule: String,
        title: String,
        months: Months,
        actor: Who,
        at: Moment,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Transfer {
    pub from: String,
    pub to: String,
    pub amount: Amount,
}

/// 立替か残高調整の、1件の中身。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RecordDetail {
    pub day: String,
    pub content: Content,
    pub cancelled: bool,
    pub standing: SettlementState,
    /// 登録から今まで、古い順。
    pub steps: Vec<Step>,
    /// 定期支払いの、これまでの回。新しい順。
    pub occurrences: Vec<Occurrence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Content {
    Expense {
        title: String,
        months: Option<Months>,
        payer: String,
        amount: Amount,
        split: Split,
        shares: Vec<Share>,
        memo: String,
    },
    Adjustment {
        raised: String,
        lowered: String,
        amount: Amount,
        reason: String,
        /// もとにした記録。
        reference: Option<Box<Line>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Share {
    pub name: String,
    pub amount: Amount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Split {
    Equal,
    Ratio,
    Amounts,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SettlementState {
    Open,
    Settled {
        settlement: String,
        day: String,
    },
    /// 精算した後に額が変わり、差額が次の精算に入る。
    DifferenceOpen {
        settlement: String,
        day: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Step {
    pub at: Moment,
    pub actor: Who,
    pub action: Action,
    pub reason: Option<Reason>,
    /// 直前の版から変わったところ。
    pub changes: Vec<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Registered,
    Corrected,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Reason {
    pub choice: Option<ReasonChoice>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ReasonChoice {
    Mistake,
    FullRefund,
    NoCharge,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "field", rename_all = "camelCase")]
pub enum Change {
    Title {
        before: String,
        after: String,
    },
    Amount {
        before: Amount,
        after: Amount,
    },
    Payer {
        before: String,
        after: String,
    },
    Split {
        before: Split,
        after: Split,
    },
    Share {
        name: String,
        before: Amount,
        after: Amount,
    },
    Day {
        before: String,
        after: String,
    },
    Memo {
        before: String,
        after: String,
    },
    /// 残高調整の理由。
    AdjustmentReason {
        before: String,
        after: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Occurrence {
    pub months: Months,
    pub record: String,
    pub amount: Amount,
    /// いちばん多い回を100とした割合。棒の長さに使う。
    pub percent: u8,
}

/// 確定した精算の中身。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SettlementDetail {
    pub at: Moment,
    pub actor: Who,
    pub transfers: Vec<Transfer>,
    /// 今の貸し借り。
    pub balances: Vec<Balance>,
    /// 精算に入った記録。どれも精算したときの内容で、日付の新しい順。
    pub included: Vec<Included>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Included {
    pub action: Action,
    pub line: Line,
}

pub(crate) type Shown<'a> = (&'a MemberId, &'a DisplayName);

pub(crate) fn shown_members(balances: &[BalanceRow]) -> impl Iterator<Item = Shown<'_>> {
    balances.iter().map(|b| (b.member.id(), b.member.name()))
}

/// 一覧の行に名前が出る人。
pub(crate) fn shown_in_line(preview: &Preview) -> Vec<Shown<'_>> {
    match preview {
        Preview::Expense { expense, payer, .. } => vec![(expense.terms().payer(), payer)],
        Preview::Adjustment { people, .. } => people.iter().map(|p| (p.id(), p.name())).collect(),
    }
}

fn shown_in_transfers(settlement: &Settlement) -> impl Iterator<Item = Shown<'_>> {
    let plan = &settlement.plan;
    plan.members
        .iter()
        .filter(|m| {
            plan.transfers
                .iter()
                .any(|t| [t.sender(), t.receiver()].contains(&m.id()))
        })
        .map(|m| (m.id(), m.name()))
}

pub(crate) fn balances(rows: &[BalanceRow], names: &Names<'_>) -> Vec<Balance> {
    rows.iter()
        .map(|row| Balance {
            member: row.member.id().as_str().into(),
            name: names.member(&row.member),
            active: row.member.is_active(),
            amount: (&row.amount).into(),
        })
        .collect()
}

pub(crate) fn list(
    overview: &Overview,
    balance_rows: &[BalanceRow],
    waiting: Vec<WaitingBill>,
    people: &People,
    search: &Search,
) -> AppResult<Ledger> {
    let shown = overview.rows().iter().flat_map(|row| match &row.item {
        Item::Record(record) => shown_in_line(&record.latest().preview),
        Item::Settlement(settlement) => shown_in_transfers(settlement).collect(),
        Item::Skip(_) => vec![],
    });
    let actors = overview.rows().iter().filter_map(|row| match &row.item {
        Item::Skip(skip) => Some(Actor::Member(skip.actor)),
        Item::Record(_) | Item::Settlement(_) => None,
    });
    let names = Names::new(people, shown_members(balance_rows).chain(shown), actors);
    let searching = *search != Search::default();
    let rows: Vec<&Row> = overview
        .rows()
        .iter()
        .filter(|r| search.matches(r))
        .collect();
    let months = rows
        .chunk_by(|a, b| month_of(a.day) == month_of(b.day))
        .filter_map(|rows| rows.first().map(|first| (month_of(first.day), rows)))
        .map(|(month, rows)| {
            Ok(Month {
                month,
                total: (!searching).then(|| (&total(rows.iter().copied()).1).into()),
                rows: rows
                    .iter()
                    .map(|row| line(row, &names))
                    .collect::<AppResult<_>>()?,
            })
        })
        .collect::<AppResult<_>>()?;
    let found = searching.then(|| {
        let (count, sum) = total(rows.iter().copied());
        Found {
            count,
            total: (&sum).into(),
        }
    });
    Ok(Ledger {
        balances: balances(balance_rows, &names),
        waiting,
        months,
        found,
    })
}

fn month_of(day: ExpenseDate) -> String {
    let day = day.jst_date();
    format!("{:04}-{:02}", day.year, day.month)
}

pub(crate) fn line(row: &Row, names: &Names<'_>) -> AppResult<Line> {
    let item = match &row.item {
        Item::Record(record) => record_line(record.latest(), names)?,
        Item::Settlement(settlement) => LineItem::Settlement {
            settlement: settlement.id.as_str().into(),
            transfers: transfers(settlement, names)?,
        },
        Item::Skip(skip) => LineItem::Skip {
            rule: skip.occurrence.rule.get().to_string(),
            title: skip.title.clone(),
            months: Months::of(skip.occurrence).ok_or_else(invalid_data)?,
            actor: names.who(Actor::Member(skip.actor)),
            at: Moment::of(skip.at).ok_or_else(invalid_data)?,
        },
    };
    Ok(Line {
        day: row.day.to_string(),
        item,
    })
}

fn record_line(receipt: &Receipt, names: &Names<'_>) -> AppResult<LineItem> {
    let record = receipt.record().as_str().into();
    let cancelled = receipt.step() == RecordStep::Cancelled;
    Ok(match &receipt.preview {
        Preview::Expense { expense, payer, .. } => LineItem::Expense {
            record,
            title: expense.title().into(),
            months: months(receipt)?,
            payer: names.of(expense.terms().payer(), payer),
            amount: expense.terms().amount().into(),
            cancelled,
        },
        Preview::Adjustment {
            adjustment,
            people: [raised, lowered],
            ..
        } => LineItem::Adjustment {
            record,
            raised: names.person(raised),
            lowered: names.person(lowered),
            amount: adjustment.terms().amount().into(),
            cancelled,
        },
    })
}

fn months(receipt: &Receipt) -> AppResult<Option<Months>> {
    receipt
        .recurring
        .map(|occurrence| Months::of(occurrence).ok_or_else(invalid_data))
        .transpose()
}

fn transfers(settlement: &Settlement, names: &Names<'_>) -> AppResult<Vec<Transfer>> {
    let name = |id: &MemberId| {
        settlement
            .plan
            .members
            .iter()
            .find(|m| m.id() == id)
            .map(|m| names.of(m.id(), m.name()))
            .ok_or_else(invalid_data)
    };
    settlement
        .plan
        .transfers
        .iter()
        .map(|t: &SettlementTransfer| {
            Ok(Transfer {
                from: name(t.sender())?,
                to: name(t.receiver())?,
                amount: t.amount().into(),
            })
        })
        .collect()
}

pub(crate) fn record(
    overview: &Overview,
    record: &Record,
    people: &People,
) -> AppResult<RecordDetail> {
    let shown = record
        .versions()
        .flat_map(|v| v.receipt.preview.people())
        .map(|p| (p.id(), p.name()));
    let names = Names::new(people, shown, record.versions().map(|v| v.actor));
    Ok(RecordDetail {
        day: record.day().to_string(),
        content: content(record.latest(), overview, &names)?,
        cancelled: record.is_cancelled(),
        standing: match record.standing() {
            Standing::Open => SettlementState::Open,
            Standing::Settled(id) => SettlementState::Settled {
                day: settled_day(overview, &id)?,
                settlement: id.as_str().into(),
            },
            Standing::DifferenceOpen(id) => SettlementState::DifferenceOpen {
                day: settled_day(overview, &id)?,
                settlement: id.as_str().into(),
            },
        },
        steps: record
            .versions()
            .map(|version| step(version, record, &names))
            .collect::<AppResult<_>>()?,
        occurrences: match record.latest().recurring {
            Some(occurrence) => occurrences(overview, occurrence.rule)?,
            None => vec![],
        },
    })
}

/// 定期支払いの、これまでの回。
pub(crate) fn occurrences(overview: &Overview, rule: BillingRuleNo) -> AppResult<Vec<Occurrence>> {
    let past = overview.occurrences(rule);
    let most = past
        .iter()
        .map(|p| &p.amount)
        .max_by(|a, b| a.as_rational().cmp(b.as_rational()))
        .cloned()
        .unwrap_or_else(ExactAmount::zero);
    past.iter()
        .map(|p| {
            Ok(Occurrence {
                months: Months::of(p.occurrence).ok_or_else(invalid_data)?,
                record: p.record.as_str().into(),
                amount: (&p.amount).into(),
                percent: percent(&p.amount, &most),
            })
        })
        .collect()
}

fn settled_day(overview: &Overview, id: &SettlementId) -> AppResult<String> {
    overview
        .settlement(id)
        .and_then(|settlement| ExpenseDate::day_of(settlement.at))
        .map(|day| day.to_string())
        .ok_or_else(invalid_data)
}

fn content(receipt: &Receipt, overview: &Overview, names: &Names<'_>) -> AppResult<Content> {
    Ok(match &receipt.preview {
        Preview::Expense { expense, payer, .. } => Content::Expense {
            title: expense.title().into(),
            months: months(receipt)?,
            payer: names.of(expense.terms().payer(), payer),
            amount: expense.terms().amount().into(),
            split: expense.terms().allocation().method().into(),
            shares: receipt
                .preview
                .expense_lines()?
                .iter()
                .filter(|share| expense.participants().contains(share.person.id()))
                .map(|share| Share {
                    name: names.person(&share.person),
                    amount: (&share.share).into(),
                })
                .collect(),
            memo: expense.description().into(),
        },
        Preview::Adjustment {
            adjustment,
            reference,
            people: [raised, lowered],
        } => Content::Adjustment {
            raised: names.person(raised),
            lowered: names.person(lowered),
            amount: adjustment.terms().amount().into(),
            reason: adjustment.reason().into(),
            reference: reference
                .as_ref()
                .map(|r| {
                    let row = overview.started_at(r.original).ok_or_else(invalid_data)?;
                    line(row, names).map(Box::new)
                })
                .transpose()?,
        },
    })
}

impl From<SplitMethod> for Split {
    fn from(method: SplitMethod) -> Self {
        match method {
            SplitMethod::Share(ShareSplit::Equal) => Self::Equal,
            SplitMethod::Share(ShareSplit::Ratio) => Self::Ratio,
            SplitMethod::Amounts => Self::Amounts,
        }
    }
}

impl From<Split> for SplitMethod {
    fn from(split: Split) -> Self {
        match split {
            Split::Equal => Self::Share(ShareSplit::Equal),
            Split::Ratio => Self::Share(ShareSplit::Ratio),
            Split::Amounts => Self::Amounts,
        }
    }
}

impl From<RecordStep> for Action {
    fn from(step: RecordStep) -> Self {
        match step {
            RecordStep::Registered => Self::Registered,
            RecordStep::Corrected => Self::Corrected,
            RecordStep::Cancelled => Self::Cancelled,
        }
    }
}

fn step(version: &Version, record: &Record, names: &Names<'_>) -> AppResult<Step> {
    let receipt = &version.receipt;
    let change = receipt.change();
    Ok(Step {
        at: Moment::of(receipt.at).ok_or_else(invalid_data)?,
        actor: names.who(version.actor),
        action: receipt.step().into(),
        reason: change
            .filter(|c| c.reason.preset.is_some() || !c.reason.text.trim().is_empty())
            .map(|c| Reason {
                choice: c.reason.preset.map(|preset| match preset {
                    ReasonPreset::Mistake => ReasonChoice::Mistake,
                    ReasonPreset::FullRefund => ReasonChoice::FullRefund,
                    ReasonPreset::NoCharge => ReasonChoice::NoCharge,
                    ReasonPreset::Other => ReasonChoice::Other,
                }),
                text: c.reason.text.clone(),
            }),
        changes: change.map_or_else(Vec::new, |c| {
            changes(&c.before, &receipt.preview, record, names)
        }),
    })
}

fn changes(before: &Preview, after: &Preview, record: &Record, names: &Names<'_>) -> Vec<Change> {
    match (before, after) {
        (
            Preview::Expense {
                expense: old,
                payer: old_payer,
                ..
            },
            Preview::Expense {
                expense: new,
                payer: new_payer,
                ..
            },
        ) => {
            let day = |preview| record.day_of(preview).to_string();
            let (old_day, new_day) = (day(before), day(after));
            let split = |e: &roomshare_domain::expense::Expense| -> Split {
                e.terms().allocation().method().into()
            };
            [
                (old.title() != new.title()).then(|| Change::Title {
                    before: old.title().into(),
                    after: new.title().into(),
                }),
                (old.terms().amount() != new.terms().amount()).then(|| Change::Amount {
                    before: old.terms().amount().into(),
                    after: new.terms().amount().into(),
                }),
                (old.terms().payer() != new.terms().payer()).then(|| Change::Payer {
                    before: names.of(old.terms().payer(), old_payer),
                    after: names.of(new.terms().payer(), new_payer),
                }),
                (split(old) != split(new)).then(|| Change::Split {
                    before: split(old),
                    after: split(new),
                }),
            ]
            .into_iter()
            .flatten()
            .chain(share_changes(before, after, names))
            .chain(
                [
                    (old_day != new_day).then_some(Change::Day {
                        before: old_day,
                        after: new_day,
                    }),
                    (old.description() != new.description()).then(|| Change::Memo {
                        before: old.description().into(),
                        after: new.description().into(),
                    }),
                ]
                .into_iter()
                .flatten(),
            )
            .collect()
        }
        (
            Preview::Adjustment {
                adjustment: old, ..
            },
            Preview::Adjustment {
                adjustment: new, ..
            },
        ) => [
            (old.terms().amount() != new.terms().amount()).then(|| Change::Amount {
                before: old.terms().amount().into(),
                after: new.terms().amount().into(),
            }),
            (old.reason() != new.reason()).then(|| Change::AdjustmentReason {
                before: old.reason().into(),
                after: new.reason().into(),
            }),
        ]
        .into_iter()
        .flatten()
        .collect(),
        (Preview::Expense { .. }, Preview::Adjustment { .. })
        | (Preview::Adjustment { .. }, Preview::Expense { .. }) => vec![],
    }
}

fn share_changes(before: &Preview, after: &Preview, names: &Names<'_>) -> Vec<Change> {
    let mut people = after.people();
    for person in before.people() {
        if !people.iter().any(|p| p.id() == person.id()) {
            people.push(person);
        }
    }
    people
        .into_iter()
        .filter_map(|p| {
            let (old, new) = (before.share_of(p.id()), after.share_of(p.id()));
            (old != new).then(|| Change::Share {
                name: names.person(p),
                before: (&old).into(),
                after: (&new).into(),
            })
        })
        .collect()
}

pub(crate) fn settlement(
    overview: &Overview,
    settlement: &Settlement,
    balance_rows: &[BalanceRow],
    people: &People,
) -> AppResult<SettlementDetail> {
    let versions = overview.settled_in(&settlement.id);
    let shown = shown_members(balance_rows)
        .chain(shown_in_transfers(settlement))
        .chain(
            versions
                .iter()
                .flat_map(|(_, version)| shown_in_line(&version.receipt.preview)),
        );
    let actor = Actor::Member(settlement.actor);
    let names = Names::new(people, shown, [actor]);
    Ok(SettlementDetail {
        at: Moment::of(settlement.at).ok_or_else(invalid_data)?,
        actor: names.who(actor),
        transfers: transfers(settlement, &names)?,
        balances: balances(balance_rows, &names),
        included: versions
            .into_iter()
            .map(|(day, version)| {
                Ok(Included {
                    action: version.receipt.step().into(),
                    line: Line {
                        day: day.to_string(),
                        item: record_line(&version.receipt, &names)?,
                    },
                })
            })
            .collect::<AppResult<_>>()?,
    })
}

/// アドレスの `?` の後ろを、探し方に読む。読めない値があれば `None`。
pub(crate) fn search(query: &str) -> Option<Search> {
    let mut search = Search::default();
    for (name, value) in form_urlencoded::parse(query.as_bytes()) {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match name.as_ref() {
            "title" => search.title = Some(value.into()),
            "kind" => {
                search.kind = Some(match value {
                    "recurring" => Kind::Recurring,
                    "other" => Kind::OtherExpense,
                    "settlement" => Kind::SettlementOrAdjustment,
                    _unknown => return None,
                });
            }
            "payer" => search.payer = Some(MemberId::parse(value).ok()?),
            "from" => search.from = Some(ExpenseDate::parse(value)?),
            "to" => search.to = Some(ExpenseDate::parse(value)?),
            _unknown => return None,
        }
    }
    Some(search)
}

#[cfg(test)]
mod tests;
