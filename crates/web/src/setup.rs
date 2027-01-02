//! 定期支払いを作る画面と、終了する画面。

use crate::entry::{calculation, candidates, names_of, Candidate, ExpenseInput, InputProblem};
use crate::entry::{ExpensePreview, NotRecorded, TermsInput};
use crate::recurring::Planned;
use crate::value::{Amount, Months, People};
use roomshare_application::billing::setup::{self, Creating, Ending};
use roomshare_application::billing::table::{Billings, Plan, Status};
use roomshare_application::billing::{BillingInput, BillingKind, BillingRule};
use roomshare_application::error::{invalid_data, BillingFlowError};
use roomshare_application::ids::SessionId;
use roomshare_application::record::entry::MembersVersion;
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::{AppResult, RecordForm};
use roomshare_domain::billing::{
    BillingError, BillingMonth, BillingRuleNo, BillingSchedule, FirstRunDate, IntervalMonths,
};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;
use roomshare_domain::ExactAmount;
use serde::{Deserialize, Serialize};

/// 終了の画面で選べる、今の回の前と後の回の数。
const ENDINGS_AROUND: u32 = 12;

/// 定期支払いの入力。打たれたままの文字で受け取る。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RuleInput {
    /// 予定日に自動で登録するか。しなければ、毎回金額を入れる。
    pub automatic: bool,
    pub terms: TermsInput,
    /// 何か月ごとか。
    pub interval: String,
    /// 最初の回の対象の月（`YYYY-MM`）。
    pub first_month: String,
    /// 最初の回の予定日（`YYYY-MM-DD`）。
    pub first_day: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct NewRule {
    /// 会計メンバーの版。作るときに、そのまま送り返す。
    pub members_version: u64,
    pub members: Vec<Candidate>,
    pub input: RuleInput,
}

/// 入力の途中の計算と予定。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RulePreview {
    pub expense: ExpensePreview,
    /// はじめの3回。まだ決まらなければ空。
    pub planned: Vec<Planned>,
    /// 最初の予定日が先月以前のとき、作るとまとめて処理する回の数。
    pub late: Option<u32>,
    /// 同じ件名の定期支払いと重なる、最初の月。
    pub overlap: Option<String>,
    /// 作れない理由。最初に見つかった1つ。
    pub problem: Option<InputProblem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CreateRule {
    /// [`crate::entry::RegisterExpense`] と同じ、操作の ID。
    pub operation: String,
    pub members_version: u64,
    pub input: RuleInput,
    /// [`RulePreview::late`] を示したか。
    pub warned: bool,
}

/// 終了する前に確かめること。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RuleToEnd {
    pub title: String,
    /// 最後にできる回。古い順。
    pub choices: Vec<Months>,
    /// 選んでいる回。
    pub last: Months,
    /// 選んだ回より後に、もう登録してある立替。新しい順。
    pub registered: Vec<Left>,
    /// 選んだ回より後で、金額を待っている回。終了すると登録できなくなる。
    pub waiting: Vec<Months>,
    /// 選んだ回の次の回。
    pub following: Months,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Left {
    pub months: Months,
    pub record: String,
    pub amount: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct EndRule {
    /// [`crate::entry::RegisterExpense`] と同じ、操作の ID。
    pub operation: String,
    pub rule: String,
    /// 最後に扱う回の、最初の月。
    pub last: String,
}

/// 定期支払いを作った結果と、終了した結果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RuleSaved {
    pub rule: String,
    /// Discord に投稿できたか。できていなければ、あとで自動で送り直す。
    pub posted: bool,
}

pub(crate) fn start(
    current: MembersVersion,
    actor: DiscordUserId,
    now: Timestamp,
) -> AppResult<NewRule> {
    let MembersVersion { version, members } = current;
    let RecordForm::Expense(form) = RecordForm::new_expense(&members, actor) else {
        return Err(invalid_data());
    };
    let people = People::members_only(members);
    let ExpenseInput { terms, .. } = ExpenseInput::of(&form).ok_or_else(invalid_data)?;
    Ok(NewRule {
        members_version: version,
        members: candidates(&people, &names_of(&people)),
        input: RuleInput {
            automatic: false,
            terms,
            interval: "1".into(),
            first_month: this_month(now)?.to_string(),
            first_day: String::new(),
        },
    })
}

fn this_month(now: Timestamp) -> AppResult<BillingMonth> {
    let today = now.jst_datetime().ok_or_else(invalid_data)?.date;
    BillingMonth::parse(&format!("{:04}-{:02}", today.year, today.month))
        .map_err(|_| invalid_data())
}

impl RuleInput {
    fn billing(&self) -> BillingInput {
        let mut expense = ExpenseInput {
            terms: self.terms.clone(),
            day: String::new(),
            memo: String::new(),
        }
        .form();
        if !self.automatic {
            expense.amount = String::new();
        }
        BillingInput {
            kind: if self.automatic {
                BillingKind::Fixed
            } else {
                BillingKind::Variable
            },
            expense,
            interval: self.interval.trim().into(),
            first_month: self.first_month.clone(),
            first_run: self.first_day.clone(),
        }
    }

    fn schedule(&self) -> Result<BillingSchedule, InputProblem> {
        let interval = self.interval.trim().parse().ok();
        let interval = interval.and_then(|months| IntervalMonths::new(months).ok());
        Ok(BillingSchedule {
            interval: interval.ok_or(InputProblem::Interval)?,
            first_month: BillingMonth::parse(&self.first_month)
                .map_err(|_| InputProblem::FirstMonth)?,
            first_run: FirstRunDate::parse(&self.first_day).map_err(|_| InputProblem::FirstDay)?,
        })
    }

    pub(crate) fn preview(
        &self,
        members: &MembersVersion,
        balances: &[BalanceRow],
        rules: &[BillingRule],
        now: Timestamp,
    ) -> AppResult<RulePreview> {
        let input = self.billing();
        // 内容の誤りだけを先に見つけるため、予定は決まっているものとして確かめる。
        let content = BillingInput {
            interval: "1".into(),
            first_month: "2000-01".into(),
            first_run: "2000-01-01".into(),
            ..input.clone()
        };
        let checked = setup::check(&content, members);
        let expense = calculation(&input.expense, balances, |_| ExactAmount::zero(), checked)?;
        let scheduled = self.schedule().and_then(|schedule| {
            self.planned(schedule, now)
                .map_err(|_| InputProblem::FirstDay)
        });
        let overlap = match BillingMonth::parse(&self.first_month) {
            Ok(first) => setup::overlap(rules, &self.terms.title, first)?,
            Err(_) => None,
        };
        let (planned, late, wrong) = match scheduled {
            Ok((planned, late)) => (planned, late, None),
            Err(problem) => (vec![], None, Some(problem)),
        };
        Ok(RulePreview {
            problem: expense.problem.or(wrong),
            expense,
            planned,
            late,
            overlap: overlap.map(|month| month.to_string()),
        })
    }

    fn planned(
        &self,
        schedule: BillingSchedule,
        now: Timestamp,
    ) -> Result<(Vec<Planned>, Option<u32>), BillingError> {
        let mut planned = vec![];
        let mut month = schedule.first_month;
        for _ in 0..3 {
            let occurrence = schedule.occurrence(month)?;
            planned.push(Planned::of(occurrence).ok_or(BillingError::Range)?);
            month = schedule.next(month)?;
        }
        let late = match schedule.first_run.is_previous_month(now)? {
            true => Some(
                u32::try_from(schedule.due(now, None, &[])?.len())
                    .map_err(|_| BillingError::Range)?,
            ),
            false => None,
        };
        Ok((planned, late))
    }
}

impl CreateRule {
    pub(crate) fn creating(&self) -> Option<Creating> {
        Some(Creating {
            operation: SessionId::parse(&self.operation)?,
            members_version: self.members_version,
            input: self.input.billing(),
            warned: self.warned,
        })
    }
}

impl EndRule {
    pub(crate) fn ending(&self) -> Option<Ending> {
        Some(Ending {
            operation: SessionId::parse(&self.operation)?,
            rule: crate::bill::rule_of(&self.rule)?,
            last: BillingMonth::parse(&self.last).ok()?,
        })
    }
}

/// `plan` を `last` の回で終了するときに確かめること。`last` がなければ今の回を選ぶ。
/// 終了しているか、その回で終了できなければ `None`。
pub(crate) fn to_end(
    billings: &Billings<'_>,
    plan: &Plan,
    last: Option<BillingMonth>,
) -> AppResult<Option<RuleToEnd>> {
    let schedule = plan.rule.terms.schedule();
    let current = schedule
        .covering(this_month(billings.now)?)
        .unwrap_or(schedule.first_month);
    let last = last.unwrap_or(current);
    if plan.rule.end(last).is_err() {
        return Ok(None);
    }
    let months = |month: BillingMonth| {
        let occurrence = plan.rule.occurrence(month).ok();
        occurrence.and_then(Months::of).ok_or_else(invalid_data)
    };
    let interval = schedule.interval.get();
    let mut month = current;
    for _ in 0..ENDINGS_AROUND {
        match month.back(interval) {
            Ok(before) if before >= schedule.first_month => month = before,
            Ok(_) | Err(_) => break,
        }
    }
    let end = current.advance(interval.saturating_mul(ENDINGS_AROUND));
    let mut choices = vec![];
    while end.is_ok_and(|end| month <= end) {
        choices.push(months(month)?);
        month = schedule.next(month).map_err(|_| invalid_data())?;
    }
    let registered = billings
        .overview
        .occurrences(plan.rule.no)
        .into_iter()
        .filter(|past| past.occurrence.month > last)
        .map(|past| {
            Ok(Left {
                months: months(past.occurrence.month)?,
                record: past.record.as_str().into(),
                amount: (&past.amount).into(),
            })
        })
        .collect::<AppResult<_>>()?;
    let mut waiting = vec![];
    for month in plan.existing.iter().copied().filter(|month| *month > last) {
        let occurrence = billings.starting(plan, month)?;
        if occurrence.is_some_and(|one| one.status == Status::Waiting) {
            waiting.push(months(month)?);
        }
    }
    Ok(Some(RuleToEnd {
        title: plan.rule.terms.form().title,
        choices,
        last: months(last)?,
        registered,
        waiting,
        following: months(schedule.next(last).map_err(|_| invalid_data())?)?,
    }))
}

pub(crate) fn saved(rule: BillingRuleNo, posted: bool) -> RuleSaved {
    RuleSaved {
        rule: rule.get().to_string(),
        posted,
    }
}

impl NotRecorded {
    pub(crate) fn of_billing(error: BillingFlowError) -> Self {
        match error {
            BillingFlowError::InvalidSchedule | BillingFlowError::InvalidEnding => Self::Input,
            BillingFlowError::AlreadyEnded => Self::RecordChanged,
        }
    }
}
