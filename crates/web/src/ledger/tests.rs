use super::*;
use roomshare_application::draft::ConfirmationId;
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::{
    calculate, change_delta, AdjustmentDraft, Change as Target, Delivery, Member, ReasonInput,
    ReceiptKind, RecordForm,
};
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::ExpenseForm;
use roomshare_domain::ledger::{RecordKey, RecordNo};
use roomshare_domain::member::{DiscordUserId, Participation};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;

/// M-1 と M-2 は同じ名前。
fn members() -> Vec<Member> {
    [("M-1", "あおい"), ("M-2", "あおい"), ("M-3", "ひなた")]
        .map(|(id, name)| {
            Member::new(
                MemberId::parse(id).unwrap(),
                DisplayName::parse(name).unwrap(),
                None,
                Participation::Active,
            )
        })
        .into()
}

/// 2026/12/01 に登録し、翌日に訂正した記録の中身。
fn corrected(before: &RecordForm, after: &RecordForm) -> RecordDetail {
    let members = members();
    let [before, after] = [before, after].map(|form| calculate(form, &members).unwrap());
    let key = RecordKey::parse("r").unwrap();
    let user = DiscordUserId::parse("9").unwrap();
    let first = EventSeq::after(None).unwrap();
    let second = EventSeq::after(Some(first)).unwrap();
    let change = ReceiptKind::Changed {
        delta: change_delta(&before, &after, ChangeIntent::Correct),
        target: Box::new(Target {
            recurring: None,
            record: key.clone(),
            no: RecordNo::new(1).unwrap(),
            original: first,
            previous: first,
            before: before.clone(),
            settled: false,
            intent: ChangeIntent::Correct,
            reason: ReasonInput {
                preset: None,
                text: "入れまちがい".into(),
            },
        }),
    };
    let register = ReceiptKind::Registered {
        record: key.clone(),
        no: RecordNo::new(1),
    };
    let events = [
        (first, register, before, 1_796_083_200_000),
        (second, change, after, 1_796_169_600_000),
    ]
    .map(|(seq, kind, preview, at)| {
        let receipt = Receipt {
            recurring: None,
            kind,
            confirmation: ConfirmationId::restore(&format!("c-{at}")).unwrap(),
            guard: None,
            preview,
            at: Timestamp::from_unix_millis(at).unwrap(),
            delivery: Delivery::Sent,
        };
        LedgerEvent::of_record(seq, user, receipt).unwrap()
    })
    .into();
    let overview = Overview::new(events, vec![]).unwrap();
    let people = People::known(members);
    record(&overview, overview.record(&key).unwrap(), &people).unwrap()
}

fn yen(whole: &str) -> Amount {
    Amount {
        sign: match whole {
            "0" => crate::value::Sign::Zero,
            _positive => crate::value::Sign::Plus,
        },
        whole: whole.into(),
        fraction: None,
    }
}

#[test]
fn 立替の訂正は変わったところだけを示し_同じ名前の人を見分けられる() {
    let form = ExpenseForm {
        title: "ケーキ".into(),
        amount: "3000".into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    };
    let detail = corrected(
        &RecordForm::Expense(form.clone()),
        &RecordForm::Expense(ExpenseForm {
            title: "いちごのケーキ".into(),
            payer: "M-2".into(),
            split: Some(SplitMethod::Amounts),
            amounts: [("M-1", "1000"), ("M-2", "2000")]
                .map(|(id, amount)| (id.into(), amount.into()))
                .into(),
            expense_date: "2026-11-30".into(),
            description: "駅前の店".into(),
            ..form
        }),
    );
    let text = |before: &str, after: &str| (before.to_owned(), after.to_owned());
    let (title, title_after) = text("ケーキ", "いちごのケーキ");
    let (payer, payer_after) = text("あおい（M-1）", "あおい（M-2）");
    let (day, day_after) = text("2026-12-01", "2026-11-30");
    let (memo, memo_after) = text("", "駅前の店");
    assert_eq!(
        detail.steps.last().unwrap().changes,
        [
            Change::Title {
                before: title,
                after: title_after
            },
            Change::Payer {
                before: payer.clone(),
                after: payer_after.clone()
            },
            Change::Split {
                before: Split::Equal,
                after: Split::Amounts
            },
            Change::Share {
                name: payer,
                before: yen("1500"),
                after: yen("1000")
            },
            Change::Share {
                name: payer_after,
                before: yen("1500"),
                after: yen("2000")
            },
            Change::Day {
                before: day,
                after: day_after.clone()
            },
            Change::Memo {
                before: memo,
                after: memo_after
            },
        ]
    );
    assert_eq!(detail.day, day_after);
}

#[test]
fn 残高調整の訂正も_変わったところだけを示す() {
    let form = |amount: &str, reason: &str| {
        RecordForm::Adjustment(AdjustmentDraft {
            form: AdjustmentForm {
                increase: "M-1".into(),
                decrease: "M-3".into(),
                amount: amount.into(),
                reason: reason.into(),
            },
            reference: None,
        })
    };
    let detail = corrected(&form("100", "前の分"), &form("200", "前の月の分"));
    assert_eq!(
        detail.steps.last().unwrap().changes,
        [
            Change::Amount {
                before: yen("100"),
                after: yen("200")
            },
            Change::AdjustmentReason {
                before: "前の分".into(),
                after: "前の月の分".into()
            },
        ]
    );
}
