use super::*;
use roomshare_application::ids::InteractionId;
use roomshare_application::task::{OperationKey, OriginalKey, RecordSeq};
use roomshare_domain::task::{
    CancelReason, TaskAction, TaskChange as Request, TaskCommand, TaskId, TaskInput, TaskOutcome,
};
use roomshare_domain::time::Duration;

fn at(minute: u64) -> Timestamp {
    // 2026/12/01 09:00（日本時間）から数える。
    let start = Timestamp::from_unix_millis(1_796_083_200_000).unwrap();
    start
        .checked_add(Duration::from_millis(minute.saturating_mul(60_000)))
        .unwrap()
}

fn user(id: &str) -> DiscordUserId {
    DiscordUserId::parse(id).unwrap()
}

/// 操作を順に当てて、保存される記録を作る。`Undo` は直前の操作を戻す。
fn history(actions: Vec<Request>, input: &TaskInput) -> Vec<TaskRecord> {
    let id = TaskId::parse(&"a".repeat(22)).unwrap();
    let mut records: Vec<TaskRecord> = vec![];
    let changes = std::iter::once(None).chain(actions.into_iter().map(Some));
    for (minute, change) in (0..).zip(changes) {
        let last = records.last().map(|record| record.event().clone());
        let before = last.as_ref().map(TaskEvent::after);
        let reason = match &change {
            Some(Request::Cancel(reason)) => Some(CancelReason::parse(reason).unwrap()),
            _other => None,
        };
        let command = TaskCommand {
            task: id.clone(),
            actor: user("1"),
            action: match change {
                None => TaskAction::Create(input.clone()),
                Some(change) => TaskAction::Change {
                    expected: before.map(Task::revision),
                    change,
                },
            },
        };
        let TaskOutcome::Changed { kind, task } =
            command.decide(before, last.as_ref(), at(minute)).unwrap()
        else {
            continue;
        };
        let event = TaskEvent::restore(user("1"), kind, at(minute), before.cloned(), task).unwrap();
        let key =
            OperationKey::Original(OriginalKey::Interaction(InteractionId::parse("5").unwrap()));
        records.push(
            TaskRecord::restore(
                RecordSeq::new(minute.saturating_add(1)).unwrap(),
                key,
                reason,
                event,
            )
            .unwrap(),
        );
    }
    records
}

fn people() -> People {
    People::known([]).with_outsiders(&[("1", "あおい", "aoi"), ("2", "ひなた", "hinata")])
}

fn named(name: &str) -> Who {
    Who::Named { name: name.into() }
}

fn filter() -> TaskInput {
    TaskInput {
        title: "換気扇の掃除".into(),
        description: String::new(),
        deadline: "12/2".into(),
        assignees: vec!["2".into(), "3".into()],
    }
}

#[test]
fn 変更は_変わったところだけを前と後で示す() {
    let edited = TaskInput {
        title: "換気扇とコンロの掃除".into(),
        description: "シートも替える".into(),
        deadline: "12/3 18:00".into(),
        assignees: vec!["1".into()],
    };
    let records = history(vec![Request::Edit(edited)], &filter());
    let detail = detail(&records, &people(), at(1)).unwrap().unwrap();
    let deadline = |day: &str, time: Option<&str>, nearness| Deadline {
        day: day.into(),
        time: time.map(Into::into),
        nearness,
    };
    assert_eq!(
        detail.deadline,
        Some(deadline(
            "2026-12-03",
            Some("18:00"),
            Some(DeadlineNearness::Later)
        ))
    );
    let steps: &[TaskStep; 2] = detail.steps.as_slice().try_into().unwrap();
    let [added, changed] = steps;
    assert_eq!(
        (added.action, &added.changes),
        (TaskStepAction::Added, &vec![])
    );
    assert_eq!(
        changed.changes,
        [
            TaskChange::Title {
                before: "換気扇の掃除".into(),
                after: "換気扇とコンロの掃除".into()
            },
            TaskChange::Deadline {
                before: Some(deadline("2026-12-02", None, None)),
                after: Some(deadline("2026-12-03", Some("18:00"), None)),
            },
            // 名前の分からない人も、担当から消さずに示す。
            TaskChange::Assignees {
                before: vec![named("ひなた"), Who::Unknown],
                after: vec![named("あおい")],
            },
            TaskChange::Memo {
                before: String::new(),
                after: "シートも替える".into()
            },
        ]
    );
}

#[test]
fn 元に戻した操作は_何を戻したかを示す() {
    use TaskStepAction as Action;
    let other = TaskInput {
        title: "窓".into(),
        ..filter()
    };
    for (actions, expected, state) in [
        (
            vec![Request::Undo],
            Action::AddUndone,
            TaskStanding::Cancelled,
        ),
        (
            vec![Request::Edit(other), Request::Undo],
            Action::ChangeUndone,
            TaskStanding::Open,
        ),
        (
            vec![Request::Complete, Request::Undo],
            Action::CompletionUndone,
            TaskStanding::Open,
        ),
        (
            vec![Request::Complete, Request::Reopen, Request::Undo],
            Action::ReopeningUndone,
            TaskStanding::Done,
        ),
        (
            vec![
                Request::Cancel("不要".into()),
                Request::Reopen,
                Request::Undo,
            ],
            Action::ReopeningUndone,
            TaskStanding::Cancelled,
        ),
    ] {
        let detail = detail(&history(actions, &filter()), &people(), at(9))
            .unwrap()
            .unwrap();
        assert_eq!(
            (detail.steps.last().unwrap().action, detail.state),
            (expected, state)
        );
    }
}

#[test]
fn 終わったものは月ごとに分け_終わったタスクの期限は近さを示さない() {
    let finish = |at: &str| {
        let done = history(vec![Request::Complete], &filter());
        let task = done.last().unwrap().event().after();
        Finished {
            task: Task::restore(
                task.id().clone(),
                task.revision(),
                task.content().clone(),
                task.state(),
                task.creator(),
                task.created_at(),
                Due::parse(at, self::at(0)).unwrap().unwrap().at(),
            ),
            actor: user("2"),
        }
    };
    let months = finished(
        &["2026/12/9", "2026/12/1 0:00", "2026/11/30 23:59"].map(finish),
        &people(),
    )
    .unwrap();
    let counts: Vec<_> = months
        .iter()
        .map(|month| (month.month.as_str(), month.rows.len()))
        .collect();
    assert_eq!(counts, [("2026-12", 2), ("2026-11", 1)]);

    let done = history(vec![Request::Complete], &filter());
    let detail = detail(&done, &people(), at(60 * 24 * 30)).unwrap().unwrap();
    assert_eq!(detail.deadline.unwrap().nearness, None);
}
