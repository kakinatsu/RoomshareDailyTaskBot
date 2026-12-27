use roomshare_application::ids::{InteractionId, SessionId};
use roomshare_application::task::{OperationKey, OriginalKey, Page, RecordSeq, Toggle};
use roomshare_domain::revision::Revision;
use roomshare_domain::task::TaskId;

pub const LIST_PICK: &str = "v1:t:list:pick";
pub const HISTORY_PICK: &str = "v1:t:history:pick";
/// 準備中で押せないボタン。文言を変えても、この識別子は保つ。
pub const RECURRING_UNAVAILABLE: &str = "v1:n:unused599cd3f1f39b342";

/// 入力フォームの準備。変更と取消は、画面で見ていた版を持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskPreparation {
    New,
    Edit(TaskId, Revision),
    Cancel(TaskId, Revision),
}

/// 遅延応答を使わず、最初の応答で画面かフォームを返す入口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskEntry {
    Menu,
    /// 準備できた入力フォームを開く。
    Open(SessionId),
}

impl TaskEntry {
    pub fn parse(route: &str) -> Option<Self> {
        match route.split_once(':') {
            None if route == "menu" => Some(Self::Menu),
            Some(("open", form)) => SessionId::parse(form).map(Self::Open),
            None | Some(_) => None,
        }
    }

    pub fn custom_id(&self) -> String {
        match self {
            Self::Menu => "v1:t:menu".into(),
            Self::Open(form) => format!("v1:t:open:{form}"),
        }
    }
}

/// ボタンとフォームの送信が求める操作（`v1:t:` の後ろ）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskRoute {
    List(Page),
    History(Page),
    Detail(TaskId, Page),
    /// 履歴の 1 行から、そのタスクの詳細へ。
    FromRecord(RecordSeq),
    Reason(RecordSeq),
    Prepare(TaskPreparation),
    Submit(SessionId),
    ConfirmCancel(SessionId),
    Toggle {
        to: Toggle,
        task: TaskId,
        expected: Revision,
    },
    Undo(OriginalKey),
    Retry(OperationKey),
    Resync(TaskId),
}

/// タスクの ID は `T-` とフォームの ID。
fn task_id(s: &str) -> Option<TaskId> {
    s.strip_prefix("T-")
        .and_then(SessionId::parse)
        .and_then(|_| TaskId::parse(s))
}

/// 版と通し番号。先頭に 0 を付けない数字。
fn number(s: &str) -> Option<u64> {
    if s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        None
    } else {
        s.parse().ok()
    }
}

fn page(s: &str) -> Option<Page> {
    s.parse().ok().and_then(Page::new)
}

fn original_key(key: &OriginalKey) -> String {
    match key {
        OriginalKey::Form(id) => format!("f:{id}"),
        OriginalKey::Interaction(id) => format!("i:{id}"),
    }
}

fn operation_key(key: &OperationKey) -> String {
    match key {
        OperationKey::Original(key) => original_key(key),
        OperationKey::Undo(key) => format!("u:{}", original_key(key)),
    }
}

fn parse_original_key(value: &str) -> Option<OriginalKey> {
    if let Some(id) = value.strip_prefix("f:") {
        return SessionId::parse(id).map(OriginalKey::Form);
    }
    value
        .strip_prefix("i:")
        .and_then(InteractionId::parse)
        .map(OriginalKey::Interaction)
}

fn parse_operation_key(value: &str) -> Option<OperationKey> {
    match value.strip_prefix("u:") {
        Some(original) => parse_original_key(original).map(OperationKey::Undo),
        None => parse_original_key(value).map(OperationKey::Original),
    }
}

impl TaskRoute {
    /// `submit` だけがフォームの送信（`modal`）で、ほかはボタンの押下。
    pub fn parse(route: &str, modal: bool) -> Option<Self> {
        let p: Vec<_> = route.split(':').collect();
        let revision = |s: &str| number(s).and_then(Revision::new);
        let seq = |s: &str| number(s).and_then(RecordSeq::new);
        if modal {
            return match p.as_slice() {
                ["submit", sid] => SessionId::parse(sid).map(Self::Submit),
                _ => None,
            };
        }
        Some(match p.as_slice() {
            ["list", n] => Self::List(page(n)?),
            ["history", n] => Self::History(page(n)?),
            ["detail", id, n] => Self::Detail(task_id(id)?, page(n)?),
            ["from", s] => Self::FromRecord(seq(s)?),
            ["event", s] => Self::Reason(seq(s)?),
            ["prepare", "new"] => Self::Prepare(TaskPreparation::New),
            ["prepare", "edit", id, rev] => {
                Self::Prepare(TaskPreparation::Edit(task_id(id)?, revision(rev)?))
            }
            ["prepare", "cancel", id, rev] => {
                Self::Prepare(TaskPreparation::Cancel(task_id(id)?, revision(rev)?))
            }
            ["cancel", sid] => Self::ConfirmCancel(SessionId::parse(sid)?),
            ["a", to @ ("complete" | "reopen"), id, rev] => Self::Toggle {
                to: if *to == "complete" {
                    Toggle::Complete
                } else {
                    Toggle::Reopen
                },
                task: task_id(id)?,
                expected: revision(rev)?,
            },
            ["undo", rest @ ..] => {
                Self::Undo(parse_operation_key(&rest.join(":"))?.original()?.clone())
            }
            ["retry", rest @ ..] => Self::Retry(parse_operation_key(&rest.join(":"))?),
            ["sync", id] => Self::Resync(task_id(id)?),
            _ => return None,
        })
    }

    /// `v1:t:` から始まるボタンの識別子を読む。
    pub fn parse_button(custom_id: &str) -> Option<Self> {
        Self::parse(custom_id.strip_prefix("v1:t:")?, false)
    }

    pub fn custom_id(&self) -> String {
        match self {
            Self::List(page) => format!("v1:t:list:{}", page.get()),
            Self::History(page) => format!("v1:t:history:{}", page.get()),
            Self::Detail(task, page) => format!("v1:t:detail:{}:{}", task.as_str(), page.get()),
            Self::FromRecord(seq) => format!("v1:t:from:{}", seq.get()),
            Self::Reason(seq) => format!("v1:t:event:{}", seq.get()),
            Self::Prepare(TaskPreparation::New) => "v1:t:prepare:new".into(),
            Self::Prepare(TaskPreparation::Edit(task, seen)) => {
                format!("v1:t:prepare:edit:{}:{}", task.as_str(), seen.get())
            }
            Self::Prepare(TaskPreparation::Cancel(task, seen)) => {
                format!("v1:t:prepare:cancel:{}:{}", task.as_str(), seen.get())
            }
            Self::Submit(form) => format!("v1:t:submit:{form}"),
            Self::ConfirmCancel(form) => format!("v1:t:cancel:{form}"),
            Self::Toggle { to, task, expected } => {
                let to = match to {
                    Toggle::Complete => "complete",
                    Toggle::Reopen => "reopen",
                };
                format!("v1:t:a:{to}:{}:{}", task.as_str(), expected.get())
            }
            Self::Undo(key) => format!("v1:t:undo:{}", original_key(key)),
            Self::Retry(key) => format!("v1:t:retry:{}", operation_key(key)),
            Self::Resync(task) => format!("v1:t:sync:{}", task.as_str()),
        }
    }

    /// タスクのチャンネルの投稿に付くボタンか。
    pub fn is_public(&self) -> bool {
        match self {
            Self::Detail(..)
            | Self::Prepare(TaskPreparation::Edit(..))
            | Self::Toggle {
                to: Toggle::Complete,
                ..
            } => true,
            Self::List(_)
            | Self::History(_)
            | Self::FromRecord(_)
            | Self::Reason(_)
            | Self::Prepare(TaskPreparation::New | TaskPreparation::Cancel(..))
            | Self::Submit(_)
            | Self::ConfirmCancel(_)
            | Self::Toggle {
                to: Toggle::Reopen, ..
            }
            | Self::Undo(_)
            | Self::Retry(_)
            | Self::Resync(_) => false,
        }
    }

    /// このタスクを完了または変更するボタンか。
    pub fn changes_open_task(&self, id: &TaskId) -> bool {
        match self {
            Self::Prepare(TaskPreparation::Edit(task, _))
            | Self::Toggle {
                to: Toggle::Complete,
                task,
                ..
            } => task == id,
            Self::List(_)
            | Self::History(_)
            | Self::Detail(..)
            | Self::FromRecord(_)
            | Self::Reason(_)
            | Self::Prepare(TaskPreparation::New | TaskPreparation::Cancel(..))
            | Self::Submit(_)
            | Self::ConfirmCancel(_)
            | Self::Toggle {
                to: Toggle::Reopen, ..
            }
            | Self::Undo(_)
            | Self::Retry(_)
            | Self::Resync(_) => false,
        }
    }
}
