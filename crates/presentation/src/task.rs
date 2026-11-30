//! 通常タスクの画面（Discord のメッセージとフォーム）と、ボタン・フォームから届いた値の読み取り。
//!
//! アプリ層の型（[`TaskScreen`] など）を受けて JSON を作るだけで、時計も保存先も使わない。
use crate::discord::{
    button, danger_button, embed_message, message, message_rows, primary_button, problem,
    select_menu, select_option, success_button, COLOR_CONFIRM, COLOR_DANGER, COLOR_SUCCESS,
    COLOR_TASK,
};
use roomshare_application::ids::{InteractionId, SessionId};
use roomshare_application::task::{
    Detail, FormFields, FormStage, MalformedFields, OperationKey, OriginalKey, Outcome,
    OutcomeKind, Page, RecordSeq, Rejection, StoreError, TaskForm, TaskProblem, TaskRecord,
    TaskScreen, Toggle, PAGE_SIZE,
};
use roomshare_domain::revision::Revision;
use roomshare_domain::task::{InputError, Task, TaskEventKind, TaskId, TaskInput, TaskState};
use roomshare_domain::time::Timestamp;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// `n` 単位（UTF-16）までに縮める。縮めたら「…」を付ける。
pub fn short(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut count: usize = 0;
    for c in s.chars() {
        let next = count.saturating_add(c.len_utf16());
        if next > n {
            out.push('…');
            break;
        }
        out.push(c);
        count = next;
    }
    out
}

fn rejection_text(r: Rejection) -> &'static str {
    match r {
        Rejection::Input(InputError::Deadline) => ja!("task.error.deadline"),
        Rejection::Input(InputError::Title) => ja!("expense.invalid_title"),
        Rejection::Input(InputError::Description) => ja!("task.error.description"),
        Rejection::Input(InputError::Assignees) => ja!("task.error.assignees"),
        Rejection::Reason => ja!("task.error.reason"),
        Rejection::Stale => ja!("task.error.stale"),
        Rejection::Owner => ja!("interaction.unavailable"),
        Rejection::Expired => ja!("task.error.expired"),
        Rejection::Missing => ja!("task.error.missing"),
    }
}

fn problem_text(p: &TaskProblem) -> &'static str {
    match p {
        TaskProblem::IdUnavailable => ja!("interaction.temporary_failure"),
        TaskProblem::Store(StoreError::WriteUnknown) => ja!("storage.write_unknown"),
        TaskProblem::Store(
            StoreError::Unreadable | StoreError::Invalid | StoreError::WriteFailed,
        ) => ja!("storage.read_failed"),
        TaskProblem::Missing => ja!("task.error.missing"),
        TaskProblem::Unavailable => ja!("interaction.unavailable"),
        TaskProblem::Expired => ja!("task.error.expired"),
        TaskProblem::Malformed => ja!("form.invalid_structure"),
        TaskProblem::Stale(_) => ja!("task.error.stale"),
    }
}

/// 失敗の画面。古い版のときは、そのタスクの詳細へ戻れる。ほかは一覧へ戻る。
pub fn problem_screen(p: &TaskProblem) -> Value {
    let back = match p {
        TaskProblem::Stale(task) => format!("v1:t:detail:{}:0", task.as_str()),
        TaskProblem::IdUnavailable
        | TaskProblem::Store(_)
        | TaskProblem::Missing
        | TaskProblem::Unavailable
        | TaskProblem::Expired
        | TaskProblem::Malformed => "v1:t:list:0".into(),
    };
    let label = match p {
        TaskProblem::Stale(_) => ja!("task.view_detail"),
        TaskProblem::IdUnavailable
        | TaskProblem::Store(_)
        | TaskProblem::Missing
        | TaskProblem::Unavailable
        | TaskProblem::Expired
        | TaskProblem::Malformed => ja!("task.back_list"),
    };
    embed_message(
        ja!("message.error_title"),
        problem_text(p),
        COLOR_DANGER,
        vec![vec![button(label, &back)]],
    )
}

pub fn menu() -> Value {
    // 文言を変えても、既存の準備中ボタンの識別子は保つ。
    let mut recurring = button(ja!("task.recurring"), "v1:n:unused599cd3f1f39b342");
    recurring["disabled"] = json!(true);
    message_rows(
        ja!("task.menu"),
        vec![
            vec![
                primary_button(ja!("task.normal"), "v1:t:list:0"),
                recurring,
                button(ja!("task.history"), "v1:t:history:0"),
            ],
            vec![button(ja!("menu.back_to_home"), "v1:n:home")],
        ],
    )
}

/// 自分あての画面以外で、メニューを経ない操作をされたとき。
pub fn open_menu() -> Value {
    problem(ja!("interaction.open_menu"))
}

/// 準備を始めたことを、すぐに返す画面（準備の結果は後で差し替える）。
pub fn progress(custom_id: &str) -> Value {
    message(
        &ja!(
            "task.progress",
            operation = if custom_id.starts_with("v1:t:prepare:edit:") {
                ja!("task.edit_operation")
            } else if custom_id.starts_with("v1:t:prepare:cancel:") {
                ja!("task.skip")
            } else {
                ja!("task.normal")
            }
        ),
        vec![
            button(ja!("preparation.recheck"), custom_id),
            button(ja!("preparation.leave"), "v1:t:menu"),
        ],
    )
}

/// フォームの準備を読むのが遅れたとき。同じボタンで開き直せる。
pub fn open_retry(custom_id: &str) -> Value {
    message(
        ja!("task.open_retry"),
        vec![primary_button(ja!("form.retry_open"), custom_id)],
    )
}

fn state(t: &Task) -> &'static str {
    match t.state() {
        TaskState::Done => ja!("task.done"),
        TaskState::Cancelled => ja!("task.cancelled"),
        TaskState::Open => ja!("task.open"),
    }
}

fn action(kind: TaskEventKind) -> &'static str {
    match kind {
        TaskEventKind::Create => ja!("task.action.create"),
        TaskEventKind::Edit => ja!("task.action.edit"),
        TaskEventKind::Complete => ja!("task.action.complete"),
        TaskEventKind::Cancel => ja!("task.action.cancel"),
        TaskEventKind::Reopen => ja!("task.action.reopen"),
        TaskEventKind::UndoCreate => ja!("task.action.undo_create"),
        TaskEventKind::Undo => ja!("task.action.undo"),
    }
}

fn people(t: &Task, limit: usize) -> String {
    let assignees: Vec<_> = t.content().assignees.iter().collect();
    if assignees.is_empty() {
        return ja!("task.unassigned").into();
    }
    let mut s = assignees
        .iter()
        .take(limit)
        .map(|u| format!("<@{u}>"))
        .collect::<Vec<_>>()
        .join(" ");
    if assignees.len() > limit {
        s.push_str(&ja!(
            "task.more_people",
            count = assignees.len().saturating_sub(limit)
        ));
    }
    s
}

/// Discord の時刻の書き方で使う、UNIX 時刻の秒。
fn seconds(at: Timestamp) -> i64 {
    at.as_signed_unix_millis() / 1000
}

fn due(t: &Task) -> String {
    t.content()
        .due
        .map(|d| format!("<t:{}:f>", seconds(d.at())))
        .unwrap_or_else(|| ja!("task.no_deadline").into())
}

fn title(t: &Task) -> &str {
    t.content().title.as_str()
}

fn optional_lines(t: &Task, limit: usize) -> Vec<String> {
    let mut lines = vec![];
    if t.content().assignees.iter().next().is_some() {
        lines.push(ja!("task.assignee_line", people = people(t, limit)));
    }
    if t.content().due.is_some() {
        lines.push(ja!("task.due_line", deadline = due(t)));
    }
    lines
}

fn page_count(total: u64) -> u64 {
    total
        .div_ceil(u64::try_from(PAGE_SIZE).unwrap_or(10))
        .max(1)
}

fn list_summary(t: &Task) -> String {
    let mut parts = vec![title(t).into()];
    parts.extend(optional_lines(t, 3));
    parts.join("／")
}

/// 前後のページへのボタン。次のページは、保存先が 1 件多く返したときだけ。
fn pages(buttons: &mut Vec<Value>, prefix: &str, page: Page, more: bool) {
    let page = page.get();
    if page > 0 {
        buttons.push(button(
            ja!("change.previous"),
            &format!("{prefix}:{}", page - 1),
        ));
    }
    if more {
        buttons.push(button(
            ja!("change.next"),
            &format!("{prefix}:{}", page + 1),
        ));
    }
}

fn list(tasks: &[Task], page: Page, total: u64) -> Value {
    let heading = if total == 0 {
        ja!("task.list_empty_title").into()
    } else {
        ja!(
            "task.list_title",
            count = page_count(total),
            page = page.get() + 1
        )
    };
    let mut rows = vec![];
    let lines = tasks
        .iter()
        .take(PAGE_SIZE)
        .enumerate()
        .map(|(i, t)| format!("{}. {}", i + 1, list_summary(t)))
        .collect::<Vec<_>>();
    if !tasks.is_empty() {
        rows.push(vec![select_menu(
            "v1:t:list:pick",
            ja!("task.pick"),
            tasks
                .iter()
                .take(PAGE_SIZE)
                .map(|t| {
                    let mut info = vec![];
                    if let Some(due) = t.content().due {
                        info.push(ja!("task.option_due", deadline = due.to_input()));
                    }
                    if t.content().assignees.iter().next().is_some() {
                        info.push(ja!(
                            "task.option_people",
                            count = t.content().assignees.iter().count()
                        ));
                    }
                    let info = if info.is_empty() {
                        ja!("task.open").into()
                    } else {
                        info.join("／")
                    };
                    select_option(
                        title(t),
                        &format!("v1:t:detail:{}:0", t.id().as_str()),
                        &info,
                    )
                })
                .collect(),
        )]);
    }
    rows.push(vec![primary_button(ja!("task.add"), "v1:t:prepare:new")]);
    let mut nav = vec![];
    pages(&mut nav, "v1:t:list", page, tasks.len() > PAGE_SIZE);
    nav.push(button(ja!("task.back_menu"), "v1:t:menu"));
    rows.push(nav);
    embed_message(
        &heading,
        &if lines.is_empty() {
            ja!("task.empty").into()
        } else {
            lines.join("\n")
        },
        COLOR_TASK,
        rows,
    )
}

fn actor(r: &TaskRecord) -> String {
    format!("<@{}>", r.event().actor())
}

fn record_line(r: &TaskRecord) -> String {
    ja!(
        "task.event_line",
        action = display_action(r.event().kind()),
        actor = actor(r),
        at = seconds(r.event().at()),
        title = short(title(r.event().after()), 65)
    )
}

fn display_action(kind: TaskEventKind) -> String {
    match kind {
        TaskEventKind::Cancel | TaskEventKind::UndoCreate => format!("❌ {}", action(kind)),
        TaskEventKind::Complete => format!("✅ {}", action(kind)),
        TaskEventKind::Create
        | TaskEventKind::Edit
        | TaskEventKind::Reopen
        | TaskEventKind::Undo => action(kind).into(),
    }
}

fn history(records: &[TaskRecord], page: Page, total: u64) -> Value {
    let heading = if total == 0 {
        ja!("task.history_empty_title").into()
    } else {
        ja!(
            "task.history_title",
            count = page_count(total),
            page = page.get() + 1
        )
    };
    let mut rows = vec![];
    if !records.is_empty() {
        rows.push(vec![select_menu(
            "v1:t:history:pick",
            ja!("task.pick"),
            records
                .iter()
                .take(PAGE_SIZE)
                .map(|r| {
                    select_option(
                        title(r.event().after()),
                        &format!("v1:t:from:{}", r.seq().get()),
                        action(r.event().kind()),
                    )
                })
                .collect(),
        )]);
    }
    let lines = records
        .iter()
        .take(PAGE_SIZE)
        .map(record_line)
        .collect::<Vec<_>>();
    let mut nav = vec![];
    pages(&mut nav, "v1:t:history", page, records.len() > PAGE_SIZE);
    nav.push(button(ja!("task.back_menu"), "v1:t:menu"));
    rows.push(nav);
    embed_message(
        &heading,
        &if lines.is_empty() {
            ja!("task.no_history").into()
        } else {
            lines.join("\n")
        },
        COLOR_TASK,
        rows,
    )
}

fn change_buttons(t: &Task) -> [Value; 2] {
    let (id, revision) = (t.id().as_str(), t.revision().get());
    [
        success_button(
            ja!("task.complete"),
            &format!("v1:t:a:complete:{id}:{revision}"),
        ),
        button(
            ja!("task.edit"),
            &format!("v1:t:prepare:edit:{id}:{revision}"),
        ),
    ]
}

fn detail(d: &Detail) -> Value {
    let t = &d.task;
    let id = t.id().as_str();
    let (heading, color) = match t.state() {
        TaskState::Open => (title(t).to_string(), COLOR_TASK),
        TaskState::Done => (format!("✅ {}", title(t)), COLOR_SUCCESS),
        TaskState::Cancelled => (format!("❌ {}", title(t)), COLOR_DANGER),
    };
    let mut lines = vec![ja!("task.state_line", state = state(t))];
    lines.extend(optional_lines(t, 25));
    if !t.content().description.as_str().is_empty() {
        lines.push(ja!(
            "task.public_description",
            description = t.content().description.as_str()
        ));
    }
    lines.push(ja!(
        "task.creator_line",
        creator = format!("<@{}>", t.creator())
    ));
    if d.post_pending {
        lines.push(ja!("task.post_pending").into());
    }
    lines.push(ja!(
        "task.history_title",
        count = page_count(d.total),
        page = d.page.get() + 1
    ));
    let mut main = vec![];
    match t.state() {
        TaskState::Open => {
            let [complete, _] = change_buttons(t);
            main.push(complete);
            main.push(primary_button(
                ja!("task.edit"),
                &format!("v1:t:prepare:edit:{id}:{}", t.revision().get()),
            ));
            main.push(danger_button(
                ja!("task.skip"),
                &format!("v1:t:prepare:cancel:{id}:{}", t.revision().get()),
            ));
        }
        TaskState::Done | TaskState::Cancelled => main.push(primary_button(
            ja!("task.reopen"),
            &format!("v1:t:a:reopen:{id}:{}", t.revision().get()),
        )),
    }
    let mut rows = vec![main];
    if d.post_pending {
        rows.push(vec![button(
            ja!("task.recheck_post"),
            &format!("v1:t:sync:{id}"),
        )]);
    }
    let reasons = d
        .records
        .iter()
        .take(PAGE_SIZE)
        .filter(|r| r.reason().is_some())
        .count();
    let mut reason_buttons = vec![];
    for r in d.records.iter().take(PAGE_SIZE) {
        lines.push(record_line(r));
        if let Some(reason) = r.reason() {
            lines.push(ja!(
                "task.reason_summary",
                reason = short(reason.as_str(), 80)
            ));
            let label = if reasons == 1 {
                ja!("task.view_reason").into()
            } else {
                ja!(
                    "task.view_numbered_reason",
                    number = reason_buttons.len() + 1
                )
            };
            reason_buttons.push(button(&label, &format!("v1:t:event:{}", r.seq().get())));
        }
    }
    // 最大10件の理由を2行へ収める。主操作・整理待ち・ナビを足しても5行。
    rows.extend(reason_buttons.chunks(5).map(|r| r.to_vec()));
    let mut nav = vec![];
    pages(
        &mut nav,
        &format!("v1:t:detail:{id}"),
        d.page,
        d.records.len() > PAGE_SIZE,
    );
    nav.push(button(ja!("task.back_list"), "v1:t:list:0"));
    nav.push(button(ja!("task.history"), "v1:t:history:0"));
    rows.push(nav);
    lines.push(ja!("task.id", id = id));
    embed_message(&heading, &lines.join("\n"), color, rows)
}

fn reason(r: &TaskRecord) -> Value {
    embed_message(
        title(r.event().after()),
        &ja!(
            "task.event_reason",
            action = action(r.event().kind()),
            actor = actor(r),
            at = seconds(r.event().at()),
            reason = r.reason().map_or("", |r| r.as_str())
        ),
        COLOR_TASK,
        vec![vec![button(
            ja!("task.back_detail"),
            &format!("v1:t:detail:{}:0", r.event().after().id().as_str()),
        )]],
    )
}

/// タスクのチャンネルに出す投稿。ID は本文に出さず、ボタンにだけ持たせる。
pub fn public_post(t: &Task) -> Value {
    let mut lines = optional_lines(t, 25);
    let description = t
        .content()
        .description
        .as_str()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !description.is_empty() {
        lines.push(ja!(
            "task.public_description",
            description = short(&description, 100)
        ));
    }
    let [complete, edit] = change_buttons(t);
    embed_message(
        title(t),
        &lines.join("\n"),
        COLOR_TASK,
        vec![vec![
            complete,
            edit,
            button(
                ja!("task.public_detail"),
                &format!("v1:t:detail:{}:0", t.id().as_str()),
            ),
        ]],
    )
}

/// タスクのチャンネルにある、この Bot のこのタスクの投稿か。表示に ID を出さずに見分ける。
/// 古い版（正の数）のボタンでもよい。見つけ直した後に、保存されている最新の版で出し直す。
pub fn identifies_public_post(message: &Value, task: &TaskId, bot: &str) -> bool {
    message["author"]["id"] == bot
        && message["author"]["bot"] == true
        && message["components"].as_array().is_some_and(|rows| {
            rows.iter()
                .filter(|row| row["type"] == 1)
                .filter_map(|row| row["components"].as_array())
                .flatten()
                .any(|button| {
                    button["type"] == 2
                        && button["custom_id"].as_str().is_some_and(|id| {
                            ["v1:t:a:complete:", "v1:t:prepare:edit:"]
                                .iter()
                                .any(|prefix| {
                                    id.strip_prefix(prefix)
                                        .and_then(|s| s.rsplit_once(':'))
                                        .is_some_and(|(target, revision)| {
                                            target == task.as_str()
                                                && revision.parse::<u64>().is_ok_and(|r| {
                                                    r > 0 && r.to_string() == revision
                                                })
                                        })
                                })
                        })
                })
        })
}

fn ready(f: &TaskForm, problem: Option<Rejection>) -> Value {
    let mut rows = vec![vec![primary_button(
        ja!("form.open"),
        &format!("v1:t:open:{}", f.id.as_str()),
    )]];
    if let FormStage::Edit(revision) = f.stage {
        rows.push(vec![danger_button(
            ja!("task.cancel_task"),
            &format!("v1:t:prepare:cancel:{}:{}", f.task.as_str(), revision.get()),
        )]);
    }
    rows.push(vec![button(ja!("task.back_list"), "v1:t:list:0")]);
    match problem {
        Some(p) => embed_message(
            ja!("task.input_problem_title"),
            rejection_text(p),
            COLOR_DANGER,
            rows,
        ),
        None => message_rows(
            &format!(
                "**{}**",
                match f.stage {
                    FormStage::Create => ja!("task.normal"),
                    FormStage::Edit(_) | FormStage::Cancel(_) => &f.input.title,
                }
            ),
            rows,
        ),
    }
}

fn text(id: &str, value: &str, max: usize, required: bool, style: u8) -> Value {
    let mut v = json!({"type":4,"custom_id":id,"style":style,"required":required,"max_length":max});
    if !value.is_empty() {
        v["value"] = json!(value);
    }
    v
}

fn label(name: &str, c: Value) -> Value {
    json!({"type":18,"label":name,"component":c})
}

/// 入力フォーム。取消では理由だけを受ける。
pub fn modal(f: &TaskForm) -> Value {
    let cancel = match f.stage {
        FormStage::Cancel(_) => true,
        FormStage::Create | FormStage::Edit(_) => false,
    };
    let components = if cancel {
        vec![label(
            ja!("task.reason"),
            text("reason", &f.reason, 1000, true, 2),
        )]
    } else {
        vec![
            label(
                ja!("expense.field.title"),
                text("title", &f.input.title, 100, true, 1),
            ),
            label(
                ja!("task.description"),
                text("description", &f.input.description, 1000, false, 2),
            ),
            json!({"type":18,"label":ja!("task.deadline"),"description":ja!("task.deadline_hint"),"component":text("deadline",&f.input.deadline,40,false,1)}),
            label(
                ja!("task.assignees"),
                json!({"type":5,"custom_id":"assignees","required":false,"min_values":0,"max_values":25,"default_values":f.input.assignees.iter().map(|id|json!({"id":id,"type":"user"})).collect::<Vec<_>>()}),
            ),
        ]
    };
    json!({"title":if cancel {ja!("task.skip")} else {ja!("task.form_title")},"custom_id":format!("v1:t:submit:{}",f.id.as_str()),"components":components})
}

/// フォームから届いた欄を、欄の ID と種類で読む。`expected` の欄がちょうど 1 つずつあること。
fn fields<'a>(
    data: &'a Value,
    expected: &[(&str, u8)],
) -> Result<BTreeMap<&'a str, &'a Value>, MalformedFields> {
    let mut fields = BTreeMap::new();
    for label in data["components"].as_array().ok_or(MalformedFields)? {
        let c = &label["component"];
        let id = c["custom_id"].as_str().ok_or(MalformedFields)?;
        if label["type"] != 18
            || !expected.iter().any(|(k, t)| id == *k && c["type"] == *t)
            || fields.insert(id, c).is_some()
        {
            return Err(MalformedFields);
        }
    }
    if fields.len() != expected.len() {
        return Err(MalformedFields);
    }
    Ok(fields)
}

fn value(fields: &BTreeMap<&str, &Value>, id: &str) -> Result<String, MalformedFields> {
    fields
        .get(id)
        .and_then(|c| c["value"].as_str())
        .map(String::from)
        .ok_or(MalformedFields)
}

/// フォームの送信の値。理由だけの形か、タスクの 4 つの欄の形か。どちらのフォームかは、アプリ層が確かめる。
pub fn parse(data: &Value) -> Result<FormFields, MalformedFields> {
    if let Ok(fields) = fields(data, &[("reason", 4)]) {
        return value(&fields, "reason").map(FormFields::Reason);
    }
    let fields = fields(
        data,
        &[
            ("title", 4),
            ("description", 4),
            ("deadline", 4),
            ("assignees", 5),
        ],
    )?;
    let assignees = fields
        .get("assignees")
        .and_then(|c| c["values"].as_array())
        .ok_or(MalformedFields)?
        .iter()
        .map(|v| v.as_str().map(String::from).ok_or(MalformedFields))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(FormFields::Task(TaskInput {
        title: value(&fields, "title")?,
        description: value(&fields, "description")?,
        deadline: value(&fields, "deadline")?,
        assignees,
    }))
}

fn cancel_confirmation(f: &TaskForm) -> Value {
    embed_message(
        ja!("task.cancel_title"),
        &ja!(
            "task.cancel_confirmation",
            reason = f.reason,
            title = f.input.title
        ),
        COLOR_DANGER,
        vec![
            vec![danger_button(
                ja!("task.confirm_cancel"),
                &format!("v1:t:cancel:{}", f.id.as_str()),
            )],
            vec![button(ja!("task.back_list"), "v1:t:list:0")],
        ],
    )
}

fn outcome(o: &Outcome) -> Value {
    let t = &o.task;
    let text = match o.result {
        OutcomeKind::Applied(kind) => match kind {
            TaskEventKind::Undo => ja!("task.saved_undo", title = title(t)),
            TaskEventKind::UndoCreate => ja!("task.saved_undo_create", title = title(t)),
            TaskEventKind::Create
            | TaskEventKind::Edit
            | TaskEventKind::Complete
            | TaskEventKind::Cancel
            | TaskEventKind::Reopen => ja!("task.saved", action = action(kind), title = title(t)),
        },
        OutcomeKind::Unchanged => ja!("task.noop").into(),
        OutcomeKind::Rejected(r) => rejection_text(r).into(),
    };
    let mut main = vec![];
    if let Some((key, kind)) = &o.undo {
        let label = match kind {
            TaskEventKind::Complete => ja!("task.undo_complete"),
            TaskEventKind::Create
            | TaskEventKind::Edit
            | TaskEventKind::Reopen
            | TaskEventKind::Cancel
            | TaskEventKind::Undo
            | TaskEventKind::UndoCreate => ja!("task.undo"),
        };
        main.push(button(label, &format!("v1:t:undo:{}", original_key(key))));
    }
    if o.post_pending {
        main.push(primary_button(
            ja!("task.recheck_post"),
            &format!("v1:t:sync:{}", t.id().as_str()),
        ));
    }
    let rows = vec![
        main,
        vec![
            button(
                ja!("task.view_detail"),
                &format!("v1:t:detail:{}:0", t.id().as_str()),
            ),
            button(ja!("task.back_list"), "v1:t:list:0"),
        ],
    ];
    let description = std::iter::once(text)
        .chain(optional_lines(t, 25))
        .collect::<Vec<_>>()
        .join("\n");
    match o.result {
        OutcomeKind::Rejected(_) => {
            embed_message(ja!("task.rejected_title"), &description, COLOR_DANGER, rows)
        }
        OutcomeKind::Applied(_) | OutcomeKind::Unchanged => {
            if o.post_pending {
                embed_message(
                    ja!("task.pending_title"),
                    &format!("{description}\n{}", ja!("task.post_pending")),
                    COLOR_CONFIRM,
                    rows,
                )
            } else {
                message_rows(&description, rows)
            }
        }
    }
}

fn retry(key: &OperationKey) -> Value {
    embed_message(
        ja!("task.operation_pending"),
        ja!("task.operation_retry_hint"),
        COLOR_CONFIRM,
        vec![
            vec![primary_button(
                ja!("task.retry_operation"),
                &format!("v1:t:retry:{}", operation_key(key)),
            )],
            vec![button(ja!("task.history"), "v1:t:history:0")],
        ],
    )
}

pub fn screen(s: &TaskScreen) -> Value {
    match s {
        TaskScreen::List { tasks, page, total } => list(tasks, *page, *total),
        TaskScreen::History {
            records,
            page,
            total,
        } => history(records, *page, *total),
        TaskScreen::Detail(d) => detail(d),
        TaskScreen::Reason(r) => reason(r),
        TaskScreen::Ready { form, problem } => ready(form, *problem),
        TaskScreen::CancelConfirmation(f) => cancel_confirmation(f),
        TaskScreen::Outcome(o) => outcome(o),
        TaskScreen::Retry(key) => retry(key),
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
    PrepareNew,
    PrepareChange {
        task: TaskId,
        seen: Revision,
        cancel: bool,
    },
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
            ["prepare", "new"] => Self::PrepareNew,
            ["prepare", stage @ ("edit" | "cancel"), id, rev] => Self::PrepareChange {
                task: task_id(id)?,
                seen: revision(rev)?,
                cancel: *stage == "cancel",
            },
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
}

#[cfg(test)]
mod tests;
