#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "試験では前提の作成と期待する成功の取り出しに使う"
)]
mod common;
use common::*;
use roomshare_application::error::invalid_data;
use roomshare_application::record::*;
use roomshare_dialogue::record::{Definition, Drafts, FormSession, Stage};
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordFamily;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::revision::EventSeq;
use roomshare_persistence::record::ExpenseInputBody;
use roomshare_presentation::error::Text;
use roomshare_presentation::record as ui;
use serde_json::json;

fn members() -> Vec<Member> {
    (1..=3).map(|n| member(n, &format!("人{n}"))).collect()
}
fn input(amount: &str) -> RecordForm {
    RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: amount.into(),
            reason: "導入前の貸し借り".into(),
        },
        reference: None,
    })
}
fn adj(i: &mut RecordForm) -> &mut AdjustmentDraft {
    match i {
        RecordForm::Adjustment(a) => a,
        RecordForm::Expense(_) | RecordForm::Recurring(_, _) => panic!("not an adjustment"),
    }
}

fn seq(n: u64) -> EventSeq {
    EventSeq::new(n).unwrap()
}
fn event(n: u64, old: Option<&Event>, input: RecordForm, cancel: bool) -> Event {
    let intent = if cancel {
        ChangeIntent::Cancel
    } else {
        ChangeIntent::Correct
    };
    let change = old.map(|e| {
        let r = e.receipt().unwrap();
        Change {
            recurring: None,
            settled: false,
            record: r.record().clone(),
            no: r.no().unwrap(),
            original: r.change().map(|ch| ch.original).unwrap_or(seq(e.seq)),
            previous: seq(e.seq),
            before: r.preview,
            intent,
            reason: ReasonInput {
                preset: cancel.then_some(ReasonPreset::Mistake),
                text: if cancel {
                    "誤登録".into()
                } else {
                    String::new()
                },
            },
        }
    });
    let preview = calculate(&input, &members()).unwrap();
    let kind = match change {
        Some(ch) => ReceiptKind::Changed {
            delta: change_delta(&ch.before, &preview, intent),
            target: Box::new(ch),
        },
        None => ReceiptKind::Registered {
            record: record("stable-adjustment"),
            no: Some(no(1)),
        },
    };
    let r = Receipt {
        recurring: None,
        kind,
        confirmation: cid(&format!("op-{n}")),
        preview,
        at: at(1000),
        delivery: Delivery::Pending,
    };
    Event {
        guild: "guild".into(),
        seq: n,
        record_id: Some(r.record().as_str().into()),
        record_no: Some(1),
        confirmation: r.confirmation.as_str().into(),
        actor: ACTOR.into(),
        kind: if old.is_none() {
            "adjustment_registered"
        } else if cancel {
            "adjustment_cancelled"
        } else {
            "adjustment_corrected"
        }
        .into(),
        recorded_at: 1000,
        occurred_at: 1000,
        body: json(&r),
    }
}
fn amounts(events: &[Event]) -> Vec<String> {
    replay("guild", &members(), events)
        .unwrap()
        .balances()
        .values()
        .map(|v| v.as_rational().to_string())
        .collect()
}
fn deltas(r: &Receipt) -> Vec<String> {
    match &r.kind {
        ReceiptKind::Changed { delta, .. } => delta
            .iter()
            .map(|(_, v)| v.as_rational().to_string())
            .collect(),
        ReceiptKind::Registered { .. } => panic!("not a change"),
    }
}

#[test]
fn 残高調整を100円から150円へ訂正して取り消すと_差分は正確で番号は変わらない() {
    let first = event(1, None, input("100"), false);
    let second = event(2, Some(&first), input("150"), false);
    let third = event(3, Some(&second), input("150"), true);
    assert_eq!(amounts(std::slice::from_ref(&first)), ["100", "-100", "0"]);
    assert_eq!(
        amounts(&[first.clone(), second.clone()]),
        ["150", "-150", "0"]
    );
    assert_eq!(deltas(&second.receipt().unwrap()), ["50", "-50"]);
    assert_eq!(deltas(&third.receipt().unwrap()), ["-150", "150"]);
    assert_eq!(
        amounts(&[first.clone(), second.clone(), third.clone()]),
        ["0", "0", "0"]
    );
    for e in [&first, &second, &third] {
        let r = e.receipt().unwrap();
        assert_eq!(ui::receipt_label(&r), "A-1");
        assert_eq!(r.record().as_str(), "stable-adjustment");
    }
    let detail = roomshare_application::record::query::RecordDetail::find(
        vec![
            first.decoded().unwrap(),
            second.decoded().unwrap(),
            third.decoded().unwrap(),
        ],
        RecordKey::parse("stable-adjustment").as_ref(),
    )
    .unwrap();
    let view = roomshare_presentation::history::expense_detail(&detail, 0).unwrap();
    assert!(view["embeds"][0]["description"]
        .as_str()
        .unwrap()
        .contains("取消済み"));
    assert!(!view.to_string().contains("v1:r:change:"));
    assert_eq!(first.receipt().unwrap().preview.input(), input("100"));
}

#[test]
fn 直前より古い版への訂正と取消は拒む() {
    let first = event(1, None, input("100"), false);
    let second = event(2, Some(&first), input("150"), false);
    for stale in [
        event(3, Some(&first), input("900"), false),
        event(3, Some(&first), input("100"), true),
    ] {
        assert_eq!(
            replay("guild", &members(), &[first.clone(), second.clone(), stale]),
            Err(invalid_data())
        );
    }
}

#[test]
fn 取消済みの残高調整は再び取り消せない() {
    let first = event(1, None, input("100"), false);
    let second = event(2, Some(&first), input("150"), false);
    let cancelled = event(3, Some(&second), input("150"), true);
    let recancelled = event(4, Some(&cancelled), input("150"), true);
    assert_eq!(
        replay(
            "guild",
            &members(),
            &[first, second, cancelled, recancelled]
        ),
        Err(invalid_data())
    );
}

#[test]
fn 残高調整の保存内容で人や参照や差分や理由が壊れていれば_読み戻さない() {
    let first = event(1, None, input("100"), false);
    let second = event(2, Some(&first), input("150"), false);
    for (path, value) in [
        ("/preview/input/adjustment/increase", json!("M-3")),
        (
            "/preview/input/adjustment/reference",
            json!({"id":"A-1", "original":1}),
        ),
        ("/delta/0/delta_n", json!("100")),
        ("/change/before/input/adjustment/reason", json!("改変")),
        ("/preview/input/adjustment/reason", json!("")),
    ] {
        let mut bad = second.clone();
        let mut body: serde_json::Value = serde_json::from_str(&bad.body).unwrap();
        *body.pointer_mut(path).unwrap() = value;
        bad.body = serde_json::to_string(&body).unwrap();
        assert_eq!(
            replay("guild", &members(), &[first.clone(), bad]),
            Err(invalid_data()),
            "{path}"
        );
    }
}

#[test]
fn validates_inputs_and_keeps_large_integer_effects_exact() {
    for amount in ["0", "-1", "1.5", "", "1e2"] {
        assert!(calculate(&input(amount), &members()).is_err());
    }
    for kind in ["same", "unknown", "blank"] {
        let mut i = input("100");
        let a = &mut adj(&mut i).form;
        match kind {
            "same" => a.decrease = a.increase.clone(),
            "unknown" => a.decrease = "M-9".into(),
            _ => a.reason = " ".into(),
        }
        assert!(calculate(&i, &members()).is_err());
    }
    let big = format!("1{}1", "0".repeat(98));
    let first = event(1, None, input(&big), false);
    let second = event(2, Some(&first), input("1"), false);
    assert_eq!(amounts(&[first, second]), ["1", "-1", "0"]);
    let mut reverse = input("123");
    let a = &mut adj(&mut reverse).form;
    std::mem::swap(&mut a.increase, &mut a.decrease);
    assert_eq!(
        amounts(&[event(1, None, reverse, false)]),
        ["-123", "123", "0"]
    );
}

#[test]
fn 残高調整の訂正フォームは金額と調整理由だけを受け取り元の対象を保つ() {
    let first = event(1, None, input("100"), false);
    let second = event(2, Some(&first), input("150"), false);
    let s = FormSession {
        id: roomshare_application::ids::SessionId::parse("abcdefghijklmnopqrstuA").unwrap(),
        guild: roomshare_application::ids::GuildId::parse("1").unwrap(),
        actor: roomshare_domain::member::DiscordUserId::parse("1").unwrap(),
        channel: roomshare_application::ids::ChannelId::parse("1").unwrap(),
        expires: at(1000),
        definition: Definition::V2,
        guard: None,
        members: members(),
        input: input("150"),
        stage: Stage::Basic,
        allowed_splits: vec![SplitMethod::Share(ShareSplit::Equal)],
        change: second.receipt().unwrap().change().cloned(),
    };
    let modal = ui::modal(&s).unwrap();
    assert_eq!(modal["components"].as_array().unwrap().len(), 2);
    let data = json!({"components":[{"type":18,"component":{"type":4,"custom_id":"amount","value":"200"}},
        {"type":18,"component":{"type":4,"custom_id":"adjustment_reason","value":"訂正した調整理由"}}]});
    let mut result = ui::parse(&s, &data).unwrap();
    assert_eq!(adj(&mut result).form.amount, "200");
    assert_eq!(adj(&mut result).form.increase, "M-1");
    let mut forged = data.clone();
    forged["components"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":18,"component":{"type":4,"custom_id":"reference","value":"A-9"}}));
    assert!(ui::parse(&s, &forged).is_err());
    forged["components"][2]["component"]["custom_id"] = json!("increase");
    assert!(ui::parse(&s, &forged).is_err());
}

#[test]
fn reason_only_correction_has_zero_delta_and_public_reply_only_shows_changed_fields() {
    let first = event(1, None, input("100"), false);
    let mut changed = input("100");
    adj(&mut changed).form.reason = "免除の合意".into();
    let second = event(2, Some(&first), changed, false);
    let r = second.receipt().unwrap();
    assert!(deltas(&r).iter().all(|v| v == "0"));
    assert_eq!(amounts(&[first, second]), ["100", "-100", "0"]);
    let post = ui::change_post(&r, actor("1")).unwrap();
    let text = post["embeds"][0]["description"].as_str().unwrap();
    assert!(text.contains("導入前の貸し借り → 免除の合意"));
    assert!(!text.contains("金額："));
    assert!(!text.contains("支払"));
    assert!(!text.contains("増やす人"));
    assert!(text.contains("＋0円"));
    assert_eq!(post["allowed_mentions"], json!({"parse":[]}));
}

#[test]
fn draft_confirmation_rejects_unchanged_amount_including_leading_zeroes_and_allows_reason_only() {
    let first = event(1, None, input("100"), false);
    let second = event(2, Some(&first), input("150"), false);
    let change = second.receipt().unwrap().change().cloned();
    let mut state = Drafts::default();
    let mut same = input("0100");
    let draft = state
        .save(&key("draft"), None, same.clone(), change.clone(), at(1))
        .unwrap();
    assert!(state
        .prepare(draft.guard(), &members(), at(2))
        .unwrap_err()
        .text()
        .contains("変更がありません"));
    adj(&mut same).form.reason = "理由だけを直す".into();
    let changed = state
        .save(&key("edit"), Some(draft.guard()), same, change, at(3))
        .unwrap();
    let confirmation = state.prepare(changed.guard(), &members(), at(4)).unwrap();
    let receipt = state
        .confirm(
            confirmation.id().as_str(),
            confirmation.guard(),
            at(5),
            record("unused"),
            |_| Ok(()),
        )
        .unwrap();
    assert!(deltas(&receipt).iter().all(|d| d == "0"));
}

fn text(key: &str) -> String {
    let all: serde_json::Value =
        serde_json::from_str(include_str!("../../presentation/locales/ja.json")).unwrap();
    all[key].as_str().unwrap().into()
}

#[test]
fn input_errors_keep_their_order_and_messages() {
    let err = |i: &RecordForm| calculate(i, &members()).unwrap_err().text().to_string();
    // 金額は「同じ人」より先に見る。
    let mut i = input("0");
    adj(&mut i).form.decrease = "M-1".into();
    assert_eq!(err(&i), text("expense.invalid_total"));
    // 理由・人の誤りは、金額の誤りより先に見る。
    let mut i = input("0");
    adj(&mut i).form.reason = " ".into();
    assert_eq!(err(&i), text("adjustment.invalid_input"));
    let mut i = input("0");
    adj(&mut i).form.increase = "x".into();
    assert_eq!(err(&i), text("adjustment.invalid_input"));
}

#[test]
fn a_stored_adjustment_with_expense_only_fields_is_unreadable() {
    let mut stored = ExpenseInputBody::from(&input("100"));
    assert_eq!(stored.decode().unwrap(), input("100"));
    stored.title = "立替の件名".into();
    assert_eq!(
        stored.decode().unwrap_err().text(),
        text("storage.invalid_data")
    );
}

#[test]
fn a_correction_cannot_swap_people_or_change_the_origin_but_can_change_the_amount() {
    let first = event(1, None, input("100"), false);
    let r = first.receipt().unwrap();
    let ch = Change {
        recurring: None,
        settled: false,
        record: r.record().clone(),
        no: r.no().unwrap(),
        original: seq(1),
        previous: seq(1),
        before: r.preview.clone(),
        intent: ChangeIntent::Correct,
        reason: ReasonInput::default(),
    };
    let check = |i: &RecordForm| check_fixed_terms(&ch, i);
    assert!(check(&input("150")).is_ok());
    let mut swapped = input("100");
    let a = &mut adj(&mut swapped).form;
    std::mem::swap(&mut a.increase, &mut a.decrease);
    assert_eq!(
        check(&swapped).unwrap_err().text(),
        text("adjustment.fixed_terms")
    );
    let mut only_decrease = input("100");
    adj(&mut only_decrease).form.decrease = "M-3".into();
    assert_eq!(
        check(&only_decrease).unwrap_err().text(),
        text("adjustment.fixed_terms")
    );
    let mut origin = input("100");
    adj(&mut origin).reference = Some(Reference {
        target: ReferenceTarget::Record(RecordFamily::Expense, no(1)),
        original: seq(1),
    });
    assert_eq!(
        check(&origin).unwrap_err().text(),
        text("adjustment.fixed_terms")
    );
    assert_eq!(
        check(&expense(|_| {})).unwrap_err().text(),
        text("adjustment.fixed_terms")
    );
}
