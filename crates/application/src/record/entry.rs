//! 下書きと確認を挟まずに、1回の操作で立替を記録する手順。

use super::{calculate, AppResult, Delivery, Member, Preview, Receipt, ReceiptKind, RecordForm};
use crate::error::{AppError, FormError};
use crate::ids::{ConfirmationId, RequestKey, SessionId};
use crate::record::delivery::RecordPublisher;
use roomshare_domain::expense::{Expense, ExpenseForm, ExpenseInputError};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::time::Timestamp;

/// 会計メンバー（参加中と停止中の全員）と、その版。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MembersVersion {
    pub version: u64,
    pub members: Vec<Member>,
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
    /// 会計メンバーが `members_version` のままなら、`receipt` を台帳の末尾に書く。
    /// 同じ操作がすでに記録されていれば、書かずにその受領を返す。
    async fn record(&self, receipt: &Receipt, members_version: u64) -> AppResult<Receipt>;
}

/// 新しい立替の登録。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    /// 入力を始めるときに決めた操作。送り直しても変わらない。
    pub operation: SessionId,
    /// 利用者が見ていた会計メンバーの版。
    pub members_version: u64,
    pub form: ExpenseForm,
}

/// 立替日まで決まっている入力を確かめ、記録する内容にする。
pub fn preview(form: &ExpenseForm, members: &[Member]) -> AppResult<Preview> {
    let preview = calculate(&RecordForm::Expense(form.clone()), members)?;
    if preview.expense_date().is_none() {
        return Err(ExpenseInputError::ExpenseDate.into());
    }
    Ok(preview)
}

/// 立替を1件だけ記録して公開し、その記録を返す。公開に失敗しても、記録は残る。
pub async fn register<S: EntryStore, P: RecordPublisher>(
    store: &S,
    publisher: &P,
    registration: &Registration,
    now: Timestamp,
) -> Result<RecordKey, P::Error>
where
    P::Error: From<AppError>,
{
    let id = ConfirmationId::for_request(&RequestKey::from(&registration.operation));
    let receipt = match store.recorded(&id).await? {
        Some(receipt) => receipt,
        None => match record_new(store, publisher, registration, &id, now).await {
            Ok(receipt) => receipt,
            // 確かめている間に、先に送られた同じ操作が記録を終えていれば、その結果を返す。
            Err(refused) => store.recorded(&id).await?.ok_or(refused)?,
        },
    };
    if !registered(&receipt)
        .is_some_and(|expense| expense.matches_form(&registration.form) == Ok(true))
    {
        return Err(AppError::from(FormError::AlreadySubmitted).into());
    }
    if receipt.delivery != Delivery::Sent {
        // 記録は済んでいる。送れなかった投稿は、あとで自動で送り直す。
        let _unsent = publisher.publish(receipt.record()).await;
    }
    Ok(receipt.record().clone())
}

/// 見ていた会計メンバーと投稿できるかを確かめて、記録する。
async fn record_new<S: EntryStore, P: RecordPublisher>(
    store: &S,
    publisher: &P,
    registration: &Registration,
    id: &ConfirmationId,
    now: Timestamp,
) -> Result<Receipt, P::Error>
where
    P::Error: From<AppError>,
{
    let Registration {
        operation,
        members_version,
        form,
    } = registration;
    let current = store.members_version().await?;
    if current.version != *members_version {
        return Err(AppError::from(FormError::CandidatesChanged).into());
    }
    let preview = preview(form, &current.members)?;
    publisher.check_posting().await?;
    let receipt = Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: RecordKey::parse(operation.as_str()).ok_or(AppError::IdUnavailable)?,
            no: None,
        },
        confirmation: id.clone(),
        preview,
        at: now,
        delivery: Delivery::Pending,
    };
    Ok(store.record(&receipt, *members_version).await?)
}

/// 新しい立替の登録なら、その内容。
fn registered(receipt: &Receipt) -> Option<&Expense> {
    match (&receipt.kind, &receipt.preview) {
        (ReceiptKind::Registered { .. }, Preview::Expense { expense, .. }) => Some(expense),
        (ReceiptKind::Registered { .. }, Preview::Adjustment { .. })
        | (ReceiptKind::Changed { .. }, _) => None,
    }
}

#[cfg(test)]
mod tests;
