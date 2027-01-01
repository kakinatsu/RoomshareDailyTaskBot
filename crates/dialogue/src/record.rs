//! 立替と残高調整の対話。下書き・確認・フォームの準備の中身と、それを作る規則。
//!
//! 立替も残高調整も、同じ下書きの流れ（[`crate::draft`]）を通る。一人の利用者は、
//! どちらか一つの下書きを持つ。

use crate::draft::{self, Confirming, DraftGuard, PrepareError, Target};
use roomshare_application::error::{AppError, DraftError, StorageError};
use roomshare_application::ids::{ChannelId, ConfirmationId, GuildId, RequestKey, SessionId};
use roomshare_application::record::{
    calculate, change_delta, check_change, AppResult, Change, Delivery, Member, Preview, Receipt,
    ReceiptKind, RecordForm,
};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;

impl Target for Change {
    fn intent(&self) -> ChangeIntent {
        self.intent
    }
}

/// 入力フォームの段（どの項目を出すか）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// 件名・金額・人・分け方。残高調整では、人・金額・理由。
    /// 定期支払いの回では、金額だけ（最初に入れた画面と同じ）。
    Basic,
    /// 定期支払いの回で、その回だけ変える件名・人・分け方。
    Conditions,
    Ratio,
    /// 一人ずつの金額。
    Amounts,
    Details,
    /// 訂正の理由。
    Reason,
    /// 取消の理由（選択肢「その他」の本文）。
    CancelOther,
    /// 下書きの置き換え（フォームは出さない。置き換える内容を覚えるだけ）。
    Replace,
}

impl Stage {
    /// 数値の段。比率か金額で分ける立替で、負担する人がいれば、その数値を打つ段。ほかは基本の段。
    pub fn of_numbers(input: &RecordForm) -> Self {
        match input {
            RecordForm::Expense(f) | RecordForm::Recurring(_, f) if !f.participants.is_empty() => {
                match f.split {
                    Some(SplitMethod::Share(ShareSplit::Ratio)) => Self::Ratio,
                    Some(SplitMethod::Amounts) => Self::Amounts,
                    Some(SplitMethod::Share(ShareSplit::Equal)) | None => Self::Basic,
                }
            }
            RecordForm::Expense(_) | RecordForm::Recurring(_, _) | RecordForm::Adjustment(_) => {
                Self::Basic
            }
        }
    }
}

/// 入力フォームの定義の版。`V1` は、分け方が均等だけのフォーム。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Definition {
    V1,
    V2,
}

/// 入力フォームの準備。フォームを開いたときに、この内容で出す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormSession {
    pub id: SessionId,
    pub guild: GuildId,
    pub actor: DiscordUserId,
    /// 準備した画面のチャンネル。ほかのチャンネルからは開けない。
    pub channel: ChannelId,
    pub expires: Timestamp,
    pub definition: Definition,
    /// 続きを書く下書きの版。新しく始めるなら `None`。
    pub guard: Option<DraftGuard>,
    /// 準備したときの候補。
    pub members: Vec<Member>,
    pub input: RecordForm,
    pub stage: Stage,
    /// 選べる分け方。
    pub allowed_splits: Vec<SplitMethod>,
    pub change: Option<Change>,
}

impl FormSession {
    /// 立替日を選べるか。定期支払いは対象月と紛らわしいので、訂正でも選べない。
    pub fn selects_expense_date(&self) -> bool {
        match &self.input {
            RecordForm::Expense(_) => self.change.as_ref().is_none_or(|c| c.recurring.is_none()),
            RecordForm::Recurring(_, _) | RecordForm::Adjustment(_) => false,
        }
    }
}

/// 下書き（入力と、訂正・取消の対象）。
pub type Draft = draft::Draft<RecordForm, Change>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationContent {
    preview: Preview,
    record_key: Option<RecordKey>,
    recurring: Option<roomshare_domain::billing::BillingOccurrence>,
}

impl From<Preview> for ConfirmationContent {
    fn from(preview: Preview) -> Self {
        Self {
            preview,
            record_key: None,
            recurring: None,
        }
    }
}

pub type Confirmation = draft::Confirmation<Change, ConfirmationContent>;
impl Confirmation {
    pub fn recurring(&self) -> Option<roomshare_domain::billing::BillingOccurrence> {
        self.target()
            .and_then(|t| t.recurring)
            .or(self.content().recurring)
    }

    pub fn with_recurring(
        mut self,
        o: Option<roomshare_domain::billing::BillingOccurrence>,
    ) -> Self {
        self.preview.recurring = o;
        self
    }

    pub fn preview(&self) -> &Preview {
        &self.content().preview
    }

    /// 確認を出した時刻。
    pub fn prepared_at(&self) -> Option<Timestamp> {
        self.expires().checked_sub(draft::CONFIRMATION_LIFETIME)
    }

    pub fn record_key(&self) -> Option<&RecordKey> {
        self.target()
            .map(|c| &c.record)
            .or(self.content().record_key.as_ref())
    }

    pub fn with_record_key(mut self, key: RecordKey) -> Self {
        self.preview.record_key = Some(key);
        self
    }
}

/// 一人分の下書き・確認・受領（保存層が読み戻す形）。
pub type Workspace = draft::Workspace<RecordForm, Change, ConfirmationContent, Receipt>;

/// 一人分の下書き・確認・受領。操作は [`crate::draft`] の規則に、記録の中身の規則を足して行う。
/// 失敗した操作は何も変えない。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Drafts(Workspace);

impl From<Workspace> for Drafts {
    fn from(workspace: Workspace) -> Self {
        Self(workspace)
    }
}

impl Drafts {
    /// 保存層が書き出すための、中身。
    pub fn workspace(&self) -> &Workspace {
        &self.0
    }

    /// `now` に使える下書き。
    pub fn current(&self, now: Timestamp) -> Option<&Draft> {
        self.0.current(now)
    }

    /// 今の確認の名前。下書きの今の版に出した、まだ確定できる確認。
    pub fn active_confirmation(&self, now: Timestamp) -> Option<&ConfirmationId> {
        self.0.active_confirmation(now).map(|c| c.id())
    }

    /// 確認 `id` を確定した受領。
    pub fn receipt(&self, id: &ConfirmationId) -> Option<&Receipt> {
        self.0.receipt(id)
    }

    /// 下書きを、訂正・取消の対象 `change` とともに保存する。
    pub fn save(
        &mut self,
        session: &RequestKey,
        guard: Option<&DraftGuard>,
        input: RecordForm,
        change: Option<Change>,
        now: Timestamp,
    ) -> AppResult<Draft> {
        self.0
            .save(session, guard.map(DraftGuard::claim), input, change, now)
            .map_err(AppError::from)
    }

    pub fn discard(
        &mut self,
        guard: &DraftGuard,
        request: &RequestKey,
        now: Timestamp,
    ) -> AppResult<()> {
        self.0
            .discard(request, guard.claim(), now)
            .map_err(AppError::from)
    }

    /// 下書きを、訂正・取消の対象 `change` を持つ新しい下書き（`new_id` の最初の版）に置き換える。
    pub fn replace(
        &mut self,
        guard: &DraftGuard,
        request: &RequestKey,
        new_id: &RequestKey,
        input: RecordForm,
        change: Option<Change>,
        now: Timestamp,
    ) -> AppResult<Draft> {
        self.0
            .replace(request, guard.claim(), new_id, input, change, now)
            .map_err(AppError::from)
    }

    /// 下書きの版に対して、確認を出す。訂正・取消の規則（[`check_change`]）と計算（[`calculate`]）を通す。
    pub fn prepare(
        &mut self,
        guard: &DraftGuard,
        members: &[Member],
        now: Timestamp,
    ) -> AppResult<Confirmation> {
        self.0
            .prepare(
                guard.claim(),
                now,
                |d| check_change(&d.input().for_confirmation(d.target(), now), d.target()),
                |d| {
                    calculate(&d.input().for_confirmation(d.target(), now), members).map(
                        |preview| ConfirmationContent {
                            preview,
                            record_key: None,
                            recurring: d.input().recurring(),
                        },
                    )
                },
            )
            .map_err(|e| match e {
                PrepareError::Unavailable => AppError::Draft(DraftError::Unavailable),
                PrepareError::Content(e) => e,
            })
    }

    pub fn prepare_record(
        &mut self,
        guard: &DraftGuard,
        members: &[Member],
        now: Timestamp,
        fresh: impl FnOnce() -> AppResult<RecordKey>,
    ) -> AppResult<Confirmation> {
        let mut next = self.clone();
        let mut c = next.prepare(guard, members, now)?;
        if c.record_key().is_none() {
            c = c.with_record_key(fresh()?);
            next.0.restore_confirmation(c.clone());
        }
        *self = next;
        Ok(c)
    }

    /// 確定する。確認に内部の名前があればそれを使い、なければ `fresh` にする。
    /// `check` は、記録する前に受領を確かめる（台帳につながるかなど）。失敗したら何も変えない。
    /// すでに確定していたら、そのときの受領を返す（`check` は呼ばない）。
    pub fn confirm(
        &mut self,
        id: &str,
        guard: &DraftGuard,
        now: Timestamp,
        fresh: RecordKey,
        check: impl FnOnce(&Receipt) -> AppResult<()>,
    ) -> AppResult<Receipt> {
        let ready = match self.0.begin_confirm(id, guard.claim(), now)? {
            Confirming::Done(receipt) => return Ok(receipt),
            Confirming::Ready(ready) => ready,
        };
        let c = ready.confirmation();
        let kind = match c.target() {
            Some(target) => ReceiptKind::Changed {
                delta: change_delta(&target.before, c.preview(), target.intent),
                target: Box::new(target.clone()),
            },
            None => ReceiptKind::Registered {
                record: c.record_key().cloned().unwrap_or(fresh),
                no: None,
            },
        };
        let receipt = Receipt {
            recurring: c.recurring(),
            kind,
            confirmation: c.id().clone(),
            preview: c.preview().clone(),
            at: now,
            delivery: Delivery::Pending,
        };
        check(&receipt)?;
        ready.commit(receipt.clone());
        Ok(receipt)
    }
}

/// 取消の確認を出す。`request` は取消のフォームを送った要求。確認の内容は、元の記録の今の版。
pub fn cancellation(
    request: &RequestKey,
    change: Change,
    now: Timestamp,
) -> AppResult<Confirmation> {
    let preview = change.before.clone();
    Confirmation::cancellation(request, change, preview.into(), now)
        .ok_or(AppError::Storage(StorageError::InvalidData))
}

pub mod flow;

#[cfg(test)]
mod tests;
