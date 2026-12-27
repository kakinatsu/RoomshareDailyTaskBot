use super::*;
use roomshare_application::task::{OriginalKey, RecordSeq};
use roomshare_domain::revision::Revision;

const SESSION: &str = "AAAAAAAAAAAAAAAAAAAAAA";
const TASK: &str = "T-AAAAAAAAAAAAAAAAAAAAAA";

fn task() -> TaskId {
    TaskId::parse(TASK).unwrap()
}
fn rev(n: u64) -> Revision {
    Revision::new(n).unwrap()
}

#[test]
fn 保存結果の再確認は操作キーの4種類を同じボタンで読み戻せる() {
    use roomshare_application::ids::InteractionId;

    let form = OriginalKey::Form(SessionId::parse(SESSION).unwrap());
    let interaction = OriginalKey::Interaction(InteractionId::parse("200000000000000010").unwrap());
    for (key, custom_id) in [
        (
            OperationKey::Original(form.clone()),
            "v1:t:retry:f:AAAAAAAAAAAAAAAAAAAAAA",
        ),
        (
            OperationKey::Original(interaction.clone()),
            "v1:t:retry:i:200000000000000010",
        ),
        (
            OperationKey::Undo(form),
            "v1:t:retry:u:f:AAAAAAAAAAAAAAAAAAAAAA",
        ),
        (
            OperationKey::Undo(interaction),
            "v1:t:retry:u:i:200000000000000010",
        ),
    ] {
        assert_eq!(
            screen(&TaskScreen::Retry(key.clone())),
            json!({
                "embeds": [{"title":"⏳ 保存結果を確認しています", "description":"新しく登録せず同じ操作を再確認してください。", "color":COLOR_CONFIRM}],
                "content": "",
                "components": [{"type": 1, "components": [
                    {"type": 2, "style": 1, "label": "保存結果を再確認", "custom_id": custom_id}]}, {"type":1,"components":[
                    {"type": 2, "style": 2, "label": "履歴", "custom_id": "v1:t:history:0"}
                ]}],
                "allowed_mentions": {"parse": []}
            })
        );
        assert_eq!(
            TaskRoute::parse(custom_id.strip_prefix("v1:t:").unwrap(), false),
            Some(TaskRoute::Retry(key))
        );
    }
}

#[test]
fn 操作キーの不正な書式は再確認ボタンでも受け付けない() {
    for key in [
        "", "x:1", "i:0", "i:012", "f:short", "u:u:i:1", "u:", "i:1:2",
    ] {
        assert_eq!(
            TaskRoute::parse(&format!("retry:{key}"), false),
            None,
            "{key:?}"
        );
    }
}

#[test]
fn routes_read_every_button_the_screens_make() {
    let session = SessionId::parse(SESSION).unwrap();
    for (route, want) in [
        ("list:0", TaskRoute::List(Page::FIRST)),
        (
            "history:100000",
            TaskRoute::History(Page::new(100_000).unwrap()),
        ),
        (
            &format!("detail:{TASK}:2"),
            TaskRoute::Detail(task(), Page::new(2).unwrap()),
        ),
        ("from:7", TaskRoute::FromRecord(RecordSeq::new(7).unwrap())),
        ("event:7", TaskRoute::Reason(RecordSeq::new(7).unwrap())),
        ("prepare:new", TaskRoute::Prepare(TaskPreparation::New)),
        (
            &format!("prepare:edit:{TASK}:3"),
            TaskRoute::Prepare(TaskPreparation::Edit(task(), rev(3))),
        ),
        (
            &format!("prepare:cancel:{TASK}:3"),
            TaskRoute::Prepare(TaskPreparation::Cancel(task(), rev(3))),
        ),
        (
            &format!("cancel:{SESSION}"),
            TaskRoute::ConfirmCancel(session.clone()),
        ),
        (
            &format!("a:complete:{TASK}:1"),
            TaskRoute::Toggle {
                to: Toggle::Complete,
                task: task(),
                expected: rev(1),
            },
        ),
        (
            &format!("a:reopen:{TASK}:2"),
            TaskRoute::Toggle {
                to: Toggle::Reopen,
                task: task(),
                expected: rev(2),
            },
        ),
        (
            &format!("undo:f:{SESSION}"),
            TaskRoute::Undo(OriginalKey::Form(session.clone())),
        ),
        (
            &format!("retry:u:f:{SESSION}"),
            TaskRoute::Retry(OperationKey::Undo(OriginalKey::Form(session.clone()))),
        ),
        (&format!("sync:{TASK}"), TaskRoute::Resync(task())),
    ] {
        assert_eq!(want.custom_id(), format!("v1:t:{route}"));
        assert_eq!(TaskRoute::parse(route, false), Some(want), "{route}");
        assert_eq!(TaskRoute::parse(route, true), None, "{route}");
    }
    let submit = TaskRoute::Submit(session.clone());
    assert_eq!(submit.custom_id(), format!("v1:t:submit:{SESSION}"));
    assert_eq!(
        TaskRoute::parse(&format!("submit:{SESSION}"), true),
        Some(submit)
    );
    for (route, want) in [
        ("menu", TaskEntry::Menu),
        (&format!("open:{SESSION}"), TaskEntry::Open(session)),
    ] {
        assert_eq!(want.custom_id(), format!("v1:t:{route}"));
        assert_eq!(TaskEntry::parse(route), Some(want), "{route}");
    }
    for route in ["", "menu:", "open", "open:", "open:short", "list:0"] {
        assert_eq!(TaskEntry::parse(route), None, "{route}");
    }
}

#[test]
fn 公開の投稿から押せるのは完了と変更と詳細だけ() {
    for (route, public) in [
        (format!("a:complete:{TASK}:1"), true),
        (format!("prepare:edit:{TASK}:1"), true),
        (format!("detail:{TASK}:0"), true),
        (format!("a:reopen:{TASK}:1"), false),
        (format!("prepare:cancel:{TASK}:1"), false),
        ("prepare:new".into(), false),
        ("list:0".into(), false),
        ("history:0".into(), false),
        ("from:1".into(), false),
        ("event:1".into(), false),
        (format!("cancel:{SESSION}"), false),
        (format!("undo:f:{SESSION}"), false),
        (format!("retry:f:{SESSION}"), false),
        (format!("sync:{TASK}"), false),
    ] {
        assert_eq!(
            TaskRoute::parse(&route, false).unwrap().is_public(),
            public,
            "{route}"
        );
    }
}

#[test]
fn routes_reject_forged_or_malformed_ids() {
    for route in [
        &*format!("submit:{SESSION}"),
        "list:100001",
        "list:x",
        "detail:T-x:0",
        &format!("detail:{TASK}"),
        "from:0",
        "from:07",
        &format!("prepare:edit:{TASK}:0"),
        &format!("prepare:edit:{TASK}:01"),
        &format!("prepare:delete:{TASK}:1"),
        &format!("a:cancel:{TASK}:1"),
        "cancel:short",
        // 元に戻す操作そのものは、元に戻せない。
        &format!("undo:u:f:{SESSION}"),
        "undo:",
        "retry:x:1",
        "unknown",
    ] {
        assert_eq!(TaskRoute::parse(route, false), None, "{route}");
    }
}

#[test]
fn problems_name_the_reason_and_lead_back() {
    let stale = problem_screen(&TaskProblem::Stale(task()));
    assert_eq!(
        stale["components"][0]["components"][0]["custom_id"],
        format!("v1:t:detail:{TASK}:0")
    );
    for (problem, text) in [
        (
            TaskProblem::Store(StoreError::WriteUnknown),
            ja!("storage.write_unknown"),
        ),
        (
            TaskProblem::Store(StoreError::WriteFailed),
            ja!("storage.read_failed"),
        ),
        (
            TaskProblem::Store(StoreError::Invalid),
            ja!("storage.read_failed"),
        ),
        (TaskProblem::Missing, ja!("task.error.missing")),
        (TaskProblem::Unavailable, ja!("interaction.unavailable")),
        (TaskProblem::Expired, ja!("task.error.expired")),
        (TaskProblem::Malformed, ja!("form.invalid_structure")),
    ] {
        let screen = problem_screen(&problem);
        assert_eq!(screen["embeds"][0]["description"], text, "{problem:?}");
        assert_eq!(
            screen["components"][0]["components"][0]["custom_id"],
            "v1:t:list:0"
        );
    }
}

#[test]
fn form_fields_are_read_by_shape() {
    let reason = serde_json::json!({"components":[{"type":18,"component":{"type":4,"custom_id":"reason","value":"今回は不要"}}]});
    assert_eq!(parse(&reason), Ok(FormFields::Reason("今回は不要".into())));
    let mut extra = reason.clone();
    extra["components"].as_array_mut().unwrap().push(
        serde_json::json!({"type":18,"component":{"type":4,"custom_id":"title","value":"x"}}),
    );
    assert_eq!(parse(&extra), Err(MalformedFields));
    let no_value =
        serde_json::json!({"components":[{"type":18,"component":{"type":4,"custom_id":"reason"}}]});
    assert_eq!(parse(&no_value), Err(MalformedFields));
}

#[test]
fn 準備中の画面は操作の名前と同じ準備への再確認を示す() {
    for (preparation, operation, id) in [
        (
            TaskPreparation::New,
            ja!("task.normal"),
            "v1:t:prepare:new".into(),
        ),
        (
            TaskPreparation::Edit(task(), rev(3)),
            ja!("task.edit_operation"),
            format!("v1:t:prepare:edit:{TASK}:3"),
        ),
        (
            TaskPreparation::Cancel(task(), rev(3)),
            ja!("task.skip"),
            format!("v1:t:prepare:cancel:{TASK}:3"),
        ),
    ] {
        let screen = progress(&preparation);
        assert_eq!(
            screen["content"],
            ja!("task.progress", operation = operation)
        );
        assert_eq!(screen["components"][0]["components"][0]["custom_id"], id);
    }
}

#[test]
fn ページ送りは前後のページを指し上限の先は出さない() {
    for (page, more, ids) in [
        (0, true, vec!["v1:t:list:1"]),
        (2, true, vec!["v1:t:list:1", "v1:t:list:3"]),
        (2, false, vec!["v1:t:list:1"]),
        (100_000, true, vec!["v1:t:list:99999"]),
    ] {
        let mut buttons = vec![];
        pages(
            &mut buttons,
            TaskRoute::List,
            Page::new(page).unwrap(),
            more,
        );
        let actual: Vec<_> = buttons.iter().map(|b| b["custom_id"].clone()).collect();
        assert_eq!(actual, ids, "{page}");
    }
}

#[test]
fn 未完了の投稿と見なすのは同じタスクの完了と変更のボタンだけ() {
    for (id, expected) in [
        (format!("v1:t:a:complete:{TASK}:1"), true),
        (format!("v1:t:prepare:edit:{TASK}:1"), true),
        (format!("v1:t:a:reopen:{TASK}:1"), false),
        (format!("v1:t:prepare:cancel:{TASK}:1"), false),
        (format!("v1:t:detail:{TASK}:0"), false),
        (
            format!("v1:t:a:complete:T-{}:1", "B".repeat(21) + "A"),
            false,
        ),
    ] {
        let route = TaskRoute::parse_button(&id).unwrap();
        assert_eq!(route.changes_open_task(&task()), expected, "{id}");
    }
}
