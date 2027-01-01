//! 画面の試験で使う、立替と精算の例。
use roomshare_application::ids::{ChannelId, ConfirmationId, GuildId, SessionId};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::query::{HistoryPage, RecordDetail};
use roomshare_application::record::*;
use roomshare_application::settlement::{Plan, Settlement};
use roomshare_dialogue::record::{Definition, FormSession, Stage};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordKey, RecordNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, BookId, MemberId, SettlementId};
use roomshare_presentation::{error::Problem, history};
use serde_json::{json, Value};

pub fn members() -> Vec<Member> {
    [(1, "なつ"), (2, "たろう")]
        .into_iter()
        .map(|(n, name)| {
            Member::new(
                MemberId::parse(&format!("M-{n}")).unwrap(),
                roomshare_domain::member::DisplayName::parse(name).unwrap(),
                None,
                roomshare_domain::member::Participation::Active,
            )
        })
        .collect()
}
pub fn input(amount: &str) -> RecordForm {
    RecordForm::Expense(ExpenseForm {
        title: "牛乳".into(),
        amount: amount.into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    })
}
pub fn at() -> Timestamp {
    Timestamp::from_unix_millis(1000).unwrap()
}
pub fn by() -> Actor {
    Actor::Member(DiscordUserId::parse("1").unwrap())
}
pub fn receipt(input: &RecordForm, n: u64) -> Receipt {
    Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: RecordKey::parse(&format!("record{n}")).unwrap(),
            no: Some(RecordNo::new(n).unwrap()),
        },
        confirmation: ConfirmationId::restore(&format!("confirmation{n}")).unwrap(),
        preview: calculate(input, &members()).unwrap(),
        at: at(),
        delivery: Delivery::Sent,
    }
}
pub fn events(amount: &str, count: u64) -> Vec<LedgerEvent> {
    (1..=count)
        .map(|n| {
            LedgerEvent::of_record(EventSeq::new(n).unwrap(), by(), receipt(&input(amount), n))
                .unwrap()
        })
        .collect()
}
pub fn render_history(events: Vec<LedgerEvent>, page: usize) -> Result<Value, Problem> {
    history::accounting_history(&HistoryPage::new(events, vec![], page))
}
pub fn render_detail(events: &[LedgerEvent], record: &str, page: usize) -> Result<Value, Problem> {
    let key = RecordKey::parse(record).unwrap();
    history::expense_detail(&RecordDetail::find(events.to_vec(), Some(&key))?, page)
}
pub fn book() -> BookId {
    BookId::parse("book").unwrap()
}
pub fn plan(events: &[LedgerEvent]) -> Plan {
    Plan::new(&book(), &members(), events).unwrap()
}
pub fn settled(plan: Plan) -> Settlement {
    Settlement {
        id: SettlementId::parse("S-1").unwrap(),
        confirmation: SessionId::from_bytes([1; 16]),
        actor: DiscordUserId::parse("1").unwrap(),
        at: at(),
        seq: EventSeq::after(plan.through).unwrap(),
        plan,
    }
}
pub fn body(v: &Value) -> String {
    std::iter::once(v["content"].as_str().unwrap_or(""))
        .chain(
            v["embeds"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|e| e["description"].as_str()),
        )
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .into()
}
pub fn rows(v: &Value) -> Value {
    json!(v["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| json!([c["label"], c["style"]]))
            .collect::<Vec<_>>())
        .collect::<Vec<_>>())
}
pub fn changed(input: &RecordForm, intent: ChangeIntent) -> Receipt {
    let mut r = receipt(input, 1);
    let ch = Change {
        recurring: None,
        settled: false,
        record: r.record().clone(),
        no: r.no().unwrap(),
        original: EventSeq::new(1).unwrap(),
        previous: EventSeq::new(1).unwrap(),
        before: r.preview.clone(),
        intent,
        reason: ReasonInput {
            preset: (intent == ChangeIntent::Cancel).then_some(ReasonPreset::Mistake),
            text: "誤登録".into(),
        },
    };
    r.kind = ReceiptKind::Changed {
        delta: change_delta(&ch.before, &r.preview, intent),
        target: Box::new(ch),
    };
    r
}
pub fn plan_id() -> SessionId {
    SessionId::from_bytes([4; 16])
}
pub fn session(input: RecordForm) -> FormSession {
    FormSession {
        id: SessionId::from_bytes([2; 16]),
        guild: GuildId::parse("1").unwrap(),
        actor: DiscordUserId::parse("1").unwrap(),
        channel: ChannelId::parse("1").unwrap(),
        expires: at(),
        definition: Definition::V2,
        guard: None,
        members: members(),
        input,
        stage: Stage::Basic,
        allowed_splits: vec![SplitMethod::Share(ShareSplit::Equal)],
        change: None,
    }
}
