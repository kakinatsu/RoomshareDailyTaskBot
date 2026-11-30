//! 通常タスクの規則。
//!
//! 利用者がフォームに打った値は、検証の前の [`TaskInput`] で持ち、操作のときに検証する。
//! 操作（作成・編集・完了・再開・取消・元に戻す）の判定は [`TaskCommand::decide`] が行い、
//! 次の版のタスクか「変更なし」を返す。保存と Discord への投稿は、呼び出し側が行う。

mod deadline;

use crate::member::DiscordUserId;
use crate::revision::Revision;
use crate::time::{Duration, Timestamp};
use std::collections::BTreeSet;

pub use deadline::Due;

/// 件名の上限（UTF-16 の単位で数える。Discord の文字数制限と同じ数え方）。
pub const TITLE_MAX_UNITS: usize = 100;
/// 説明と取消理由の上限（UTF-16 の単位）。
pub const TEXT_MAX_UNITS: usize = 1000;
/// 担当者の上限（Discord のユーザー選択の上限）。
pub const ASSIGNEES_MAX: usize = 25;
/// 「元に戻す」ができる時間（操作から数える）。
pub const UNDO_WINDOW: Duration = Duration::from_millis(600_000);

fn utf16_units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// タスクの内部ID。利用者には見せない。作るのは呼び出し側（乱数）で、ここでは形だけを確かめる。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskId(String);

impl TaskId {
    /// 1〜64 文字の、空白を含まない ASCII。
    pub fn parse(value: &str) -> Option<Self> {
        (!value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_graphic()))
            .then(|| Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 件名。前後の空白を除いて 1〜100 単位。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Title(String);

impl Title {
    pub fn parse(value: &str) -> Result<Self, InputError> {
        let trimmed = value.trim();
        if trimmed.is_empty() || utf16_units(value) > TITLE_MAX_UNITS {
            return Err(InputError::Title);
        }
        Ok(Self(trimmed.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 説明（任意）。打たれたまま、1000 単位まで。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Description(String);

impl Description {
    pub fn parse(value: &str) -> Result<Self, InputError> {
        if utf16_units(value) > TEXT_MAX_UNITS {
            return Err(InputError::Description);
        }
        Ok(Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 担当者（任意）。25 人まで、同じ人は1回だけ。選んだ順を保つ。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Assignees(Vec<DiscordUserId>);

impl Assignees {
    pub fn parse<'a>(values: impl IntoIterator<Item = &'a str>) -> Result<Self, InputError> {
        let users = values
            .into_iter()
            .map(|v| DiscordUserId::parse(v).ok_or(InputError::Assignees))
            .collect::<Result<Vec<_>, _>>()?;
        if users.len() > ASSIGNEES_MAX || users.iter().collect::<BTreeSet<_>>().len() != users.len()
        {
            return Err(InputError::Assignees);
        }
        Ok(Self(users))
    }

    pub fn iter(&self) -> impl Iterator<Item = DiscordUserId> + '_ {
        self.0.iter().copied()
    }
}

/// 取消の理由（必須）。前後の空白を除いて空でなく、打たれたままで 1000 単位まで。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CancelReason(String);

impl CancelReason {
    pub fn parse(value: &str) -> Result<Self, TaskError> {
        if value.trim().is_empty() || utf16_units(value) > TEXT_MAX_UNITS {
            return Err(TaskError::Reason);
        }
        Ok(Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// フォームに打たれたままの値（未検証の入力）。誤った値も消さずにフォームへ戻すために持つ。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TaskInput {
    pub title: String,
    pub description: String,
    pub deadline: String,
    pub assignees: Vec<String>,
}

/// 入力のどの欄が規則に合わないか。最初に見つかった欄を返す（件名 → 説明 → 担当者 → 期限）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    Title,
    Description,
    Assignees,
    Deadline,
}

impl TaskInput {
    /// 検証して、タスクの中身にする。期限の年を省いたときは `now`（JST）から決める。
    pub fn validate(&self, now: Timestamp) -> Result<TaskContent, InputError> {
        let title = Title::parse(&self.title)?;
        let description = Description::parse(&self.description)?;
        let assignees = Assignees::parse(self.assignees.iter().map(String::as_str))?;
        let due = Due::parse(&self.deadline, now)?;
        Ok(TaskContent {
            title,
            description,
            due,
            assignees,
        })
    }
}

/// タスクの中身（検証済み）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskContent {
    pub title: Title,
    pub description: Description,
    pub due: Option<Due>,
    pub assignees: Assignees,
}

impl TaskContent {
    /// 編集フォームの初期値。期限は、打ち直せる形（JST の `YYYY/MM/DD HH:MM`）にする。
    pub fn to_input(&self) -> TaskInput {
        TaskInput {
            title: self.title.as_str().into(),
            description: self.description.as_str().into(),
            deadline: self.due.map(Due::to_input).unwrap_or_default(),
            assignees: self.assignees.iter().map(|u| u.to_string()).collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Open,
    Done,
    Cancelled,
}

/// 1件のタスクのある版。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    id: TaskId,
    revision: Revision,
    content: TaskContent,
    state: TaskState,
    creator: DiscordUserId,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl Task {
    /// 保存されていたタスクを読み戻す。
    /// 時刻の大小は確かめない。Worker の時計は戻ることがあり、更新時刻が作成時刻より前の版も作られるため。
    pub fn restore(
        id: TaskId,
        revision: Revision,
        content: TaskContent,
        state: TaskState,
        creator: DiscordUserId,
        created_at: Timestamp,
        updated_at: Timestamp,
    ) -> Self {
        Self {
            id,
            revision,
            content,
            state,
            creator,
            created_at,
            updated_at,
        }
    }

    pub fn id(&self) -> &TaskId {
        &self.id
    }
    pub fn revision(&self) -> Revision {
        self.revision
    }
    pub fn content(&self) -> &TaskContent {
        &self.content
    }
    pub fn state(&self) -> TaskState {
        self.state
    }
    pub fn creator(&self) -> DiscordUserId {
        self.creator
    }
    pub fn created_at(&self) -> Timestamp {
        self.created_at
    }
    pub fn updated_at(&self) -> Timestamp {
        self.updated_at
    }

    /// 中身と状態を変えた次の版。
    fn next(
        &self,
        kind: TaskEventKind,
        content: TaskContent,
        state: TaskState,
        now: Timestamp,
    ) -> Result<TaskOutcome, TaskError> {
        let task = Self {
            id: self.id.clone(),
            revision: self.revision.next().ok_or(TaskError::RevisionExhausted)?,
            content,
            state,
            creator: self.creator,
            created_at: self.created_at,
            updated_at: now,
        };
        Ok(TaskOutcome::Changed { kind, task })
    }

    fn require_open(&self) -> Result<(), TaskError> {
        match self.state {
            TaskState::Open => Ok(()),
            TaskState::Done | TaskState::Cancelled => Err(TaskError::Stale),
        }
    }

    /// このタスクに変更を当てた結果。
    fn decide(
        &self,
        actor: DiscordUserId,
        expected: Option<Revision>,
        change: &TaskChange,
        original: Option<&TaskEvent>,
        now: Timestamp,
    ) -> Result<TaskOutcome, TaskError> {
        // すでに求めた状態なら、見ていた版が古くても「変更なし」にする（二度押しや行き違い）。
        if change.is_reached_in(self.state) {
            return Ok(TaskOutcome::Unchanged);
        }
        expected
            .ok_or(TaskError::Stale)?
            .ensure_current(self.revision)
            .map_err(|_| TaskError::Stale)?;
        match change {
            TaskChange::Edit(input) => {
                self.require_open()?;
                let content = input.validate(now)?;
                if content == self.content {
                    return Ok(TaskOutcome::Unchanged);
                }
                self.next(TaskEventKind::Edit, content, TaskState::Open, now)
            }
            TaskChange::Complete => {
                self.require_open()?;
                self.next(
                    TaskEventKind::Complete,
                    self.content.clone(),
                    TaskState::Done,
                    now,
                )
            }
            TaskChange::Cancel(reason) => {
                self.require_open()?;
                CancelReason::parse(reason)?;
                self.next(
                    TaskEventKind::Cancel,
                    self.content.clone(),
                    TaskState::Cancelled,
                    now,
                )
            }
            TaskChange::Reopen => self.next(
                TaskEventKind::Reopen,
                self.content.clone(),
                TaskState::Open,
                now,
            ),
            TaskChange::Undo => self.undo(actor, original.ok_or(TaskError::Missing)?, now),
        }
    }

    /// 記録 `event` の操作を元に戻す。
    fn undo(
        &self,
        actor: DiscordUserId,
        event: &TaskEvent,
        now: Timestamp,
    ) -> Result<TaskOutcome, TaskError> {
        if event.actor != actor {
            return Err(TaskError::Owner);
        }
        // 終わりの瞬間からは戻せない。終わりが表せないほど先なら、期限はない。
        if event
            .at
            .checked_add(UNDO_WINDOW)
            .is_some_and(|end| end <= now)
        {
            return Err(TaskError::Expired);
        }
        // 記録の後にタスクが変わっていたら戻さない。
        if event.after.id != self.id || event.after.revision != self.revision {
            return Err(TaskError::Stale);
        }
        match event.kind {
            // 作成を戻すと、取消と同じ結果になる。
            TaskEventKind::Create => self.next(
                TaskEventKind::UndoCreate,
                self.content.clone(),
                TaskState::Cancelled,
                now,
            ),
            TaskEventKind::Edit | TaskEventKind::Complete | TaskEventKind::Reopen => {
                let before = event.before.as_ref().ok_or(TaskError::Missing)?;
                self.next(
                    TaskEventKind::Undo,
                    before.content.clone(),
                    before.state,
                    now,
                )
            }
            // 取消と、元に戻す操作そのものは戻せない。
            TaskEventKind::Cancel | TaskEventKind::Undo | TaskEventKind::UndoCreate => {
                Err(TaskError::Stale)
            }
        }
    }
}

/// 利用者が求めた操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskAction {
    /// 作成。まだ版がない。
    Create(TaskInput),
    /// 今あるタスクへの変更。`expected` は、利用者が見ていた版。
    /// 版を持たない依頼も受け、すでに求めた状態なら「変更なし」、そうでなければ [`TaskError::Stale`] にする。
    Change {
        expected: Option<Revision>,
        change: TaskChange,
    },
}

/// 今あるタスクへの変更。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskChange {
    Edit(TaskInput),
    Complete,
    Reopen,
    /// 理由は未検証のまま持つ。未完了かどうかを先に確かめ、その後に理由を確かめる。
    Cancel(String),
    /// 操作を元に戻す。戻す操作の記録は [`TaskCommand::decide`] に渡す。
    Undo,
}

impl TaskChange {
    /// この変更が求める状態に、すでになっているか。
    fn is_reached_in(&self, state: TaskState) -> bool {
        match (self, state) {
            (Self::Complete, TaskState::Done)
            | (Self::Reopen, TaskState::Open)
            | (Self::Cancel(_), TaskState::Cancelled) => true,
            (Self::Complete, TaskState::Open | TaskState::Cancelled)
            | (Self::Reopen, TaskState::Done | TaskState::Cancelled)
            | (Self::Cancel(_), TaskState::Open | TaskState::Done)
            | (
                Self::Edit(_) | Self::Undo,
                TaskState::Open | TaskState::Done | TaskState::Cancelled,
            ) => false,
        }
    }
}

/// 操作の依頼。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskCommand {
    pub task: TaskId,
    pub actor: DiscordUserId,
    pub action: TaskAction,
}

/// 記録に残る操作の種類。作成を元に戻したときは、取消と同じ結果になるので分けて記録する。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskEventKind {
    Create,
    Edit,
    Complete,
    Reopen,
    Cancel,
    Undo,
    UndoCreate,
}

/// タスクの操作の記録（元に戻すときに使う分）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskEvent {
    actor: DiscordUserId,
    kind: TaskEventKind,
    at: Timestamp,
    before: Option<Task>,
    after: Task,
}

impl TaskEvent {
    /// 保存されていた記録を読み戻す。次のどれかに当たれば `None`。
    /// - 作成の記録なのに前の版がある。作成以外の記録なのに前の版がない。
    /// - 前の版が、別のタスクか、後の版の1つ前でない。
    pub fn restore(
        actor: DiscordUserId,
        kind: TaskEventKind,
        at: Timestamp,
        before: Option<Task>,
        after: Task,
    ) -> Option<Self> {
        let consistent = match (kind, &before) {
            (TaskEventKind::Create, None) => true,
            (TaskEventKind::Create, Some(_)) => false,
            (
                TaskEventKind::Edit
                | TaskEventKind::Complete
                | TaskEventKind::Reopen
                | TaskEventKind::Cancel
                | TaskEventKind::Undo
                | TaskEventKind::UndoCreate,
                None,
            ) => false,
            (
                TaskEventKind::Edit
                | TaskEventKind::Complete
                | TaskEventKind::Reopen
                | TaskEventKind::Cancel
                | TaskEventKind::Undo
                | TaskEventKind::UndoCreate,
                Some(b),
            ) => b.id == after.id && b.revision.next() == Some(after.revision),
        };
        consistent.then_some(Self {
            actor,
            kind,
            at,
            before,
            after,
        })
    }

    pub fn actor(&self) -> DiscordUserId {
        self.actor
    }
    pub fn kind(&self) -> TaskEventKind {
        self.kind
    }
    pub fn at(&self) -> Timestamp {
        self.at
    }
    pub fn before(&self) -> Option<&Task> {
        self.before.as_ref()
    }
    pub fn after(&self) -> &Task {
        &self.after
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskError {
    /// 見ていた版が古い、または今の状態ではできない操作。
    Stale,
    /// タスク、または元に戻す記録がない。
    Missing,
    /// 元に戻せるのは、その操作をした本人だけ。
    Owner,
    /// 元に戻せる時間を過ぎた。
    Expired,
    /// 取消の理由が規則に合わない。
    Reason,
    Input(InputError),
    /// 版の番号を使い切った（実際には起きない）。
    RevisionExhausted,
}

impl From<InputError> for TaskError {
    fn from(e: InputError) -> Self {
        Self::Input(e)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskOutcome {
    /// 次の版。記録の種類と一緒に返す。
    Changed { kind: TaskEventKind, task: Task },
    /// すでに求めた状態か、中身が同じ。版を増やさず、記録も残さない。
    Unchanged,
}

impl TaskCommand {
    /// 今のタスク `current` に、この操作を当てた結果。
    /// `original` は、元に戻すときに戻す操作の記録。ほかの操作では使わない。
    pub fn decide(
        &self,
        current: Option<&Task>,
        original: Option<&TaskEvent>,
        now: Timestamp,
    ) -> Result<TaskOutcome, TaskError> {
        match &self.action {
            TaskAction::Create(input) => {
                if current.is_some() {
                    return Err(TaskError::Stale);
                }
                Ok(TaskOutcome::Changed {
                    kind: TaskEventKind::Create,
                    task: Task {
                        id: self.task.clone(),
                        revision: Revision::FIRST,
                        content: input.validate(now)?,
                        state: TaskState::Open,
                        creator: self.actor,
                        created_at: now,
                        updated_at: now,
                    },
                })
            }
            TaskAction::Change { expected, change } => current
                .ok_or(TaskError::Missing)?
                .decide(self.actor, *expected, change, original, now),
        }
    }
}

#[cfg(test)]
mod tests;
