use super::*;
use crate::billing::{occurrence_now, BillingInput, BillingKind};
use crate::ids::ConfirmationId;
use crate::ledger::LedgerEvent;
use crate::record::{
    calculate, change_delta, Change, Delivery, Member, ReasonInput, Receipt, ReceiptKind,
    RecordForm,
};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordKey, RecordNo};
use roomshare_domain::member::{DiscordUserId, DisplayName, Participation};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::MemberId;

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

fn month(text: &str) -> BillingMonth {
    BillingMonth::parse(text).unwrap()
}

/// 2026/12/22 の正午（JST）。
fn now() -> Timestamp {
    Timestamp::from_unix_millis(20_809 * 86_400_000 + 3 * 3_600_000).unwrap()
}

fn form(title: &str, amount: &str) -> ExpenseForm {
    ExpenseForm {
        title: title.into(),
        amount: amount.into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    }
}

/// 毎月20日か25日に動く設定。`kind` が固定型なら 1000 円。
fn plan(no: u64, kind: BillingKind, title: &str, interval: &str, day: &str) -> Plan {
    let amount = match kind {
        BillingKind::Fixed => "1000",
        BillingKind::Variable => "",
    };
    let input = BillingInput {
        kind,
        expense: form(title, amount),
        interval: interval.into(),
        first_month: "2026-09".into(),
        first_run: format!("2026-09-{day}"),
    };
    Plan {
        rule: BillingRule {
            no: BillingRuleNo::new(no).unwrap(),
            terms: input.validate(&members()).unwrap(),
            ending: None,
        },
        existing: vec![],
    }
}

#[derive(Default)]
struct Book {
    events: Vec<LedgerEvent>,
    skips: Vec<BillingSkip>,
}

impl Book {
    fn push(&mut self, of: BillingOccurrence, kind: ReceiptKind, amount: &str) {
        let seq = EventSeq::after(self.events.last().map(LedgerEvent::seq)).unwrap();
        let receipt = Receipt {
            recurring: Some(of),
            kind,
            confirmation: ConfirmationId::restore(&format!("c-{}", seq.get())).unwrap(),
            preview: calculate(&RecordForm::Expense(form("費目", amount)), &members()).unwrap(),
            at: now(),
            delivery: Delivery::Sent,
        };
        let user = DiscordUserId::parse("1").unwrap();
        self.events
            .push(LedgerEvent::of_record(seq, user, receipt).unwrap());
    }

    fn register(&mut self, plan: &Plan, at: &str, amount: &str) {
        let seq = EventSeq::after(self.events.last().map(LedgerEvent::seq)).unwrap();
        let kind = ReceiptKind::Registered {
            record: RecordKey::parse(&format!("r{}", seq.get())).unwrap(),
            no: RecordNo::new(seq.get()),
        };
        self.push(plan.rule.occurrence(month(at)).unwrap(), kind, amount);
    }

    /// 最後に登録した立替を取り消す。
    fn cancel_last(&mut self, preset: ReasonPreset) {
        let last = self.events.last().unwrap();
        let before = last.receipt().unwrap().clone();
        let RecordForm::Expense(input) = before.preview.input() else {
            panic!("立替だけを登録する");
        };
        let kind = ReceiptKind::Changed {
            delta: change_delta(&before.preview, &before.preview, ChangeIntent::Cancel),
            target: Box::new(Change {
                recurring: before.recurring,
                record: before.record().clone(),
                no: before.no().unwrap(),
                original: last.seq(),
                previous: last.seq(),
                before: before.preview.clone(),
                settled: false,
                intent: ChangeIntent::Cancel,
                reason: ReasonInput {
                    preset: Some(preset),
                    text: "理由".into(),
                },
            }),
        };
        self.push(before.recurring.unwrap(), kind, &input.amount);
    }

    fn skip(&mut self, plan: &Plan, at: &str) {
        self.skips.push(BillingSkip {
            after: self.events.last().map(LedgerEvent::seq),
            order: u64::try_from(self.skips.len() + 1).unwrap(),
            occurrence: plan.rule.occurrence(month(at)).unwrap(),
            title: "費目".into(),
            actor: DiscordUserId::parse("1").unwrap(),
            at: now(),
        });
    }
}

fn show(cell: &Option<Occurrence<'_>>) -> String {
    let Some(occurrence) = cell else {
        return "－".into();
    };
    let status = match occurrence.status {
        Status::Scheduled => "予定".into(),
        Status::Waiting => "金額待ち".into(),
        Status::Registered(_) => occurrence.amount().unwrap().decimal_or_fraction(),
        Status::NoCharge => "請求なし".into(),
        Status::Cancelled => "取消済み".into(),
        Status::Closed => "終了".into(),
    };
    format!("{}:{status}", occurrence.id.month.month())
}

fn table(plans: &[Plan], book: Book) -> Vec<String> {
    let overview = Overview::new(book.events, book.skips).unwrap();
    let billings = Billings {
        plans,
        overview: &overview,
        now: now(),
    };
    billings
        .rows(&columns(month("2026-12")).unwrap())
        .unwrap()
        .iter()
        .map(|row| row.cells.iter().map(show).collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn 表は8月から1月までを並べ_回ごとの今の状態を示す() {
    let fixed = plan(1, BillingKind::Fixed, "家賃", "1", "25");
    let variable = plan(2, BillingKind::Variable, "電気代", "1", "20");
    let bimonthly = plan(3, BillingKind::Variable, "水道代", "2", "20");
    let mut book = Book::default();
    book.register(&fixed, "2026-09", "1000");
    book.register(&fixed, "2026-10", "1000");
    book.cancel_last(ReasonPreset::NoCharge);
    book.register(&fixed, "2026-11", "1000");
    book.cancel_last(ReasonPreset::Mistake);
    // 取り消した回を登録し直したら、新しい立替を示す。
    book.register(&variable, "2026-09", "800");
    book.cancel_last(ReasonPreset::Mistake);
    book.register(&variable, "2026-09", "900");
    book.skip(&variable, "2026-10");
    book.register(&bimonthly, "2026-09", "5000");
    assert_eq!(
        table(&[fixed, variable, bimonthly], book),
        [
            "－ 9:1000 10:請求なし 11:取消済み 12:予定 1:予定",
            "－ 9:900 10:請求なし 11:金額待ち 12:金額待ち 1:予定",
            // 2か月分をまとめた回は、含む月の両方に入る。
            "－ 9:5000 9:5000 11:金額待ち 11:金額待ち 1:予定",
        ]
    );
}

#[test]
fn 終了した設定は_終わりより後に残った回だけを示し_登録できないと分かる() {
    let ended = |no, title| {
        let mut plan = plan(no, BillingKind::Variable, title, "1", "20");
        plan.rule.ending = Some(month("2026-09"));
        plan
    };
    let mut kept = ended(1, "電気代");
    kept.existing = vec![month("2026-09"), month("2026-10")];
    let old = ended(2, "ガス代");
    let mut book = Book::default();
    book.register(&kept, "2026-09", "900");
    book.register(&kept, "2026-11", "700");
    book.skip(&old, "2026-09");
    assert_eq!(
        table(&[kept, old], book),
        ["－ 9:900 10:終了 11:700 － －", "－ 9:請求なし － － － －"]
    );
}

#[test]
fn 合計はその月から始まる回だけを足す() {
    let fixed = plan(1, BillingKind::Fixed, "家賃", "1", "25");
    let bimonthly = plan(2, BillingKind::Variable, "水道代", "2", "20");
    let plans = [fixed, bimonthly];
    let mut book = Book::default();
    book.register(&plans[0], "2026-09", "1000");
    book.register(&plans[0], "2026-10", "1000");
    book.register(&plans[1], "2026-09", "5000");
    let overview = Overview::new(book.events, vec![]).unwrap();
    let billings = Billings {
        plans: &plans,
        overview: &overview,
        now: now(),
    };
    let columns = columns(month("2026-12")).unwrap();
    let rows = billings.rows(&columns).unwrap();
    let totals: Vec<_> = columns
        .iter()
        .enumerate()
        .map(|(at, month)| total(&rows, at, *month).decimal_or_fraction())
        .collect();
    assert_eq!(totals, ["0", "6000", "1000", "0", "0", "0"]);
}

#[test]
fn 金額待ちは変動型の予定日が来た回だけで_次の予定は終了までに限る() {
    let fixed = plan(1, BillingKind::Fixed, "家賃", "1", "25");
    let variable = plan(2, BillingKind::Variable, "電気代", "1", "20");
    let mut ended = plan(3, BillingKind::Variable, "ガス代", "1", "20");
    ended.rule.ending = Some(month("2026-10"));
    let plans = [fixed, variable, ended];
    let mut book = Book::default();
    book.register(&plans[1], "2026-09", "900");
    book.skip(&plans[1], "2026-10");
    book.register(&plans[1], "2026-11", "900");
    book.register(&plans[2], "2026-09", "900");
    let overview = Overview::new(book.events, book.skips).unwrap();
    let billings = Billings {
        plans: &plans,
        overview: &overview,
        now: now(),
    };
    let waiting: Vec<_> = billings
        .waiting()
        .unwrap()
        .into_iter()
        .map(|(plan, occurrence)| (plan.rule.no.get(), occurrence.id.month.to_string()))
        .collect();
    assert_eq!(waiting, [(2, "2026-12".into()), (3, "2026-10".into())]);
    let next: Vec<_> = plans
        .iter()
        .map(|plan| billings.next(plan).unwrap().map(|o| o.month.to_string()))
        .collect();
    assert_eq!(next, [Some("2026-12".into()), Some("2027-01".into()), None]);
}

#[test]
fn 請求なしと取消の後に登録し直した回は_最後の操作で今の状態が決まる() {
    let variable = plan(1, BillingKind::Variable, "電気代", "1", "20");
    let occurrence = |book: &Book| {
        let now = occurrence_now(
            &book.events,
            &book.skips,
            variable.rule.no,
            month("2026-11"),
        );
        let table = table(
            std::slice::from_ref(&variable),
            Book {
                events: book.events.clone(),
                skips: book.skips.clone(),
            },
        );
        let cell = table[0].split(' ').nth(3).unwrap().to_owned();
        (now.state, now.skip.is_some(), cell)
    };
    let mut book = Book::default();
    book.skip(&variable, "2026-11");
    assert_eq!(
        occurrence(&book),
        (OccurrenceState::NoCharge, true, "11:請求なし".into())
    );
    book.register(&variable, "2026-11", "900");
    assert_eq!(
        occurrence(&book),
        (OccurrenceState::Registered, false, "11:900".into())
    );
    book.cancel_last(ReasonPreset::Mistake);
    assert_eq!(
        occurrence(&book),
        (OccurrenceState::Cancelled, false, "11:取消済み".into())
    );
    book.skip(&variable, "2026-11");
    assert_eq!(
        occurrence(&book),
        (OccurrenceState::NoCharge, true, "11:請求なし".into())
    );
}
