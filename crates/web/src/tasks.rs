//! タスクの一覧と、1件の中身。

use crate::value::{Moment, Names, People, Who};
use roomshare_application::error::invalid_data;
use roomshare_application::record::AppResult;
use roomshare_application::task::board::{Finished, Nearness};
use roomshare_application::task::TaskRecord;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::task::{Assignees, Due, Task, TaskEvent, TaskEventKind, TaskState};
use roomshare_domain::time::Timestamp;
use roomshare_domain::Actor;
use serde::Serialize;

/// メニューに添える数。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Menu {
    pub open_tasks: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TaskBoard {
    pub open: Vec<OpenTask>,
    /// 最近終わったもの。
    pub finished: Vec<FinishedTask>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct OpenTask {
    pub task: String,
    pub title: String,
    pub deadline: Option<Deadline>,
    pub assignees: Vec<Who>,
    pub added: Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct FinishedTask {
    pub task: String,
    pub title: String,
    /// 完了ではなく、取りやめたか。
    pub cancelled: bool,
    pub ended: Done,
}

/// いつ誰がしたか。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Done {
    pub actor: Who,
    pub at: Moment,
}

/// 終わったものを月ごとに分けたもの。新しい順。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct FinishedMonth {
    pub month: String,
    pub rows: Vec<FinishedTask>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Deadline {
    pub day: String,
    /// 時刻を決めていれば、その時刻。
    pub time: Option<String>,
    /// 今の期限として示すときだけある。
    pub nearness: Option<DeadlineNearness>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum DeadlineNearness {
    Overdue,
    Today,
    Tomorrow,
    Later,
}

impl From<Nearness> for DeadlineNearness {
    fn from(value: Nearness) -> Self {
        match value {
            Nearness::Overdue => Self::Overdue,
            Nearness::Today => Self::Today,
            Nearness::Tomorrow => Self::Tomorrow,
            Nearness::Later => Self::Later,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TaskDetail {
    pub title: String,
    pub state: TaskStanding,
    pub deadline: Option<Deadline>,
    pub assignees: Vec<Who>,
    pub memo: String,
    /// 古い順。
    pub steps: Vec<TaskStep>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum TaskStanding {
    Open,
    Done,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TaskStep {
    pub at: Moment,
    pub actor: Who,
    pub action: TaskStepAction,
    /// 取りやめた理由。
    pub reason: Option<String>,
    pub changes: Vec<TaskChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum TaskStepAction {
    Added,
    Changed,
    Completed,
    Reopened,
    Cancelled,
    AddUndone,
    ChangeUndone,
    CompletionUndone,
    ReopeningUndone,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "field", rename_all = "camelCase")]
pub enum TaskChange {
    Title {
        before: String,
        after: String,
    },
    Deadline {
        before: Option<Deadline>,
        after: Option<Deadline>,
    },
    Assignees {
        before: Vec<Who>,
        after: Vec<Who>,
    },
    Memo {
        before: String,
        after: String,
    },
}

fn assignees(assignees: &Assignees) -> impl Iterator<Item = Actor> + '_ {
    assignees.iter().map(Actor::Member)
}

pub(crate) fn people_in_board(open: &[Task], finished: &[Finished]) -> Vec<Actor> {
    open.iter()
        .flat_map(|task| {
            assignees(&task.content().assignees).chain([Actor::Member(task.creator())])
        })
        .chain(finished.iter().map(|done| Actor::Member(done.actor)))
        .collect()
}

pub(crate) fn people_in_history(history: &[TaskRecord]) -> Vec<Actor> {
    history
        .iter()
        .flat_map(|record| {
            let event = record.event();
            assignees(&event.after().content().assignees).chain([Actor::Member(event.actor())])
        })
        .collect()
}

pub(crate) fn board(
    open: &[Task],
    finished: &[Finished],
    people: &People,
    now: Timestamp,
) -> AppResult<TaskBoard> {
    let names = Names::new(people, [], people_in_board(open, finished));
    Ok(TaskBoard {
        open: open
            .iter()
            .map(|task| {
                let content = task.content();
                Ok(OpenTask {
                    task: task.id().as_str().into(),
                    title: content.title.as_str().into(),
                    deadline: content.due.map(|due| near(due, now)).transpose()?,
                    assignees: named(&content.assignees, &names),
                    added: done(task.creator(), task.created_at(), &names)?,
                })
            })
            .collect::<AppResult<_>>()?,
        finished: finished
            .iter()
            .map(|done| finished_task(done, &names))
            .collect::<AppResult<_>>()?,
    })
}

pub(crate) fn finished(finished: &[Finished], people: &People) -> AppResult<Vec<FinishedMonth>> {
    let names = Names::new(people, [], people_in_board(&[], finished));
    let mut months: Vec<FinishedMonth> = vec![];
    for done in finished {
        let row = finished_task(done, &names)?;
        let month = month_of(done.task.updated_at())?;
        match months.last_mut() {
            Some(last) if last.month == month => last.rows.push(row),
            Some(_) | None => months.push(FinishedMonth {
                month,
                rows: vec![row],
            }),
        }
    }
    Ok(months)
}

/// `history` は1件の記録すべて（古い順）。
pub(crate) fn detail(
    history: &[TaskRecord],
    people: &People,
    now: Timestamp,
) -> AppResult<Option<TaskDetail>> {
    let Some(last) = history.last() else {
        return Ok(None);
    };
    let names = Names::new(people, [], people_in_history(history));
    let task = last.event().after();
    let content = task.content();
    let state = match task.state() {
        TaskState::Open => TaskStanding::Open,
        TaskState::Done => TaskStanding::Done,
        TaskState::Cancelled => TaskStanding::Cancelled,
    };
    Ok(Some(TaskDetail {
        title: content.title.as_str().into(),
        state,
        deadline: content
            .due
            .map(|due| match state {
                TaskStanding::Open => near(due, now),
                TaskStanding::Done | TaskStanding::Cancelled => deadline(due),
            })
            .transpose()?,
        assignees: named(&content.assignees, &names),
        memo: content.description.as_str().into(),
        steps: history
            .iter()
            .map(|record| step(record, &names))
            .collect::<AppResult<_>>()?,
    }))
}

fn step(record: &TaskRecord, names: &Names<'_>) -> AppResult<TaskStep> {
    let event = record.event();
    Ok(TaskStep {
        at: Moment::of(event.at()).ok_or_else(invalid_data)?,
        actor: names.who(Actor::Member(event.actor())),
        action: action(event),
        reason: record
            .reason()
            .map(|reason| reason.as_str().to_owned())
            .filter(|reason| !reason.is_empty()),
        changes: match event.before() {
            Some(before) => changes(before, event.after(), names)?,
            None => vec![],
        },
    })
}

fn action(event: &TaskEvent) -> TaskStepAction {
    match event.kind() {
        TaskEventKind::Create => TaskStepAction::Added,
        TaskEventKind::Edit => TaskStepAction::Changed,
        TaskEventKind::Complete => TaskStepAction::Completed,
        TaskEventKind::Reopen => TaskStepAction::Reopened,
        TaskEventKind::Cancel => TaskStepAction::Cancelled,
        TaskEventKind::UndoCreate => TaskStepAction::AddUndone,
        // 何を戻したかは、戻す前の状態と後の状態で決まる。
        TaskEventKind::Undo => match (event.before().map(Task::state), event.after().state()) {
            (Some(TaskState::Done | TaskState::Cancelled), TaskState::Open) => {
                TaskStepAction::CompletionUndone
            }
            (_, TaskState::Done | TaskState::Cancelled) => TaskStepAction::ReopeningUndone,
            (Some(TaskState::Open) | None, TaskState::Open) => TaskStepAction::ChangeUndone,
        },
    }
}

fn changes(before: &Task, after: &Task, names: &Names<'_>) -> AppResult<Vec<TaskChange>> {
    let (before, after) = (before.content(), after.content());
    let mut changes = vec![];
    if before.title != after.title {
        changes.push(TaskChange::Title {
            before: before.title.as_str().into(),
            after: after.title.as_str().into(),
        });
    }
    if before.due != after.due {
        changes.push(TaskChange::Deadline {
            before: before.due.map(deadline).transpose()?,
            after: after.due.map(deadline).transpose()?,
        });
    }
    if before.assignees != after.assignees {
        changes.push(TaskChange::Assignees {
            before: named(&before.assignees, names),
            after: named(&after.assignees, names),
        });
    }
    if before.description != after.description {
        changes.push(TaskChange::Memo {
            before: before.description.as_str().into(),
            after: after.description.as_str().into(),
        });
    }
    Ok(changes)
}

fn named(who: &Assignees, names: &Names<'_>) -> Vec<Who> {
    assignees(who).map(|actor| names.who(actor)).collect()
}

fn done(actor: DiscordUserId, at: Timestamp, names: &Names<'_>) -> AppResult<Done> {
    Ok(Done {
        actor: names.who(Actor::Member(actor)),
        at: Moment::of(at).ok_or_else(invalid_data)?,
    })
}

fn finished_task(finished: &Finished, names: &Names<'_>) -> AppResult<FinishedTask> {
    let task = &finished.task;
    Ok(FinishedTask {
        task: task.id().as_str().into(),
        title: task.content().title.as_str().into(),
        cancelled: task.state() == TaskState::Cancelled,
        ended: done(finished.actor, task.updated_at(), names)?,
    })
}

fn month_of(at: Timestamp) -> AppResult<String> {
    let date = at.jst_datetime().ok_or_else(invalid_data)?.date;
    Ok(format!("{:04}-{:02}", date.year, date.month))
}

fn deadline(due: Due) -> AppResult<Deadline> {
    let at = due.at().jst_datetime().ok_or_else(invalid_data)?;
    Ok(Deadline {
        day: format!(
            "{:04}-{:02}-{:02}",
            at.date.year, at.date.month, at.date.day
        ),
        time: (!due.is_end_of_day()).then(|| format!("{:02}:{:02}", at.hour, at.minute)),
        nearness: None,
    })
}

fn near(due: Due, now: Timestamp) -> AppResult<Deadline> {
    Ok(Deadline {
        nearness: Nearness::of(due, now).map(Into::into),
        ..deadline(due)?
    })
}

#[cfg(test)]
mod tests;
