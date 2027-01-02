//! 下書きと確認を挟まずに、1回の操作で立替を登録・訂正・取消する手順。

use super::{
    calculate, change_delta, check_change, validate_reason, AppResult, Change, Delivery, Member,
    Preview, ReasonInput, Receipt, ReceiptKind, RecordForm,
};
use crate::billing::entry::{SeenOccurrence, Target};
use crate::error::{AdjustmentError, AppError, ChangeError, FormError, SettlementError};
use crate::ids::{ConfirmationId, RequestKey, SessionId};
use crate::record::delivery::RecordPublisher;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ExpenseForm, ExpenseInputError};
use roomshare_domain::ledger::{RecordFamily, RecordKey};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;

/// 会計メンバー（参加中と停止中の全員）と、その版。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MembersVersion {
    pub version: u64,
    pub members: Vec<Member>,
}

/// 利用者が見ていたもの。記録と同時に、今も同じかを確かめる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Premise {
    pub members_version: u64,
    /// 定期支払いの回を登録するときの、その回。
    pub occurrence: Option<SeenOccurrence>,
}

/// 立替の記録先。サーバーと、操作した人で絞ってある。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait EntryStore {
    async fn members_version(&self) -> AppResult<MembersVersion>;
    /// 操作 `id` で記録した受領。ほかの人の操作なら誤り。
    async fn recorded(&self, id: &ConfirmationId) -> AppResult<Option<Receipt>>;
    /// 立替 `record` の今の内容。取り消してあれば誤り。
    async fn change_target(&self, record: &RecordKey, intent: ChangeIntent) -> AppResult<Change>;
    /// 定期支払いの回の今の姿。回がなければ `None`。
    async fn billing_target(
        &self,
        rule: BillingRuleNo,
        month: BillingMonth,
        now: Timestamp,
    ) -> AppResult<Option<Target>>;
    /// `premise` が今も同じで、訂正・取消の対象も `receipt` を作ったときのままなら、`receipt` を台帳の末尾に書く。
    /// 同じ操作がすでに記録されていれば、書かずにその受領を返す。
    async fn record(&self, receipt: &Receipt, premise: &Premise) -> AppResult<Receipt>;
}

/// 立替に対する、1回の操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    /// 入力を始めるときに決めた操作。送り直しても変わらない。
    pub operation: SessionId,
    /// 利用者が見ていた会計メンバーの版。
    pub members_version: u64,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Register(ExpenseForm),
    /// 利用者が見ていた `seen` の定期支払いの回を登録する。固定型は設定のとおりなので、`form` がない。
    RegisterBill {
        seen: SeenOccurrence,
        form: Option<ExpenseForm>,
    },
    /// 利用者が見ていた `seen` の立替を、訂正するか取り消す。
    Revise {
        seen: Seen,
        revision: Revision,
    },
}

/// 利用者が見ていた立替。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub record: RecordKey,
    /// 見ていた版のイベント。
    pub version: EventSeq,
    pub settled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Revision {
    Correct { form: ExpenseForm, reason: String },
    Cancel { reason: ReasonPreset, text: String },
}

impl Revision {
    fn intent(&self) -> ChangeIntent {
        match self {
            Self::Correct { .. } => ChangeIntent::Correct,
            Self::Cancel { .. } => ChangeIntent::Cancel,
        }
    }

    fn reason(&self) -> ReasonInput {
        match self {
            Self::Correct { reason, .. } => ReasonInput {
                preset: None,
                text: reason.clone(),
            },
            Self::Cancel { reason, text } => ReasonInput {
                preset: Some(*reason),
                text: text.clone(),
            },
        }
    }
}

/// 立替日まで決まっている入力を確かめ、記録する内容にする。
pub fn preview(form: &ExpenseForm, members: &[Member]) -> AppResult<Preview> {
    let preview = calculate(&RecordForm::Expense(form.clone()), members)?;
    if preview.expense_date().is_none() {
        return Err(ExpenseInputError::ExpenseDate.into());
    }
    Ok(preview)
}

/// `change` の立替を `form` に訂正したときの、確かめた内容。定期支払いの立替日は変えられない。
pub fn correction(change: &Change, form: &ExpenseForm, members: &[Member]) -> AppResult<Preview> {
    let form = dated(change, form);
    let preview = preview(&form, members)?;
    check_change(&RecordForm::Expense(form), Some(change))?;
    Ok(preview)
}

/// 操作を1回だけ記録して公開し、その記録を返す。公開に失敗しても、記録は残る。
pub async fn submit<S: EntryStore, P: RecordPublisher>(
    store: &S,
    publisher: &P,
    submission: &Submission,
    now: Timestamp,
) -> Result<RecordKey, P::Error>
where
    P::Error: From<AppError>,
{
    let id = ConfirmationId::for_request(&RequestKey::from(&submission.operation));
    let receipt = match store.recorded(&id).await? {
        Some(receipt) => receipt,
        None => match record_new(store, publisher, submission, &id, now).await {
            Ok(receipt) => receipt,
            // 確かめている間に、先に送られた同じ操作が記録を終えていれば、その結果を返す。
            Err(refused) => store.recorded(&id).await?.ok_or(refused)?,
        },
    };
    if !is_result_of(&submission.action, &receipt) {
        return Err(AppError::from(FormError::AlreadySubmitted).into());
    }
    if receipt.delivery != Delivery::Sent {
        // 記録は済んでいる。送れなかった投稿は、あとで自動で送り直す。
        let _unsent = publisher.publish(receipt.record()).await;
    }
    Ok(receipt.record().clone())
}

/// 利用者が見ていたものが今も同じかと、投稿できるかを確かめて、記録する。
async fn record_new<S: EntryStore, P: RecordPublisher>(
    store: &S,
    publisher: &P,
    submission: &Submission,
    id: &ConfirmationId,
    now: Timestamp,
) -> Result<Receipt, P::Error>
where
    P::Error: From<AppError>,
{
    let Submission {
        operation,
        members_version,
        action,
    } = submission;
    let current = store.members_version().await?;
    if current.version != *members_version {
        return Err(AppError::from(FormError::CandidatesChanged).into());
    }
    let registered = || -> AppResult<_> {
        Ok(ReceiptKind::Registered {
            record: RecordKey::parse(operation.as_str()).ok_or(AppError::IdUnavailable)?,
            no: None,
        })
    };
    let mut premise = Premise {
        members_version: *members_version,
        occurrence: None,
    };
    let (kind, recurring, preview) = match action {
        Action::Register(form) => (registered()?, None, preview(form, &current.members)?),
        Action::RegisterBill { seen, form } => {
            let target = store
                .billing_target(seen.rule, seen.month, now)
                .await?
                .filter(|target| target.can_register && target.seen == *seen)
                .ok_or(AppError::from(ChangeError::Stale))?;
            premise.occurrence = Some(*seen);
            let form = RecordForm::Recurring(target.occurrence, target.form(form.as_ref())?);
            (
                registered()?,
                Some(target.occurrence),
                calculate(&form, &current.members)?,
            )
        }
        Action::Revise { seen, revision } => {
            let change = store.change_target(&seen.record, revision.intent()).await?;
            let recurring = change.recurring;
            let (kind, preview) = revise(change, seen, revision, &current.members)?;
            (kind, recurring, preview)
        }
    };
    publisher.check_posting().await?;
    let receipt = Receipt {
        recurring,
        kind,
        confirmation: id.clone(),
        preview,
        at: now,
        delivery: Delivery::Pending,
    };
    Ok(store.record(&receipt, &premise).await?)
}

fn revise(
    mut change: Change,
    seen: &Seen,
    revision: &Revision,
    members: &[Member],
) -> AppResult<(ReceiptKind, Preview)> {
    if change.previous != seen.version {
        return Err(ChangeError::Stale.into());
    }
    if change.settled != seen.settled {
        return Err(SettlementError::ClosedChanged.into());
    }
    // ここで扱うのは立替だけ。残高調整は、2人を変えないなどの別の決まりを持つ。
    if change.family() != RecordFamily::Expense {
        return Err(AdjustmentError::FixedTerms.into());
    }
    change.reason = revision.reason();
    let preview = match revision {
        Revision::Correct { form, .. } => correction(&change, form, members)?,
        Revision::Cancel { .. } => {
            validate_reason(&change)?;
            change.before.clone()
        }
    };
    Ok((
        ReceiptKind::Changed {
            delta: change_delta(&change.before, &preview, change.intent),
            target: Box::new(change),
        },
        preview,
    ))
}

/// `receipt` が、`action` を記録したものか。
fn is_result_of(action: &Action, receipt: &Receipt) -> bool {
    let holds = |form: &ExpenseForm| match &receipt.preview {
        Preview::Expense { expense, .. } => expense.matches_form(form) == Ok(true),
        Preview::Adjustment { .. } => false,
    };
    match (action, &receipt.kind) {
        (Action::Register(form), ReceiptKind::Registered { .. }) => {
            receipt.recurring.is_none() && holds(form)
        }
        (Action::RegisterBill { seen, form }, ReceiptKind::Registered { .. }) => {
            receipt
                .recurring
                .is_some_and(|o| o.rule == seen.rule && o.month == seen.month)
                && form
                    .as_ref()
                    .is_none_or(|form| holds(&on_day_of(&receipt.preview, form)))
        }
        (Action::Revise { seen, revision }, ReceiptKind::Changed { target, .. }) => {
            target.record == seen.record
                && target.previous == seen.version
                && target.intent == revision.intent()
                && target.reason == revision.reason()
                && match revision {
                    Revision::Correct { form, .. } => holds(&dated(target, form)),
                    Revision::Cancel { .. } => true,
                }
        }
        (Action::Register(_) | Action::RegisterBill { .. }, ReceiptKind::Changed { .. })
        | (Action::Revise { .. }, ReceiptKind::Registered { .. }) => false,
    }
}

/// 定期支払いなら、立替日を元のままにした `form`。
fn dated(change: &Change, form: &ExpenseForm) -> ExpenseForm {
    match change.recurring {
        Some(_) => on_day_of(&change.before, form),
        None => form.clone(),
    }
}

/// 立替日を `preview` と同じにした `form`。
fn on_day_of(preview: &Preview, form: &ExpenseForm) -> ExpenseForm {
    let day = preview.expense_date();
    ExpenseForm {
        expense_date: day.map_or_else(|| form.expense_date.clone(), |on| on.to_string()),
        ..form.clone()
    }
}

#[cfg(test)]
mod tests;
