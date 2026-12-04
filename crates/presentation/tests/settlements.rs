#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::arithmetic_side_effects,
    reason = "試験では前提の作成（番号の計算を含む）と期待する成功の取り出しに使う"
)]
mod common;
use common::*;
use num_rational::BigRational;
use num_traits::{Signed, Zero};
use roomshare_application::ids::SessionId;
use roomshare_application::record::*;
use roomshare_application::settlement::flow::PostStatus;
use roomshare_application::settlement::{Plan, Settlement};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::{ExactAmount, SettlementId};
use roomshare_persistence::settlement::fixtures::{settlement_from_json, settlement_json};
use roomshare_presentation::settlement as settlement_ui;

mod settlements {
    pub use super::common::{balances_from_checkpoint, checkpoint_balances, plan};
}

fn members(n: u64) -> Vec<Member> {
    (1..=n)
        .map(|n| common::member(n, &format!("人{n}")))
        .collect()
}
fn expense(
    seq: u64,
    amount: &str,
    payer: &str,
    people: &[Member],
    participants: &[&str],
    weights: &[&str],
) -> Event {
    let input = common::expense(|f| {
        f.title = "買物".into();
        f.amount = amount.into();
        f.payer = payer.into();
        f.participants = participants.iter().map(|s| s.to_string()).collect();
        f.split = Some(if weights.is_empty() {
            SplitMethod::Share(ShareSplit::Equal)
        } else {
            SplitMethod::Share(ShareSplit::Ratio)
        });
        f.ratios = participants
            .iter()
            .zip(weights)
            .map(|(id, w)| (id.to_string(), w.to_string()))
            .collect();
    });
    let r = Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: common::record(&format!("opaque-{seq}")),
            no: Some(common::no(seq)),
        },
        confirmation: common::cid(&format!("op-{seq}")),
        guard: Some(common::guard("d", 1)),
        preview: calculate(&input, people).unwrap(),
        at: common::at(1000 + seq),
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
        recorded_at: 1000 + seq,
        occurred_at: 1000 + seq,
        body: common::json(&r),
    }
}
fn close(events: &mut Vec<Event>, p: Plan, number: u64) {
    let seq = EventSeq::after(p.through).unwrap().get();
    let r = Settlement {
        id: SettlementId::parse(&format!("S-{number}")).unwrap(),
        confirmation: SessionId::from_bytes([u8::try_from(number).unwrap(); 16]),
        actor: DiscordUserId::parse(ACTOR).unwrap(),
        at: at(2000 + seq),
        seq: EventSeq::new(seq).unwrap(),
        plan: p,
    };
    events.push(Event {
        guild: "guild".into(),
        seq,
        record_id: None,
        record_no: None,
        confirmation: r.confirmation.as_str().into(),
        actor: ACTOR.into(),
        kind: "settlement_confirmed".into(),
        recorded_at: 2000 + seq,
        occurred_at: 2000 + seq,
        body: settlement_json(&r).unwrap(),
    });
}
/// 支払い（払う人、受け取る人、額）。
fn transfers(p: &Plan) -> Vec<(&str, &str, String)> {
    p.transfers
        .iter()
        .map(|t| {
            (
                t.sender().as_str(),
                t.receiver().as_str(),
                t.amount().as_integer().to_string(),
            )
        })
        .collect()
}
/// 繰越（人、分子、分母）。
fn carry(p: &Plan) -> Vec<(&str, String, String)> {
    p.carry
        .iter()
        .map(|(id, a)| {
            let r = a.as_rational();
            (id.as_str(), r.numer().to_string(), r.denom().to_string())
        })
        .collect()
}
fn assert_carry(p: &Plan) {
    let sum = p
        .carry
        .iter()
        .map(|(_, a)| a.as_rational().clone())
        .sum::<BigRational>();
    assert!(sum.is_zero());
    assert!(p
        .carry
        .iter()
        .all(|(_, a)| a.as_rational().abs() < BigRational::from_integer(1.into())));
}
#[test]
fn spec_examples_and_four_person_matching_are_exact_and_deterministic() {
    let m = members(3);
    let e = expense(1, "1201", "M-1", &m, &["M-1", "M-2"], &[]);
    let p = settlements::plan("guild", &m, &[e]).unwrap();
    assert_eq!(transfers(&p), [("M-2", "M-1", "600".into())]);
    assert_eq!(
        carry(&p)
            .into_iter()
            .map(|(_, n, d)| (n, d))
            .collect::<Vec<_>>(),
        [("1".into(), "2".into()), ("-1".into(), "2".into())]
    );
    assert_carry(&p);
    let events = [
        expense(1, "1", "M-1", &m, &["M-2"], &[]),
        expense(2, "1", "M-3", &m, &["M-1", "M-3"], &[]),
    ];
    let p = settlements::plan("guild", &m, &events).unwrap();
    assert_eq!(transfers(&p)[0].1, "M-1");
    assert_eq!(transfers(&p)[0].2, "1");
    assert_eq!(
        carry(&p),
        [
            ("M-1", "-1".into(), "2".into()),
            ("M-3", "1".into(), "2".into())
        ]
    );
    assert_carry(&p);
    let m = members(4);
    let ids = ["M-1", "M-2", "M-3", "M-4"];
    let weights = ["1", "14", "19", "2"];
    let events = [
        expense(1, "6", "M-1", &m, &ids, &weights),
        expense(2, "3", "M-4", &m, &ids, &weights),
    ];
    let p = settlements::plan("guild", &m, &events).unwrap();
    assert_eq!(
        transfers(&p),
        [
            ("M-3", "M-1", "5".into()),
            ("M-2", "M-4", "2".into()),
            ("M-2", "M-1", "1".into())
        ]
    );
    assert_carry(&p);
    let mut reversed = m.clone();
    reversed.reverse();
    let q = settlements::plan("guild", &reversed, &events).unwrap();
    assert_eq!(p.transfers, q.transfers);
}
#[test]
fn closed_expense_correction_keeps_original_close_and_only_difference_is_next_target() {
    let m = members(3);
    let e = expense(1, "1201", "M-1", &m, &["M-1", "M-2"], &[]);
    let mut events = vec![e.clone()];
    let p = settlements::plan("guild", &m, &events).unwrap();
    close(&mut events, p, 1);
    let closing = events[1].body.clone();
    let mut r = e.receipt().unwrap();
    let before = r.preview.clone();
    let mut input = before.input();
    common::form_of(&mut input).amount = "1203".into();
    r.preview = calculate(&input, &m).unwrap();
    let target = Change {
        recurring: None,
        settled: true,
        record: r.record().clone(),
        no: r.no().unwrap(),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before,
        intent: ChangeIntent::Correct,
        reason: ReasonInput::default(),
    };
    r.kind = ReceiptKind::Changed {
        delta: change_delta(&target.before, &r.preview, ChangeIntent::Correct),
        target: Box::new(target),
    };
    r.confirmation = common::cid("correct");
    r.at = common::at(3000);
    events.push(Event {
        seq: 3,
        confirmation: r.confirmation.as_str().into(),
        kind: "expense_corrected".into(),
        recorded_at: 3000,
        occurred_at: 3000,
        body: common::json(&r),
        ..e
    });
    let p = settlements::plan("guild", &m, &events).unwrap();
    assert_eq!(p.targets, [EventSeq::new(3).unwrap()]);
    assert_eq!(
        p.previous.as_ref().map(|(id, s)| (id.as_str(), s.get())),
        Some(("S-1", 2))
    );
    assert_eq!(p.before[0].1.as_rational().to_string(), "3/2");
    let checkpoint = settlements::checkpoint_balances(&events).unwrap();
    let full = replay("guild", &m, &events).unwrap();
    for (id, a) in full.balances() {
        assert_eq!(
            checkpoint
                .get(id)
                .map(|a| a.as_rational().clone())
                .unwrap_or_default(),
            *a.as_rational()
        );
    }
    assert_eq!(events[1].body, closing);
    assert!(settlement_ui::result(
        &book("guild").unwrap(),
        &settlement_from_json(&closing).unwrap(),
        &decode(&events).unwrap(),
        PostStatus::Sent,
        0
    )
    .is_ok());
    close(&mut events, p, 2);
    let empty = settlements::plan("guild", &m, &events).unwrap();
    assert!(empty.targets.is_empty());
    assert!(settlement_ui::preview(&empty, "confirmation", 0)
        .unwrap()
        .to_string()
        .contains("新しい未精算イベントはありません"));
}
#[test]
fn corrupt_plan_is_rejected_on_ledger_replay_and_zero_transfers_can_close() {
    let m = members(3);
    let mut events = vec![expense(1, "1", "M-1", &m, &["M-1", "M-2"], &[])];
    let p = settlements::plan("guild", &m, &events).unwrap();
    assert!(p.transfers.is_empty());
    close(&mut events, p, 1);
    replay("guild", &m, &events).unwrap();
    let valid = events.clone();
    for field in ["carry", "targets", "transfers", "before"] {
        let mut corrupted = valid.clone();
        let mut r: serde_json::Value = serde_json::from_str(&corrupted[1].body).unwrap();
        if field == "transfers" {
            r["plan"][field] = serde_json::json!([{"sender":"M-2","receiver":"M-1","amount":"1"}]);
        } else {
            r["plan"][field] = serde_json::json!([]);
        }
        corrupted[1].body = r.to_string();
        assert!(replay("guild", &m, &corrupted).is_err(), "{field}");
    }
}

#[test]
fn maximum_precision_screens_and_many_targets_fit_discord_without_truncating() {
    let mut m = members(5);
    for person in &mut m {
        *person = roomshare_application::record::Member::new(
            person.id().clone(),
            roomshare_domain::member::DisplayName::parse(&"😀".repeat(32)).unwrap(),
            person.discord(),
            person.participation(),
        );
    }
    let amount = "9".repeat(100);
    let ids = ["M-1", "M-2", "M-3", "M-4", "M-5"];
    let weights = ["1", "2", "3", "4", "7"];
    let mut events = (1..=12)
        .map(|seq| expense(seq, &amount, "M-1", &m, &ids, &weights))
        .collect::<Vec<_>>();
    let p = settlements::plan("guild", &m, &events).unwrap();
    assert_carry(&p);
    let first = settlement_ui::preview(&p, "cid", 0).unwrap();
    roomshare_presentation::record::validate_message(&first).unwrap();
    let targets = settlement_ui::targets(
        &book("guild").unwrap(),
        &p,
        &decode(&events).unwrap(),
        "cid",
        0,
    )
    .unwrap();
    assert!(targets.to_string().contains("v1:s:targets:cid:1"));
    close(&mut events, p.clone(), 1);
    let receipt = settlement_from_json(&events[12].body).unwrap();
    let post = settlement_ui::public_post(&receipt).unwrap();
    roomshare_presentation::record::validate_message(&post).unwrap();
    assert_eq!(post["allowed_mentions"], serde_json::json!({"parse":[]}));
    for page in 0..12 {
        roomshare_presentation::record::validate_message(
            &settlement_ui::result(
                &book("guild").unwrap(),
                &receipt,
                &decode(&events).unwrap(),
                PostStatus::Sent,
                page,
            )
            .unwrap(),
        )
        .unwrap();
    }
    let cp = settlements::balances_from_checkpoint(&events, EventSeq::new(13).unwrap(), &p.carry)
        .unwrap();
    let full = replay("guild", &m, &events).unwrap();
    for (id, a) in full.balances() {
        assert_eq!(
            cp.get(id)
                .map(|a| a.as_rational().clone())
                .unwrap_or_default(),
            *a.as_rational()
        );
    }
    let mut bad = p.carry.clone();
    bad[0].1 = ExactAmount::new(999.into(), 1.into()).unwrap();
    assert!(
        settlements::balances_from_checkpoint(&events, EventSeq::new(13).unwrap(), &bad).is_err()
    );
    let mut corrupted = events.clone();
    let mut r: serde_json::Value = serde_json::from_str(&corrupted[12].body).unwrap();
    r["plan"]["rule_version"] = serde_json::json!(2);
    corrupted[12].body = r.to_string();
    assert!(replay("guild", &m, &corrupted).is_err());
}
