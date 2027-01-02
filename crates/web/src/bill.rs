//! 定期支払いの回を登録するか、請求なしにする操作。

use crate::entry::{calculation, candidates, names_of, Candidate, ExpenseInput, ExpensePreview};
use crate::value::People;
use roomshare_application::billing::entry::{self, Skipping, Target};
use roomshare_application::error::invalid_data;
use roomshare_application::ids::SessionId;
use roomshare_application::record::entry::{Action, Submission};
use roomshare_application::record::query::BalanceRow;
use roomshare_application::record::{self, AppResult, Member, RecordForm};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::ExactAmount;
use serde::{Deserialize, Serialize};

/// まだ立替のない回で、できること。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BillEntry {
    pub seen: SeenBill,
    pub members: Vec<Candidate>,
    /// 登録するときの、はじめの入力。設定の内容と同じ。
    pub input: ExpenseInput,
    pub can_register: bool,
    pub can_skip: bool,
}

/// 利用者が見ている回。確定するときに、そのまま送り返す。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SeenBill {
    pub rule: String,
    pub month: String,
    pub event: Option<u64>,
    pub skip: Option<u64>,
    pub members_version: u64,
}

/// 額の決まっている費用では、設定のとおりに登録するので、`input` を送らない。
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct BillToPreview {
    pub rule: String,
    pub month: String,
    pub input: Option<ExpenseInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RegisterBill {
    /// [`crate::entry::RegisterExpense`] と同じ、操作の ID。
    pub operation: String,
    pub seen: SeenBill,
    pub input: Option<ExpenseInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SkipBill {
    /// [`crate::entry::RegisterExpense`] と同じ、操作の ID。
    pub operation: String,
    pub seen: SeenBill,
}

/// 回に対してできることが何もなければ `None`。
pub(crate) fn start(
    target: &Target,
    members_version: u64,
    people: &People,
) -> AppResult<Option<BillEntry>> {
    if !target.can_register && !target.can_skip {
        return Ok(None);
    }
    let seen = &target.seen;
    Ok(Some(BillEntry {
        seen: SeenBill {
            rule: seen.rule.get().to_string(),
            month: seen.month.to_string(),
            event: seen.event.map(EventSeq::get),
            skip: seen.skip,
            members_version,
        },
        members: candidates(people, &names_of(people)),
        input: ExpenseInput::of(&target.rule.terms.form()).ok_or_else(invalid_data)?,
        can_register: target.can_register,
        can_skip: target.can_skip,
    }))
}

/// 打っている間の計算。`last` は、前の回の額。
pub(crate) fn preview(
    target: &Target,
    input: Option<&ExpenseInput>,
    now: &[BalanceRow],
    last: Option<&ExactAmount>,
) -> AppResult<ExpensePreview> {
    let form = target.form(input.map(ExpenseInput::form).as_ref())?;
    let members: Vec<Member> = now.iter().map(|row| row.member.clone()).collect();
    let recurring = RecordForm::Recurring(target.occurrence, form.clone());
    let checked = record::calculate(&recurring, &members);
    let mut preview = calculation(&form, now, |_| ExactAmount::zero(), checked)?;
    let amount = form.terms().ok().map(|t| ExactAmount::from_yen(t.amount()));
    preview.difference = amount
        .zip(last)
        .map(|(amount, last)| (&amount.minus(last)).into());
    Ok(preview)
}

pub(crate) fn rule_of(text: &str) -> Option<BillingRuleNo> {
    BillingRuleNo::new(text.parse().ok()?)
}

impl BillToPreview {
    pub(crate) fn occurrence(&self) -> Option<(BillingRuleNo, BillingMonth)> {
        Some((rule_of(&self.rule)?, BillingMonth::parse(&self.month).ok()?))
    }
}

impl SeenBill {
    fn read(&self) -> Option<entry::SeenOccurrence> {
        Some(entry::SeenOccurrence {
            rule: rule_of(&self.rule)?,
            month: BillingMonth::parse(&self.month).ok()?,
            event: match self.event {
                Some(seq) => Some(EventSeq::new(seq)?),
                None => None,
            },
            skip: self.skip,
        })
    }
}

impl RegisterBill {
    pub(crate) fn submission(&self) -> Option<Submission> {
        Some(Submission {
            operation: SessionId::parse(&self.operation)?,
            members_version: self.seen.members_version,
            action: Action::RegisterBill {
                seen: self.seen.read()?,
                form: self.input.as_ref().map(ExpenseInput::form),
            },
        })
    }
}

impl SkipBill {
    pub(crate) fn skipping(&self) -> Option<Skipping> {
        Some(Skipping {
            operation: SessionId::parse(&self.operation)?,
            seen: self.seen.read()?,
        })
    }
}
