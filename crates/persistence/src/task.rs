use roomshare_application::ids::{ChannelId, GuildId, InteractionId, MessageId, SessionId};
use roomshare_application::task::{
    FormScope, FormStage, Operation, OperationKey, OperationState, OriginalKey, RecordSeq,
    Rejection, RequestKind, Settlement, StoreError, TaskForm, TaskRecord, TaskRequest, Toggle,
};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::Revision;
use roomshare_domain::task::{
    Assignees, CancelReason, Description, Due, InputError, Task, TaskContent, TaskEvent,
    TaskEventKind, TaskId, TaskInput, TaskState, Title,
};
use roomshare_domain::time::Timestamp;
use serde::{Deserialize, Serialize};

#[cfg(target_arch = "wasm32")]
pub mod d1;

type Stored<T> = Result<T, StoreError>;

fn invalid<T>(value: Option<T>) -> Stored<T> {
    value.ok_or(StoreError::Invalid)
}

/// フォームに打たれたままの値。DB は JSON の中を参照しない。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputBody {
    pub title: String,
    pub description: String,
    pub deadline: String,
    pub assignees: Vec<String>,
}

impl From<&TaskInput> for InputBody {
    fn from(i: &TaskInput) -> Self {
        Self {
            title: i.title.clone(),
            description: i.description.clone(),
            deadline: i.deadline.clone(),
            assignees: i.assignees.clone(),
        }
    }
}

impl From<InputBody> for TaskInput {
    fn from(i: InputBody) -> Self {
        Self {
            title: i.title,
            description: i.description,
            deadline: i.deadline,
            assignees: i.assignees,
        }
    }
}

/// タスクの見出しと、指定した版を結合した行。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRow {
    pub id: String,
    pub revision: u64,
    pub title: String,
    pub description: String,
    pub due: Option<i64>,
    pub state: String,
    pub creator: String,
    pub created_at: u64,
    pub updated_at: u64,
}

fn state_code(state: TaskState) -> &'static str {
    match state {
        TaskState::Open => "open",
        TaskState::Done => "done",
        TaskState::Cancelled => "cancelled",
    }
}

impl TaskRow {
    pub fn decode(&self, assignees: &[AssigneeRow]) -> Stored<Task> {
        let content = TaskContent {
            title: Title::parse(&self.title).map_err(|_| StoreError::Invalid)?,
            description: Description::parse(&self.description).map_err(|_| StoreError::Invalid)?,
            due: self
                .due
                .map(|d| Due::from_timestamp(Timestamp::from_signed_unix_millis(d))),
            assignees: Assignees::parse(AssigneeRow::users(assignees)?.iter().map(String::as_str))
                .map_err(|_| StoreError::Invalid)?,
        };
        let state = match self.state.as_str() {
            "open" => TaskState::Open,
            "done" => TaskState::Done,
            "cancelled" => TaskState::Cancelled,
            _ => return Err(StoreError::Invalid),
        };
        Ok(Task::restore(
            invalid(TaskId::parse(&self.id))?,
            invalid(Revision::new(self.revision))?,
            content,
            state,
            invalid(DiscordUserId::parse(&self.creator))?,
            invalid(Timestamp::from_unix_millis(self.created_at))?,
            invalid(Timestamp::from_unix_millis(self.updated_at))?,
        ))
    }

    /// 1970 年より前の時刻は、保存できないので `Invalid`。
    pub fn encode(t: &Task) -> Stored<Self> {
        let content = t.content();
        Ok(Self {
            id: t.id().as_str().into(),
            revision: t.revision().get(),
            title: content.title.as_str().into(),
            description: content.description.as_str().into(),
            due: content.due.map(|d| d.at().as_signed_unix_millis()),
            state: state_code(t.state()).into(),
            creator: t.creator().to_string(),
            created_at: invalid(t.created_at().as_unix_millis())?,
            updated_at: invalid(t.updated_at().as_unix_millis())?,
        })
    }
}

/// 記録の操作の種類（`task_events.action`）。
pub fn kind_code(kind: TaskEventKind) -> &'static str {
    match kind {
        TaskEventKind::Create => "create",
        TaskEventKind::Edit => "edit",
        TaskEventKind::Complete => "complete",
        TaskEventKind::Reopen => "reopen",
        TaskEventKind::Cancel => "cancel",
        TaskEventKind::Undo => "undo",
        TaskEventKind::UndoCreate => "undo_create",
    }
}

fn kind(code: &str) -> Stored<TaskEventKind> {
    Ok(match code {
        "create" => TaskEventKind::Create,
        "edit" => TaskEventKind::Edit,
        "complete" => TaskEventKind::Complete,
        "reopen" => TaskEventKind::Reopen,
        "cancel" => TaskEventKind::Cancel,
        "undo" => TaskEventKind::Undo,
        "undo_create" => TaskEventKind::UndoCreate,
        _ => return Err(StoreError::Invalid),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRow {
    pub source: String,
    pub source_id: String,
    pub undo: u8,
}

impl KeyRow {
    pub fn encode(key: &OperationKey) -> Self {
        let (original, undo) = match key {
            OperationKey::Original(original) => (original, 0),
            OperationKey::Undo(original) => (original, 1),
        };
        let (source, source_id) = match original {
            OriginalKey::Form(id) => ("form", id.to_string()),
            OriginalKey::Interaction(id) => ("interaction", id.to_string()),
        };
        Self {
            source: source.into(),
            source_id,
            undo,
        }
    }

    pub fn decode(&self) -> Stored<OperationKey> {
        let original = match self.source.as_str() {
            "form" => OriginalKey::Form(invalid(SessionId::parse(&self.source_id))?),
            "interaction" => {
                OriginalKey::Interaction(invalid(InteractionId::parse(&self.source_id))?)
            }
            _ => return Err(StoreError::Invalid),
        };
        match self.undo {
            0 => Ok(OperationKey::Original(original)),
            1 => Ok(OperationKey::Undo(original)),
            _ => Err(StoreError::Invalid),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct AssigneeRow {
    pub position: u64,
    pub user: String,
}

impl AssigneeRow {
    pub fn encode(task: &Task) -> Stored<Vec<Self>> {
        task.content()
            .assignees
            .iter()
            .enumerate()
            .map(|(position, user)| {
                Ok(Self {
                    position: u64::try_from(position).map_err(|_| StoreError::Invalid)?,
                    user: user.to_string(),
                })
            })
            .collect()
    }

    fn users(rows: &[Self]) -> Stored<Vec<String>> {
        rows.iter()
            .enumerate()
            .map(|(position, row)| {
                if u64::try_from(position).ok() != Some(row.position) {
                    return Err(StoreError::Invalid);
                }
                Ok(row.user.clone())
            })
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct EventRow {
    pub seq: u64,
    #[serde(flatten)]
    pub key: KeyRow,
    pub task: String,
    pub revision: u64,
    pub actor: String,
    pub action: String,
    pub reason: Option<String>,
    pub at: u64,
}

fn json<T: for<'de> Deserialize<'de>>(text: &str) -> Stored<T> {
    serde_json::from_str(text).map_err(|_| StoreError::Invalid)
}

/// 書く値を JSON にする。この形は必ず書ける。
fn to_json<T: Serialize>(value: &T) -> Stored<String> {
    serde_json::to_string(value).map_err(|_| StoreError::Invalid)
}

impl EventRow {
    pub fn decode(&self, before: Option<Task>, after: Task) -> Stored<TaskRecord> {
        if after.id().as_str() != self.task || after.revision().get() != self.revision {
            return Err(StoreError::Invalid);
        }
        let event = invalid(TaskEvent::restore(
            invalid(DiscordUserId::parse(&self.actor))?,
            kind(&self.action)?,
            invalid(Timestamp::from_unix_millis(self.at))?,
            before,
            after,
        ))?;
        let reason = self
            .reason
            .as_deref()
            .map(|r| CancelReason::parse(r).map_err(|_| StoreError::Invalid))
            .transpose()?;
        invalid(TaskRecord::restore(
            invalid(RecordSeq::new(self.seq))?,
            self.key.decode()?,
            reason,
            event,
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRow {
    #[serde(flatten)]
    pub key: KeyRow,
    pub task: String,
    pub actor: String,
    pub action: String,
    pub expected_revision: Option<u64>,
    pub input: Option<String>,
    pub reason: Option<String>,
}

impl CommandRow {
    pub fn encode(r: &TaskRequest) -> Stored<Self> {
        let (action, input, reason) = match &r.kind {
            RequestKind::Create { input, .. } => ("create", Some(input), None),
            RequestKind::Edit { input, .. } => ("edit", Some(input), None),
            RequestKind::Cancel { shown, reason, .. } => {
                ("cancel", shown.as_ref(), Some(reason.clone()))
            }
            RequestKind::Toggle {
                to: Toggle::Complete,
                ..
            } => ("complete", None, None),
            RequestKind::Toggle {
                to: Toggle::Reopen, ..
            } => ("reopen", None, None),
            RequestKind::Undo { .. } => ("undo", None, None),
        };
        Ok(Self {
            key: KeyRow::encode(&r.key()),
            task: r.task.as_str().into(),
            actor: r.actor.to_string(),
            action: action.into(),
            expected_revision: r.expected().map(Revision::get),
            input: input.map(|i| to_json(&InputBody::from(i))).transpose()?,
            reason,
        })
    }

    pub fn decode(&self) -> Stored<TaskRequest> {
        let key = self.key.decode()?;
        let expected = self
            .expected_revision
            .map(|r| invalid(Revision::new(r)))
            .transpose()?;
        let input = self
            .input
            .as_deref()
            .map(|i| json::<InputBody>(i).map(TaskInput::from))
            .transpose()?;
        let kind = match (
            self.action.as_str(),
            key,
            expected,
            input,
            self.reason.as_ref(),
        ) {
            (
                "create",
                OperationKey::Original(OriginalKey::Form(session)),
                None,
                Some(input),
                None,
            ) => RequestKind::Create { session, input },
            (
                "edit",
                OperationKey::Original(OriginalKey::Form(session)),
                Some(expected),
                Some(input),
                None,
            ) => RequestKind::Edit {
                session,
                expected,
                input,
            },
            (
                "cancel",
                OperationKey::Original(OriginalKey::Form(session)),
                Some(expected),
                shown,
                Some(reason),
            ) => RequestKind::Cancel {
                session,
                expected,
                reason: reason.clone(),
                shown,
            },
            (
                "complete",
                OperationKey::Original(OriginalKey::Interaction(interaction)),
                Some(expected),
                None,
                None,
            ) => RequestKind::Toggle {
                interaction,
                expected,
                to: Toggle::Complete,
            },
            (
                "reopen",
                OperationKey::Original(OriginalKey::Interaction(interaction)),
                Some(expected),
                None,
                None,
            ) => RequestKind::Toggle {
                interaction,
                expected,
                to: Toggle::Reopen,
            },
            ("undo", OperationKey::Undo(original), Some(expected), None, None) => {
                RequestKind::Undo { original, expected }
            }
            _ => return Err(StoreError::Invalid),
        };
        Ok(TaskRequest {
            task: invalid(TaskId::parse(&self.task))?,
            actor: invalid(DiscordUserId::parse(&self.actor))?,
            kind,
        })
    }
}

/// 通らなかった理由（`task_operations.rejection`）。
pub fn rejection_code(r: Rejection) -> &'static str {
    match r {
        Rejection::Stale => "stale",
        Rejection::Missing => "missing",
        Rejection::Owner => "owner",
        Rejection::Expired => "expired",
        Rejection::Reason => "reason",
        Rejection::Input(InputError::Title) => "title",
        Rejection::Input(InputError::Description) => "description",
        Rejection::Input(InputError::Assignees) => "assignees",
        Rejection::Input(InputError::Deadline) => "deadline",
    }
}

fn rejection(code: &str) -> Stored<Rejection> {
    Ok(match code {
        "stale" => Rejection::Stale,
        "missing" => Rejection::Missing,
        "owner" => Rejection::Owner,
        "expired" => Rejection::Expired,
        "reason" => Rejection::Reason,
        "title" => Rejection::Input(InputError::Title),
        "description" => Rejection::Input(InputError::Description),
        "assignees" => Rejection::Input(InputError::Assignees),
        "deadline" => Rejection::Input(InputError::Deadline),
        _ => return Err(StoreError::Invalid),
    })
}

/// 書き換えない結果の状態と拒否理由。
pub fn settlement_codes(s: Settlement) -> (&'static str, Option<&'static str>) {
    match s {
        Settlement::Unchanged => ("noop", None),
        Settlement::Rejected(r) => ("rejected", Some(rejection_code(r))),
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct OperationRow {
    #[serde(flatten)]
    pub command: CommandRow,
    pub status: String,
    pub rejection: Option<String>,
    pub confirmation: Option<String>,
}

impl OperationRow {
    pub fn decode(&self) -> Stored<Operation> {
        let request = self.command.decode()?;
        if (self.status == "rejected") != self.rejection.is_some()
            || (self.status == "awaiting") != self.confirmation.is_some()
        {
            return Err(StoreError::Invalid);
        }
        let state = match self.status.as_str() {
            "awaiting" => match &request.kind {
                // 確認を待つのは、確認の画面で見せる入力を持つ取消だけ。
                RequestKind::Cancel { shown: Some(_), .. } => OperationState::Awaiting {
                    confirmation: invalid(SessionId::parse(invalid(
                        self.confirmation.as_deref(),
                    )?))?,
                },
                RequestKind::Cancel { shown: None, .. }
                | RequestKind::Create { .. }
                | RequestKind::Edit { .. }
                | RequestKind::Toggle { .. }
                | RequestKind::Undo { .. } => return Err(StoreError::Invalid),
            },
            "pending" => OperationState::Pending,
            "applied" => OperationState::Applied,
            "noop" => OperationState::Unchanged,
            "rejected" => OperationState::Rejected(rejection(invalid(self.rejection.as_deref())?)?),
            _ => return Err(StoreError::Invalid),
        };
        Ok(Operation { request, state })
    }
}

/// 入力フォームの準備（`task_form_sessions.body`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormBody {
    pub id: String,
    pub root: String,
    pub guild: String,
    pub actor: String,
    pub channel: String,
    pub expires: u64,
    pub task: String,
    pub revision: u64,
    pub stage: String,
    pub input: InputBody,
    pub reason: String,
}

impl FormBody {
    pub fn encode(f: &TaskForm) -> Stored<Self> {
        let (stage, revision) = match f.stage {
            FormStage::Create => ("edit", 0),
            FormStage::Edit(r) => ("edit", r.get()),
            FormStage::Cancel(r) => ("cancel", r.get()),
        };
        Ok(Self {
            id: f.id.as_str().into(),
            root: f.root.as_str().into(),
            guild: f.scope.guild.to_string(),
            actor: f.scope.actor.to_string(),
            channel: f.scope.channel.to_string(),
            expires: invalid(f.expires.as_unix_millis())?,
            task: f.task.as_str().into(),
            revision,
            stage: stage.into(),
            input: InputBody::from(&f.input),
            reason: f.reason.clone(),
        })
    }

    pub fn decode(&self) -> Stored<TaskForm> {
        let stage = match (self.stage.as_str(), Revision::new(self.revision)) {
            ("edit", None) => FormStage::Create,
            ("edit", Some(r)) => FormStage::Edit(r),
            ("cancel", Some(r)) => FormStage::Cancel(r),
            _ => return Err(StoreError::Invalid),
        };
        Ok(TaskForm {
            id: invalid(SessionId::parse(&self.id))?,
            root: invalid(SessionId::parse(&self.root))?,
            scope: FormScope {
                guild: invalid(GuildId::parse(&self.guild))?,
                actor: invalid(DiscordUserId::parse(&self.actor))?,
                channel: invalid(ChannelId::parse(&self.channel))?,
            },
            expires: invalid(Timestamp::from_unix_millis(self.expires))?,
            task: invalid(TaskId::parse(&self.task))?,
            stage,
            input: self.input.clone().into(),
            reason: self.reason.clone(),
        })
    }
}

/// 公開投稿の行（`task_posts` の一部）。
#[derive(Clone, Debug, Deserialize)]
pub struct PostRow {
    pub channel: Option<String>,
    pub message: Option<String>,
    pub published_revision: Option<u64>,
    pub dirty: u8,
    pub uncertain: u8,
}

/// 公開投稿の今の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostState {
    /// 投稿した（しようとした）チャンネル。まだなければ `None`。
    pub channel: Option<ChannelId>,
    /// 投稿のメッセージ。まだないか、消したなら `None`。
    pub message: Option<MessageId>,
    /// 投稿に出ているタスクの版。まだなければ `None`。
    pub published: Option<Revision>,
    /// 出し直しが要る。
    pub dirty: bool,
    /// 投稿を送ったが、応答（メッセージの ID）を保存できたか分からない。
    pub uncertain: bool,
}

impl PostRow {
    pub fn decode(&self) -> Stored<PostState> {
        Ok(PostState {
            channel: self
                .channel
                .as_deref()
                .map(|s| invalid(ChannelId::parse(s)))
                .transpose()?,
            message: self
                .message
                .as_deref()
                .map(|s| invalid(MessageId::parse(s)))
                .transpose()?,
            published: self
                .published_revision
                .map(|r| invalid(Revision::new(r)))
                .transpose()?,
            dirty: self.dirty != 0,
            uncertain: self.uncertain != 0,
        })
    }
}

/// フォームとして書く値。
pub fn form_json(form: &TaskForm) -> Stored<String> {
    to_json(&FormBody::encode(form)?)
}

/// フォームの値を読み戻す。
pub fn form_from_json(text: &str) -> Stored<TaskForm> {
    json::<FormBody>(text)?.decode()
}

#[cfg(test)]
mod tests;
