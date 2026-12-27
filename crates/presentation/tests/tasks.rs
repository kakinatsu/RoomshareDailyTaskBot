#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "試験では前提の作成と期待する成功の取り出しに使う"
)]
//! 通常タスクの規則・画面・保存形式を、層をまたいで確かめる。
//! Discord の上限は表示層の検査（`roomshare_presentation::discord::validation::validate_message`）で確かめる。
use chrono::{TimeZone, Utc};
use roomshare_application::ids::{ChannelId, GuildId, InteractionId, SessionId};
use roomshare_application::task::{
    Detail, FormFields, FormScope, FormStage, MalformedFields, OperationKey, OriginalKey, Page,
    RecordSeq, TaskForm, TaskRecord, TaskScreen,
};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::Revision;
use roomshare_domain::task::{
    Assignees, CancelReason, Description, Due, InputError, Task, TaskAction, TaskChange,
    TaskCommand, TaskContent, TaskError, TaskEvent, TaskEventKind, TaskId, TaskInput, TaskOutcome,
    TaskState, Title, UNDO_WINDOW,
};
use roomshare_domain::time::{Duration, Timestamp};
use roomshare_persistence::task::{AssigneeRow, TaskRow};
use roomshare_presentation::discord::validation::validate_message;
use roomshare_presentation::task as ui;
use serde_json::json;

fn at(s: &str) -> Timestamp {
    Timestamp::from_signed_unix_millis(
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .timestamp_millis(),
    )
}
fn actor() -> DiscordUserId {
    DiscordUserId::parse("123456789012345678").unwrap()
}
fn input() -> TaskInput {
    TaskInput {
        title: "風呂掃除".into(),
        description: "洗剤は棚".into(),
        deadline: "11/25 21:00".into(),
        assignees: vec!["123456789012345678".into()],
    }
}
fn task_id() -> TaskId {
    TaskId::parse("T-AAAAAAAAAAAAAAAAAAAAAA").unwrap()
}
fn command(action: TaskAction) -> TaskCommand {
    TaskCommand {
        task: task_id(),
        actor: actor(),
        action,
    }
}
fn change(expected: u64, change: TaskChange) -> TaskCommand {
    command(TaskAction::Change {
        expected: Revision::new(expected),
        change,
    })
}
fn decide(
    current: Option<&Task>,
    cmd: &TaskCommand,
    original: Option<&TaskEvent>,
    now: Timestamp,
) -> Result<Option<(TaskEventKind, Task)>, TaskError> {
    cmd.decide(current, original, now).map(|o| match o {
        TaskOutcome::Changed { kind, task } => Some((kind, task)),
        TaskOutcome::Unchanged => None,
    })
}
fn created(now: Timestamp) -> Task {
    decide(None, &command(TaskAction::Create(input())), None, now)
        .unwrap()
        .unwrap()
        .1
}
/// 中身と状態だけを変えた同じ版（画面の試験用）。
fn with(t: &Task, content: TaskContent, state: TaskState) -> Task {
    Task::restore(
        t.id().clone(),
        t.revision(),
        content,
        state,
        t.creator(),
        t.created_at(),
        t.updated_at(),
    )
}
fn content(title: &str, description: &str, due: Option<Due>, assignees: &[String]) -> TaskContent {
    TaskContent {
        title: Title::parse(title).unwrap(),
        description: Description::parse(description).unwrap(),
        due,
        assignees: Assignees::parse(assignees.iter().map(String::as_str)).unwrap(),
    }
}
fn detail(t: &Task, records: Vec<TaskRecord>, pending: bool) -> serde_json::Value {
    ui::screen(&TaskScreen::Detail(Detail {
        task: t.clone(),
        total: records.len().try_into().unwrap(),
        records,
        page: Page::FIRST,
        post_pending: pending,
    }))
}
fn deadline(text: &str, now: Timestamp) -> Result<Option<i64>, InputError> {
    Due::parse(text, now).map(|d| d.map(|d| d.at().as_signed_unix_millis()))
}
fn deadline_input(due: Option<i64>) -> String {
    due.map(|d| Due::from_timestamp(Timestamp::from_signed_unix_millis(d)).to_input())
        .unwrap_or_default()
}
fn ms(s: &str) -> i64 {
    at(s).as_signed_unix_millis()
}

#[test]
fn deadlines_use_jst_nearest_future_date_leap_day_and_clear() {
    let now = at("2026-11-21T15:01:00Z"); // JST 11/22
    for (s, want) in [
        ("11/25", "2026-11-25T14:59:00Z"),
        ("11/25 21:00", "2026-11-25T12:00:00Z"),
        ("2027/1/5 9:00", "2027-01-05T00:00:00Z"),
        ("2020/1/5 9:00", "2020-01-05T00:00:00Z"),
        ("11/21", "2027-11-21T14:59:00Z"),
        ("2/29", "2028-02-29T14:59:00Z"),
        ("11/22 0:01", "2026-11-21T15:01:00Z"),
    ] {
        let d = deadline(s, now).unwrap();
        assert_eq!(d, Some(ms(want)), "{s}");
        assert_eq!(deadline(&deadline_input(d), now).unwrap(), d);
    }
    assert_eq!(deadline("  ", now).unwrap(), None);
    for s in [
        "2/30",
        "13/1",
        "2027/2/29",
        "2027/1/5 24:00",
        "2027/1/5 9:60",
        "11/25 noon",
        "2027-01-05",
        "1/1/1/1",
        "0/1/1",
        "2027/1/5 1:1:1",
    ] {
        assert_eq!(deadline(s, now), Err(InputError::Deadline), "{s}");
    }
    assert_eq!(
        deadline("11/22 0:00", now).unwrap(),
        Some(ms("2026-11-21T15:00:00Z"))
    ); // today, even before now
    assert!(Utc
        .timestamp_millis_opt(deadline("2027/1/5", now).unwrap().unwrap())
        .single()
        .is_some());
}
#[test]
fn full_width_deadlines_match_ascii_without_accepting_invalid_dates() {
    let now = at("2026-11-21T15:01:00Z");
    for (full, ascii) in [
        ("１１／２５　２１：００", "11/25 21:00"),
        ("２０２７／１／５ ９：００", "2027/1/5 9:00"),
        ("１１/２５ 21：００", "11/25 21:00"),
        ("２／２９", "2/29"),
    ] {
        assert_eq!(deadline(full, now), deadline(ascii, now), "{full}");
    }
    for invalid in ["２／３０", "１１／２５ ２４：００", "２０２７－０１－０５"]
    {
        assert_eq!(
            deadline(invalid, now),
            Err(InputError::Deadline),
            "{invalid}"
        );
    }
}
#[test]
fn public_task_id_is_hidden_from_display_and_kept_in_buttons_and_details() {
    let t = created(at("2026-11-21T00:00:00Z"));
    let id = t.id().as_str();
    let v = ui::public_post(&t);
    assert_eq!(v["embeds"][0]["title"], "風呂掃除");
    assert!(!v["content"].as_str().unwrap().contains(id));
    for row in v["components"].as_array().unwrap() {
        for b in row["components"].as_array().unwrap() {
            assert!(!b["label"].as_str().unwrap().contains(id));
            assert!(b["custom_id"].as_str().unwrap().contains(id));
        }
    }
    assert!(detail(&t, vec![], false)["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains(id));
}
#[test]
fn public_description_is_optional_compact_and_limited_without_changing_detail() {
    let base_task = created(at("2026-11-21T00:00:00Z"));
    let base = "";
    for (description, excerpt) in [
        (String::new(), String::new()),
        ("洗剤は棚".into(), "洗剤は棚".into()),
        ("あ".repeat(100), "あ".repeat(100)),
        ("あ".repeat(101), format!("{}…", "あ".repeat(100))),
        ("🧹".repeat(51), format!("{}…", "🧹".repeat(50))),
        (
            " 洗剤は棚\r\n\r\n 最後に換気する \n".into(),
            "洗剤は棚 最後に換気する".into(),
        ),
        (" \r\n \n".into(), String::new()),
        (
            "@everyone <@123456789012345678>".into(),
            "@everyone <@123456789012345678>".into(),
        ),
    ] {
        let t = with(
            &base_task,
            content("風呂掃除", &description, None, &[]),
            TaskState::Open,
        );
        let post = ui::public_post(&t);
        let expected = if excerpt.is_empty() {
            serde_json::Value::Null
        } else {
            json!(format!("{base}説明：{excerpt}"))
        };
        assert_eq!(
            post["embeds"][0]["description"], expected,
            "{description:?}"
        );
        assert_eq!(post["allowed_mentions"], json!({"parse":[]}));
        let view = detail(&t, vec![], false);
        let shown = view["embeds"][0]["description"].as_str().unwrap();
        assert!(!shown.contains("通知：なし"));
        if !description.is_empty() {
            assert!(shown.contains(&format!("説明：{description}")));
        }
        validate_message(&post).unwrap();
    }
    let t = with(
        &base_task,
        content("風呂掃除", "", None, &[]),
        TaskState::Open,
    );
    let post = ui::public_post(&t);
    let buttons: Vec<_> = post["components"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["components"].as_array().unwrap())
        .collect();
    assert_eq!(
        buttons
            .iter()
            .map(|b| b["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["完了", "変更", "詳細"]
    );
    assert_eq!(
        buttons[2]["custom_id"],
        format!("v1:t:detail:{}:0", t.id().as_str())
    );
}
#[test]
fn detail_button_alone_does_not_identify_a_post_for_recovery() {
    let t = created(at("2026-11-21T00:00:00Z"));
    let mut post = ui::public_post(&t);
    post["author"] = json!({"id":"bot", "bot":true});
    assert!(ui::identifies_public_post(&post, t.id(), "bot"));
    post["components"] = json!([{"type":1,"components":[{"type":2,"custom_id":format!("v1:t:detail:{}:0",t.id().as_str())}]}]);
    assert!(!ui::identifies_public_post(&post, t.id(), "bot"));
}
#[test]
fn undo_all_four_operations_requires_version_owner_and_strict_ten_minutes() {
    let now = at("2026-11-21T00:00:00Z");
    let first = created(now);
    let window = Duration::from_millis(UNDO_WINDOW.as_millis());
    let just_before = now
        .checked_add(Duration::from_millis(UNDO_WINDOW.as_millis() - 1))
        .unwrap();
    for kind in [
        TaskEventKind::Create,
        TaskEventKind::Edit,
        TaskEventKind::Complete,
        TaskEventKind::Reopen,
    ] {
        let (before, cmd) = match kind {
            TaskEventKind::Create => (None, command(TaskAction::Create(input()))),
            TaskEventKind::Edit => {
                let mut i = input();
                i.title = "変更".into();
                (Some(first.clone()), change(1, TaskChange::Edit(i)))
            }
            TaskEventKind::Complete => (Some(first.clone()), change(1, TaskChange::Complete)),
            TaskEventKind::Reopen => (
                Some(with(&first, first.content().clone(), TaskState::Done)),
                change(1, TaskChange::Reopen),
            ),
            TaskEventKind::Cancel | TaskEventKind::Undo | TaskEventKind::UndoCreate => {
                unreachable!()
            }
        };
        let (got, after) = decide(before.as_ref(), &cmd, None, now).unwrap().unwrap();
        assert_eq!(got, kind);
        let e = TaskEvent::restore(actor(), kind, now, before.clone(), after.clone()).unwrap();
        let undo = change(after.revision().get(), TaskChange::Undo);
        let (undo_kind, restored) = decide(Some(&after), &undo, Some(&e), just_before)
            .unwrap()
            .unwrap();
        assert_eq!(restored.revision(), after.revision().next().unwrap());
        if kind == TaskEventKind::Create {
            assert_eq!(undo_kind, TaskEventKind::UndoCreate);
            assert_eq!(restored.state(), TaskState::Cancelled);
            assert_eq!(restored.id(), after.id());
        } else {
            let before = before.unwrap();
            assert_eq!(undo_kind, TaskEventKind::Undo);
            assert_eq!(restored.content(), before.content());
            assert_eq!(restored.state(), before.state());
        }
        assert_eq!(
            decide(
                Some(&after),
                &undo,
                Some(&e),
                now.checked_add(window).unwrap()
            ),
            Err(TaskError::Expired)
        );
        let mut other = undo.clone();
        other.actor = DiscordUserId::parse("999").unwrap();
        assert_eq!(
            decide(Some(&after), &other, Some(&e), now),
            Err(TaskError::Owner)
        );
        let newer = Task::restore(
            after.id().clone(),
            after.revision().next().unwrap(),
            content("他人の変更", "", None, &[]),
            after.state(),
            after.creator(),
            after.created_at(),
            after.updated_at(),
        );
        assert_eq!(
            decide(Some(&newer), &undo, Some(&e), now),
            Err(TaskError::Stale)
        );
    }
}
#[test]
fn input_limits_and_same_state_operations_do_not_make_new_versions() {
    let now = at("2026-11-21T00:00:00Z");
    let mut i = input();
    i.title = "あ".repeat(100);
    i.description = "あ".repeat(1000);
    assert!(i.validate(now).is_ok());
    i.title.push('あ');
    assert_eq!(i.validate(now), Err(InputError::Title));
    i = input();
    i.description = "あ".repeat(1001);
    assert_eq!(i.validate(now), Err(InputError::Description));
    i = input();
    i.assignees.push(i.assignees[0].clone());
    assert_eq!(i.validate(now), Err(InputError::Assignees));
    i = input();
    i.assignees = vec![];
    i.deadline = String::new();
    i.description = String::new();
    assert_eq!(i.validate(now).map(|c| c.due), Ok(None));
    let t = created(now);
    assert_eq!(
        decide(Some(&t), &change(1, TaskChange::Edit(input())), None, now),
        Ok(None)
    );
    assert_eq!(
        decide(Some(&t), &change(1, TaskChange::Reopen), None, now),
        Ok(None)
    );
    let done = with(&t, t.content().clone(), TaskState::Done);
    assert_eq!(
        decide(Some(&done), &change(1, TaskChange::Complete), None, now),
        Ok(None)
    );
    assert_eq!(
        decide(
            Some(&done),
            &change(1, TaskChange::Cancel("今回は不要".into())),
            None,
            now
        ),
        Err(TaskError::Stale)
    );
}
#[test]
fn task_modal_user_select_retains_empty_fields_and_rejects_wrong_or_duplicate_fields() {
    let session = SessionId::parse("AAAAAAAAAAAAAAAAAAAAAA").unwrap();
    let f = TaskForm {
        id: session.clone(),
        root: session,
        scope: FormScope {
            guild: GuildId::parse("100000000000000002").unwrap(),
            actor: actor(),
            channel: ChannelId::parse("100000000000000004").unwrap(),
        },
        expires: Timestamp::from_signed_unix_millis(100),
        task: task_id(),
        stage: FormStage::Edit(Revision::FIRST),
        input: input(),
        reason: String::new(),
    };
    let m = ui::modal(&f);
    assert_eq!(m["components"].as_array().unwrap().len(), 4);
    let user = &m["components"][3]["component"];
    assert_eq!(user["type"], 5);
    assert_eq!(user["required"], false);
    assert_eq!(user["min_values"], 0);
    assert_eq!(user["default_values"][0]["id"], f.input.assignees[0]);
    let data = json!({"components":[{"type":18,"component":{"type":4,"custom_id":"title","value":"仕事"}},{"type":18,"component":{"type":4,"custom_id":"description","value":""}},{"type":18,"component":{"type":4,"custom_id":"deadline","value":"bad"}},{"type":18,"component":{"type":5,"custom_id":"assignees","values":[]}}]});
    let Ok(FormFields::Task(i)) = ui::parse(&data) else {
        panic!("not a task form")
    };
    assert!(i.assignees.is_empty());
    assert!(i.description.is_empty());
    assert_eq!(i.deadline, "bad");
    let mut missing = data.clone();
    missing["components"].as_array_mut().unwrap().pop();
    assert_eq!(ui::parse(&missing), Err(MalformedFields));
    let mut wrong = data.clone();
    wrong["components"][3]["component"]["type"] = json!(3);
    assert_eq!(ui::parse(&wrong), Err(MalformedFields));
    let mut dup = data.clone();
    dup["components"]
        .as_array_mut()
        .unwrap()
        .push(data["components"][0].clone());
    assert_eq!(ui::parse(&dup), Err(MalformedFields));
}
#[test]
fn max_length_screens_fit_discord_limits_and_never_ping() {
    let first = created(at("2026-11-21T00:00:00Z"));
    let assignees: Vec<String> = (1..=25)
        .map(|i| format!("1000000000000000{i:02}"))
        .collect();
    let long = content(
        &"🧹".repeat(50),
        &"あ".repeat(1000),
        first.content().due,
        &assignees,
    );
    let t = with(&first, long.clone(), TaskState::Open);
    let cancelled = Task::restore(
        t.id().clone(),
        t.revision().next().unwrap(),
        long,
        TaskState::Cancelled,
        t.creator(),
        t.created_at(),
        t.updated_at(),
    );
    let records: Vec<_> = (1..=11)
        .map(|i| {
            let e = TaskEvent::restore(
                actor(),
                TaskEventKind::Cancel,
                Timestamp::from_signed_unix_millis(100),
                Some(t.clone()),
                cancelled.clone(),
            )
            .unwrap();
            TaskRecord::restore(
                RecordSeq::new(i).unwrap(),
                OperationKey::Original(OriginalKey::Interaction(
                    InteractionId::parse("1").unwrap(),
                )),
                Some(CancelReason::parse(&"あ".repeat(1000)).unwrap()),
                e,
            )
            .unwrap()
        })
        .collect();
    let tasks = (0..11)
        .map(|i| {
            Task::restore(
                TaskId::parse(&format!("T-{i}")).unwrap(),
                t.revision(),
                t.content().clone(),
                t.state(),
                t.creator(),
                t.created_at(),
                t.updated_at(),
            )
        })
        .collect::<Vec<_>>();
    for v in [
        ui::screen(&TaskScreen::List {
            total: 0,
            tasks,
            page: Page::FIRST,
        }),
        ui::screen(&TaskScreen::History {
            total: 0,
            records: records.clone(),
            page: Page::FIRST,
        }),
        detail(&t, records, true),
        ui::public_post(&t),
    ] {
        validate_message(&v).unwrap();
        assert_eq!(v["allowed_mentions"], json!({"parse":[]}));
    }
}
#[test]
fn 保存したタスクの列と担当者は同じ値に戻り_規則違反は読まない() {
    let task = created(at("2026-11-21T15:01:00Z"));
    let row = TaskRow::encode(&task).unwrap();
    let assignees = AssigneeRow::encode(&task).unwrap();
    assert_eq!(row.decode(&assignees), Ok(task));
    for (broken, users) in [
        (
            TaskRow {
                state: "foo".into(),
                ..row.clone()
            },
            assignees.clone(),
        ),
        (
            TaskRow {
                revision: 0,
                ..row.clone()
            },
            assignees.clone(),
        ),
        (
            row.clone(),
            vec![AssigneeRow {
                position: 0,
                user: "0123".into(),
            }],
        ),
        (
            TaskRow {
                creator: "abc".into(),
                ..row
            },
            assignees,
        ),
    ] {
        assert_eq!(
            broken.decode(&users),
            Err(roomshare_application::task::StoreError::Invalid),
            "{broken:?}"
        );
    }
}
#[test]
fn undo_of_an_undo_create_record_is_stale() {
    let now = at("2026-11-21T15:01:00Z");
    let first = created(now);
    let create =
        TaskEvent::restore(actor(), TaskEventKind::Create, now, None, first.clone()).unwrap();
    let (kind, cancelled) = decide(
        Some(&first),
        &change(1, TaskChange::Undo),
        Some(&create),
        now,
    )
    .unwrap()
    .unwrap();
    assert_eq!(kind, TaskEventKind::UndoCreate);
    let record = TaskEvent::restore(
        actor(),
        TaskEventKind::UndoCreate,
        now,
        Some(first),
        cancelled.clone(),
    )
    .unwrap();
    assert_eq!(
        decide(
            Some(&cancelled),
            &change(2, TaskChange::Undo),
            Some(&record),
            now
        ),
        Err(TaskError::Stale)
    );
}
