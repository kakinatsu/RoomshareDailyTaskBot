//! 台帳の一覧と、1件の中身。

use crate::value::{percent, person, text, Amount, Moment, Months, Names, Who};
use roomshare_application::error::invalid_data;
use roomshare_application::record::overview::{
    total, Item, Kind, Overview, Record, Row, Search, Standing, Version,
};
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::{AppResult, Member, Preview, Receipt};
use roomshare_application::settlement::Settlement;
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::{ExpenseDate, ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordStep;
use roomshare_domain::{ExactAmount, MemberId, SettlementId, SettlementTransfer};
use serde::Serialize;

/// 会計メンバーの、今の貸し借り。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Balance {
    pub member: String,
    pub name: String,
    pub active: bool,
    pub amount: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Ledger {
    pub balances: Vec<Balance>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
    Raised {
        before: String,
        after: String,
    },
    Lowered {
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
    /// 精算に入った記録。新しい順。
    pub included: Vec<Included>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Included {
    pub action: Action,
    pub line: Line,
}

pub(crate) fn balances(rows: &[BalanceRow]) -> Vec<Balance> {
    rows.iter()
        .map(|row| Balance {
            member: row.member.id().as_str().into(),
            name: text(row.member.name()),
            active: row.member.is_active(),
            amount: (&row.amount).into(),
        })
        .collect()
}

pub(crate) fn list(
    overview: &Overview,
    balances: Vec<Balance>,
    members: &[Member],
    search: &Search,
) -> AppResult<Ledger> {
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
                    .map(|row| line(row, members))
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
        balances,
        months,
        found,
    })
}

fn month_of(day: ExpenseDate) -> String {
    let day = day.jst_date();
    format!("{:04}-{:02}", day.year, day.month)
}

fn line(row: &Row, members: &[Member]) -> AppResult<Line> {
    let item = match &row.item {
        Item::Record(record) => record_line(record.latest())?,
        Item::Settlement(settlement) => LineItem::Settlement {
            settlement: settlement.id.as_str().into(),
            transfers: transfers(settlement)?,
        },
        Item::Skip(skip) => LineItem::Skip {
            rule: skip.occurrence.rule.get().to_string(),
            title: skip.title.clone(),
            months: Months::of(skip.occurrence).ok_or_else(invalid_data)?,
            actor: Names(members).of_skip(skip),
            at: Moment::of(skip.at).ok_or_else(invalid_data)?,
        },
    };
    Ok(Line {
        day: row.day.to_string(),
        item,
    })
}

fn record_line(receipt: &Receipt) -> AppResult<LineItem> {
    let record = receipt.record().as_str().into();
    let cancelled = receipt.step() == RecordStep::Cancelled;
    Ok(match &receipt.preview {
        Preview::Expense { expense, payer, .. } => LineItem::Expense {
            record,
            title: expense.title().into(),
            months: months(receipt)?,
            payer: text(payer),
            amount: expense.terms().amount().into(),
            cancelled,
        },
        Preview::Adjustment {
            adjustment,
            people: [raised, lowered],
            ..
        } => LineItem::Adjustment {
            record,
            raised: person(raised),
            lowered: person(lowered),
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

fn transfers(settlement: &Settlement) -> AppResult<Vec<Transfer>> {
    let name = |id: &MemberId| {
        settlement
            .plan
            .members
            .iter()
            .find(|m| m.id() == id)
            .map(|m| text(m.name()))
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
    members: &[Member],
) -> AppResult<RecordDetail> {
    let past = overview.occurrences(record);
    let most = past
        .iter()
        .map(|p| &p.amount)
        .max_by(|a, b| a.as_rational().cmp(b.as_rational()))
        .cloned()
        .unwrap_or_else(ExactAmount::zero);
    Ok(RecordDetail {
        day: record.day().to_string(),
        content: content(record.latest(), overview, members)?,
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
            .map(|version| step(version, record, members))
            .collect::<AppResult<_>>()?,
        occurrences: past
            .iter()
            .map(|p| {
                Ok(Occurrence {
                    months: Months::of(p.occurrence).ok_or_else(invalid_data)?,
                    record: p.record.as_str().into(),
                    amount: (&p.amount).into(),
                    percent: percent(&p.amount, &most),
                })
            })
            .collect::<AppResult<_>>()?,
    })
}

fn settled_day(overview: &Overview, id: &SettlementId) -> AppResult<String> {
    overview
        .settlement(id)
        .and_then(|settlement| ExpenseDate::day_of(settlement.at))
        .map(|day| day.to_string())
        .ok_or_else(invalid_data)
}

fn content(receipt: &Receipt, overview: &Overview, members: &[Member]) -> AppResult<Content> {
    Ok(match &receipt.preview {
        Preview::Expense { expense, payer, .. } => Content::Expense {
            title: expense.title().into(),
            months: months(receipt)?,
            payer: text(payer),
            amount: expense.terms().amount().into(),
            split: expense.terms().allocation().method().into(),
            shares: receipt
                .preview
                .expense_lines()?
                .iter()
                .filter(|share| expense.participants().contains(share.person.id()))
                .map(|share| Share {
                    name: person(&share.person),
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
            raised: person(raised),
            lowered: person(lowered),
            amount: adjustment.terms().amount().into(),
            reason: adjustment.reason().into(),
            reference: reference
                .as_ref()
                .map(|r| {
                    let row = overview.started_at(r.original).ok_or_else(invalid_data)?;
                    line(row, members).map(Box::new)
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

impl From<RecordStep> for Action {
    fn from(step: RecordStep) -> Self {
        match step {
            RecordStep::Registered => Self::Registered,
            RecordStep::Corrected => Self::Corrected,
            RecordStep::Cancelled => Self::Cancelled,
        }
    }
}

fn step(version: &Version, record: &Record, members: &[Member]) -> AppResult<Step> {
    let receipt = &version.receipt;
    let change = receipt.change();
    let registered = record
        .versions()
        .next()
        .and_then(|first| ExpenseDate::day_of(first.receipt.at));
    Ok(Step {
        at: Moment::of(receipt.at).ok_or_else(invalid_data)?,
        actor: Names(members).of(version.actor),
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
            changes(&c.before, &receipt.preview, registered)
        }),
    })
}

/// 変わったところ。立替日の指定がない版は、`registered`（最初に登録した日）とみなす。
fn changes(before: &Preview, after: &Preview, registered: Option<ExpenseDate>) -> Vec<Change> {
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
            let day = |date: Option<ExpenseDate>| {
                date.or(registered)
                    .map(|on| on.to_string())
                    .unwrap_or_default()
            };
            let (old_day, new_day) = (day(old.expense_date()), day(new.expense_date()));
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
                    before: text(old_payer),
                    after: text(new_payer),
                }),
                (split(old) != split(new)).then(|| Change::Split {
                    before: split(old),
                    after: split(new),
                }),
            ]
            .into_iter()
            .flatten()
            .chain(share_changes(before, after))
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
                adjustment: old,
                people: [old_raised, old_lowered],
                ..
            },
            Preview::Adjustment {
                adjustment: new,
                people: [new_raised, new_lowered],
                ..
            },
        ) => [
            (old_raised.id() != new_raised.id()).then(|| Change::Raised {
                before: person(old_raised),
                after: person(new_raised),
            }),
            (old_lowered.id() != new_lowered.id()).then(|| Change::Lowered {
                before: person(old_lowered),
                after: person(new_lowered),
            }),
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

fn share_changes(before: &Preview, after: &Preview) -> Vec<Change> {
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
                name: person(p),
                before: (&old).into(),
                after: (&new).into(),
            })
        })
        .collect()
}

pub(crate) fn settlement(
    overview: &Overview,
    settlement: &Settlement,
    balances: Vec<Balance>,
    members: &[Member],
) -> AppResult<SettlementDetail> {
    let mut included = vec![];
    for row in overview.rows() {
        let Item::Record(record) = &row.item else {
            continue;
        };
        for version in record.versions() {
            if version.settled_in.as_ref() == Some(&settlement.id) {
                included.push(Included {
                    action: version.receipt.step().into(),
                    line: Line {
                        day: row.day.to_string(),
                        item: record_line(&version.receipt)?,
                    },
                });
            }
        }
    }
    Ok(SettlementDetail {
        at: Moment::of(settlement.at).ok_or_else(invalid_data)?,
        actor: Names(members).of(roomshare_domain::Actor::Member(settlement.actor)),
        transfers: transfers(settlement)?,
        balances,
        included,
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
