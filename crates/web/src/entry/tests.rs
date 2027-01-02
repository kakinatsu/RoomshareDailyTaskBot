use super::*;
use crate::value::{Fraction, Sign};
use roomshare_application::ids::ConfirmationId;
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::{calculate, Receipt, ReceiptKind};
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo, IntervalMonths};
use roomshare_domain::ledger::RecordNo;
use roomshare_domain::member::{DisplayName, Participation};
use roomshare_domain::revision::EventSeq;

fn members() -> Vec<Member> {
    [
        ("M-1", "あおい", Participation::Active),
        ("M-2", "みなと", Participation::Inactive),
        ("M-3", "ひなた", Participation::Active),
    ]
    .map(|(id, name, participation)| {
        Member::new(
            MemberId::parse(id).unwrap(),
            DisplayName::parse(name).unwrap(),
            DiscordUserId::parse(id.trim_start_matches("M-")),
            participation,
        )
    })
    .into()
}

/// あおいは100円受け取り、ひなたは100円払う。
fn balances_now() -> Vec<BalanceRow> {
    members()
        .into_iter()
        .zip([100, 0, -100])
        .map(|(member, amount)| BalanceRow {
            member,
            amount: ExactAmount::new(amount.into(), 1.into()).unwrap(),
        })
        .collect()
}

fn input(amount: &str, split: Split, shares: &[(&str, &str)]) -> ExpenseInput {
    ExpenseInput {
        terms: TermsInput {
            title: "食料品".into(),
            amount: amount.into(),
            payer: "M-1".into(),
            split,
            shares: shares
                .iter()
                .map(|(member, value)| ShareInput {
                    member: (*member).into(),
                    value: (*value).into(),
                })
                .collect(),
        },
        day: "2026-12-30".into(),
        memo: String::new(),
    }
}

fn amount(sign: Sign, whole: &str, fraction: Option<(&str, &str)>) -> Amount {
    Amount {
        sign,
        whole: whole.into(),
        fraction: fraction.map(|(n, d)| Fraction {
            numerator: n.into(),
            denominator: d.into(),
        }),
    }
}

/// メンバーごとの、負担と登録した後の貸し借り。
fn rows(preview: &ExpensePreview) -> Vec<(&str, &Amount, &Amount)> {
    let rows = preview.rows.iter().flatten();
    rows.map(|r| (r.member.as_str(), &r.share, &r.balance))
        .collect()
}

#[test]
fn 打っている間に_負担と登録した後の貸し借りを出す() {
    let shown = preview(
        &input("１,２０１", Split::Equal, &[("M-1", ""), ("M-3", "")]),
        &balances_now(),
    )
    .unwrap();
    assert_eq!(shown.problem, None);
    let half = amount(Sign::Plus, "600", Some(("1", "2")));
    let zero = amount(Sign::Zero, "0", None);
    assert_eq!(
        rows(&shown),
        [
            ("M-1", &half, &amount(Sign::Plus, "700", Some(("1", "2")))),
            ("M-2", &zero, &zero),
            ("M-3", &half, &amount(Sign::Minus, "700", Some(("1", "2")))),
        ]
    );
}

#[test]
fn 件名がまだでも計算は見せ_登録できない理由を1つ示す() {
    let mut untitled = input("1000", Split::Ratio, &[("M-1", "1"), ("M-3", "0．25")]);
    untitled.terms.title = " ".into();
    let shown = preview(&untitled, &balances_now()).unwrap();
    assert_eq!(shown.problem, Some(InputProblem::Title));
    assert_eq!(rows(&shown).len(), 3);

    let equal = [("M-1", ""), ("M-3", "")];
    for (case, problem) in [
        (input("", Split::Equal, &equal), InputProblem::Amount),
        (input("1000", Split::Equal, &[]), InputProblem::Participants),
        (input("1000", Split::Ratio, &equal), InputProblem::Ratios),
        (
            input("1000", Split::Amounts, &[("M-1", "1,5x")]),
            InputProblem::Amounts,
        ),
        (
            input("1000", Split::Amounts, &[("M-1", "900")]),
            InputProblem::Mismatch,
        ),
        (
            ExpenseInput {
                day: String::new(),
                ..input("1000", Split::Equal, &equal)
            },
            InputProblem::Day,
        ),
        (
            ExpenseInput {
                memo: "あ".repeat(1001),
                ..input("1000", Split::Equal, &equal)
            },
            InputProblem::Memo,
        ),
        (
            {
                let mut unpaid = input("1000", Split::Equal, &equal);
                unpaid.terms.payer = String::new();
                unpaid
            },
            InputProblem::Payer,
        ),
    ] {
        let shown = preview(&case, &balances_now()).unwrap();
        assert_eq!(shown.problem, Some(problem), "{case:?}");
    }
}

#[test]
fn 残りの額は_最後の1人だけに勧める() {
    let rest = |shares: &[(&str, &str)]| {
        let input = input("4380", Split::Amounts, shares);
        preview(&input, &balances_now()).unwrap().rest.unwrap()
    };
    let suggested = |amount: Amount, last: Option<&str>| Rest {
        amount,
        last: last.map(Into::into),
    };
    assert_eq!(
        rest(&[("M-1", ""), ("M-3", "")]),
        suggested(amount(Sign::Plus, "4380", None), None)
    );
    assert_eq!(
        rest(&[("M-1", "3000"), ("M-3", "")]),
        suggested(amount(Sign::Plus, "1380", None), Some("M-3"))
    );
    assert_eq!(
        rest(&[("M-1", "4500"), ("M-3", "")]),
        suggested(amount(Sign::Minus, "120", None), None)
    );
}

#[test]
fn はじめの入力は_支払った人が操作した人で_負担する人が参加中の全員() {
    let started = |actor: &str| {
        start(
            MembersVersion {
                version: 7,
                members: members(),
            },
            DiscordUserId::parse(actor).unwrap(),
            // 日本時間の 2026/12/31 0:00。
            Timestamp::from_unix_millis(1_798_642_800_000).unwrap(),
        )
        .unwrap()
    };
    let new = started("3");
    assert_eq!(new.members_version, 7);
    assert_eq!(
        new.members
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>(),
        ["あおい", "ひなた", "みなと（停止中）"]
    );
    let mut expected = input("", Split::Equal, &[("M-1", ""), ("M-3", "")]);
    expected.terms.title = String::new();
    expected.terms.payer = "M-3".into();
    expected.day = "2026-12-31".into();
    assert_eq!(new.input, expected);
    assert_eq!(started("2").input.terms.payer, "", "停止中の人は選ばない");
}

#[test]
fn 前の立替は_件名に合うものを新しい順に呼び出す() {
    let forms = [
        input("698", Split::Equal, &[("M-3", ""), ("M-1", "")]),
        input("1000", Split::Ratio, &[("M-1", "3"), ("M-3", "1")]),
        input("900", Split::Amounts, &[("M-3", "900")]),
    ];
    let occurrence = BillingOccurrence {
        rule: BillingRuleNo::new(1).unwrap(),
        month: BillingMonth::parse("2026-12").unwrap(),
        interval: IntervalMonths::new(1).unwrap(),
    };
    let mut before = None;
    let events = forms
        .iter()
        .chain([&forms[0]])
        .enumerate()
        .map(|(n, form)| {
            let seq = EventSeq::after(before).unwrap();
            before = Some(seq);
            let recurring = (n == 3).then_some(occurrence);
            let receipt = Receipt {
                recurring,
                kind: ReceiptKind::Registered {
                    record: RecordKey::parse(&format!("r{n}")).unwrap(),
                    no: RecordNo::new(seq.get()),
                },
                confirmation: ConfirmationId::restore(&format!("c{n}")).unwrap(),
                preview: calculate(&RecordForm::Expense(form.form()), &members()).unwrap(),
                at: Timestamp::from_unix_millis(1_798_642_800_000).unwrap(),
                delivery: Delivery::Sent,
            };
            LedgerEvent::of_record(seq, DiscordUserId::parse("1").unwrap(), receipt).unwrap()
        })
        .collect();
    let overview = Overview::new(events, vec![]).unwrap();
    let people = People::members_only(members());
    let terms = |title: &str| {
        let found = past(&overview, &people, title).unwrap();
        found.into_iter().map(|p| p.terms).collect::<Vec<_>>()
    };
    let [first, second, third] = forms.map(|form| form.terms);
    assert_eq!(terms("料"), [third, second, first], "定期支払いは出さない");
    assert!(terms("無い").is_empty());
    assert!(terms(" ").is_empty());
}
