//! 立替・残高調整の手順（ユースケース）。
//!
//! フォームの制約と取消理由の文言は [`Frontend`] が、公開先の確認と配送は [`RecordPublisher`] が受け持つ。

use super::{
    calculate, cancellation, validate_reason, AppResult, Change, Confirmation, Definition, Draft,
    Drafts, FormSession, Member, ReasonInput, Receipt, RecordForm, Reference, Stage,
};
use crate::draft::{DraftGuard, RequestKey};
use crate::error::{
    AppError, ChangeError, ConfirmationError, DraftError, FormError, FormUse, SettlementError,
    StorageError,
};
use crate::ids::{ChannelId, GuildId, IdUnavailable, SessionId};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordFamily, RecordKey};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::{Duration, Timestamp};

/// 下書きの状態を書き換えるときに、あわせて読む行。
#[derive(Clone, Copy, Debug)]
pub enum Lookup<'a> {
    None,
    /// このフォームの送信で保存した下書き。
    Adopt(&'a RequestKey),
    /// この要求で行った破棄。
    Discard(&'a RequestKey),
    /// この要求で行った置き換え。
    Replace(&'a RequestKey),
    /// この確認の受領と、確認そのもの。
    Confirm(&'a str),
}

#[expect(
    clippy::large_enum_variant,
    reason = "1 回の依頼で一つ作ってすぐ使い終わる値"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Pending(Confirmation),
    Closed,
}

/// 台帳（記録のイベントの列）。確定の前に読んでおき、確定してよいかを確かめる。
pub trait History {
    /// 残高調整の受領 `receipt` を、今の台帳の末尾につなげてよいか。
    fn check_append(&self, receipt: &Receipt) -> AppResult<()>;
    /// 記録 `record` の今の版のイベント。
    fn head(&self, record: &RecordKey) -> Option<EventSeq>;
}

/// 立替・残高調整の保存先。サーバーと、操作した人で絞ってある。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait RecordStore {
    type History: History;

    /// 会計メンバー（参加中と停止中の全員）。一人もいなければ誤り。
    async fn members(&self) -> AppResult<Vec<Member>>;
    /// 保存された今の下書き。期限は見ない。
    async fn stored_draft(&self) -> AppResult<Option<Draft>>;
    /// フォームの送信 `session` で保存した下書き。
    async fn adopted(&self, session: &RequestKey) -> AppResult<Option<Draft>>;
    /// 確認 `id` の受領。
    async fn receipt(&self, id: &str) -> AppResult<Option<Receipt>>;
    /// 下書きの版 `guard` を確定した受領。
    async fn receipt_for(&self, guard: &DraftGuard) -> AppResult<Option<Receipt>>;
    /// 確認 `id` の版。行がなければ `None`。
    async fn operation_guard(&self, id: &str) -> AppResult<Option<DraftGuard>>;
    /// 確認 `id`。行がなければ `None`。
    async fn operation(&self, id: &str) -> AppResult<Option<Operation>>;
    /// 取消の確認を書く。同じ名前の確認がすでにあれば書かない。ほかの取消の確認は使えなくする。
    async fn put_cancellation(&self, c: &Confirmation) -> AppResult<()>;
    /// 下書きの状態を読み、`f` で書き換えて保存する。ほかの書き込みと重なったら、読み直してやり直す。
    /// `f` が失敗しても、読んだままの状態を書き戻す（失敗した操作は何も変えない）。
    async fn update<T>(
        &self,
        lookup: Lookup<'_>,
        f: impl FnMut(&mut Drafts) -> AppResult<T>,
    ) -> AppResult<T>;
    /// フォームの準備。ほかの人の準備なら誤り。
    async fn session(&self, id: &SessionId) -> AppResult<FormSession>;
    async fn put_session(&self, s: &FormSession) -> AppResult<()>;
    async fn history(&self) -> AppResult<Self::History>;
    /// 最初のイベントが `original` の記録が、精算済みか。
    async fn is_settled(&self, original: EventSeq) -> AppResult<bool>;
    /// 残高調整が参照する記録（立替・残高調整・精算）。
    async fn adjustment_reference(&self, id: &RecordKey) -> AppResult<Reference>;
    /// 訂正・取消の対象。元の記録の今の版を写す。理由は空。
    async fn change_target(&self, id: &RecordKey, intent: ChangeIntent) -> AppResult<Change>;
}

pub trait Runtime {
    fn now(&self) -> Timestamp;
    fn fresh_session(&self) -> Result<SessionId, IdUnavailable>;
    /// 新しい記録の内部の名前。
    fn fresh_record(&self) -> Result<RecordKey, IdUnavailable>;
    /// フォームの準備を使える長さ。
    fn form_lifetime(&self) -> Duration;
}

pub trait Frontend {
    type Error: From<AppError>;

    /// 準備 `s` のフォームが、画面に収まるか。
    fn check_form(&self, s: &FormSession) -> Result<(), Self::Error>;
    /// 取消の理由の選択肢を選んだときの、理由の本文。「その他」は空（利用者が書く）。
    fn preset_reason(&self, preset: ReasonPreset) -> String;
}

#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait RecordPublisher {
    type Error;

    /// 記録を公開する場所が使えるか（確定の前に確かめる）。
    async fn check_posting(&self) -> Result<(), Self::Error>;
    /// 確定した記録 `record` の、まだ公開していない受領を公開する。
    async fn publish(&self, record: &RecordKey) -> Result<(), Self::Error>;
}

/// 準備をどこから始めるか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    New,
    /// 新しい残高調整。参照する記録があれば、その名前。
    Adjustment(Option<RecordKey>),
    Change(RecordKey, ChangeIntent),
    Resume,
    Known(DraftGuard, Stage),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub guild: GuildId,
    pub actor: DiscordUserId,
    pub channel: ChannelId,
}

/// 下書きの画面。確認を出せたらその内容、出せなければ理由と入力のまとめを見せる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftScreen {
    pub draft: Draft,
    pub confirmation: Result<Confirmation, AppError>,
    pub basic: FormSession,
    /// その回だけの条件を開くフォーム（定期支払いの回だけ）。
    pub conditions: Option<FormSession>,
    /// 数値の段（比率・金額）を開くフォーム。
    pub numbers: Option<FormSession>,
    /// 説明の段を開くフォーム（立替だけ）。
    pub details: Option<FormSession>,
    /// 訂正の理由を開くフォーム（訂正だけ）。
    pub reason: Option<FormSession>,
    pub page: usize,
    /// 画面を作れなかったときに、準備し直す入口。
    pub entry: Entry,
}

#[expect(
    clippy::large_enum_variant,
    reason = "1 回の依頼で一つ作ってすぐ使い終わる値"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordScreen<E> {
    /// 保存済みの下書きがある。続けるか、破棄するかを選ぶ。
    DraftChoice(Draft),
    /// 別の下書きがある。それを続けるか、置き換えるかを選ぶ（置き換える内容は `session`）。
    ChangeDraftChoice {
        draft: Draft,
        session: FormSession,
    },
    /// 取消の理由の選択肢。選んだ理由ごとの準備。
    CancelChoice(Vec<(ReasonPreset, FormSession)>),
    /// フォームを開くボタン。
    Ready(FormSession),
    Draft(Box<DraftScreen>),
    /// 準備できなかった。同じ入口から準備し直せる。
    Progress {
        entry: Entry,
        problem: E,
    },
    CancelConfirmation {
        confirmation: Confirmation,
        page: usize,
    },
    Result(Receipt),
    Discarded,
}

#[expect(
    clippy::large_enum_variant,
    reason = "1 回の依頼で一つ作ってすぐ使い終わる値"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opening {
    Form(FormSession),
    /// 準備の期限が切れた。下書きがあるので、その段から準備し直す。
    Expired(Entry),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    pub input: RecordForm,
    /// 理由の欄の本文（前後の空白を除く）。理由の段でなければ見ない。
    pub reason: Option<String>,
}

/// 1 回の依頼ごとに作る。
pub struct Records<'a, S, R, F, D> {
    store: &'a S,
    runtime: &'a R,
    frontend: &'a F,
    delivery: &'a D,
    scope: Scope,
}

type Flow<T, F> = Result<T, <F as Frontend>::Error>;
type Screen<F> = RecordScreen<<F as Frontend>::Error>;

fn app<E: From<AppError>>(e: impl Into<AppError>) -> E {
    E::from(e.into())
}

fn invalid() -> AppError {
    AppError::Storage(StorageError::InvalidData)
}

impl<'a, S, R, F, D> Records<'a, S, R, F, D>
where
    S: RecordStore,
    R: Runtime,
    F: Frontend,
    D: RecordPublisher,
    F::Error: From<D::Error>,
{
    pub fn new(
        store: &'a S,
        runtime: &'a R,
        frontend: &'a F,
        delivery: &'a D,
        scope: Scope,
    ) -> Self {
        Self {
            store,
            runtime,
            frontend,
            delivery,
            scope,
        }
    }

    pub async fn draft(&self) -> AppResult<Option<Draft>> {
        let now = self.runtime.now();
        Ok(self.store.stored_draft().await?.filter(|d| d.is_live(now)))
    }

    pub async fn prepare(&self, entry: &Entry) -> Flow<Screen<F>, F> {
        let current = if matches!(entry, Entry::Change(_, ChangeIntent::Cancel)) {
            None
        } else {
            self.draft().await?
        };
        if let (Entry::New, Some(d)) = (entry, &current) {
            return Ok(RecordScreen::DraftChoice(d.clone()));
        }
        self.delivery.check_posting().await?;
        let members = self.store.members().await?;
        let (guard, input, stage, change) = match entry {
            Entry::New => (
                None,
                RecordForm::new_expense(&members, self.scope.actor).dated_today(self.runtime.now()),
                Stage::Basic,
                None,
            ),
            Entry::Adjustment(origin) => {
                let reference = match origin {
                    Some(id) => Some(self.store.adjustment_reference(id).await?),
                    None => None,
                };
                let input = RecordForm::new_adjustment(reference);
                if let Some(d) = current {
                    let session = self
                        .session(
                            &members,
                            Some(d.guard().clone()),
                            input,
                            Stage::Replace,
                            None,
                        )
                        .await?;
                    return Ok(RecordScreen::ChangeDraftChoice { draft: d, session });
                }
                (None, input, Stage::Basic, None)
            }
            Entry::Change(id, intent) => {
                let ch = self.store.change_target(id, *intent).await?;
                match intent {
                    ChangeIntent::Cancel => return self.cancel_choice(&members, ch).await,
                    ChangeIntent::Correct => {}
                }
                if let Some(d) = current {
                    let session = self
                        .session(
                            &members,
                            Some(d.guard().clone()),
                            ch.before.input(),
                            Stage::Replace,
                            Some(ch),
                        )
                        .await?;
                    return Ok(RecordScreen::ChangeDraftChoice { draft: d, session });
                }
                (None, ch.before.input(), Stage::Basic, Some(ch))
            }
            Entry::Resume => {
                let d = current.ok_or(AppError::Draft(DraftError::NotFound))?;
                // 数値の段の入力が足りなければ、その段から続ける。
                let numbers = d.input().numbers_stage();
                let stage = if numbers != Stage::Basic && calculate(d.input(), &members).is_err() {
                    numbers
                } else {
                    Stage::Basic
                };
                let (guard, input, change, _) = d.into_parts();
                (Some(guard), input, stage, change)
            }
            Entry::Known(g, stage) => {
                let d = current
                    .filter(|d| d.guard() == g)
                    .ok_or(AppError::Draft(DraftError::Unavailable))?;
                let split = match stage {
                    Stage::Ratio => Some(SplitMethod::Share(ShareSplit::Ratio)),
                    Stage::Amounts => Some(SplitMethod::Amounts),
                    Stage::Basic
                    | Stage::Conditions
                    | Stage::Details
                    | Stage::Reason
                    | Stage::CancelOther
                    | Stage::Replace => None,
                };
                if split.is_some() && split != d.input().split() {
                    return Err(app(DraftError::SplitChanged));
                }
                let (guard, input, change, _) = d.into_parts();
                (Some(guard), input, *stage, change)
            }
        };
        let session = self.session(&members, guard, input, stage, change).await?;
        Ok(RecordScreen::Ready(session))
    }

    /// フォームの準備を作って保存する。置き換えの段のほかは、フォームが画面に収まることを先に確かめる。
    async fn session(
        &self,
        members: &[Member],
        guard: Option<DraftGuard>,
        input: RecordForm,
        stage: Stage,
        change: Option<Change>,
    ) -> Flow<FormSession, F> {
        let session = FormSession {
            change,
            id: self.runtime.fresh_session().map_err(AppError::from)?,
            guild: self.scope.guild,
            actor: self.scope.actor,
            channel: self.scope.channel,
            expires: self
                .runtime
                .now()
                .checked_add(self.runtime.form_lifetime())
                .ok_or_else(invalid)?,
            definition: Definition::V2,
            guard,
            members: members.into(),
            input,
            stage,
            allowed_splits: vec![
                SplitMethod::Share(ShareSplit::Equal),
                SplitMethod::Share(ShareSplit::Ratio),
                SplitMethod::Amounts,
            ],
        };
        match stage {
            Stage::Replace => {}
            Stage::Basic
            | Stage::Ratio
            | Stage::Amounts
            | Stage::Conditions
            | Stage::Details
            | Stage::Reason
            | Stage::CancelOther => self.frontend.check_form(&session)?,
        }
        self.store.put_session(&session).await?;
        Ok(session)
    }

    /// 取消の理由の選択肢。選択肢ごとに、その理由を入れた準備を作る。残高調整では「全額返金」を出さない。
    async fn cancel_choice(&self, members: &[Member], change: Change) -> Flow<Screen<F>, F> {
        let mut choices = vec![];
        for preset in [
            ReasonPreset::Mistake,
            ReasonPreset::FullRefund,
            ReasonPreset::NoCharge,
            ReasonPreset::Other,
        ] {
            if preset == ReasonPreset::NoCharge && change.recurring.is_none() {
                continue;
            }
            if preset == ReasonPreset::FullRefund && change.family() == RecordFamily::Adjustment {
                continue;
            }
            let mut ch = change.clone();
            ch.reason = ReasonInput {
                preset: Some(preset),
                text: self.frontend.preset_reason(preset),
            };
            let s = self
                .session(
                    members,
                    None,
                    ch.before.input(),
                    Stage::CancelOther,
                    Some(ch),
                )
                .await?;
            choices.push((preset, s));
        }
        Ok(RecordScreen::CancelChoice(choices))
    }

    pub async fn open(&self, id: &SessionId) -> Flow<Opening, F> {
        let s = self.store.session(id).await?;
        if s.channel != self.scope.channel {
            return Err(app(FormError::OtherChannel(FormUse::Open)));
        }
        if self.runtime.now() >= s.expires {
            return match s.guard {
                Some(g) => Ok(Opening::Expired(Entry::Known(g, s.stage))),
                None => Err(app(FormError::Expired)),
            };
        }
        Ok(Opening::Form(s))
    }

    /// 送信されたフォームの準備。送信の値を読む前に確かめる。
    pub async fn submitted_form(&self, id: &SessionId) -> Flow<FormSession, F> {
        let s = self.store.session(id).await?;
        if s.stage == Stage::Replace {
            return Err(app(ConfirmationError::Mismatch));
        }
        if s.channel != self.scope.channel {
            return Err(app(FormError::OtherChannel(FormUse::Submit)));
        }
        Ok(s)
    }

    /// フォームの送信。下書きを保存して、下書きの画面を返す。取消の理由なら、取消の確認を出す。
    pub async fn submit(&self, s: FormSession, submitted: Submission) -> Flow<Screen<F>, F> {
        let Submission { input, reason } = submitted;
        // 送り直しでも同じ入力になるよう、送信した時刻ではなく準備した時刻をもとにする。
        let prepared = s
            .expires
            .checked_sub(self.runtime.form_lifetime())
            .ok_or_else(invalid)?;
        let input = input.with_dated_input(prepared);
        let mut change = s.change.clone();
        match s.stage {
            Stage::Reason | Stage::CancelOther => {
                let text = reason.ok_or(AppError::Form(FormError::MissingReason))?;
                let ch = change.as_mut().ok_or_else(invalid)?;
                ch.reason.text = text;
                validate_reason(ch)?;
            }
            Stage::Basic
            | Stage::Conditions
            | Stage::Ratio
            | Stage::Amounts
            | Stage::Details
            | Stage::Replace => {}
        }
        let key = session_key(&s.id)?;
        if s.stage == Stage::CancelOther {
            if let Some(r) = self
                .store
                .receipt_for(&DraftGuard::first(key.clone()))
                .await?
            {
                if r.change() != change.as_ref() {
                    return Err(app(FormError::AlreadySubmitted));
                }
                return Ok(RecordScreen::Result(r));
            }
            if self.runtime.now() >= s.expires {
                return Err(app(ConfirmationError::Expired));
            }
            let c = self
                .prepare_cancel(change.ok_or_else(invalid)?, &key)
                .await?;
            return Ok(cancel_screen(c));
        }
        let adopted = self.store.adopted(&key).await?;
        if let Some(old) = &adopted {
            if old.input() != &input || old.target() != change.as_ref() {
                return Err(app(FormError::AlreadySubmitted));
            }
            if let Some(receipt) = self.store.receipt_for(old.guard()).await? {
                return Ok(RecordScreen::Result(receipt));
            }
        }
        if adopted.is_none() && self.runtime.now() >= s.expires {
            return Err(app(FormError::ExpiredBeforeSave));
        }
        if s.members != self.store.members().await? {
            return Err(app(FormError::CandidatesChanged));
        }
        let draft = match self
            .save_draft(&key, s.guard.as_ref(), input, change, s.expires)
            .await
        {
            Ok(d) => d,
            Err(e) => {
                if s.guard.is_none() {
                    if let Some(d) = self.draft().await? {
                        return Ok(RecordScreen::DraftChoice(d));
                    }
                }
                return Err(e.into());
            }
        };
        // 確定したあとの送り直しなら、終わった下書きの確認を出さずに受領を返す。
        if let Some(receipt) = self.store.receipt_for(draft.guard()).await? {
            return Ok(RecordScreen::Result(receipt));
        }
        self.draft_screen(&draft, 0).await
    }

    async fn save_draft(
        &self,
        session: &RequestKey,
        guard: Option<&DraftGuard>,
        input: RecordForm,
        change: Option<Change>,
        valid_until: Timestamp,
    ) -> AppResult<Draft> {
        self.store
            .update(Lookup::Adopt(session), |s| {
                let now = self.runtime.now();
                let adopted = s.workspace().adopted().any(|(k, _)| k == session);
                if !adopted && now >= valid_until {
                    return Err(AppError::Form(FormError::ExpiredBeforeSave));
                }
                s.save(session, guard, input.clone(), change.clone(), now)
            })
            .await
    }

    /// 下書きの画面。確認を出し、続きのフォームの準備を作る。準備できなければ、準備し直す入口を返す。
    pub async fn draft_screen(&self, draft: &Draft, page: usize) -> Flow<Screen<F>, F> {
        if self
            .draft()
            .await?
            .is_none_or(|d| d.guard() != draft.guard())
        {
            return Err(app(DraftError::Unavailable));
        }
        let members = self.store.members().await?;
        let confirmation = self.prepare_confirmation(draft.guard()).await;
        let stage = draft.input().numbers_stage();
        let entry = Entry::Known(draft.guard().clone(), stage);
        let sessions = async {
            let session = |stage| {
                self.session(
                    &members,
                    Some(draft.guard().clone()),
                    draft.input().clone(),
                    stage,
                    draft.target().cloned(),
                )
            };
            let basic = session(Stage::Basic).await?;
            let conditions = match draft.input() {
                RecordForm::Recurring(_, _) => Some(session(Stage::Conditions).await?),
                RecordForm::Expense(_) | RecordForm::Adjustment(_) => None,
            };
            let numbers = match stage {
                Stage::Basic => None,
                Stage::Ratio
                | Stage::Amounts
                | Stage::Conditions
                | Stage::Details
                | Stage::Reason
                | Stage::CancelOther
                | Stage::Replace => Some(session(stage).await?),
            };
            let details = match draft.input() {
                RecordForm::Expense(_) | RecordForm::Recurring(_, _) => {
                    Some(session(Stage::Details).await?)
                }
                RecordForm::Adjustment(_) => None,
            };
            let reason = match draft.target() {
                Some(_) => Some(session(Stage::Reason).await?),
                None => None,
            };
            Ok::<_, F::Error>((basic, conditions, numbers, details, reason))
        };
        Ok(match sessions.await {
            Ok((basic, conditions, numbers, details, reason)) => {
                RecordScreen::Draft(Box::new(DraftScreen {
                    draft: draft.clone(),
                    confirmation,
                    basic,
                    conditions,
                    numbers,
                    details,
                    reason,
                    page,
                    entry,
                }))
            }
            Err(problem) => RecordScreen::Progress { entry, problem },
        })
    }

    /// 下書きの版 `guard` に、確認を出す。
    async fn prepare_confirmation(&self, guard: &DraftGuard) -> AppResult<Confirmation> {
        let members = self.store.members().await?;
        self.store
            .update(Lookup::None, |s| {
                s.prepare_record(guard, &members, self.runtime.now(), || {
                    self.runtime.fresh_record().map_err(AppError::from)
                })
            })
            .await
    }

    /// 確認の内容の別のページ。取消の確認か、下書きの画面。
    pub async fn preview(&self, id: &str, page: usize) -> Flow<Screen<F>, F> {
        let c = self.confirmation(id).await?;
        if self.runtime.now() >= c.expires() {
            return Err(app(ConfirmationError::Expired));
        }
        if c.target()
            .is_some_and(|ch| ch.intent == ChangeIntent::Cancel)
        {
            return Ok(RecordScreen::CancelConfirmation {
                confirmation: c,
                page,
            });
        }
        let draft = self
            .draft()
            .await?
            .filter(|d| d.guard() == c.guard())
            .ok_or(AppError::Draft(DraftError::Unavailable))?;
        self.draft_screen(&draft, page).await
    }

    /// 取消の理由の選択肢（「その他」以外）を選んだ。取消の確認を出す。
    pub async fn pick_cancel(&self, id: &SessionId) -> Flow<Screen<F>, F> {
        let s = self.store.session(id).await?;
        if s.channel != self.scope.channel {
            return Err(app(ConfirmationError::Expired));
        }
        let picked = s.change.as_ref().is_some_and(|ch| {
            ch.intent == ChangeIntent::Cancel && ch.reason.preset != Some(ReasonPreset::Other)
        });
        if s.stage != Stage::CancelOther || !picked {
            return Err(app(ConfirmationError::Mismatch));
        }
        let key = session_key(&s.id)?;
        if let Some(r) = self
            .store
            .receipt_for(&DraftGuard::first(key.clone()))
            .await?
        {
            return Ok(RecordScreen::Result(r));
        }
        if self.runtime.now() >= s.expires {
            return Err(app(ConfirmationError::Expired));
        }
        let c = self
            .prepare_cancel(s.change.ok_or_else(invalid)?, &key)
            .await?;
        Ok(cancel_screen(c))
    }

    /// 取消の確認を出す。同じ要求の二度目は、一度目の確認を返す（対象が違えば誤り）。
    async fn prepare_cancel(
        &self,
        change: Change,
        request: &RequestKey,
    ) -> AppResult<Confirmation> {
        if change.intent != ChangeIntent::Cancel {
            return Err(AppError::Confirmation(ConfirmationError::Mismatch));
        }
        validate_reason(&change)?;
        let id = request.as_str();
        match self.store.operation(id).await? {
            Some(Operation::Pending(c)) if c.target() == Some(&change) => return Ok(c),
            Some(Operation::Pending(_)) => {
                return Err(AppError::Form(FormError::AlreadySubmitted));
            }
            Some(Operation::Closed) => {
                return Err(AppError::Confirmation(ConfirmationError::Expired));
            }
            None => {}
        }
        let c = cancellation(request, change, self.runtime.now())?;
        self.store.put_cancellation(&c).await?;
        let stored = self.confirmation(id).await?;
        if stored.target() != c.target() {
            return Err(AppError::Form(FormError::AlreadySubmitted));
        }
        Ok(stored)
    }

    /// 確定を待っている確認 `id`。
    async fn confirmation(&self, id: &str) -> AppResult<Confirmation> {
        match self.store.operation(id).await? {
            Some(Operation::Pending(c)) => Ok(c),
            Some(Operation::Closed) => Err(AppError::Confirmation(ConfirmationError::Expired)),
            None => Err(AppError::Storage(StorageError::ConfirmationReadFailed)),
        }
    }

    /// 置き換えの段の準備（別の下書きを置き換える内容）で、今の下書きを置き換え、その基本の段を準備する。
    pub async fn replace(&self, id: &SessionId) -> Flow<Screen<F>, F> {
        let s = self.store.session(id).await?;
        if s.stage != Stage::Replace {
            return Err(app(ConfirmationError::Mismatch));
        }
        if s.channel != self.scope.channel || self.runtime.now() >= s.expires {
            return Err(app(ConfirmationError::Expired));
        }
        let key = session_key(&s.id)?;
        let guard = s
            .guard
            .as_ref()
            .ok_or(AppError::Draft(DraftError::Unavailable))?;
        let d = self
            .replace_draft(guard, &key, &key, s.input, s.change)
            .await?;
        self.prepare(&Entry::Known(d.guard().clone(), Stage::Basic))
            .await
    }

    /// 下書きを、新しい立替（`new_id` の最初の版）に置き換え、その基本の段を準備する。
    pub async fn replace_with_new(
        &self,
        guard: &DraftGuard,
        request: &RequestKey,
        new_id: &RequestKey,
    ) -> Flow<Screen<F>, F> {
        let members = self.store.members().await?;
        let input =
            RecordForm::new_expense(&members, self.scope.actor).dated_today(self.runtime.now());
        let d = self
            .replace_draft(guard, request, new_id, input, None)
            .await?;
        self.prepare(&Entry::Known(d.guard().clone(), Stage::Basic))
            .await
    }

    async fn replace_draft(
        &self,
        guard: &DraftGuard,
        request: &RequestKey,
        new_id: &RequestKey,
        input: RecordForm,
        change: Option<Change>,
    ) -> AppResult<Draft> {
        self.store
            .update(Lookup::Replace(request), |s| {
                s.replace(
                    guard,
                    request,
                    new_id,
                    input.clone(),
                    change.clone(),
                    self.runtime.now(),
                )
            })
            .await
    }

    pub async fn discard(&self, guard: &DraftGuard, request: &RequestKey) -> Flow<Screen<F>, F> {
        self.store
            .update(Lookup::Discard(request), |s| {
                s.discard(guard, request, self.runtime.now())
            })
            .await?;
        Ok(RecordScreen::Discarded)
    }

    /// 確認 `id` を確定し、記録を公開して、受領を返す。
    pub async fn confirm(&self, id: &str) -> Flow<Screen<F>, F> {
        let guard = self
            .store
            .operation_guard(id)
            .await?
            .ok_or(AppError::Storage(StorageError::ConfirmationReadFailed))?;
        if self.store.receipt_for(&guard).await?.is_none() {
            self.delivery.check_posting().await?;
        }
        let receipt = self.commit(id, &guard).await?;
        self.delivery.publish(receipt.record()).await?;
        let receipt = self
            .store
            .receipt_for(&guard)
            .await?
            .ok_or(AppError::Storage(StorageError::ReceiptReadFailed))?;
        Ok(RecordScreen::Result(receipt))
    }

    /// 確定する。残高調整は、台帳の末尾につなげてよいかを先に確かめる。
    /// 確定できなかったときは、精算されたか・元の記録が変わったかを見て、理由を詳しくする。
    async fn commit(&self, id: &str, guard: &DraftGuard) -> AppResult<Receipt> {
        let history = self.store.history().await?;
        if let Some(receipt) = self.store.receipt(id).await? {
            return Ok(receipt);
        }
        let fresh = match self.store.operation(id).await? {
            Some(Operation::Pending(c)) => c.record_key().cloned().ok_or_else(invalid)?,
            Some(Operation::Closed) => {
                return Err(AppError::Confirmation(ConfirmationError::NotFound))
            }
            None => return Err(AppError::Storage(StorageError::ConfirmationReadFailed)),
        };
        let saved = self
            .store
            .update(Lookup::Confirm(id), |s| {
                s.confirm(id, guard, self.runtime.now(), fresh.clone(), |r| {
                    match r.family() {
                        RecordFamily::Adjustment => history.check_append(r),
                        RecordFamily::Expense => Ok(()),
                    }
                })
                .map(|_| ())
            })
            .await;
        if let Err(error) = saved {
            if self.store.receipt(id).await?.is_some() {
                return Err(error);
            }
            if let Ok(c) = self.confirmation(id).await {
                if let Some(ch) = c.target() {
                    if self.store.is_settled(ch.original).await? != ch.settled {
                        return Err(AppError::Settlement(SettlementError::ClosedChanged));
                    }
                    let now = self.store.history().await?;
                    if now.head(&ch.record) != Some(ch.previous) {
                        return Err(AppError::Change(ChangeError::Stale));
                    }
                }
            }
            return Err(error);
        }
        self.store
            .receipt(id)
            .await?
            .ok_or(AppError::Storage(StorageError::ReceiptReadFailed))
    }
}

fn cancel_screen<E>(c: Confirmation) -> RecordScreen<E> {
    RecordScreen::CancelConfirmation {
        confirmation: c,
        page: 0,
    }
}

/// フォームの準備の名前を、要求の鍵にする（準備の名前は、送信を見分ける鍵を兼ねる）。
fn session_key(id: &SessionId) -> AppResult<RequestKey> {
    RequestKey::parse(id.as_str()).ok_or_else(invalid)
}

#[cfg(test)]
mod tests;
