//! 定期支払いを、費目を縦、月を横に並べた表にする。

use crate::billing::{settle, BillingKind, BillingRule, BillingSkip};
use crate::error::invalid_data;
use crate::record::overview::{Overview, Record};
use crate::record::AppResult;
use roomshare_domain::billing::{
    BillingError, BillingMonth, BillingOccurrence, BillingRuleNo, OccurrenceState,
    ScheduledOccurrence,
};
use roomshare_domain::time::Timestamp;
use roomshare_domain::ExactAmount;

/// 定期支払いの設定と、終了していればその後に残った回。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub rule: BillingRule,
    /// 既に作った回。終了した設定でだけ使うので、続いている設定では空でよい。
    pub existing: Vec<BillingMonth>,
}

/// 請求回の今の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status<'a> {
    /// まだ処理していない。固定型では、定時処理が来るまで予定日を過ぎてもここに入る。
    Scheduled,
    /// 予定日が来て、金額を待っている（変動型）。
    Waiting,
    Registered(&'a Record),
    NoCharge,
    Cancelled,
    /// 立替がないまま設定が終わり、もう登録できない。
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occurrence<'a> {
    pub id: BillingOccurrence,
    pub scheduled: ScheduledOccurrence,
    pub status: Status<'a>,
    /// この回の立替。取り消したものも含む。
    pub record: Option<&'a Record>,
    /// この回を請求なしにした操作。その後に登録し直していれば `None`。
    pub skip: Option<&'a BillingSkip>,
}

impl Occurrence<'_> {
    pub fn amount(&self) -> Option<ExactAmount> {
        match self.status {
            Status::Registered(record) => record.valid_expense(),
            Status::Scheduled
            | Status::Waiting
            | Status::NoCharge
            | Status::Cancelled
            | Status::Closed => None,
        }
    }
}

/// 台帳と今の時刻から見た、定期支払い。
#[derive(Clone, Copy, Debug)]
pub struct Billings<'a> {
    pub plans: &'a [Plan],
    pub overview: &'a Overview,
    pub now: Timestamp,
}

impl<'a> Billings<'a> {
    pub fn plan(&self, no: BillingRuleNo) -> Option<&'a Plan> {
        self.plans.iter().find(|plan| plan.rule.no == no)
    }

    /// `month` を含む回。回がなければ `None`。
    pub fn covering(
        &self,
        plan: &'a Plan,
        month: BillingMonth,
    ) -> AppResult<Option<Occurrence<'a>>> {
        match plan.rule.terms.schedule().covering(month) {
            Some(first) => self.starting(plan, first),
            None => Ok(None),
        }
    }

    /// `month` から始まる回。回がなければ `None`。
    pub fn starting(
        &self,
        plan: &'a Plan,
        month: BillingMonth,
    ) -> AppResult<Option<Occurrence<'a>>> {
        let rule = &plan.rule;
        let (Ok(id), Ok(scheduled)) = (
            rule.occurrence(month),
            rule.terms.schedule().occurrence(month),
        ) else {
            return Ok(None);
        };
        let record = self.overview.occurrence(rule.no, month);
        let recorded = self.overview.skip(rule.no, month);
        let ended = rule.ending.is_some_and(|last| month > last);
        if ended && record.is_none() && recorded.is_none() && !plan.existing.contains(&month) {
            return Ok(None);
        }
        let now = settle(record.map(|r| (r.latest_seq(), r.latest())), recorded);
        let status = match now.state {
            OccurrenceState::Registered => Status::Registered(record.ok_or_else(invalid_data)?),
            OccurrenceState::NoCharge => Status::NoCharge,
            OccurrenceState::Cancelled => Status::Cancelled,
            OccurrenceState::Pending if ended => Status::Closed,
            OccurrenceState::Pending => match rule.terms.kind() {
                BillingKind::Variable if scheduled.at <= self.now => Status::Waiting,
                BillingKind::Variable | BillingKind::Fixed => Status::Scheduled,
            },
        };
        Ok(Some(Occurrence {
            id,
            scheduled,
            status,
            record,
            skip: now.skip,
        }))
    }

    /// 金額を待っている回。設定の番号順で、同じ設定の中では古い順。
    pub fn waiting(&self) -> AppResult<Vec<(&'a Plan, Occurrence<'a>)>> {
        let mut found = vec![];
        for plan in self.plans {
            let rule = &plan.rule;
            let due = rule
                .terms
                .schedule()
                .due(self.now, rule.ending, &[])
                .map_err(|_| invalid_data())?;
            for scheduled in due {
                if let Some(occurrence) = self.starting(plan, scheduled.month)? {
                    if occurrence.status == Status::Waiting {
                        found.push((plan, occurrence));
                    }
                }
            }
        }
        Ok(found)
    }

    /// これから予定日が来る、いちばん近い回。先に登録や請求なしを済ませた回は飛ばす。
    pub fn next(&self, plan: &'a Plan) -> AppResult<Option<ScheduledOccurrence>> {
        let schedule = plan.rule.terms.schedule();
        let mut month = schedule.first_month;
        loop {
            if plan.rule.ending.is_some_and(|last| month > last) {
                return Ok(None);
            }
            let scheduled = schedule.occurrence(month).map_err(|_| invalid_data())?;
            if scheduled.at > self.now
                && self
                    .starting(plan, month)?
                    .is_some_and(|occurrence| occurrence.status == Status::Scheduled)
            {
                return Ok(Some(scheduled));
            }
            month = schedule.next(month).map_err(|_| invalid_data())?;
        }
    }

    /// 表の行。終了した設定は、表に出る回があるときだけ入れる。
    pub fn rows(&self, columns: &[BillingMonth]) -> AppResult<Vec<Row<'a>>> {
        let mut rows = vec![];
        for plan in self.plans {
            let cells = columns
                .iter()
                .map(|month| self.covering(plan, *month))
                .collect::<AppResult<Vec<_>>>()?;
            if plan.rule.ending.is_none() || cells.iter().any(Option::is_some) {
                rows.push(Row { plan, cells });
            }
        }
        Ok(rows)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    pub plan: &'a Plan,
    /// 列の月を含む回。何か月分かをまとめた回は、含む月のすべてに入る。
    pub cells: Vec<Option<Occurrence<'a>>>,
}

/// 表に並べる月。`month` の4か月前から、次の月まで。
pub fn columns(month: BillingMonth) -> Result<Vec<BillingMonth>, BillingError> {
    let first = month.back(4)?;
    (0..6).map(|n| first.advance(n)).collect()
}

/// `column` 番目の `month` から始まる回の、登録した立替の合計。
pub fn total(rows: &[Row<'_>], column: usize, month: BillingMonth) -> ExactAmount {
    rows.iter()
        .filter_map(|row| row.cells.get(column)?.as_ref())
        .filter(|occurrence| occurrence.id.month == month)
        .filter_map(Occurrence::amount)
        .fold(ExactAmount::zero(), |sum, amount| sum.plus(&amount))
}

#[cfg(test)]
mod tests;
