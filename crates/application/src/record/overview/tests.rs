use super::*;
use crate::draft::ConfirmationId;
use crate::ids::SessionId;
use crate::record::{
    calculate, change_delta, AdjustmentDraft, Change, Delivery, Member, ReasonInput, RecordForm,
};
use crate::settlement::Plan;
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo, IntervalMonths};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordNo;
use roomshare_domain::member::{DiscordUserId, DisplayName, Participation};
use roomshare_domain::BookId;

fn user() -> DiscordUserId {
    DiscordUserId::parse("1").unwrap()
}

fn members() -> [Member; 2] {
    [("M-1", "あおい"), ("M-2", "ひなた")].map(|(id, name)| {
        Member::new(
            MemberId::parse(id).unwrap(),
            DisplayName::parse(name).unwrap(),
            None,
            Participation::Active,
        )
    })
}

/// 2026年12月の `day` 日の正午（JST）。
fn noon(day: u64) -> Timestamp {
    Timestamp::from_unix_millis((20_787 + day) * 86_400_000 + 3 * 3_600_000).unwrap()
}

fn on(text: &str) -> ExpenseDate {
    ExpenseDate::parse(text).unwrap()
}

fn month(text: &str) -> BillingOccurrence {
    BillingOccurrence {
        rule: BillingRuleNo::new(1).unwrap(),
        month: BillingMonth::parse(text).unwrap(),
        interval: IntervalMonths::new(1).unwrap(),
    }
}

fn expense(title: &str, amount: &str, payer: &str, date: &str) -> RecordForm {
    RecordForm::Expense(ExpenseForm {
        title: title.into(),
        amount: amount.into(),
        payer: payer.into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        expense_date: date.into(),
        ..ExpenseForm::default()
    })
}

/// 台帳に順に足していく。番号は1から、操作した日は `day`。
#[derive(Default)]
struct Book {
    events: Vec<LedgerEvent>,
}

impl Book {
    fn seq(&self) -> EventSeq {
        EventSeq::after(self.events.last().map(LedgerEvent::seq)).unwrap()
    }

    fn push(
        &mut self,
        day: u64,
        form: &RecordForm,
        kind: ReceiptKind,
        recurring: Option<BillingOccurrence>,
    ) {
        let seq = self.seq();
        let receipt = Receipt {
            recurring,
            kind,
            confirmation: ConfirmationId::restore(&format!("c-{}", seq.get())).unwrap(),
            guard: None,
            preview: calculate(form, &members()).unwrap(),
            at: noon(day),
            delivery: Delivery::Sent,
        };
        self.events
            .push(LedgerEvent::of_record(seq, user(), receipt).unwrap());
    }

    fn register(
        &mut self,
        day: u64,
        key: &str,
        form: &RecordForm,
        recurring: Option<BillingOccurrence>,
    ) {
        let kind = ReceiptKind::Registered {
            record: RecordKey::parse(key).unwrap(),
            no: RecordNo::new(self.seq().get()),
        };
        self.push(day, form, kind, recurring);
    }

    fn change(&mut self, day: u64, key: &str, intent: ChangeIntent, form: &RecordForm) {
        let key = RecordKey::parse(key).unwrap();
        let versions: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.receipt().is_some_and(|r| r.record() == &key))
            .collect();
        let (first, last) = (versions[0], versions[versions.len() - 1]);
        let before = last.receipt().unwrap().clone();
        let target = Change {
            recurring: before.recurring,
            record: key,
            no: before.no().unwrap(),
            original: first.seq(),
            previous: last.seq(),
            before: before.preview.clone(),
            settled: false,
            intent,
            reason: match intent {
                ChangeIntent::Correct => ReasonInput::default(),
                ChangeIntent::Cancel => ReasonInput {
                    preset: Some(ReasonPreset::Mistake),
                    text: "二重に登録した".into(),
                },
            },
        };
        let delta = change_delta(
            &before.preview,
            &calculate(form, &members()).unwrap(),
            intent,
        );
        let kind = ReceiptKind::Changed {
            target: Box::new(target),
            delta,
        };
        self.push(day, form, kind, before.recurring);
    }

    fn settle(&mut self, day: u64, id: &str) {
        let seq = self.seq();
        let plan = Plan::new(&BookId::parse("test").unwrap(), &members(), &self.events).unwrap();
        let settlement = Settlement {
            id: SettlementId::parse(id).unwrap(),
            confirmation: SessionId::from_bytes([9; 16]),
            actor: user(),
            at: noon(day),
            seq,
            plan,
        };
        self.events
            .push(LedgerEvent::of_settlement(seq, settlement).unwrap());
    }

    fn overview(&self, skips: Vec<BillingSkip>) -> Overview {
        Overview::new(self.events.clone(), skips).unwrap()
    }

    fn standing(&self, key: &str) -> Standing {
        self.overview(vec![])
            .record(&RecordKey::parse(key).unwrap())
            .unwrap()
            .standing()
    }
}

fn skip(day: u64, title: &str) -> BillingSkip {
    BillingSkip {
        after: None,
        order: 1,
        occurrence: month("2026-12"),
        title: title.into(),
        actor: user(),
        at: noon(day),
    }
}

fn name(row: &Row) -> String {
    let name = match &row.item {
        Item::Settlement(s) => s.id.as_str().into(),
        Item::Skip(s) => format!("請求なし {}", s.title),
        Item::Record(r) => match &r.latest().preview {
            Preview::Adjustment { .. } => "調整".into(),
            Preview::Expense { expense, .. } => format!(
                "{}{} {}",
                expense.title(),
                if r.is_cancelled() {
                    "（取消済み）"
                } else {
                    ""
                },
                expense.terms().amount().as_integer(),
            ),
        },
    };
    format!("{} {name}", row.day)
}

fn adjustment() -> RecordForm {
    RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: "100".into(),
            reason: "前の分".into(),
        },
        reference: None,
    })
}

/// 立替日と操作した日が違う立替、訂正、取消、定期支払い、精算、調整、請求なしを1つずつ持つ。
fn sample() -> Book {
    let mut book = Book::default();
    book.register(
        1,
        "gas-11",
        &expense("ガス代", "5000", "M-2", ""),
        Some(month("2026-11")),
    );
    book.settle(2, "S-1");
    book.register(
        10,
        "cake",
        &expense("ケーキ", "3520", "M-1", "2026-12-25"),
        None,
    );
    book.register(
        11,
        "pizza",
        &expense("Pizza", "2900", "M-2", "2026-12-03"),
        None,
    );
    book.register(
        12,
        "gas-12",
        &expense("ガス代", "6130", "M-2", ""),
        Some(month("2026-12")),
    );
    book.change(
        13,
        "cake",
        ChangeIntent::Correct,
        &expense("ケーキ", "3201", "M-1", "2026-12-12"),
    );
    book.change(
        14,
        "pizza",
        ChangeIntent::Cancel,
        &expense("Pizza", "2900", "M-2", "2026-12-03"),
    );
    book.register(15, "adjustment", &adjustment(), None);
    book
}

#[test]
fn 一覧は記録ごとに今の内容を1行にし_日付の新しい順に並べる() {
    let overview = sample().overview(vec![skip(12, "水道代")]);
    assert_eq!(
        overview.rows().iter().map(name).collect::<Vec<_>>(),
        [
            "2026-12-15 調整",
            // 同じ日付の中では、記録の新しい順。訂正しても、登録した順のまま。
            "2026-12-12 ガス代 6130",
            "2026-12-12 ケーキ 3201",
            "2026-12-12 請求なし 水道代",
            "2026-12-03 Pizza（取消済み） 2900",
            "2026-12-02 S-1",
            "2026-12-01 ガス代 5000",
        ]
    );
}

#[test]
fn 探すと条件をすべて満たす行だけが残り_有効な立替だけを合計する() {
    let overview = sample().overview(vec![skip(12, "水道代")]);
    let title = |t: &str| Search {
        title: Some(t.into()),
        ..Search::default()
    };
    let kind = |k| Search {
        kind: Some(k),
        ..Search::default()
    };
    for (search, found, count, sum) in [
        (Search::default(), 7, 3, "14331"),
        (title("ガス"), 2, 2, "11130"),
        (title("水道"), 1, 0, "0"),
        // 取り消した立替は、一覧には出すが合計には入れない。
        (title("pizza"), 1, 0, "0"),
        (title("家賃"), 0, 0, "0"),
        (kind(Kind::Recurring), 3, 2, "11130"),
        (kind(Kind::OtherExpense), 2, 1, "3201"),
        (kind(Kind::SettlementOrAdjustment), 2, 0, "0"),
        (
            Search {
                payer: Some(MemberId::parse("M-2").unwrap()),
                ..Search::default()
            },
            3,
            2,
            "11130",
        ),
        // 日付の範囲は、両端の日を含む。
        (
            Search {
                from: Some(on("2026-12-02")),
                to: Some(on("2026-12-12")),
                ..Search::default()
            },
            5,
            2,
            "9331",
        ),
        (
            Search {
                from: Some(on("2026-12-02")),
                ..title("ガス")
            },
            1,
            1,
            "6130",
        ),
    ] {
        let rows: Vec<_> = overview
            .rows()
            .iter()
            .filter(|row| search.matches(row))
            .collect();
        let (n, amount) = total(rows.iter().copied());
        assert_eq!(
            (rows.len(), n, amount.decimal_or_fraction().as_str()),
            (found, count, sum),
            "{search:?}"
        );
    }
}

#[test]
fn 精算した後に額が変わったときだけ_差額が次の精算に入る() {
    let settled = Standing::Settled(SettlementId::parse("S-1").unwrap());
    let mut book = Book::default();
    book.register(1, "cake", &expense("ケーキ", "3000", "M-1", ""), None);
    assert_eq!(book.standing("cake"), Standing::Open);
    book.settle(2, "S-1");
    assert_eq!(book.standing("cake"), settled);
    book.change(
        3,
        "cake",
        ChangeIntent::Correct,
        &expense("いちごのケーキ", "3000", "M-1", ""),
    );
    assert_eq!(book.standing("cake"), settled);
    book.change(
        4,
        "cake",
        ChangeIntent::Correct,
        &expense("いちごのケーキ", "2000", "M-1", ""),
    );
    assert_eq!(
        book.standing("cake"),
        Standing::DifferenceOpen(SettlementId::parse("S-1").unwrap())
    );
    book.settle(5, "S-2");
    assert_eq!(
        book.standing("cake"),
        Standing::Settled(SettlementId::parse("S-2").unwrap())
    );
}

#[test]
fn 額が動かない訂正だけが後の精算に入っても_額が動いた精算を示す() {
    let mut book = Book::default();
    book.register(1, "cake", &expense("ケーキ", "3000", "M-1", ""), None);
    book.settle(2, "S-1");
    let renamed = expense("いちごのケーキ", "3000", "M-1", "");
    book.change(3, "cake", ChangeIntent::Correct, &renamed);
    book.settle(4, "S-2");
    let standing = |id| SettlementId::parse(id).unwrap();
    assert_eq!(book.standing("cake"), Standing::Settled(standing("S-1")));
    book.change(5, "cake", ChangeIntent::Cancel, &renamed);
    assert_eq!(
        book.standing("cake"),
        Standing::DifferenceOpen(standing("S-1"))
    );
}

#[test]
fn 精算に入った記録は_後で立替日を直しても精算したときの日付のまま示す() {
    let mut book = Book::default();
    book.register(1, "cake", &expense("ケーキ", "3000", "M-1", ""), None);
    book.register(
        2,
        "pizza",
        &expense("Pizza", "2900", "M-2", "2026-12-05"),
        None,
    );
    book.settle(6, "S-1");
    book.change(
        7,
        "cake",
        ChangeIntent::Correct,
        &expense("ケーキ", "3000", "M-1", "2026-12-20"),
    );
    let overview = book.overview(vec![]);
    let included: Vec<_> = overview
        .settled_in(&SettlementId::parse("S-1").unwrap())
        .into_iter()
        .map(|(day, version)| (day, version.seq.get()))
        .collect();
    assert_eq!(included, [(on("2026-12-05"), 2), (on("2026-12-01"), 1)]);
}

#[test]
fn 定期支払いのこれまでの回は_取り消したものを除いて新しい順に出す() {
    let mut book = sample();
    book.register(
        16,
        "gas-10",
        &expense("ガス代", "4000", "M-2", ""),
        Some(month("2026-10")),
    );
    book.register(
        17,
        "gas-09",
        &expense("ガス代", "3000", "M-2", ""),
        Some(month("2026-09")),
    );
    book.change(
        18,
        "gas-09",
        ChangeIntent::Cancel,
        &expense("ガス代", "3000", "M-2", ""),
    );
    let overview = book.overview(vec![]);
    let of = |key: &str| {
        let record = overview.record(&RecordKey::parse(key).unwrap()).unwrap();
        overview
            .occurrences(record)
            .into_iter()
            .map(|p| {
                (
                    p.occurrence.month.to_string(),
                    p.record.as_str().to_string(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of("gas-11"),
        [
            ("2026-12", "gas-12"),
            ("2026-11", "gas-11"),
            ("2026-10", "gas-10")
        ]
        .map(|(m, k)| (m.to_string(), k.to_string()))
    );
    assert_eq!(of("cake"), []);
}
