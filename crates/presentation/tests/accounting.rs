#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "試験では前提の作成と期待する成功の取り出しに使う"
)]
mod common;
use common::*;
use roomshare_application::record::*;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::revision::EventSeq;
use roomshare_presentation::amount::mixed;
use roomshare_presentation::error::Text;

fn members() -> Vec<Member> {
    (1..=3).map(|n| member(n, &format!("人{n}"))).collect()
}

#[test]
fn 新しい保存表から本番の読み戻しを通して_受領と端数の残高を復元できる() {
    use roomshare_application::ledger::{self, LedgerEvent};
    use roomshare_persistence::ledger::tables::Tables;
    use serde_json::{from_value, json};

    let tables = Tables {
        events: from_value(json!([{"seq":1,"kind":"expense_registered","actor":ACTOR,
            "at":1000,"confirmation":"op-1","record":"milk"}]))
        .unwrap(),
        records: from_value(json!([{"record":"milk","family":"expense","no":1}])).unwrap(),
        confirmations: from_value(json!([{"id":"op-1","actor":ACTOR,"kind":"register",
            "family":"expense","draft_id":"draft","revision":1,"record_key":"milk",
            "expires":601000,"status":"committed"}]))
        .unwrap(),
        expenses: from_value(
            json!([{"confirmation":"op-1","title":"牛乳","description":"",
            "amount":"1","payer":1,"payer_name":"人1","split":"equal"}]),
        )
        .unwrap(),
        people: from_value(json!([
            {"confirmation":"op-1","member":1,"position":0,"name":"人1"},
            {"confirmation":"op-1","member":2,"position":1,"name":"人2"}
        ]))
        .unwrap(),
        shares: from_value(json!([
            {"confirmation":"op-1","member":1,"position":0,"name":"人1",
                "weight_n":null,"weight_d":null,"amount":null,"share_n":"1","share_d":"2"},
            {"confirmation":"op-1","member":2,"position":1,"name":"人2",
                "weight_n":null,"weight_d":null,"amount":null,"share_n":"1","share_d":"2"}
        ]))
        .unwrap(),
        posts: from_value(json!([{"seq":1,"status":"pending","message_id":null}])).unwrap(),
        ..Tables::default()
    };
    let people = vec![member(1, "人1"), member(2, "人2")];
    let expected = Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: record("milk"),
            no: Some(no(1)),
        },
        confirmation: cid("op-1"),
        guard: Some(guard("draft", 1)),
        preview: calculate(
            &expense(|f| {
                f.amount = "1".into();
                f.participants = vec!["M-1".into(), "M-2".into()];
                f.expense_date = "1970-01-01".into();
            }),
            &people,
        )
        .unwrap(),
        at: at(1000),
        delivery: Delivery::Pending,
    };
    let events = tables.decode().unwrap();
    assert_eq!(
        events,
        [LedgerEvent::of_record(
            EventSeq::new(1).unwrap(),
            roomshare_domain::member::DiscordUserId::parse(ACTOR).unwrap(),
            expected
        )
        .unwrap()]
    );
    let state = ledger::replay(&book("guild").unwrap(), &people, &events).unwrap();
    assert_eq!(
        state
            .balances()
            .values()
            .map(|v| mixed(v.as_rational(), true))
            .collect::<Vec<_>>(),
        ["＋¹⁄₂円", "−¹⁄₂円"]
    );
}
fn event(seq: u64, payer: &str, amount: &str) -> Event {
    let input = expense(|f| {
        f.amount = amount.into();
        f.payer = payer.into();
        f.participants = vec!["M-1".into(), "M-2".into()];
    });
    let r = Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: record(&format!("expense-{seq}")),
            no: Some(no(seq)),
        },
        confirmation: cid(&format!("op-{seq}")),
        guard: Some(guard("draft", 1)),
        preview: calculate(&input, &members()).unwrap(),
        at: at(1000),
        delivery: Delivery::Pending,
    };
    Event {
        guild: "guild".into(),
        seq,
        record_id: Some(r.record().as_str().into()),
        record_no: Some(seq),
        confirmation: r.confirmation.as_str().into(),
        actor: ACTOR.into(),
        kind: "expense_registered".into(),
        recorded_at: 1000,
        occurred_at: 1000,
        body: json(&r),
    }
}

#[test]
fn ledger_replays_exact_halves_and_reverse_payment_without_rounding() {
    let first = event(1, "M-1", "1");
    let book = replay("guild", &members(), std::slice::from_ref(&first)).unwrap();
    let balances: Vec<_> = book
        .balances()
        .values()
        .map(|a| mixed(a.as_rational(), true))
        .collect();
    assert_eq!(balances, ["＋¹⁄₂円", "−¹⁄₂円", "＋0円"]);
    let book = replay("guild", &members(), &[first, event(2, "M-2", "1")]).unwrap();
    assert!(book
        .balances()
        .values()
        .all(|a| mixed(a.as_rational(), true) == "＋0円"));
    let huge = format!("1{}1", "0".repeat(98));
    let book = replay("guild", &members(), &[event(1, "M-1", &huge)]).unwrap();
    assert_eq!(
        book.balances()
            .values()
            .next()
            .unwrap()
            .as_rational()
            .numer()
            .to_string(),
        huge
    );
    assert_eq!(
        book.balances()
            .values()
            .next()
            .unwrap()
            .as_rational()
            .denom()
            .to_string(),
        "2"
    );
}

#[test]
fn invalid_ledger_is_rejected_instead_of_becoming_a_balance() {
    for edit in [
        "denominator",
        "share",
        "delta",
        "duplicate",
        "reference",
        "sequence",
        "guild",
    ] {
        let mut e = event(1, "M-1", "1");
        let mut b = body(&e);
        match edit {
            "denominator" => b.preview.exact[0].share_d = "0".into(),
            "share" => b.preview.exact[0].share_n = "2".into(),
            "delta" => b.preview.exact[0].delta_n = "0".into(),
            "duplicate" => {
                b.preview.exact.push(b.preview.exact[0].clone());
                b.preview.people.push(b.preview.people[0].clone());
            }
            "reference" => b.confirmation = "another".into(),
            "sequence" => e.seq = 2,
            "guild" => e.guild = "another".into(),
            _ => unreachable!(),
        }
        set_body(&mut e, &b);
        assert!(replay("guild", &members(), &[e]).is_err(), "{edit}");
    }
}

#[test]
fn 保存する人物は金額ラベルを持たず_分子と分母から端数を復元する() {
    let e = event(1, "M-1", "1");
    let saved: serde_json::Value = serde_json::from_str(&e.body).unwrap();
    assert_eq!(
        saved["preview"]["people"],
        serde_json::json!([
            {"id":"M-1", "name":"人1"},
            {"id":"M-2", "name":"人2"}
        ])
    );
    assert_eq!(
        saved["preview"]["exact"],
        serde_json::json!([
            {"id":"M-1", "share_n":"1", "share_d":"2", "delta_n":"1", "delta_d":"2"},
            {"id":"M-2", "share_n":"1", "share_d":"2", "delta_n":"-1", "delta_d":"2"}
        ])
    );
    let restored = e.receipt().unwrap();
    assert_eq!(
        restored.preview,
        event(1, "M-1", "1").receipt().unwrap().preview
    );
    replay("guild", &members(), &[e]).unwrap();
}

#[test]
fn record_identity_and_display_number_are_independent_of_event_sequence() {
    let mut e = event(1, "M-1", "1");
    e.seq = 3;
    e.record_no = Some(2);
    let mut r = e.receipt().unwrap_err().text();
    assert_eq!(r, "保存内容を読めませんでした。");
    let mut saved = body(&e);
    saved.id = "E-2".into();
    set_body(&mut e, &saved);
    assert_eq!(e.receipt().unwrap().no(), Some(no(2)));
    assert_eq!(e.receipt().unwrap().record().as_str(), "expense-1");
    let restored = e.restore().unwrap();
    assert_eq!(restored.meta.record_id.as_str(), "E-3");
    e.record_id = Some("another-expense".into());
    r = e.receipt().unwrap_err().text();
    assert_eq!(r, "保存内容を読めませんでした。");
}

fn amend(old: &Event, seq: u64, amount: &str, cancel: bool) -> Event {
    let mut r = old.receipt().unwrap();
    let original = r
        .change()
        .map(|ch| ch.original)
        .unwrap_or(EventSeq::new(old.seq).unwrap());
    let before = r.preview.clone();
    let mut input = before.input();
    let f = form_of(&mut input);
    f.amount = amount.into();
    f.payer = "M-2".into();
    f.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    f.ratios = [("M-1".into(), "1".into()), ("M-2".into(), "2".into())].into();
    let intent = if cancel {
        ChangeIntent::Cancel
    } else {
        ChangeIntent::Correct
    };
    r.preview = if cancel {
        before.clone()
    } else {
        calculate(&input, &members()).unwrap()
    };
    let target = Change {
        recurring: None,
        settled: false,
        record: r.record().clone(),
        no: r.no().unwrap(),
        original,
        previous: EventSeq::new(old.seq).unwrap(),
        before: before.clone(),
        intent,
        reason: ReasonInput {
            preset: cancel.then_some(roomshare_domain::change::ReasonPreset::FullRefund),
            text: if cancel {
                "全額返金".into()
            } else {
                String::new()
            },
        },
    };
    r.kind = ReceiptKind::Changed {
        delta: change_delta(&before, &r.preview, intent),
        target: Box::new(target),
    };
    r.confirmation = cid(&format!("change-{seq}"));
    Event {
        seq,
        confirmation: r.confirmation.as_str().into(),
        kind: if cancel {
            "expense_cancelled".into()
        } else {
            "expense_corrected".into()
        },
        body: json(&r),
        ..old.clone()
    }
}

fn deltas(r: &Receipt) -> Vec<(String, String)> {
    match &r.kind {
        ReceiptKind::Changed { delta, .. } => delta
            .iter()
            .map(|(id, v)| (id.as_str().into(), v.as_rational().to_string()))
            .collect(),
        ReceiptKind::Registered { .. } => vec![],
    }
}

#[test]
fn correction_is_exact_new_effect_minus_old_and_cancellation_reverses_current_effect() {
    let first = event(1, "M-1", "1000");
    let corrected = amend(&first, 2, "900", false);
    let r = corrected.receipt().unwrap();
    assert_eq!(
        deltas(&r).into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        ["-800", "800"]
    );
    let book = replay("guild", &members(), &[first.clone(), corrected.clone()]).unwrap();
    assert_eq!(
        book.balances()
            .values()
            .map(|a| mixed(a.as_rational(), true))
            .collect::<Vec<_>>(),
        ["−300円", "＋300円", "＋0円"]
    );
    let cancelled = amend(&corrected, 3, "900", true);
    let book = replay("guild", &members(), &[first, corrected, cancelled]).unwrap();
    assert!(book
        .balances()
        .values()
        .all(|a| mixed(a.as_rational(), true) == "＋0円"));
}

#[test]
fn fractional_corrections_reject_stale_heads_and_tampered_snapshots() {
    let first = event(1, "M-1", "1");
    let second = amend(&first, 2, "1", false);
    let book = replay("guild", &members(), &[first.clone(), second.clone()]).unwrap();
    assert_eq!(
        book.balances()
            .values()
            .next()
            .unwrap()
            .as_rational()
            .to_string(),
        "-1/3"
    );
    let stale = amend(&first, 3, "2", false);
    assert!(replay("guild", &members(), &[first.clone(), second, stale]).is_err());
    let mut bad = second_from(&first);
    let mut b = body(&bad);
    b.change.as_mut().unwrap().before.input.title = "改変".into();
    set_body(&mut bad, &b);
    assert!(replay("guild", &members(), &[first, bad]).is_err());
}

fn second_from(first: &Event) -> Event {
    amend(first, 2, "1", false)
}

#[test]
fn 負担者を変更し支払者を対象外にしても直接登録と同じ残高になる() {
    let first = event(1, "M-1", "1001");
    let mut corrected = amend(&first, 2, "901", false);
    let mut receipt = corrected.receipt().unwrap();
    let mut input = receipt.preview.input();
    let f = form_of(&mut input);
    f.participants = vec!["M-3".into()];
    f.split = Some(SplitMethod::Share(ShareSplit::Equal));
    receipt.preview = calculate(&input, &members()).unwrap();
    let ReceiptKind::Changed { target, delta } = &mut receipt.kind else {
        unreachable!()
    };
    *delta = change_delta(&target.before, &receipt.preview, ChangeIntent::Correct);
    assert_eq!(
        deltas(&receipt)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        ["M-1", "M-2", "M-3"]
    );
    corrected.body = json(&receipt);
    let changed = replay("guild", &members(), &[first.clone(), corrected.clone()]).unwrap();
    let mut direct = first.clone();
    receipt.kind = ReceiptKind::Registered {
        record: receipt.record().clone(),
        no: receipt.no(),
    };
    receipt.confirmation = cid(&first.confirmation);
    direct.body = json(&receipt);
    assert_eq!(
        changed.balances(),
        replay("guild", &members(), &[direct]).unwrap().balances()
    );
    let cancelled = amend(&corrected, 3, "901", true);
    assert!(replay(
        "guild",
        &members(),
        &[first.clone(), corrected.clone(), cancelled.clone()]
    )
    .unwrap()
    .balances()
    .values()
    .all(|a| mixed(a.as_rational(), true) == "＋0円"));
    let recancelled = amend(&cancelled, 4, "901", true);
    assert!(replay(
        "guild",
        &members(),
        &[first, corrected, cancelled, recancelled]
    )
    .is_err());
}
