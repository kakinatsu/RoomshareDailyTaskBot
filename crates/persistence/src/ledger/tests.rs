use super::tables::*;
use super::*;
use crate::record::invalid;
use crate::record::tables::{ConfirmationRow, ExpenseRow};
use crate::settlement::tables::{PlanRow, SettlementRow};
use roomshare_application::ids::{RequestKey, SessionId};
use roomshare_application::record::{Member, RecordForm};
use roomshare_application::settlement::Plan;
use roomshare_dialogue::record::Drafts;
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;
use roomshare_domain::BookId;

type InconsistentTables = (&'static str, fn(&mut Tables));

fn tables() -> Tables {
    let members: Vec<_> = (1..=2)
        .map(|n| {
            Member::new(
                roomshare_domain::MemberId::parse(&format!("M-{n}")).unwrap(),
                roomshare_domain::member::DisplayName::parse(&format!("人{n}")).unwrap(),
                DiscordUserId::parse(&n.to_string()),
                roomshare_domain::member::Participation::Active,
            )
        })
        .collect();
    let mut drafts = Drafts::default();
    let draft = drafts
        .save(
            &RequestKey::parse("draft").unwrap(),
            None,
            RecordForm::Expense(ExpenseForm {
                title: "牛乳".into(),
                amount: "1".into(),
                payer: "M-1".into(),
                participants: vec!["M-1".into(), "M-2".into()],
                split: Some(SplitMethod::Share(ShareSplit::Equal)),
                ..ExpenseForm::default()
            }),
            None,
            Timestamp::from_unix_millis(1).unwrap(),
        )
        .unwrap();
    let confirmation = drafts
        .prepare_record(
            draft.guard(),
            &members,
            Timestamp::from_unix_millis(2).unwrap(),
            || Ok(RecordKey::parse("milk").unwrap()),
        )
        .unwrap();
    let (expense, people, shares) =
        ExpenseRow::encode(confirmation.id().as_str(), confirmation.preview()).unwrap();
    Tables {
        events: vec![EventRow {
            seq: 1,
            kind: "expense_registered".into(),
            actor: "1".into(),
            at: 3,
            confirmation: confirmation.id().as_str().into(),
            record: Some("milk".into()),
        }],
        records: vec![RecordRow {
            billing_rule: None,
            billing_month: None,
            billing_interval: None,
            record: "milk".into(),
            family: "expense".into(),
            no: 1,
        }],
        confirmations: vec![ConfirmationRow {
            billing_rule: None,
            billing_month: None,
            billing_interval: None,
            id: confirmation.id().as_str().into(),
            actor: "1".into(),
            kind: "register".into(),
            family: "expense".into(),
            draft_id: "draft".into(),
            revision: 1,
            record_key: Some("milk".into()),
            expires: 600002,
            status: "committed".into(),
        }],
        expenses: vec![expense],
        people,
        shares,
        posts: vec![PostRow {
            seq: 1,
            status: "pending".into(),
            message_id: None,
        }],
        ..Tables::default()
    }
}

fn with_settlement() -> Tables {
    let mut tables = tables();
    let events = tables.decode().unwrap();
    let members = roomshare_application::ledger::recorded_members(&events);
    let plan = Plan::new(&BookId::parse("book").unwrap(), &members, &events).unwrap();
    let (mut row, balances, transfers, targets) = PlanRow::encode(
        &SessionId::from_bytes([1; 16]),
        DiscordUserId::parse("1").unwrap(),
        Timestamp::from_unix_millis(600003).unwrap(),
        0,
        &plan,
    )
    .unwrap();
    row.status = "committed".into();
    row.committed_at = Some(4);
    tables.events.push(EventRow {
        seq: 2,
        kind: "settlement_confirmed".into(),
        actor: "1".into(),
        at: 4,
        confirmation: row.id.clone(),
        record: None,
    });
    tables.settlements.push(SettlementRow {
        no: 1,
        seq: 2,
        plan: row.id.clone(),
    });
    tables.plans.push(row);
    tables.balances = balances;
    tables.transfers = transfers;
    tables.targets = targets;
    tables
}

#[test]
fn 記録と精算の表は_本番の読み戻しで台帳になり端数の繰越まで再計算できる() {
    let tables = with_settlement();
    let events = tables.decode().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(
        tables.settlement(&tables.events[1]),
        Ok(events[1].settled().unwrap().clone())
    );
    let book = roomshare_application::ledger::replay(
        &BookId::parse("book").unwrap(),
        &roomshare_application::ledger::recorded_members(&events),
        &events,
    )
    .unwrap();
    assert_eq!(
        book.last_sequence(),
        roomshare_domain::revision::EventSeq::new(2)
    );
    assert_eq!(
        events[1]
            .settled()
            .unwrap()
            .plan
            .carry
            .iter()
            .map(|(id, amount)| (id.as_str(), amount.decimal_or_fraction()))
            .collect::<Vec<_>>(),
        [("M-1", "0.5".into()), ("M-2", "-0.5".into())]
    );
}

#[test]
fn 記録の操作者や状態や内部idや種類や番号が食い違えば_保存内容の誤りとして読まない() {
    assert_eq!(tables().decode().unwrap().len(), 1);
    let cases: [InconsistentTables; 7] = [
        ("actor", |t| t.confirmations[0].actor = "2".into()),
        ("status", |t| t.confirmations[0].status = "pending".into()),
        ("record_key", |t| {
            t.confirmations[0].record_key = Some("other".into())
        }),
        ("missing record_key", |t| {
            t.confirmations[0].record_key = None
        }),
        ("family", |t| t.records[0].family = "adjustment".into()),
        ("no", |t| t.records[0].no = 0),
        ("kind", |t| t.events[0].kind = "expense_cancelled".into()),
    ];
    for (name, edit) in cases {
        let mut tables = tables();
        edit(&mut tables);
        assert_eq!(tables.decode(), Err(invalid()), "{name}");
    }
}

#[test]
fn 精算の操作者や状態や記録の有無や確定時刻が食い違えば_保存内容の誤りとして読まない() {
    let cases: [InconsistentTables; 7] = [
        ("actor", |t| t.plans[0].actor = "2".into()),
        ("status", |t| t.plans[0].status = "pending".into()),
        ("record", |t| t.events[1].record = Some("milk".into())),
        ("confirmation", |t| {
            t.events[1].confirmation = "other".into()
        }),
        ("plan", |t| t.settlements[0].plan = "other".into()),
        ("committed_at", |t| t.plans[0].committed_at = Some(5)),
        ("missing committed_at", |t| t.plans[0].committed_at = None),
    ];
    for (name, edit) in cases {
        let mut tables = with_settlement();
        edit(&mut tables);
        assert_eq!(
            tables.settlement(&tables.events[1]),
            Err(invalid()),
            "{name}"
        );
        assert_eq!(tables.decode(), Err(invalid()), "{name}");
    }
}
#[test]
fn 種類の名前は書いて読むと同じ種類に戻る() {
    use RecordFamily::{Adjustment, Expense};
    use RecordStep::{Cancelled, Corrected, Registered};
    let mut kinds = vec![EntryKind::SettlementConfirmed];
    for family in [Expense, Adjustment] {
        for step in [Registered, Corrected, Cancelled] {
            kinds.push(EntryKind::Record(family, step));
        }
    }
    for kind in kinds {
        assert_eq!(entry_kind(kind_name(kind)), Some(kind));
    }
    assert_eq!(entry_kind("expense"), None);
}

#[test]
fn 立替日は保存した日のまま読み_列が空なら登録した日とみなす() {
    let book = BookId::parse("book").unwrap();
    // 2026-12-28 00:00 JST
    let start = Timestamp::from_unix_millis(1_798_383_600_000).unwrap();
    // 記録した時刻は 1970-01-01 09:00 JST の3ミリ秒後。
    let registered = Timestamp::from_signed_unix_millis(-32_400_000);
    for (column, occurred_at) in [(Some("2026-12-28"), start), (None, registered)] {
        let mut tables = tables();
        tables.expenses[0].expense_date = column.map(Into::into);
        let event = tables.decode().unwrap().remove(0).restore(&book).unwrap();
        assert_eq!(
            (event.meta.recorded_at, event.meta.occurred_at),
            (Timestamp::from_unix_millis(3).unwrap(), occurred_at),
        );
    }
}
