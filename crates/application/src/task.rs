//! 通常タスクの手順（ユースケース）。
//!
//! 操作は二度当てない。操作ごとに鍵（[`OperationKey`]）を決め、まず「受け付けた」記録を残してから
//! タスクを書き換える。書き換えの応答が失われても、同じ鍵で再確認すれば、同じ操作の結果に戻れる。
//! 書き換えは、読んだ版のままのときだけ通る（保存先が確かめる）。版が変わっていたら、読み直して判定し直す。

pub mod board;
pub mod delivery;

use crate::ids::{ChannelId, GuildId, IdUnavailable, InteractionId, SessionId};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::Revision;
use roomshare_domain::task::{
    CancelReason, InputError, Task, TaskAction, TaskChange, TaskCommand, TaskError, TaskEvent,
    TaskEventKind, TaskId, TaskInput, TaskOutcome, TaskState, UNDO_WINDOW,
};
use roomshare_domain::time::{Duration, Timestamp};
use std::num::NonZeroU64;

/// 一覧・履歴の 1 ページの件数。保存先は、次のページがあるかを知るために 1 件多く返す。
pub const PAGE_SIZE: usize = 10;
const PAGE_MAX: u64 = 100_000;
/// 書き換えが競合したときに、読み直して判定し直す回数。
const ATTEMPTS: usize = 4;

/// 一覧・履歴のページ番号。0 から。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Page(u64);

impl Page {
    pub const FIRST: Self = Self(0);

    pub fn new(value: u64) -> Option<Self> {
        (value <= PAGE_MAX).then_some(Self(value))
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

/// タスクの操作の記録の通し番号（保存先が振る）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordSeq(NonZeroU64);

impl RecordSeq {
    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }
}

/// 元に戻せる操作の鍵。フォームの送信は、そのフォームの最初の ID で、ボタンの押下は、その操作の ID で呼ぶ。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OriginalKey {
    Form(SessionId),
    Interaction(InteractionId),
}

/// 操作の鍵。同じ操作を二度当てないために使う。元に戻す操作は、戻す操作の鍵から作る。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OperationKey {
    Original(OriginalKey),
    Undo(OriginalKey),
}

impl OperationKey {
    /// 元に戻せる操作の鍵か。元に戻す操作そのものは、元に戻せない。
    pub fn original(&self) -> Option<&OriginalKey> {
        match self {
            Self::Original(key) => Some(key),
            Self::Undo(_) => None,
        }
    }
}

/// ボタンひとつで行う状態の変更。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Complete,
    Reopen,
}

/// 受け付けた操作の中身。どこから来たか（フォーム、ボタン、元に戻す）で、鍵の作り方が決まる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestKind {
    /// フォームからの作成。
    Create {
        session: SessionId,
        input: TaskInput,
    },
    /// フォームからの変更。
    Edit {
        session: SessionId,
        expected: Revision,
        input: TaskInput,
    },
    /// フォームからの取消。理由は未検証のまま持つ（ドメイン層が、未完了かを先に確かめてから理由を確かめる）。
    /// `shown` は、確認の画面で見せるタスクの入力。理由を受けた時点で残し、確定のときは持たない。
    Cancel {
        session: SessionId,
        expected: Revision,
        reason: String,
        shown: Option<TaskInput>,
    },
    /// ボタンからの完了・再開。
    Toggle {
        interaction: InteractionId,
        expected: Revision,
        to: Toggle,
    },
    /// 操作を元に戻す。`expected` は、戻す操作の後の版。
    Undo {
        original: OriginalKey,
        expected: Revision,
    },
}

/// 受け付けた操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRequest {
    pub task: TaskId,
    pub actor: DiscordUserId,
    pub kind: RequestKind,
}

impl TaskRequest {
    pub fn key(&self) -> OperationKey {
        match &self.kind {
            RequestKind::Create { session, .. }
            | RequestKind::Edit { session, .. }
            | RequestKind::Cancel { session, .. } => {
                OperationKey::Original(OriginalKey::Form(session.clone()))
            }
            RequestKind::Toggle { interaction, .. } => {
                OperationKey::Original(OriginalKey::Interaction(*interaction))
            }
            RequestKind::Undo { original, .. } => OperationKey::Undo(original.clone()),
        }
    }

    /// 見ていた版。作成にはない。
    pub fn expected(&self) -> Option<Revision> {
        match &self.kind {
            RequestKind::Create { .. } => None,
            RequestKind::Edit { expected, .. }
            | RequestKind::Cancel { expected, .. }
            | RequestKind::Toggle { expected, .. }
            | RequestKind::Undo { expected, .. } => Some(*expected),
        }
    }

    /// 取消の理由。取消でなければ空。
    pub fn reason(&self) -> &str {
        match &self.kind {
            RequestKind::Cancel { reason, .. } => reason,
            RequestKind::Create { .. }
            | RequestKind::Edit { .. }
            | RequestKind::Toggle { .. }
            | RequestKind::Undo { .. } => "",
        }
    }

    fn command(&self) -> TaskCommand {
        let change = |change| TaskAction::Change {
            expected: self.expected(),
            change,
        };
        let action = match &self.kind {
            RequestKind::Create { input, .. } => TaskAction::Create(input.clone()),
            RequestKind::Edit { input, .. } => change(TaskChange::Edit(input.clone())),
            RequestKind::Cancel { reason, .. } => change(TaskChange::Cancel(reason.clone())),
            RequestKind::Toggle {
                to: Toggle::Complete,
                ..
            } => change(TaskChange::Complete),
            RequestKind::Toggle {
                to: Toggle::Reopen, ..
            } => change(TaskChange::Reopen),
            RequestKind::Undo { .. } => change(TaskChange::Undo),
        };
        TaskCommand {
            task: self.task.clone(),
            actor: self.actor,
            action,
        }
    }
}

/// 操作が通らなかった理由（ドメイン層の判定）。受け付けた操作の結果として残る。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// 見ていた版が古い、または今の状態ではできない。
    Stale,
    /// タスク、または元に戻す記録がない。
    Missing,
    /// 元に戻せるのは、その操作をした本人だけ。
    Owner,
    /// 元に戻せる時間を過ぎた。
    Expired,
    /// 取消の理由が規則に合わない。
    Reason,
    /// 入力が規則に合わない。
    Input(InputError),
}

impl Rejection {
    /// ドメイン層の失敗を、残せる理由にする。版の番号を使い切ったとき（実際には起きない）は残さない。
    fn from_task_error(e: TaskError) -> Option<Self> {
        match e {
            TaskError::Stale => Some(Self::Stale),
            TaskError::Missing => Some(Self::Missing),
            TaskError::Owner => Some(Self::Owner),
            TaskError::Expired => Some(Self::Expired),
            TaskError::Reason => Some(Self::Reason),
            TaskError::Input(e) => Some(Self::Input(e)),
            TaskError::RevisionExhausted => None,
        }
    }
}

/// 受け付けた操作の、今の状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperationState {
    /// 取消の理由を受け、確認を待っている。`confirmation` は確認の画面のフォーム。
    Awaiting { confirmation: SessionId },
    /// 受け付けたが、まだ結果が決まっていない。
    Pending,
    /// タスクを書き換えた（記録がある）。
    Applied,
    /// すでに求めた状態か、中身が同じ。書き換えていない。
    Unchanged,
    /// 通らなかった。
    Rejected(Rejection),
}

/// 受け付けた操作と、その状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub request: TaskRequest,
    pub state: OperationState,
}

/// 決まった結果のうち、タスクを書き換えないもの。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settlement {
    Unchanged,
    Rejected(Rejection),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRecord {
    seq: RecordSeq,
    key: OperationKey,
    reason: Option<CancelReason>,
    event: TaskEvent,
}

impl TaskRecord {
    /// 保存されていた記録を読み戻す。理由は取消の記録にだけある（なければ `None`）。
    pub fn restore(
        seq: RecordSeq,
        key: OperationKey,
        reason: Option<CancelReason>,
        event: TaskEvent,
    ) -> Option<Self> {
        let consistent = match event.kind() {
            TaskEventKind::Cancel => reason.is_some(),
            TaskEventKind::Create
            | TaskEventKind::Edit
            | TaskEventKind::Complete
            | TaskEventKind::Reopen
            | TaskEventKind::Undo
            | TaskEventKind::UndoCreate => reason.is_none(),
        };
        consistent.then_some(Self {
            seq,
            key,
            reason,
            event,
        })
    }

    pub fn seq(&self) -> RecordSeq {
        self.seq
    }
    pub fn key(&self) -> &OperationKey {
        &self.key
    }
    pub fn reason(&self) -> Option<&CancelReason> {
        self.reason.as_ref()
    }
    pub fn event(&self) -> &TaskEvent {
        &self.event
    }

    /// `now` の時点で、元に戻すボタンを見せてよいか。戻せる種類で、戻せる時間のうち。
    /// 最終的に戻せるかは、元に戻す操作を受け付けたときにドメイン層が決める。
    pub fn undo_offer(&self, now: Timestamp) -> Option<&OriginalKey> {
        let kind = match self.event.kind() {
            TaskEventKind::Create
            | TaskEventKind::Edit
            | TaskEventKind::Complete
            | TaskEventKind::Reopen => true,
            TaskEventKind::Cancel | TaskEventKind::Undo | TaskEventKind::UndoCreate => false,
        };
        // Worker の時計は戻ることがあるので、記録より前の時刻でも、終わりの前なら見せる。
        let within = self
            .event
            .at()
            .checked_add(UNDO_WINDOW)
            .is_none_or(|end| now < end);
        if kind && within {
            self.key.original()
        } else {
            None
        }
    }
}

/// フォームを使える人と場所。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormScope {
    pub guild: GuildId,
    pub actor: DiscordUserId,
    pub channel: ChannelId,
}

/// フォームで何をするか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormStage {
    Create,
    /// 見ていた版を持つ。
    Edit(Revision),
    /// 取消（理由を受ける）。見ていた版を持つ。
    Cancel(Revision),
}

/// 入力フォームの準備。開くたび、出し直すたびに ID を振り直す。`root` は最初の ID で、操作の鍵になる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskForm {
    pub id: SessionId,
    pub root: SessionId,
    pub scope: FormScope,
    pub expires: Timestamp,
    pub task: TaskId,
    pub stage: FormStage,
    /// 打たれたままの入力。取消では、確認の画面で見せるタスクの入力。
    pub input: TaskInput,
    /// 打たれたままの取消の理由。取消でなければ空。
    pub reason: String,
}

/// フォームから受けた値。どの欄があったかを見て分ける（フォームの種類と合うかは手順が確かめる）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormFields {
    Task(TaskInput),
    Reason(String),
}

/// フォームから受けた値の形が誤っている（欄の過不足、種類の誤り）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MalformedFields;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    Unreadable,
    /// 読めたが、保存内容が規則に合わない。
    Invalid,
    /// 書けなかった（書いていない）。
    WriteFailed,
    /// 書けたか分からない。
    WriteUnknown,
}

/// 保存先。サーバーと操作した人で絞ったものを渡す（ほかの人の操作とフォームは読まない）。
///
/// Workers は 1 本の実行で動くので、`Send` は求めない。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait TaskStore {
    async fn task(&self, id: &TaskId) -> Result<Option<Task>, StoreError>;
    /// 未完了のタスク。期限の近い順、期限のないものは後ろ、同じなら作った順。最大 `PAGE_SIZE + 1` 件。
    async fn open_tasks(&self, page: Page) -> Result<Vec<Task>, StoreError>;
    /// 未完了タスクの総件数（読み取りのみ）。
    async fn open_task_count(&self) -> Result<u64, StoreError>;
    /// 記録の総件数。`task` を渡せばそのタスクだけ（読み取りのみ）。
    async fn record_count(&self, task: Option<&TaskId>) -> Result<u64, StoreError>;
    /// 記録。新しい順。`task` を渡せばそのタスクだけ。最大 `PAGE_SIZE + 1` 件。
    async fn records(
        &self,
        task: Option<&TaskId>,
        page: Page,
    ) -> Result<Vec<TaskRecord>, StoreError>;
    async fn record(&self, key: &OperationKey) -> Result<Option<TaskRecord>, StoreError>;
    async fn record_key(&self, seq: RecordSeq) -> Result<Option<OperationKey>, StoreError>;
    async fn record_task(&self, seq: RecordSeq) -> Result<Option<TaskId>, StoreError>;
    async fn operation(&self, key: &OperationKey) -> Result<Option<Operation>, StoreError>;
    /// 操作を受け付ける。同じ鍵がすでにあれば、中身は書き換えない。確認待ちだったなら、結果待ちにする。
    async fn submit(&self, request: &TaskRequest, now: Timestamp) -> Result<(), StoreError>;
    /// 取消を、確認待ちとして受け付ける。同じ鍵がすでにあれば何もしない。
    async fn hold(
        &self,
        request: &TaskRequest,
        confirmation: &SessionId,
        now: Timestamp,
    ) -> Result<(), StoreError>;
    /// 操作の結果のタスクを記録する。操作が結果待ちで、タスクが `before` の版のままのときだけ書く。
    /// 書けたら、タスク・公開投稿の整理待ち・操作の状態（書き換えた）が一緒に変わる。
    async fn apply(
        &self,
        request: &TaskRequest,
        kind: TaskEventKind,
        at: Timestamp,
        before: Option<&Task>,
        after: &Task,
    ) -> Result<(), StoreError>;
    /// 書き換えない結果を残す。操作が結果待ちで、タスクが `read` の版のままのときだけ書く。
    async fn settle(
        &self,
        key: &OperationKey,
        task: &TaskId,
        read: Option<Revision>,
        settlement: Settlement,
    ) -> Result<(), StoreError>;
    async fn put_form(&self, form: &TaskForm) -> Result<(), StoreError>;
    async fn form(&self, id: &SessionId) -> Result<Option<TaskForm>, StoreError>;
    /// 公開投稿の整理待ちがあるか。公開投稿の行がなければ `None`。
    async fn post_pending(&self, task: &TaskId) -> Result<Option<bool>, StoreError>;
    /// 公開投稿を、出し直しが要るものにする。
    async fn mark_post_stale(&self, task: &TaskId) -> Result<(), StoreError>;
}

pub trait Runtime {
    fn now(&self) -> Timestamp;
    fn fresh_session(&self) -> Result<SessionId, IdUnavailable>;
    /// フォームを使える長さ。
    fn form_lifetime(&self) -> Duration;
}

/// 公開投稿（タスクのチャンネル）を、保存されたタスクに合わせる。失敗しても、整理待ちのまま残るだけ。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait TaskPostReconciler {
    async fn reconcile(&self, task: &TaskId);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskScreen {
    List {
        tasks: Vec<Task>,
        total: u64,
        page: Page,
    },
    History {
        records: Vec<TaskRecord>,
        total: u64,
        page: Page,
    },
    Detail(Detail),
    /// 記録の理由。
    Reason(TaskRecord),
    /// フォームを開くボタン。入力が規則に合わなかったときは、その理由も見せる。
    Ready {
        form: TaskForm,
        problem: Option<Rejection>,
    },
    CancelConfirmation(TaskForm),
    Outcome(Outcome),
    /// 結果が分からない。同じ操作を再確認できる。
    Retry(OperationKey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    pub task: Task,
    /// このタスクの記録。最大 `PAGE_SIZE + 1` 件。
    pub records: Vec<TaskRecord>,
    pub total: u64,
    pub page: Page,
    pub post_pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub task: Task,
    pub result: OutcomeKind,
    pub post_pending: bool,
    /// 元に戻すボタンを見せるなら、戻す操作の鍵と種類。
    pub undo: Option<(OriginalKey, TaskEventKind)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    Applied(TaskEventKind),
    Unchanged,
    Rejected(Rejection),
}

/// 画面に出す失敗。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskProblem {
    IdUnavailable,
    Store(StoreError),
    /// タスク・記録・フォームがない。
    Missing,
    /// この人・この場所からは使えない。
    Unavailable,
    /// フォームの期限が切れた。
    Expired,
    /// 依頼の形が誤っている。
    Malformed,
    /// 見ていた版が古いか、今の状態ではできない。タスクの詳細へ戻れる。
    Stale(TaskId),
}

impl From<StoreError> for TaskProblem {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

pub type TaskResult<T> = Result<T, TaskProblem>;

/// 1 回の依頼ごとに作る。
pub struct Tasks<'a, S, R, D> {
    store: &'a S,
    runtime: &'a R,
    delivery: &'a D,
    scope: FormScope,
}

impl<'a, S: TaskStore, R: Runtime, D: TaskPostReconciler> Tasks<'a, S, R, D> {
    pub fn new(store: &'a S, runtime: &'a R, delivery: &'a D, scope: FormScope) -> Self {
        Self {
            store,
            runtime,
            delivery,
            scope,
        }
    }

    pub async fn list(&self, page: Page) -> TaskResult<TaskScreen> {
        Ok(TaskScreen::List {
            tasks: self.store.open_tasks(page).await?,
            total: self.store.open_task_count().await?,
            page,
        })
    }

    pub async fn history(&self, page: Page) -> TaskResult<TaskScreen> {
        Ok(TaskScreen::History {
            records: self.store.records(None, page).await?,
            total: self.store.record_count(None).await?,
            page,
        })
    }

    pub async fn detail(&self, id: &TaskId, page: Page) -> TaskResult<TaskScreen> {
        let task = self.store.task(id).await?.ok_or(TaskProblem::Missing)?;
        let records = self.store.records(Some(id), page).await?;
        let post_pending = self
            .store
            .post_pending(id)
            .await?
            .ok_or(TaskProblem::Missing)?;
        Ok(TaskScreen::Detail(Detail {
            task,
            records,
            total: self.store.record_count(Some(id)).await?,
            page,
            post_pending,
        }))
    }

    /// 履歴の 1 行から、そのタスクの詳細を開く。
    pub async fn detail_of_record(&self, seq: RecordSeq) -> TaskResult<TaskScreen> {
        let id = self
            .store
            .record_task(seq)
            .await?
            .ok_or(TaskProblem::Missing)?;
        self.detail(&id, Page::FIRST).await
    }

    pub async fn reason(&self, seq: RecordSeq) -> TaskResult<TaskScreen> {
        let key = self
            .store
            .record_key(seq)
            .await?
            .ok_or(TaskProblem::Missing)?;
        let record = self.store.record(&key).await?.ok_or(TaskProblem::Missing)?;
        Ok(TaskScreen::Reason(record))
    }

    /// 作成のフォームを準備する。タスクの ID は、フォームの最初の ID から作る。
    pub async fn prepare_new(&self) -> TaskResult<TaskScreen> {
        let root = self
            .runtime
            .fresh_session()
            .map_err(|_| TaskProblem::IdUnavailable)?;
        let task = TaskId::parse(&format!("T-{root}")).ok_or(TaskProblem::Malformed)?;
        let form = TaskForm {
            id: root.clone(),
            root,
            scope: self.scope,
            expires: self.runtime.now(),
            task,
            stage: FormStage::Create,
            input: TaskInput::default(),
            reason: String::new(),
        };
        self.ready(form, None).await
    }

    /// 変更か取消のフォームを準備する。見ていた版が今の版で、未完了のときだけ。
    pub async fn prepare_change(
        &self,
        id: &TaskId,
        seen: Revision,
        cancel: bool,
    ) -> TaskResult<TaskScreen> {
        let task = self.store.task(id).await?.ok_or(TaskProblem::Missing)?;
        if task.revision() != seen || task.state() != TaskState::Open {
            return Err(TaskProblem::Stale(id.clone()));
        }
        let root = self
            .runtime
            .fresh_session()
            .map_err(|_| TaskProblem::IdUnavailable)?;
        let form = TaskForm {
            id: root.clone(),
            root,
            scope: self.scope,
            expires: self.runtime.now(),
            task: task.id().clone(),
            stage: if cancel {
                FormStage::Cancel(task.revision())
            } else {
                FormStage::Edit(task.revision())
            },
            input: task.content().to_input(),
            reason: String::new(),
        };
        self.ready(form, None).await
    }

    /// フォームを読む。この人が、この場所で準備したものだけ。
    pub async fn form(&self, id: &SessionId) -> TaskResult<TaskForm> {
        let form = self.store.form(id).await?.ok_or(TaskProblem::Missing)?;
        if form.scope != self.scope {
            return Err(TaskProblem::Unavailable);
        }
        Ok(form)
    }

    /// フォームの送信。`fields` の形が誤っていても、先にフォームと受け付け済みの操作を確かめる。
    pub async fn submit(
        &self,
        id: &SessionId,
        fields: Result<FormFields, MalformedFields>,
    ) -> TaskResult<TaskScreen> {
        let mut form = self.form(id).await?;
        let key = OperationKey::Original(OriginalKey::Form(form.root.clone()));
        // 送り直し: 期限の後でも、受け付けた操作の結果に戻れる。読めなければ、新しい送信として扱う。
        // 読めたが規則に合わない記録は、新しい送信で上書きせず、失敗として見せる。
        if let Some(operation) = self.previous(&key).await? {
            if let OperationState::Awaiting { confirmation } = &operation.state {
                return Self::confirmation(form, confirmation, &operation.request);
            }
            return self.finish(&key).await;
        }
        let now = self.runtime.now();
        if now >= form.expires {
            return Err(TaskProblem::Expired);
        }
        match (form.stage, fields.map_err(|_| TaskProblem::Malformed)?) {
            (FormStage::Cancel(_), FormFields::Reason(reason)) => form.reason = reason,
            (FormStage::Create | FormStage::Edit(_), FormFields::Task(input)) => {
                form.input = input;
                form.reason = String::new();
            }
            (FormStage::Cancel(_), FormFields::Task(_))
            | (FormStage::Create | FormStage::Edit(_), FormFields::Reason(_)) => {
                return Err(TaskProblem::Malformed)
            }
        }
        match form.stage {
            FormStage::Cancel(expected) => {
                if let Err(e) = CancelReason::parse(&form.reason) {
                    let problem = Rejection::from_task_error(e);
                    return self.ready(form, problem).await;
                }
                form.id = self
                    .runtime
                    .fresh_session()
                    .map_err(|_| TaskProblem::IdUnavailable)?;
                self.store.put_form(&form).await?;
                let request = TaskRequest {
                    task: form.task.clone(),
                    actor: self.scope.actor,
                    kind: RequestKind::Cancel {
                        session: form.root.clone(),
                        expected,
                        reason: form.reason.clone(),
                        shown: Some(form.input.clone()),
                    },
                };
                self.store.hold(&request, &form.id, now).await?;
                let operation = self
                    .store
                    .operation(&key)
                    .await?
                    .ok_or(TaskProblem::Missing)?;
                match &operation.state {
                    OperationState::Awaiting { confirmation } => {
                        Self::confirmation(form, confirmation, &operation.request)
                    }
                    OperationState::Pending
                    | OperationState::Applied
                    | OperationState::Unchanged
                    | OperationState::Rejected(_) => self.finish(&key).await,
                }
            }
            FormStage::Create => self.save(form, None, now).await,
            FormStage::Edit(expected) => self.save(form, Some(expected), now).await,
        }
    }

    /// 作成（`expected` がない）か変更のフォームの入力を検証して、受け付ける。
    async fn save(
        &self,
        form: TaskForm,
        expected: Option<Revision>,
        now: Timestamp,
    ) -> TaskResult<TaskScreen> {
        let content = match form.input.validate(now) {
            Ok(content) => content,
            Err(e) => return self.ready(form, Some(Rejection::Input(e))).await,
        };
        // 年を省いた期限は、受け付ける前に一度だけ決める。日付が変わった後の再確認で、別の日にしない。
        let mut input = form.input;
        input.deadline = content.to_input().deadline;
        let kind = match expected {
            Some(expected) => RequestKind::Edit {
                session: form.root,
                expected,
                input,
            },
            None => RequestKind::Create {
                session: form.root,
                input,
            },
        };
        self.run(TaskRequest {
            task: form.task,
            actor: self.scope.actor,
            kind,
        })
        .await
    }

    /// 取消の確認から確定する。
    pub async fn confirm_cancel(&self, id: &SessionId) -> TaskResult<TaskScreen> {
        let form = self.form(id).await?;
        let FormStage::Cancel(expected) = form.stage else {
            return Err(TaskProblem::Malformed);
        };
        let key = OperationKey::Original(OriginalKey::Form(form.root.clone()));
        if let Some(operation) = self.previous(&key).await? {
            match operation.state {
                OperationState::Awaiting { .. } => {}
                OperationState::Pending
                | OperationState::Applied
                | OperationState::Unchanged
                | OperationState::Rejected(_) => return self.finish(&key).await,
            }
        }
        if self.runtime.now() >= form.expires {
            return Err(TaskProblem::Expired);
        }
        self.run(TaskRequest {
            task: form.task,
            actor: self.scope.actor,
            kind: RequestKind::Cancel {
                session: form.root,
                expected,
                reason: form.reason,
                shown: None,
            },
        })
        .await
    }

    /// 完了・再開のボタン。
    pub async fn toggle(
        &self,
        interaction: InteractionId,
        id: &TaskId,
        expected: Revision,
        to: Toggle,
    ) -> TaskResult<TaskScreen> {
        self.run(TaskRequest {
            task: id.clone(),
            actor: self.scope.actor,
            kind: RequestKind::Toggle {
                interaction,
                expected,
                to,
            },
        })
        .await
    }

    /// 操作を元に戻す。その操作をした本人だけ。
    pub async fn undo(&self, original: &OriginalKey) -> TaskResult<TaskScreen> {
        let record = self
            .store
            .record(&OperationKey::Original(original.clone()))
            .await?
            .ok_or(TaskProblem::Missing)?;
        let event = record.event();
        if event.actor() != self.scope.actor {
            return Err(TaskProblem::Unavailable);
        }
        self.run(TaskRequest {
            task: event.after().id().clone(),
            actor: self.scope.actor,
            kind: RequestKind::Undo {
                original: original.clone(),
                expected: event.after().revision(),
            },
        })
        .await
    }

    /// 受け付けた操作の結果を確かめ直す。
    pub async fn retry(&self, key: &OperationKey) -> TaskResult<TaskScreen> {
        self.finish(key).await
    }

    /// 公開投稿を出し直してから、詳細を見せる。出し直しの成否は詳細の「整理待ち」で分かる。
    pub async fn resync(&self, id: &TaskId) -> TaskResult<TaskScreen> {
        self.store.mark_post_stale(id).await?;
        self.delivery.reconcile(id).await;
        self.detail(id, Page::FIRST).await
    }

    /// フォームの送り直しのときに見る、受け付け済みの操作。読めなければ、ないものとして扱う。
    /// 読めたが規則に合わなければ、失敗にする。
    async fn previous(&self, key: &OperationKey) -> TaskResult<Option<Operation>> {
        match self.store.operation(key).await {
            Ok(operation) => Ok(operation),
            Err(StoreError::Unreadable) => Ok(None),
            Err(e @ (StoreError::Invalid | StoreError::WriteFailed | StoreError::WriteUnknown)) => {
                Err(TaskProblem::Store(e))
            }
        }
    }

    async fn ready(
        &self,
        mut form: TaskForm,
        problem: Option<Rejection>,
    ) -> TaskResult<TaskScreen> {
        form.id = self
            .runtime
            .fresh_session()
            .map_err(|_| TaskProblem::IdUnavailable)?;
        form.expires = self
            .runtime
            .now()
            .checked_add(self.runtime.form_lifetime())
            .ok_or(TaskProblem::Malformed)?;
        self.store.put_form(&form).await?;
        Ok(TaskScreen::Ready { form, problem })
    }

    /// 確認待ちの取消を、確認の画面にする。理由と見せる入力は、受け付けたときのもの。
    fn confirmation(
        mut form: TaskForm,
        confirmation: &SessionId,
        request: &TaskRequest,
    ) -> TaskResult<TaskScreen> {
        let RequestKind::Cancel {
            reason,
            shown: Some(shown),
            ..
        } = &request.kind
        else {
            return Err(TaskProblem::Malformed);
        };
        form.id = confirmation.clone();
        form.reason = reason.clone();
        form.input = shown.clone();
        Ok(TaskScreen::CancelConfirmation(form))
    }

    async fn run(&self, request: TaskRequest) -> TaskResult<TaskScreen> {
        let key = request.key();
        if self.execute(&request).await.is_err() {
            return Ok(TaskScreen::Retry(key));
        }
        self.finish(&key).await
    }

    async fn execute(&self, request: &TaskRequest) -> Result<(), StoreError> {
        self.store.submit(request, self.runtime.now()).await?;
        // 受け付けたはずの操作が読めないときも、結果が分からないものとして扱う。
        match self.resume(&request.key()).await? {
            Some(_) => Ok(()),
            None => Err(StoreError::Invalid),
        }
    }

    /// 結果待ちの操作を判定して、結果を残す。競合したら読み直す。
    async fn resume(&self, key: &OperationKey) -> Result<Option<Operation>, StoreError> {
        for _ in 0..ATTEMPTS {
            let Some(operation) = self.store.operation(key).await? else {
                return Ok(None);
            };
            match operation.state {
                OperationState::Pending => {}
                OperationState::Awaiting { .. }
                | OperationState::Applied
                | OperationState::Unchanged
                | OperationState::Rejected(_) => return Ok(Some(operation)),
            }
            let request = operation.request;
            let current = self.store.task(&request.task).await?;
            let original = match &request.kind {
                RequestKind::Undo { original, .. } => {
                    self.store
                        .record(&OperationKey::Original(original.clone()))
                        .await?
                }
                RequestKind::Create { .. }
                | RequestKind::Edit { .. }
                | RequestKind::Cancel { .. }
                | RequestKind::Toggle { .. } => None,
            };
            let at = self.runtime.now();
            let decision = request.command().decide(
                current.as_ref(),
                original.as_ref().map(TaskRecord::event),
                at,
            );
            let read = current.as_ref().map(Task::revision);
            match decision {
                Ok(TaskOutcome::Changed { kind, task }) => {
                    self.store
                        .apply(&request, kind, at, current.as_ref(), &task)
                        .await?
                }
                Ok(TaskOutcome::Unchanged) => {
                    self.store
                        .settle(key, &request.task, read, Settlement::Unchanged)
                        .await?
                }
                Err(e) => match Rejection::from_task_error(e) {
                    Some(rejection) => {
                        self.store
                            .settle(key, &request.task, read, Settlement::Rejected(rejection))
                            .await?
                    }
                    // 判定できない値だった。結果を残さず、後で直してから再び試せるようにする。
                    None => return Err(StoreError::Invalid),
                },
            }
        }
        self.store.operation(key).await
    }

    async fn finish(&self, key: &OperationKey) -> TaskResult<TaskScreen> {
        let operation = match self.resume(key).await {
            Ok(Some(operation)) => operation,
            Ok(None) => return Err(TaskProblem::Unavailable),
            Err(_) => return Ok(TaskScreen::Retry(key.clone())),
        };
        let result = match operation.state {
            OperationState::Pending => return Ok(TaskScreen::Retry(key.clone())),
            OperationState::Awaiting { .. } => return Err(TaskProblem::Expired),
            OperationState::Applied => None,
            OperationState::Unchanged => Some(OutcomeKind::Unchanged),
            OperationState::Rejected(rejection) => Some(OutcomeKind::Rejected(rejection)),
        };
        let id = &operation.request.task;
        self.delivery.reconcile(id).await;
        let task = self.store.task(id).await?.ok_or(TaskProblem::Missing)?;
        let record = self.store.record(key).await?;
        let post_pending = self
            .store
            .post_pending(id)
            .await?
            .ok_or(TaskProblem::Missing)?;
        let result = match (result, &record) {
            (Some(result), _) => result,
            (None, Some(record)) => OutcomeKind::Applied(record.event().kind()),
            // 書き換えたのに記録がない。
            (None, None) => return Err(TaskProblem::Store(StoreError::Invalid)),
        };
        let now = self.runtime.now();
        let undo = record.as_ref().and_then(|record| {
            record
                .undo_offer(now)
                .map(|key| (key.clone(), record.event().kind()))
        });
        Ok(TaskScreen::Outcome(Outcome {
            task,
            result,
            post_pending,
            undo,
        }))
    }
}

#[cfg(test)]
mod tests;
