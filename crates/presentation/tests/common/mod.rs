#![allow(dead_code, reason = "結合テストごとに必要な共通ヘルパだけを呼び出す")]
use roomshare_application::draft::{ConfirmationId, DraftGuard, RequestKey};
use roomshare_application::error::invalid_data;
use roomshare_application::ledger::{self, LedgerEvent};
use roomshare_application::record::*;
use roomshare_application::settlement::{self, Plan};
use roomshare_domain::expense::ExpenseForm;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordKey, RecordNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;
use roomshare_domain::MemberId;
use roomshare_domain::{BookId, BookState, ExactAmount, RecordedEvent};
pub use roomshare_persistence::ledger::fixtures::EventRow as Event;
use roomshare_persistence::record::fixtures::{self as stored, ReceiptBody};

pub fn member(n: u64, name: &str) -> Member {
    Member::new(
        id(&format!("M-{n}")),
        roomshare_domain::member::DisplayName::parse(name).unwrap(),
        DiscordUserId::parse(&n.to_string()),
        roomshare_domain::member::Participation::Active,
    )
}
pub fn actor(id: &str) -> roomshare_domain::Actor {
    roomshare_domain::Actor::Member(DiscordUserId::parse(id).unwrap())
}
pub fn id(s: &str) -> MemberId {
    MemberId::parse(s).unwrap()
}
pub fn key(s: &str) -> RequestKey {
    RequestKey::parse(s).unwrap()
}
pub fn record(s: &str) -> RecordKey {
    RecordKey::parse(s).unwrap()
}
pub fn no(n: u64) -> RecordNo {
    RecordNo::new(n).unwrap()
}
pub fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}
pub fn guard(draft: &str, revision: u64) -> DraftGuard {
    DraftGuard::new(
        key(draft),
        roomshare_domain::revision::Revision::new(revision).unwrap(),
    )
}
pub fn cid(s: &str) -> ConfirmationId {
    ConfirmationId::restore(s).unwrap()
}
pub fn expense(f: impl FnOnce(&mut ExpenseForm)) -> RecordForm {
    let mut form = ExpenseForm {
        title: "牛乳".into(),
        amount: "1000".into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into(), "M-3".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    };
    f(&mut form);
    RecordForm::Expense(form)
}
pub fn form_of(input: &mut RecordForm) -> &mut ExpenseForm {
    match input {
        RecordForm::Expense(f) | RecordForm::Recurring(_, f) => f,
        RecordForm::Adjustment(_) => panic!("not an expense"),
    }
}
/// 受領の本文（保存形式）を読む。
pub fn body(e: &Event) -> ReceiptBody {
    serde_json::from_str(&e.body).unwrap()
}
/// 受領の本文（保存形式）を書く。
pub fn set_body(e: &mut Event, b: &ReceiptBody) {
    e.body = serde_json::to_string(b).unwrap();
}
/// 受領を本文にする。
pub fn json(r: &Receipt) -> String {
    stored::receipt_json(r).unwrap()
}

/// 台帳の行を読む試験の道具。行を保存層で読み、業務層の規則に渡す。
pub trait Row {
    fn decoded(&self) -> AppResult<LedgerEvent>;
    /// 受領（行と本文の食い違いも確かめる）。
    fn receipt(&self) -> AppResult<Receipt> {
        self.decoded()?.receipt().cloned().ok_or_else(invalid_data)
    }
    fn restore(&self) -> AppResult<RecordedEvent>;
}
impl Row for Event {
    fn decoded(&self) -> AppResult<LedgerEvent> {
        self.decode()
    }
    fn restore(&self) -> AppResult<RecordedEvent> {
        self.decode()?.restore(&book(&self.guild)?)
    }
}
pub fn book(guild: &str) -> AppResult<BookId> {
    BookId::parse(guild).map_err(|_| invalid_data())
}
/// 行の並びを読む（サーバーは "guild"）。
pub fn decode(rows: &[Event]) -> AppResult<Vec<LedgerEvent>> {
    decode_in("guild", rows)
}
fn decode_in(guild: &str, rows: &[Event]) -> AppResult<Vec<LedgerEvent>> {
    roomshare_persistence::ledger::fixtures::decode(guild, rows)
}
pub fn replay(guild: &str, members: &[Member], rows: &[Event]) -> AppResult<BookState> {
    ledger::replay(&book(guild)?, members, &decode_in(guild, rows)?)
}
pub fn plan(guild: &str, members: &[Member], rows: &[Event]) -> AppResult<Plan> {
    Plan::new(&book(guild)?, members, &decode_in(guild, rows)?)
}
pub fn checkpoint_balances(
    rows: &[Event],
) -> AppResult<std::collections::BTreeMap<MemberId, ExactAmount>> {
    let guild = rows.first().map_or("guild", |r| r.guild.as_str());
    settlement::checkpoint_balances(&book(guild)?, &decode_in(guild, rows)?)
}
pub fn balances_from_checkpoint(
    rows: &[Event],
    through: roomshare_domain::revision::EventSeq,
    carry: &[(MemberId, ExactAmount)],
) -> AppResult<std::collections::BTreeMap<MemberId, ExactAmount>> {
    let guild = rows.first().map_or("guild", |r| r.guild.as_str());
    settlement::balances_from_checkpoint(&book(guild)?, &decode_in(guild, rows)?, through, carry)
}
/// 試験で記録する人。
pub const ACTOR: &str = "1001";
