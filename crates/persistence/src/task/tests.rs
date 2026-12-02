use super::*;
use serde_json::json;

const SESSION: &str = "AAAAAAAAAAAAAAAAAAAAAA";
const ACTOR: &str = "100000000000000003";
const TASK: &str = "T-AAAAAAAAAAAAAAAAAAAAAA";

fn session() -> SessionId {
    SessionId::parse(SESSION).unwrap()
}
fn input_json() -> serde_json::Value {
    json!({"title":"風呂掃除","description":"","deadline":"2026/11/25 23:59","assignees":[ACTOR]})
}
fn command_row(
    action: &str,
    key: &OperationKey,
    expected: Option<u64>,
    input: Option<serde_json::Value>,
    reason: Option<&str>,
) -> CommandRow {
    CommandRow {
        key: KeyRow::encode(key),
        task: TASK.into(),
        actor: ACTOR.into(),
        action: action.into(),
        expected_revision: expected,
        input: input.map(|i| {
            serde_json::to_string(&serde_json::from_value::<InputBody>(i).unwrap()).unwrap()
        }),
        reason: reason.map(Into::into),
    }
}
fn form_key() -> OperationKey {
    OperationKey::Original(OriginalKey::Form(session()))
}
fn toggle_row() -> CommandRow {
    command_row(
        "complete",
        &OperationKey::Original(OriginalKey::Interaction(
            InteractionId::parse("200000000000000010").unwrap(),
        )),
        Some(1),
        None,
        None,
    )
}

#[test]
#[expect(non_snake_case, reason = "Issue の受け入れ条件にある試験名に合わせる")]
fn 操作の鍵は出どころ_ID_元に戻すかの3列で書き_同じ鍵に読み戻せる() {
    for (key, source, source_id, undo) in [
        (form_key(), "form", SESSION, 0),
        (
            OperationKey::Original(OriginalKey::Interaction(
                InteractionId::parse("200000000000000010").unwrap(),
            )),
            "interaction",
            "200000000000000010",
            0,
        ),
        (
            OperationKey::Undo(OriginalKey::Form(session())),
            "form",
            SESSION,
            1,
        ),
        (
            OperationKey::Undo(OriginalKey::Interaction(
                InteractionId::parse("200000000000000010").unwrap(),
            )),
            "interaction",
            "200000000000000010",
            1,
        ),
    ] {
        let row = KeyRow::encode(&key);
        assert_eq!(
            row,
            KeyRow {
                source: source.into(),
                source_id: source_id.into(),
                undo
            }
        );
        assert_eq!(row.decode(), Ok(key));
    }
}

#[test]
fn 操作は意味ごとの列で読み戻し_入力だけを_jsonで残す() {
    for row in [
        command_row("create", &form_key(), None, Some(input_json()), None),
        command_row("edit", &form_key(), Some(3), Some(input_json()), None),
        command_row(
            "cancel",
            &form_key(),
            Some(2),
            Some(input_json()),
            Some("今回は不要"),
        ),
        command_row("cancel", &form_key(), Some(2), None, Some("")),
        toggle_row(),
        CommandRow {
            action: "reopen".into(),
            ..toggle_row()
        },
        command_row(
            "undo",
            &OperationKey::Undo(OriginalKey::Form(session())),
            Some(4),
            None,
            None,
        ),
    ] {
        let request = row.decode().unwrap();
        assert_eq!(CommandRow::encode(&request), Ok(row));
    }
}

#[test]
fn 操作の種類と鍵や入力の形が食い違う行は読まない() {
    let create = command_row("create", &form_key(), None, Some(input_json()), None);
    for row in [
        CommandRow {
            key: toggle_row().key,
            ..create.clone()
        },
        CommandRow {
            expected_revision: Some(1),
            ..create.clone()
        },
        CommandRow {
            expected_revision: Some(0),
            ..toggle_row()
        },
        CommandRow {
            input: None,
            ..create.clone()
        },
        CommandRow {
            reason: Some("".into()),
            ..create.clone()
        },
        CommandRow {
            action: "delete".into(),
            ..create.clone()
        },
        CommandRow {
            task: "".into(),
            ..create.clone()
        },
        CommandRow {
            actor: "0123".into(),
            ..create
        },
        CommandRow {
            input: Some(input_json().to_string()),
            ..toggle_row()
        },
        CommandRow {
            key: form_key_row(),
            ..toggle_row()
        },
        CommandRow {
            key: KeyRow {
                source: "form".into(),
                source_id: SESSION.into(),
                undo: 2,
            },
            ..toggle_row()
        },
        CommandRow {
            input: Some("broken".into()),
            ..toggle_row()
        },
    ] {
        assert_eq!(row.decode(), Err(StoreError::Invalid), "{row:?}");
    }
}
fn form_key_row() -> KeyRow {
    KeyRow::encode(&form_key())
}

#[test]
fn 拒否の理由と確認画面は別の列に入り_どちらかしか持たない状態は読まない() {
    let cancel = command_row(
        "cancel",
        &form_key(),
        Some(2),
        Some(input_json()),
        Some("今回は不要"),
    );
    for (command, status, rejection, confirmation, want) in [
        (
            cancel.clone(),
            "awaiting",
            None,
            Some(SESSION),
            Ok(OperationState::Awaiting {
                confirmation: session(),
            }),
        ),
        (
            toggle_row(),
            "pending",
            None,
            None,
            Ok(OperationState::Pending),
        ),
        (
            toggle_row(),
            "applied",
            None,
            None,
            Ok(OperationState::Applied),
        ),
        (
            toggle_row(),
            "noop",
            None,
            None,
            Ok(OperationState::Unchanged),
        ),
        (
            toggle_row(),
            "rejected",
            Some("stale"),
            None,
            Ok(OperationState::Rejected(Rejection::Stale)),
        ),
        (
            cancel.clone(),
            "awaiting",
            None,
            None,
            Err(StoreError::Invalid),
        ),
        (
            cancel.clone(),
            "pending",
            None,
            Some(SESSION),
            Err(StoreError::Invalid),
        ),
        (
            cancel.clone(),
            "awaiting",
            Some("stale"),
            Some(SESSION),
            Err(StoreError::Invalid),
        ),
        (
            cancel,
            "awaiting",
            None,
            Some("x"),
            Err(StoreError::Invalid),
        ),
        (
            toggle_row(),
            "awaiting",
            None,
            Some(SESSION),
            Err(StoreError::Invalid),
        ),
        (
            toggle_row(),
            "rejected",
            None,
            None,
            Err(StoreError::Invalid),
        ),
        (
            toggle_row(),
            "pending",
            Some("stale"),
            None,
            Err(StoreError::Invalid),
        ),
        (
            toggle_row(),
            "rejected",
            Some("stale"),
            Some(SESSION),
            Err(StoreError::Invalid),
        ),
        (
            toggle_row(),
            "rejected",
            Some("storage"),
            None,
            Err(StoreError::Invalid),
        ),
        (toggle_row(), "done", None, None, Err(StoreError::Invalid)),
    ] {
        let row = OperationRow {
            command: command.clone(),
            status: status.into(),
            rejection: rejection.map(Into::into),
            confirmation: confirmation.map(Into::into),
        };
        assert_eq!(
            row.decode(),
            want.map(|state| Operation {
                request: command.decode().unwrap(),
                state
            }),
            "{row:?}"
        );
    }
    for r in [
        Rejection::Stale,
        Rejection::Missing,
        Rejection::Owner,
        Rejection::Expired,
        Rejection::Reason,
        Rejection::Input(InputError::Title),
        Rejection::Input(InputError::Description),
        Rejection::Input(InputError::Assignees),
        Rejection::Input(InputError::Deadline),
    ] {
        let (status, reason) = settlement_codes(Settlement::Rejected(r));
        let row = OperationRow {
            command: toggle_row(),
            status: status.into(),
            rejection: reason.map(Into::into),
            confirmation: None,
        };
        assert_eq!(
            row.decode(),
            Ok(Operation {
                request: toggle_row().decode().unwrap(),
                state: OperationState::Rejected(r)
            })
        );
    }
}

#[test]
fn フォームは既存の保存形式と段階を保つ() {
    let form = |stage: &str, revision: u64| json!({"id":SESSION,"root":SESSION,"guild":"100000000000000002","actor":ACTOR,"channel":"100000000000000004","expires":1795000600000u64,"task":"T-AAAAAAAAAAAAAAAAAAAAAA","revision":revision,"stage":stage,"input":input_json(),"reason":""});
    for (stage, revision, want) in [
        ("edit", 0, FormStage::Create),
        ("edit", 2, FormStage::Edit(Revision::new(2).unwrap())),
        ("cancel", 2, FormStage::Cancel(Revision::new(2).unwrap())),
    ] {
        let value = form(stage, revision);
        let decoded = form_from_json(&value.to_string()).unwrap();
        assert_eq!(decoded.stage, want);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&form_json(&decoded).unwrap()).unwrap(),
            value
        );
    }
    assert_eq!(
        form_from_json(&form("cancel", 0).to_string()),
        Err(StoreError::Invalid)
    );
    assert_eq!(
        form_from_json(&form("delete", 1).to_string()),
        Err(StoreError::Invalid)
    );
}

fn task_row(revision: u64, state: &str) -> TaskRow {
    TaskRow {
        id: TASK.into(),
        revision,
        title: "風呂掃除".into(),
        description: "".into(),
        due: None,
        state: state.into(),
        creator: ACTOR.into(),
        created_at: 1_795_000_000_000,
        updated_at: 1_795_000_000_000,
    }
}

#[test]
fn 担当者は並び順のまま子の表に書き_読み戻すと同じ並びになる() {
    for users in [vec![], vec![ACTOR], vec!["222", "111", ACTOR]] {
        let rows: Vec<_> = users
            .iter()
            .enumerate()
            .map(|(position, user)| AssigneeRow {
                position: u64::try_from(position).unwrap(),
                user: (*user).into(),
            })
            .collect();
        let task = task_row(1, "open").decode(&rows).unwrap();
        let written = AssigneeRow::encode(&task).unwrap();
        assert_eq!(written, rows);
        assert_eq!(TaskRow::encode(&task).unwrap().decode(&written), Ok(task));
    }
}

#[test]
fn 担当者の位置の抜けや重複した人を持つ版は読まない() {
    for rows in [
        vec![AssigneeRow {
            position: 1,
            user: ACTOR.into(),
        }],
        vec![
            AssigneeRow {
                position: 0,
                user: ACTOR.into(),
            },
            AssigneeRow {
                position: 1,
                user: ACTOR.into(),
            },
        ],
        vec![AssigneeRow {
            position: 0,
            user: "0123".into(),
        }],
    ] {
        assert_eq!(task_row(1, "open").decode(&rows), Err(StoreError::Invalid));
    }
}

fn event_row(action: &str, reason: Option<&str>, revision: u64) -> EventRow {
    EventRow {
        seq: 7,
        key: form_key_row(),
        task: TASK.into(),
        revision,
        actor: ACTOR.into(),
        action: action.into(),
        reason: reason.map(Into::into),
        at: 1_795_000_000_000,
    }
}

#[test]
fn 履歴は直前の版と変更後の版から復元し_版や理由の食い違いを読まない() {
    let before = task_row(1, "open").decode(&[]).unwrap();
    let after = task_row(2, "cancelled").decode(&[]).unwrap();
    let row = event_row("cancel", Some("今回は不要"), 2);
    let want = TaskRecord::restore(
        RecordSeq::new(7).unwrap(),
        form_key(),
        Some(CancelReason::parse("今回は不要").unwrap()),
        TaskEvent::restore(
            DiscordUserId::parse(ACTOR).unwrap(),
            TaskEventKind::Cancel,
            Timestamp::from_unix_millis(row.at).unwrap(),
            Some(before.clone()),
            after.clone(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(row.decode(Some(before.clone()), after.clone()), Ok(want));
    for (row, before, after) in [
        (
            event_row("cancel", None, 2),
            Some(before.clone()),
            after.clone(),
        ),
        (
            event_row("cancel", Some(" "), 2),
            Some(before.clone()),
            after.clone(),
        ),
        (event_row("create", Some("理由"), 1), None, before.clone()),
        (event_row("rename", None, 1), None, before.clone()),
        (
            event_row("create", None, 2),
            Some(before.clone()),
            after.clone(),
        ),
        (
            event_row("edit", None, 3),
            Some(before.clone()),
            task_row(3, "open").decode(&[]).unwrap(),
        ),
        (
            EventRow {
                seq: 0,
                ..event_row("create", None, 1)
            },
            None,
            before.clone(),
        ),
        (
            EventRow {
                task: "T-BBBBBBBBBBBBBBBBBBBBBA".into(),
                ..event_row("create", None, 1)
            },
            None,
            before.clone(),
        ),
        (event_row("create", None, 2), None, before),
    ] {
        assert_eq!(row.decode(before, after), Err(StoreError::Invalid));
    }
    for k in [
        TaskEventKind::Create,
        TaskEventKind::Edit,
        TaskEventKind::Complete,
        TaskEventKind::Reopen,
        TaskEventKind::Cancel,
        TaskEventKind::Undo,
        TaskEventKind::UndoCreate,
    ] {
        assert_eq!(kind(kind_code(k)), Ok(k));
    }
}

#[test]
fn 公開投稿の未保存は_nullで読み_空文字やゼロは読まない() {
    let absent = PostRow {
        channel: None,
        message: None,
        published_revision: None,
        dirty: 1,
        uncertain: 0,
    };
    assert_eq!(
        absent.decode(),
        Ok(PostState {
            channel: None,
            message: None,
            published: None,
            dirty: true,
            uncertain: false
        })
    );
    let full = PostRow {
        channel: Some("100000000000000005".into()),
        message: Some("300000000000000000".into()),
        published_revision: Some(3),
        dirty: 0,
        uncertain: 1,
    };
    assert_eq!(
        full.decode(),
        Ok(PostState {
            channel: ChannelId::parse("100000000000000005"),
            message: MessageId::parse("300000000000000000"),
            published: Revision::new(3),
            dirty: false,
            uncertain: true
        })
    );
    for row in [
        PostRow {
            message: Some("".into()),
            ..full.clone()
        },
        PostRow {
            published_revision: Some(0),
            ..full
        },
    ] {
        assert_eq!(row.decode(), Err(StoreError::Invalid));
    }
}
