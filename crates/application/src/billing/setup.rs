//! 下書きと確認を挟まずに、1回の操作で定期支払いを作るか終了する手順。

use super::delivery::{BillingPostStore, BillingRulePublisher};
use super::{BillingInput, BillingRule, BillingTerms};
use crate::error::{
    invalid_data, AppError, BillingFlowError, ChangeError, FormError, StorageError,
};
use crate::ids::SessionId;
use crate::record::delivery::RecordPublisher;
use crate::record::entry::{EntryStore, MembersVersion};
use crate::record::query::AccountingReadStore;
use crate::record::AppResult;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::expense::ExpenseForm;
use roomshare_domain::time::Timestamp;
use roomshare_domain::ExactAmount;

/// 予定を確かめるために並べる回の数。
const PLANNED: usize = 3;

/// 定期支払いを作る、1回の操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Creating {
    /// 画面を開いたときに決めた操作。送り直しても変わらない。
    pub operation: SessionId,
    pub members_version: u64,
    pub input: BillingInput,
    /// 予定日を過ぎた回をまとめて処理することを、利用者に示したか。
    pub warned: bool,
}

/// 定期支払いを終了する、1回の操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ending {
    pub operation: SessionId,
    pub rule: BillingRuleNo,
    /// 最後に扱う回。
    pub last: BillingMonth,
}

/// 保存する新しい設定。
#[derive(Clone, Copy, Debug)]
pub struct NewRule<'a> {
    pub operation: &'a SessionId,
    pub terms: &'a BillingTerms,
    pub members: &'a MembersVersion,
    pub now: Timestamp,
}

#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait SetupStore: EntryStore + AccountingReadStore + BillingPostStore {
    /// 操作 `id` で作った設定。ほかの人の操作は `None`。
    async fn rule_made_by(&self, id: &SessionId) -> AppResult<Option<BillingRuleNo>>;
    /// 会計メンバーが変わっていなければ保存する。ほかの操作と重なれば、書かずに `None`。
    async fn add_rule(&self, new: NewRule<'_>) -> AppResult<Option<BillingRuleNo>>;
    /// 操作 `id` で終了した設定と、最後に扱う回。ほかの人の操作は `None`。
    async fn rule_ended_by(
        &self,
        id: &SessionId,
    ) -> AppResult<Option<(BillingRuleNo, BillingMonth)>>;
    /// まだ終了していなければ終了する。終了していれば、書かずに `false`。
    async fn close_rule(&self, ending: &Ending, now: Timestamp) -> AppResult<bool>;
}

/// 予定まで作れる入力かを確かめる。
pub fn check(input: &BillingInput, members: &MembersVersion) -> AppResult<BillingTerms> {
    let wrong = |_| AppError::Billing(BillingFlowError::InvalidSchedule);
    input.schedule().map_err(wrong)?;
    let terms = input.validate(&members.members)?;
    terms.plans(PLANNED).map_err(wrong)?;
    Ok(terms)
}

/// `first` の月から `title` の定期支払いを作ると、同じ件名の設定と重なる、最初の月。
pub fn overlap(
    rules: &[BillingRule],
    title: &str,
    first: BillingMonth,
) -> AppResult<Option<BillingMonth>> {
    let mut found = None;
    for rule in rules {
        if rule.terms.form().title.trim() != title.trim() {
            continue;
        }
        let schedule = rule.terms.schedule();
        let covered = rule
            .ending
            .map(|last| last.advance(schedule.interval.get().saturating_sub(1)))
            .transpose()
            .map_err(|_| invalid_data())?;
        if covered.is_none_or(|covered| covered >= first) {
            let from = schedule.first_month.max(first);
            found = Some(found.map_or(from, |earlier: BillingMonth| earlier.min(from)));
        }
    }
    Ok(found)
}

/// 定期支払いを1回だけ作って公開する。公開に失敗しても、設定は残る。
pub async fn create<S: SetupStore, P>(
    store: &S,
    publisher: &P,
    creating: &Creating,
    now: Timestamp,
) -> AppResult<BillingRuleNo>
where
    P: RecordPublisher<Error = AppError> + BillingRulePublisher,
{
    let no = match store.rule_made_by(&creating.operation).await? {
        Some(no) => no,
        None => match add(store, publisher, creating, now).await {
            Ok(no) => no,
            // 確かめている間に、先に送られた同じ操作が作り終えていれば、その結果を返す。
            Err(refused) => store
                .rule_made_by(&creating.operation)
                .await?
                .ok_or(refused)?,
        },
    };
    let made = find(store, no).await?;
    let members = store.members_version().await?;
    // 作った後に会計メンバーが変わると、同じ入力でも計算し直せない。比べられるときだけ確かめる。
    let differs = check(&creating.input, &members).is_ok_and(|terms| {
        terms.kind() != made.terms.kind()
            || terms.schedule() != made.terms.schedule()
            || written(&terms) != written(&made.terms)
    });
    if differs {
        return Err(FormError::AlreadySubmitted.into());
    }
    // 送れなかった投稿は、あとで自動で送り直す。
    let _unsent = publisher.publish_rules().await;
    Ok(no)
}

/// 比べるための内容。比率は保存すると書き方が変わるので、数として比べる。
fn written(terms: &BillingTerms) -> (ExpenseForm, Vec<(String, Option<ExactAmount>)>) {
    let mut form = terms.form();
    let ratios = std::mem::take(&mut form.ratios)
        .into_iter()
        .map(|(member, text)| (member, ExactAmount::parse_ratio_input(&text).ok()))
        .collect();
    (form, ratios)
}

async fn add<S: SetupStore, P: RecordPublisher<Error = AppError>>(
    store: &S,
    publisher: &P,
    creating: &Creating,
    now: Timestamp,
) -> AppResult<BillingRuleNo> {
    let members = store.members_version().await?;
    if members.version != creating.members_version {
        return Err(FormError::CandidatesChanged.into());
    }
    let terms = check(&creating.input, &members)?;
    let late = terms.schedule().first_run.is_previous_month(now);
    if late.map_err(|_| AppError::Billing(BillingFlowError::InvalidSchedule))? && !creating.warned {
        return Err(ChangeError::Stale.into());
    }
    publisher.check_posting().await?;
    for _ in 0..8 {
        let new = NewRule {
            operation: &creating.operation,
            terms: &terms,
            members: &members,
            now,
        };
        if let Some(no) = store.add_rule(new).await? {
            return Ok(no);
        }
        if store.members_version().await?.version != members.version {
            return Err(FormError::CandidatesChanged.into());
        }
        if let Some(no) = store.rule_made_by(&creating.operation).await? {
            return Ok(no);
        }
    }
    Err(StorageError::Conflict.into())
}

/// 定期支払いを1回だけ終了して公開する。公開に失敗しても、終了は残る。
pub async fn end<S: SetupStore, P: BillingRulePublisher>(
    store: &S,
    publisher: &P,
    ending: &Ending,
    now: Timestamp,
) -> AppResult<()> {
    if !is_ended(store, ending).await? {
        let rule = find(store, ending.rule).await?;
        rule.end(ending.last).map_err(|_| match rule.ending {
            Some(_) => AppError::from(ChangeError::Stale),
            None => AppError::Billing(BillingFlowError::InvalidEnding),
        })?;
        if !store.close_rule(ending, now).await? && !is_ended(store, ending).await? {
            return Err(ChangeError::Stale.into());
        }
    }
    // 送れなかった投稿は、あとで自動で送り直す。
    let _unsent = publisher.publish_endings().await;
    Ok(())
}

async fn is_ended(store: &impl SetupStore, ending: &Ending) -> AppResult<bool> {
    match store.rule_ended_by(&ending.operation).await? {
        None => Ok(false),
        Some(done) if done == (ending.rule, ending.last) => Ok(true),
        Some(_) => Err(FormError::AlreadySubmitted.into()),
    }
}

async fn find(store: &impl SetupStore, no: BillingRuleNo) -> AppResult<BillingRule> {
    let rules = store.billing_rules().await?;
    let found = rules.into_iter().find(|rule| rule.no == no);
    found.ok_or(ChangeError::Stale.into())
}
