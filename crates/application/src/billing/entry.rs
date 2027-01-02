//! 下書きと確認を挟まずに、1回の操作で請求回を登録するか請求なしにする手順。
//! 登録は、立替の登録と同じ手順（[`crate::record::entry::submit`]）を通す。

use super::table::{Billings, Occurrence, Plan, Status};
use super::{BillingKind, BillingRule};
use crate::billing::delivery::BillingRequestPublisher;
use crate::error::{ChangeError, FormError};
use crate::ids::SessionId;
use crate::record::entry::EntryStore;
use crate::record::overview::{Overview, Record};
use crate::record::query::AccountingReadStore;
use crate::record::AppResult;
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo};
use roomshare_domain::expense::{ExpenseForm, ExpenseInputError, TermsError};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;

/// 利用者が見ていた請求回。立替か請求なしが増えるか、立替が変わると、別の値になる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeenOccurrence {
    pub rule: BillingRuleNo,
    pub month: BillingMonth,
    /// いちばん新しい立替の、今の版のイベント。
    pub event: Option<EventSeq>,
    /// いちばん新しい請求なしの順番。
    pub skip: Option<u64>,
}

/// 操作する請求回の、今の姿。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub rule: BillingRule,
    pub occurrence: BillingOccurrence,
    pub seen: SeenOccurrence,
    pub can_register: bool,
    pub can_skip: bool,
}

impl Target {
    pub fn of(billings: &Billings<'_>, plan: &Plan, occurrence: &Occurrence<'_>) -> Self {
        let BillingOccurrence { rule, month, .. } = occurrence.id;
        let open = plan.rule.ending.is_none_or(|last| month <= last);
        let (can_register, can_skip) = match occurrence.status {
            Status::Registered(_) => (false, false),
            Status::Scheduled | Status::Waiting => {
                (plan.rule.terms.kind() == BillingKind::Variable, true)
            }
            Status::NoCharge => (true, false),
            Status::Cancelled | Status::Closed => (true, true),
        };
        Self {
            rule: plan.rule.clone(),
            occurrence: occurrence.id,
            seen: SeenOccurrence {
                rule,
                month,
                event: occurrence.record.map(Record::latest_seq),
                skip: billings.overview.skip(rule, month).map(|skip| skip.order),
            },
            can_register: open && can_register,
            can_skip,
        }
    }

    /// 回がなければ `None`。
    pub async fn read(
        store: &impl AccountingReadStore,
        rule: BillingRuleNo,
        month: BillingMonth,
        now: Timestamp,
    ) -> AppResult<Option<Self>> {
        let rules = store.billing_rules().await?;
        let Some(rule) = rules.into_iter().find(|known| known.no == rule) else {
            return Ok(None);
        };
        let plans = [Plan {
            existing: store.billing_months(rule.no).await?,
            rule,
        }];
        let overview = Overview::new(store.events().await?, store.billing_skips().await?)?;
        let billings = Billings {
            plans: &plans,
            overview: &overview,
            now,
        };
        let [plan] = &plans;
        Ok(billings
            .starting(plan, month)?
            .map(|occurrence| Self::of(&billings, plan, &occurrence)))
    }

    /// 登録する内容。固定型は設定のとおりで、`entered` を受け取らない。立替日は登録した日になる。
    pub fn form(&self, entered: Option<&ExpenseForm>) -> AppResult<ExpenseForm> {
        match (self.rule.terms.kind(), entered) {
            (BillingKind::Fixed, Some(_)) => {
                Err(ExpenseInputError::Terms(TermsError::Malformed).into())
            }
            (BillingKind::Variable, Some(form)) => Ok(ExpenseForm {
                expense_date: String::new(),
                ..form.clone()
            }),
            (BillingKind::Fixed | BillingKind::Variable, None) => Ok(self.rule.terms.form()),
        }
    }
}

/// 請求回を請求なしにする、1回の操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipping {
    /// 画面を開いたときに決めた操作。送り直しても変わらない。
    pub operation: SessionId,
    pub seen: SeenOccurrence,
}

#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait SkipStore: EntryStore {
    /// 操作 `id` で請求なしにした回。ほかの人の操作は `None`。
    async fn skipped(&self, id: &SessionId) -> AppResult<Option<(BillingRuleNo, BillingMonth)>>;
    /// 回が見ていたときのままなら、請求なしにする。変わっていれば、書かずに `false`。
    async fn skip(&self, skipping: &Skipping, title: &str, now: Timestamp) -> AppResult<bool>;
}

/// 請求回を1回だけ請求なしにし、出してある登録依頼の投稿に反映する。投稿を直せなくても、記録は残る。
pub async fn skip(
    store: &impl SkipStore,
    publisher: &impl BillingRequestPublisher,
    skipping: &Skipping,
    now: Timestamp,
) -> AppResult<()> {
    if !is_done(store, skipping).await? {
        let SeenOccurrence { rule, month, .. } = skipping.seen;
        let target = store.billing_target(rule, month, now).await?;
        let written = match target.filter(|t| t.can_skip && t.seen == skipping.seen) {
            Some(target) => {
                let title = target.rule.terms.form().title;
                store.skip(skipping, &title, now).await?
            }
            None => false,
        };
        // 確かめている間に、先に送られた同じ操作が記録を終えていれば、その結果を使う。
        if !written && !is_done(store, skipping).await? {
            return Err(ChangeError::Stale.into());
        }
    }
    // 直せなかった投稿は、あとで自動で直す。
    let _unsent = publisher.update_requests().await;
    Ok(())
}

async fn is_done(store: &impl SkipStore, skipping: &Skipping) -> AppResult<bool> {
    let SeenOccurrence { rule, month, .. } = skipping.seen;
    match store.skipped(&skipping.operation).await? {
        None => Ok(false),
        Some(done) if done == (rule, month) => Ok(true),
        Some(_) => Err(FormError::AlreadySubmitted.into()),
    }
}
