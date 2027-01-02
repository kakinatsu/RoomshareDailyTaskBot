//! 定期支払いの表と、1回分・設定の中身。

use crate::bill::{self, BillEntry};
use crate::ledger::{occurrences, Occurrence as Past, Split};
use crate::value::{Amount, Moment, Months, Names, People, Who};
use roomshare_application::billing::entry::Target;
use roomshare_application::billing::table::{
    columns, total, Billings, Occurrence, Plan, Row, Status,
};
use roomshare_application::billing::{BillingKind, BillingTerms};
use roomshare_application::error::invalid_data;
use roomshare_application::record::{AppResult, Member, Preview};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo, ScheduledOccurrence};
use roomshare_domain::expense::SplitMethod;
use roomshare_domain::member::DisplayName;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, MemberId};
use serde::Serialize;

/// 金額を待っている回。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WaitingBill {
    pub rule: String,
    pub title: String,
    pub months: Months,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RecurringTable {
    /// 見ている月（`YYYY-MM`）。
    pub month: String,
    pub previous: Option<String>,
    pub next: Option<String>,
    pub columns: Vec<Column>,
    pub rows: Vec<RecurringRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Column {
    pub month: String,
    /// この月から始まる回の、登録した立替の合計。
    pub total: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RecurringRow {
    pub rule: String,
    pub title: String,
    pub payer: String,
    /// 何か月ごとか。
    pub interval: u32,
    /// 列と同じ順。回のない月は `null`。
    pub cells: Vec<Option<Cell>>,
    /// 見ている月の回より前で、いちばん新しい登録済みの回。
    pub last: Option<LastTime>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Cell {
    pub months: Months,
    /// この列の月から始まる回か。前の月から続く回なら `false`。
    pub starts: bool,
    pub status: OccurrenceStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OccurrenceStatus {
    Scheduled {
        day: String,
        automatic: bool,
    },
    Waiting,
    Registered {
        record: String,
        amount: Amount,
    },
    NoCharge,
    Cancelled,
    /// 立替がないまま設定が終わり、もう登録できない。
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct LastTime {
    pub months: Months,
    pub amount: Amount,
    /// 見ている月の回と同じ額か。
    pub same: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct OccurrenceDetail {
    pub title: String,
    pub months: Months,
    /// 予定日。
    pub day: String,
    pub status: OccurrenceStatus,
    pub terms: Terms,
    /// 請求なしにした操作。
    pub skip: Option<SkipStep>,
    /// 取り消した立替。
    pub cancelled: Option<String>,
    pub occurrences: Vec<Past>,
    /// この回でできること。なければ `null`。
    pub entry: Option<BillEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SkipStep {
    pub actor: Who,
    pub at: Moment,
}

/// 定期支払いの設定。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RuleDetail {
    /// `R-1` の形の番号。
    pub number: String,
    pub title: String,
    pub terms: Terms,
    pub interval: u32,
    /// 最初の回。
    pub first: Planned,
    pub next: Option<Planned>,
    /// 終了していれば、最後に扱う回。
    pub ending: Option<Months>,
    pub occurrences: Vec<Past>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Planned {
    pub months: Months,
    pub day: String,
}

/// 設定で決めた、いつもの内容。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Terms {
    /// 予定日に自動で登録するか。しなければ、毎回金額を入れる。
    pub automatic: bool,
    pub payer: String,
    /// 自動で登録する額。
    pub amount: Option<Amount>,
    pub split: Split,
    pub shares: Vec<TermShare>,
    pub memo: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TermShare {
    pub name: String,
    pub amount: Option<Amount>,
    pub ratio: Option<String>,
}

impl Planned {
    pub(crate) fn of(occurrence: ScheduledOccurrence) -> Option<Self> {
        Some(Self {
            months: Months {
                first: occurrence.month.to_string(),
                last: occurrence.last_month.to_string(),
            },
            day: day(occurrence.at).ok()?,
        })
    }
}

fn number(plan: &Plan) -> String {
    plan.rule.no.get().to_string()
}

fn day(at: Timestamp) -> AppResult<String> {
    let date = at.jst_datetime().ok_or_else(invalid_data)?.date;
    Ok(format!(
        "{:04}-{:02}-{:02}",
        date.year, date.month, date.day
    ))
}

fn months_of(plan: &Plan, month: BillingMonth) -> AppResult<Months> {
    plan.rule
        .occurrence(month)
        .ok()
        .and_then(Months::of)
        .ok_or_else(invalid_data)
}

/// 設定に出る人は、会計メンバーの今の名前で示す。
fn member<'a>(members: &'a [Member], id: &str) -> AppResult<(&'a MemberId, &'a DisplayName)> {
    members
        .iter()
        .find(|m| m.id().as_str() == id)
        .map(|m| (m.id(), m.name()))
        .ok_or_else(invalid_data)
}

pub(crate) fn waiting(billings: &Billings<'_>) -> AppResult<Vec<WaitingBill>> {
    billings
        .waiting()?
        .into_iter()
        .map(|(plan, occurrence)| {
            Ok(WaitingBill {
                rule: number(plan),
                title: plan.rule.terms.form().title,
                months: Months::of(occurrence.id).ok_or_else(invalid_data)?,
            })
        })
        .collect()
}

pub(crate) fn table(
    billings: &Billings<'_>,
    people: &People,
    month: BillingMonth,
) -> AppResult<RecurringTable> {
    let shown = columns(month).map_err(|_| invalid_data())?;
    let rows = billings.rows(&shown)?;
    let payers = rows
        .iter()
        .map(|row| member(&people.members, &row.plan.rule.terms.form().payer))
        .collect::<AppResult<Vec<_>>>()?;
    let names = Names::new(people, payers.iter().copied(), []);
    Ok(RecurringTable {
        month: month.to_string(),
        previous: month.back(1).ok().map(|m| m.to_string()),
        next: month.advance(1).ok().map(|m| m.to_string()),
        columns: shown
            .iter()
            .enumerate()
            .map(|(at, month)| Column {
                month: month.to_string(),
                total: (&total(&rows, at, *month)).into(),
            })
            .collect(),
        rows: rows
            .iter()
            .zip(&payers)
            .map(|(row, (id, name))| {
                Ok(RecurringRow {
                    rule: number(row.plan),
                    title: row.plan.rule.terms.form().title,
                    payer: names.of(id, name),
                    interval: row.plan.rule.terms.schedule().interval.get(),
                    cells: row
                        .cells
                        .iter()
                        .zip(&shown)
                        .map(|(cell, month)| {
                            cell.as_ref()
                                .map(|o| self::cell(row, o, *month))
                                .transpose()
                        })
                        .collect::<AppResult<_>>()?,
                    last: last(billings, row, &shown, month)?,
                })
            })
            .collect::<AppResult<_>>()?,
    })
}

fn cell(row: &Row<'_>, occurrence: &Occurrence<'_>, column: BillingMonth) -> AppResult<Cell> {
    Ok(Cell {
        months: Months::of(occurrence.id).ok_or_else(invalid_data)?,
        starts: occurrence.id.month == column,
        status: status(row.plan, occurrence)?,
    })
}

fn last(
    billings: &Billings<'_>,
    row: &Row<'_>,
    shown: &[BillingMonth],
    month: BillingMonth,
) -> AppResult<Option<LastTime>> {
    let current = shown
        .iter()
        .zip(&row.cells)
        .find(|(column, _)| **column == month)
        .and_then(|(_, cell)| cell.as_ref());
    let start = current.map_or(month, |o| o.id.month);
    billings
        .overview
        .occurrences(row.plan.rule.no)
        .into_iter()
        .find(|past| past.occurrence.month < start)
        .map(|past| {
            Ok(LastTime {
                months: Months::of(past.occurrence).ok_or_else(invalid_data)?,
                amount: (&past.amount).into(),
                same: current.and_then(Occurrence::amount).as_ref() == Some(&past.amount),
            })
        })
        .transpose()
}

fn status(plan: &Plan, occurrence: &Occurrence<'_>) -> AppResult<OccurrenceStatus> {
    Ok(match occurrence.status {
        Status::Scheduled => OccurrenceStatus::Scheduled {
            day: day(occurrence.scheduled.at)?,
            automatic: is_automatic(&plan.rule.terms),
        },
        Status::Waiting => OccurrenceStatus::Waiting,
        Status::Registered(record) => OccurrenceStatus::Registered {
            record: record.latest().record().as_str().into(),
            amount: (&occurrence.amount().ok_or_else(invalid_data)?).into(),
        },
        Status::NoCharge => OccurrenceStatus::NoCharge,
        Status::Cancelled => OccurrenceStatus::Cancelled,
        Status::Closed => OccurrenceStatus::Closed,
    })
}

fn is_automatic(terms: &BillingTerms) -> bool {
    match terms.kind() {
        BillingKind::Fixed => true,
        BillingKind::Variable => false,
    }
}

/// 設定の内容に出る人。
fn parties<'a>(
    plan: &Plan,
    members: &'a [Member],
) -> AppResult<Vec<(&'a MemberId, &'a DisplayName)>> {
    let form = plan.rule.terms.form();
    std::iter::once(&form.payer)
        .chain(&form.participants)
        .map(|id| member(members, id))
        .collect()
}

fn terms(plan: &Plan, members: &[Member], names: &Names<'_>) -> AppResult<Terms> {
    let form = plan.rule.terms.form();
    let name = |id: &str| member(members, id).map(|(id, name)| names.of(id, name));
    let (amount, lines) = match &plan.rule.terms {
        BillingTerms::Fixed(fixed) => {
            let preview = fixed.preview();
            let amount = match &preview {
                Preview::Expense { expense, .. } => expense.terms().amount().into(),
                Preview::Adjustment { .. } => return Err(invalid_data()),
            };
            (Some(amount), preview.expense_lines()?)
        }
        BillingTerms::Variable(_) => (None, vec![]),
    };
    let split = form.split.ok_or_else(invalid_data)?;
    Ok(Terms {
        automatic: is_automatic(&plan.rule.terms),
        payer: name(&form.payer)?,
        amount,
        split: split.into(),
        shares: form
            .participants
            .iter()
            .map(|id| {
                Ok(TermShare {
                    name: name(id)?,
                    amount: lines
                        .iter()
                        .find(|line| line.person.id().as_str() == id)
                        .map(|line| (&line.share).into()),
                    ratio: match split {
                        SplitMethod::Share(_) => form.ratios.get(id).cloned(),
                        SplitMethod::Amounts => None,
                    },
                })
            })
            .collect::<AppResult<_>>()?,
        memo: form.description,
    })
}

pub(crate) fn occurrence(
    billings: &Billings<'_>,
    people: &People,
    rule: BillingRuleNo,
    month: BillingMonth,
    members_version: u64,
) -> AppResult<Option<OccurrenceDetail>> {
    let Some(plan) = billings.plan(rule) else {
        return Ok(None);
    };
    let Some(occurrence) = billings.starting(plan, month)? else {
        return Ok(None);
    };
    let actors = occurrence.skip.map(|skip| Actor::Member(skip.actor));
    let names = Names::new(people, parties(plan, &people.members)?, actors);
    Ok(Some(OccurrenceDetail {
        title: plan.rule.terms.form().title,
        months: Months::of(occurrence.id).ok_or_else(invalid_data)?,
        day: day(occurrence.scheduled.at)?,
        status: status(plan, &occurrence)?,
        terms: terms(plan, &people.members, &names)?,
        skip: occurrence
            .skip
            .map(|skip| -> AppResult<_> {
                Ok(SkipStep {
                    actor: names.who(Actor::Member(skip.actor)),
                    at: Moment::of(skip.at).ok_or_else(invalid_data)?,
                })
            })
            .transpose()?,
        cancelled: occurrence
            .record
            .filter(|record| record.is_cancelled())
            .map(|record| record.latest().record().as_str().into()),
        occurrences: occurrences(billings.overview, rule)?,
        entry: bill::start(
            &Target::of(billings, plan, &occurrence),
            members_version,
            people,
        )?,
    }))
}

pub(crate) fn rule(
    billings: &Billings<'_>,
    people: &People,
    rule: BillingRuleNo,
) -> AppResult<Option<RuleDetail>> {
    let Some(plan) = billings.plan(rule) else {
        return Ok(None);
    };
    let names = Names::new(people, parties(plan, &people.members)?, []);
    let schedule = plan.rule.terms.schedule();
    let planned = |one: ScheduledOccurrence| Planned::of(one).ok_or_else(invalid_data);
    let first = schedule
        .occurrence(schedule.first_month)
        .map_err(|_| invalid_data())?;
    Ok(Some(RuleDetail {
        number: format!("R-{}", rule.get()),
        title: plan.rule.terms.form().title,
        terms: terms(plan, &people.members, &names)?,
        interval: schedule.interval.get(),
        first: planned(first)?,
        next: billings.next(plan)?.map(planned).transpose()?,
        ending: plan
            .rule
            .ending
            .map(|last| months_of(plan, last))
            .transpose()?,
        occurrences: occurrences(billings.overview, rule)?,
    }))
}

/// 表のアドレスの `month`。指定がなければ `now` の月、読めなければ `None`。
pub(crate) fn month(query: &str, now: Timestamp) -> Option<BillingMonth> {
    let given = form_urlencoded::parse(query.as_bytes()).find(|(name, _)| name == "month");
    let month = match given {
        Some((_, text)) => BillingMonth::parse(&text).ok()?,
        None => {
            let today = now.jst_datetime()?.date;
            BillingMonth::parse(&format!("{:04}-{:02}", today.year, today.month)).ok()?
        }
    };
    // 表に並べる月が作れないほど端の月は、読めないものとして扱う。
    columns(month).is_ok().then_some(month)
}
