#![allow(
    clippy::unwrap_used,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
use roomshare_application::ids::{ChannelId, GuildId, InteractionId, SessionId};
use roomshare_application::task::*;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::Revision;
use roomshare_domain::task::*;
use roomshare_domain::time::Timestamp;
use roomshare_presentation::task::route::TaskPreparation;
use roomshare_presentation::{discord::validation::validate_message, discord::*, task as ui};
use serde_json::{json, Value};

fn task(n: u8, state: TaskState) -> Task {
    Task::restore(
        TaskId::parse(&format!("T-{}", SessionId::from_bytes([n; 16]).as_str())).unwrap(),
        Revision::new(1).unwrap(),
        TaskContent {
            title: Title::parse("掃除").unwrap(),
            description: Description::parse("").unwrap(),
            assignees: Assignees::parse(std::iter::empty()).unwrap(),
            due: None,
        },
        state,
        user(),
        at(),
        at(),
    )
}
fn user() -> DiscordUserId {
    DiscordUserId::parse("123456789012345678").unwrap()
}
fn at() -> Timestamp {
    Timestamp::from_unix_millis(1795474800000).unwrap()
}
fn record(n: u8) -> TaskRecord {
    let before = task(n, TaskState::Open);
    let after = Task::restore(
        before.id().clone(),
        Revision::new(2).unwrap(),
        before.content().clone(),
        TaskState::Cancelled,
        user(),
        at(),
        at(),
    );
    TaskRecord::restore(
        RecordSeq::new(u64::from(n)).unwrap(),
        OperationKey::Original(OriginalKey::Interaction(
            InteractionId::parse(&n.to_string()).unwrap(),
        )),
        Some(CancelReason::parse("旅行中").unwrap()),
        TaskEvent::restore(user(), TaskEventKind::Cancel, at(), Some(before), after).unwrap(),
    )
    .unwrap()
}
fn form(stage: FormStage) -> TaskForm {
    TaskForm {
        root: SessionId::from_bytes([1; 16]),
        id: SessionId::from_bytes([1; 16]),
        task: task(1, TaskState::Open).id().clone(),
        scope: FormScope {
            guild: GuildId::parse("1").unwrap(),
            actor: user(),
            channel: ChannelId::parse("2").unwrap(),
        },
        stage,
        input: TaskInput {
            title: "掃除".into(),
            ..TaskInput::default()
        },
        reason: "旅行中".into(),
        expires: at(),
    }
}
fn body(v: &Value) -> String {
    std::iter::once(v["content"].as_str().unwrap_or(""))
        .chain(v["embeds"].as_array().unwrap().iter().flat_map(|e| {
            [
                e["title"].as_str().unwrap_or(""),
                e["description"].as_str().unwrap_or(""),
            ]
        }))
        .collect::<Vec<_>>()
        .join("\n")
}
fn components(v: &Value) -> Vec<&Value> {
    v["components"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r["components"].as_array().unwrap())
        .collect()
}
fn check(v: &Value) {
    validate_message(v).unwrap();
    assert_eq!(v["allowed_mentions"], json!({"parse":[]}));
    // 定型表示には状態アイコン以外の絵文字を置かない。
    for c in body(v).chars() {
        assert!(
            !('\u{1f300}'..='\u{1faff}').contains(&c) || c == '⏳',
            "{c}"
        );
    }
    for b in components(v).into_iter().filter(|b| b["type"] == 2) {
        assert!(!b["label"].as_str().unwrap().contains('✅'));
    }
}

#[test]
fn 一覧と履歴は0件10件11件で総ページ数と選択肢を示す() {
    for (count, suffix, options) in [
        (0, "", 0),
        (10, "（1/1ページ）", 10),
        (11, "（1/2ページ）", 10),
    ] {
        let tasks = (1..=count).map(|n| task(n, TaskState::Open)).collect();
        let records = (1..=count).map(record).collect();
        for (screen, heading, id, route) in [
            (
                TaskScreen::List {
                    tasks,
                    page: Page::FIRST,
                    total: u64::from(count),
                },
                "未完了の通常タスク",
                "v1:t:list:pick",
                "v1:t:detail:",
            ),
            (
                TaskScreen::History {
                    records,
                    page: Page::FIRST,
                    total: u64::from(count),
                },
                "タスク履歴",
                "v1:t:history:pick",
                "v1:t:from:",
            ),
        ] {
            let v = ui::screen(&screen);
            check(&v);
            assert_eq!(v["embeds"][0]["title"], format!("{heading}{suffix}"));
            assert_eq!(v["embeds"][0]["color"], COLOR_TASK);
            let choices: Vec<_> = components(&v)
                .into_iter()
                .filter(|c| c["type"] == 3)
                .collect();
            assert_eq!(
                choices
                    .iter()
                    .flat_map(|s| s["options"].as_array().unwrap())
                    .count(),
                options
            );
            for select in choices {
                assert_eq!(select["custom_id"], id);
                assert_eq!(select["placeholder"], "詳しく見るタスクを選ぶ");
                for o in select["options"].as_array().unwrap() {
                    assert!(o["value"].as_str().unwrap().starts_with(route));
                    assert!(!o.to_string().contains("<@"));
                    assert!(!o.to_string().contains("<t:"));
                }
            }
            assert!(!body(&v).contains("指定なし"));
            assert!(!body(&v).contains("期限：なし"));
        }
    }
}
#[test]
fn 選択肢は期限をjstの文字で示し長い件名もutf16上限を守る() {
    let base = task(1, TaskState::Open);
    let mut content = base.content().clone();
    content.title = Title::parse(&"𠮷".repeat(50)).unwrap();
    content.due = Due::parse("2027/1/5 9:00", at()).unwrap();
    content.assignees = Assignees::parse(["1", "2"]).unwrap();
    let t = Task::restore(
        base.id().clone(),
        base.revision(),
        content,
        base.state(),
        user(),
        at(),
        at(),
    );
    let v = ui::screen(&TaskScreen::List {
        tasks: vec![t],
        page: Page::FIRST,
        total: 1,
    });
    check(&v);
    let o = &v["components"][0]["components"][0]["options"][0];
    assert!(o["label"].as_str().unwrap().encode_utf16().count() <= 100);
    assert_eq!(o["description"], "期限 2027/01/05 09:00 JST／担当 2人");
}
#[test]
fn 詳細は状態色と末尾idを示し整理待ちだけ再確認を出す() {
    for (state, heading, color) in [
        (TaskState::Open, "掃除", COLOR_TASK),
        (TaskState::Done, "✅ 掃除", COLOR_SUCCESS),
        (TaskState::Cancelled, "❌ 掃除", COLOR_DANGER),
    ] {
        for pending in [false, true] {
            let t = task(1, state);
            let v = ui::screen(&TaskScreen::Detail(Detail {
                task: t.clone(),
                records: vec![record(1)],
                page: Page::FIRST,
                total: 11,
                post_pending: pending,
            }));
            check(&v);
            assert_eq!(v["embeds"][0]["title"], heading);
            assert_eq!(v["embeds"][0]["color"], color);
            assert!(body(&v).ends_with(&format!("-# ID: {}", t.id().as_str())));
            assert!(body(&v).contains("タスク履歴（1/2ページ）"));
            assert!(!body(&v).contains("通知：なし"));
            assert!(!body(&v).contains("担当："));
            assert_eq!(
                components(&v)
                    .iter()
                    .filter(|b| b["label"] == "投稿を再確認")
                    .count(),
                usize::from(pending)
            );
            assert_eq!(
                components(&v)
                    .iter()
                    .filter(|b| b["label"] == "取消の理由を見る")
                    .count(),
                1
            );
            if state == TaskState::Open {
                assert_eq!(
                    components(&v)
                        .iter()
                        .take(3)
                        .map(|b| b["style"].as_u64().unwrap())
                        .collect::<Vec<_>>(),
                    vec![3, 1, 4]
                );
            }
        }
    }
}
#[test]
fn 理由10件と整理待ちとページ送りがあっても詳細は5行以内() {
    let v = ui::screen(&TaskScreen::Detail(Detail {
        task: task(1, TaskState::Open),
        records: (1..=11).map(record).collect(),
        page: Page::FIRST,
        total: 11,
        post_pending: true,
    }));
    check(&v);
    assert_eq!(v["components"].as_array().unwrap().len(), 5);
    let labels: Vec<_> = components(&v)
        .iter()
        .filter_map(|b| b["label"].as_str())
        .collect();
    assert!(labels.contains(&"取消の理由（10）"));
    assert!(!labels.iter().any(|s| s.starts_with("操作")));
}
#[test]
fn 公開投稿は未設定行を省略し既存ボタン契約で識別できる() {
    let t = task(1, TaskState::Open);
    let mut v = ui::public_post(&t);
    check(&v);
    assert_eq!(v["embeds"], json!([{"title":"掃除","color":COLOR_TASK}]));
    assert_eq!(
        components(&v)
            .iter()
            .map(|b| b["style"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![3, 2, 2]
    );
    v["author"] = json!({"id":"123","bot":true});
    assert!(ui::identifies_public_post(&v, t.id(), "123"));
    assert!(!ui::identifies_public_post(&v, t.id(), "456"));
}
#[test]
fn エラーの戻り先名は行き先と一致する() {
    for (problem, label, id) in [
        (
            TaskProblem::Missing,
            "未完了一覧に戻る",
            "v1:t:list:0".into(),
        ),
        (
            TaskProblem::Stale(task(1, TaskState::Open).id().clone()),
            "詳細を見る",
            format!("v1:t:detail:{}:0", task(1, TaskState::Open).id().as_str()),
        ),
    ] {
        let v = ui::problem_screen(&problem);
        check(&v);
        assert_eq!(v["embeds"][0]["color"], COLOR_DANGER);
        assert_eq!(
            v["components"][0]["components"][0],
            json!({"type":2,"style":2,"label":label,"custom_id":id})
        );
    }
}
#[test]
fn 準備確認結果と復旧の全画面は状態に応じた形式で上限を守る() {
    let t = task(1, TaskState::Open);
    let key = OperationKey::Original(OriginalKey::Form(SessionId::from_bytes([1; 16])));
    for v in [
        ui::menu(),
        ui::open_menu(),
        ui::progress(&TaskPreparation::New),
        ui::progress(&TaskPreparation::Edit(t.id().clone(), t.revision())),
        ui::progress(&TaskPreparation::Cancel(t.id().clone(), t.revision())),
        ui::open_retry(&SessionId::from_bytes([1; 16])),
        ui::screen(&TaskScreen::Reason(record(1))),
        ui::screen(&TaskScreen::Retry(key)),
        ui::screen(&TaskScreen::CancelConfirmation(form(FormStage::Cancel(
            Revision::new(1).unwrap(),
        )))),
    ] {
        check(&v);
    }
    assert_eq!(
        ui::progress(&TaskPreparation::New)["content"],
        "⏳ 準備中...\n**通常タスク**"
    );
    for stage in [
        FormStage::Create,
        FormStage::Edit(Revision::new(1).unwrap()),
        FormStage::Cancel(Revision::new(1).unwrap()),
    ] {
        for problem in [None, Some(Rejection::Reason)] {
            let v = ui::screen(&TaskScreen::Ready {
                form: form(stage),
                problem,
            });
            check(&v);
            assert_eq!(
                v["embeds"].as_array().unwrap().len(),
                usize::from(problem.is_some())
            );
        }
    }
    for (result, pending, color) in [
        (
            OutcomeKind::Applied(TaskEventKind::Create),
            false,
            Value::Null,
        ),
        (OutcomeKind::Unchanged, false, Value::Null),
        (
            OutcomeKind::Applied(TaskEventKind::Complete),
            true,
            json!(COLOR_CONFIRM),
        ),
        (
            OutcomeKind::Rejected(Rejection::Stale),
            false,
            json!(COLOR_DANGER),
        ),
    ] {
        let v = ui::screen(&TaskScreen::Outcome(Outcome {
            task: t.clone(),
            result,
            post_pending: pending,
            undo: Some((
                OriginalKey::Form(SessionId::from_bytes([1; 16])),
                TaskEventKind::Complete,
            )),
        }));
        check(&v);
        assert_eq!(v["embeds"][0]["color"], color);
        assert_eq!(v["components"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn 通り道の画面は枠なしで主操作と戻る行を分ける() {
    let f = form(FormStage::Create);
    assert_eq!(
        ui::screen(&TaskScreen::Ready {
            form: f.clone(),
            problem: None
        }),
        json!({
            "content":"**通常タスク**", "embeds":[], "allowed_mentions":{"parse":[]},
            "components":[{"type":1,"components":[{"type":2,"style":1,"label":"入力フォームを開く","custom_id":format!("v1:t:open:{}",f.id.as_str())}]},{"type":1,"components":[{"type":2,"style":2,"label":"未完了一覧に戻る","custom_id":"v1:t:list:0"}]}]
        })
    );
    assert_eq!(
        ui::open_retry(&SessionId::from_bytes([1; 16])),
        json!({
            "content":"⏳ 読み込みに時間がかかっています", "embeds":[], "allowed_mentions":{"parse":[]},
            "components":[{"type":1,"components":[{"type":2,"style":1,"label":"もう一度開く","custom_id":format!("v1:t:open:{}", SessionId::from_bytes([1; 16]))}]}]
        })
    );
    let invalid = ui::screen(&TaskScreen::Ready {
        form: f,
        problem: Some(Rejection::Reason),
    });
    assert_eq!(invalid["embeds"][0]["color"], COLOR_DANGER);
    assert_eq!(invalid["embeds"][0]["title"], "⚠️ 入力を確認してください");
    let retry = ui::screen(&TaskScreen::Retry(OperationKey::Original(
        OriginalKey::Form(SessionId::from_bytes([1; 16])),
    )));
    assert_eq!(retry["embeds"][0]["color"], COLOR_CONFIRM);
    let reason = ui::screen(&TaskScreen::Reason(record(1)));
    assert_eq!(reason["embeds"][0]["color"], COLOR_TASK);
    assert_eq!(components(&reason)[0]["label"], "詳細に戻る");
    assert_eq!(ui::open_menu()["embeds"][0]["color"], COLOR_DANGER);
}
