//! 精算の手順を、記憶の中の保存先で確かめる。
#![allow(
    clippy::wildcard_enum_match_arm,
    reason = "試験では期待しない画面を中身付きで落とす"
)]
use super::*;
use crate::draft::{ConfirmationId, DraftGuard, RequestKey};
use crate::error::BotError;
use crate::ids::MessageId;
use crate::post::{Attempts, Claim, PostState};
use crate::record::{calculate, Delivery, Receipt, ReceiptKind, RecordForm};
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::{RecordKey, RecordNo};
use roomshare_domain::revision::{EventSeq, Revision};
use roomshare_domain::settlement::SettlementStatus;
use roomshare_domain::{MemberId, SettlementId};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("the in-memory store never waits"),
    }
}

fn member(n: u64) -> Member {
    Member::new(
        MemberId::parse(&format!("M-{n}")).unwrap(),
        roomshare_domain::member::DisplayName::parse(&format!("人{n}")).unwrap(),
        DiscordUserId::parse(&n.to_string()),
        roomshare_domain::member::Participation::Active,
    )
}
fn actor(n: u64) -> DiscordUserId {
    DiscordUserId::parse(&format!("100{n}")).unwrap()
}
fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}
fn sid(n: u8) -> SessionId {
    SessionId::from_bytes([n; 16])
}

/// 立替（M-1 が払い、M-1 と M-2 で分ける）の記録。
fn expense(seq: u64, amount: &str, members: &[Member]) -> LedgerEvent {
    let input = RecordForm::Expense(ExpenseForm {
        title: "牛乳".into(),
        amount: amount.into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    });
    let receipt = Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: RecordKey::parse(&format!("expense-{seq}")).unwrap(),
            no: RecordNo::new(seq),
        },
        confirmation: ConfirmationId::restore(&format!("op-{seq}")).unwrap(),
        guard: Some(DraftGuard::new(
            RequestKey::parse("d").unwrap(),
            Revision::new(1).unwrap(),
        )),
        preview: calculate(&input, members).unwrap(),
        at: at(1000 + seq),
        delivery: Delivery::Pending,
    };
    LedgerEvent::of_record(EventSeq::new(seq).unwrap(), actor(1), receipt).unwrap()
}

struct Saved {
    owner: DiscordUserId,
    status: SettlementStatus,
    expires: Timestamp,
    plan: Plan,
}

/// 記憶の中の保存先。確定は、SQL のトリガーと同じく台帳に精算を足す。
struct Memory {
    actor: DiscordUserId,
    members: Vec<Member>,
    events: RefCell<Vec<LedgerEvent>>,
    plans: RefCell<BTreeMap<SessionId, Saved>>,
    settlements: RefCell<BTreeMap<SessionId, Settlement>>,
    posts: RefCell<BTreeMap<SessionId, PostState>>,
    /// 確定の書き込みを失敗させる。
    fail_commit: Cell<bool>,
}

impl Memory {
    fn new(events: Vec<LedgerEvent>) -> Self {
        Self {
            actor: actor(1),
            members: vec![member(1), member(2)],
            events: RefCell::new(events),
            plans: RefCell::default(),
            settlements: RefCell::default(),
            posts: RefCell::default(),
            fail_commit: Cell::new(false),
        }
    }
}

impl SettlementStore for Memory {
    fn book(&self) -> AppResult<BookId> {
        Ok(BookId::parse("guild").unwrap())
    }
    async fn members(&self) -> AppResult<PlanMembers> {
        Ok(PlanMembers {
            members: self.members.clone(),
            version: 0,
        })
    }
    async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        Ok(self.events.borrow().clone())
    }
    async fn saved_plan(&self, id: &SessionId) -> AppResult<Option<SavedPlan>> {
        Ok(self
            .plans
            .borrow()
            .get(id)
            .filter(|s| s.owner == self.actor)
            .map(|s| SavedPlan {
                id: id.clone(),
                rules: SettlementConfirmation::restore(s.owner, s.status, s.expires),
                plan: s.plan.clone(),
            }))
    }
    async fn put_plan(
        &self,
        id: &SessionId,
        plan: &Plan,
        _roster_version: u64,
        expires: Timestamp,
    ) -> AppResult<()> {
        self.plans.borrow_mut().entry(id.clone()).or_insert(Saved {
            owner: self.actor,
            status: SettlementStatus::Pending,
            expires,
            plan: plan.clone(),
        });
        Ok(())
    }
    async fn settlement(&self, id: &SessionId) -> AppResult<Option<Settlement>> {
        Ok(self.settlements.borrow().get(id).cloned())
    }
    async fn discard(&self, id: &SessionId) -> AppResult<()> {
        if let Some(s) = self.plans.borrow_mut().get_mut(id) {
            if s.owner == self.actor && s.status == SettlementStatus::Pending {
                s.status = SettlementStatus::Discarded;
            }
        }
        Ok(())
    }
    async fn commit(&self, id: &SessionId, at: Timestamp) -> AppResult<bool> {
        if self.fail_commit.get() {
            return Ok(false);
        }
        let mut plans = self.plans.borrow_mut();
        let Some(saved) = plans.get_mut(id) else {
            return Ok(true);
        };
        saved.status = SettlementStatus::Committed;
        let seq = EventSeq::after(saved.plan.through).unwrap();
        let number = self.settlements.borrow().len() + 1;
        let s = Settlement {
            id: SettlementId::parse(&format!("S-{number}")).unwrap(),
            confirmation: id.clone(),
            actor: self.actor,
            at,
            seq,
            plan: saved.plan.clone(),
        };
        self.events
            .borrow_mut()
            .push(LedgerEvent::of_settlement(seq, s.clone()).unwrap());
        self.settlements.borrow_mut().insert(id.clone(), s);
        self.posts.borrow_mut().insert(
            id.clone(),
            PostState {
                delivery: Delivery::Pending,
                attempts: None,
            },
        );
        Ok(true)
    }
    async fn post_state(&self, id: &SessionId) -> AppResult<PostState> {
        self.posts
            .borrow()
            .get(id)
            .copied()
            .ok_or(AppError::Storage(StorageError::InvalidData))
    }
    async fn claim_post(&self, id: &SessionId, claim: &Claim) -> AppResult<bool> {
        let mut posts = self.posts.borrow_mut();
        let Some(state) = posts.get_mut(id) else {
            return Ok(false);
        };
        if state.delivery == Delivery::Sent || state.attempts.map(|a| a.last) != claim.seen() {
            return Ok(false);
        }
        *state = PostState {
            delivery: Delivery::Sending,
            attempts: Some(Attempts {
                first: state.attempts.map_or(claim.at(), |a| a.first),
                last: claim.at(),
            }),
        };
        Ok(true)
    }
    async fn posted(&self, id: &SessionId, outcome: PostOutcome) -> AppResult<()> {
        if let Some(state) = self.posts.borrow_mut().get_mut(id) {
            state.delivery = match outcome {
                PostOutcome::Sent { .. } => Delivery::Sent,
                PostOutcome::Failed => Delivery::Failed,
            };
        }
        Ok(())
    }
}

struct Clock {
    now: Cell<u64>,
    next: Cell<u8>,
    fail_at: Cell<Option<u8>>,
}

impl SettlementRuntime for Clock {
    fn now(&self) -> AppResult<Timestamp> {
        Ok(at(self.now.get()))
    }
    fn fresh_plan(&self) -> Result<SessionId, IdUnavailable> {
        let n = self.next.get();
        self.next.set(n + 1);
        if self.fail_at.get() == Some(n) {
            return Err(IdUnavailable);
        }
        Ok(sid(n))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Problem {
    App(AppError),
    NoRender,
    NoToken,
}
impl From<AppError> for Problem {
    fn from(e: AppError) -> Self {
        Self::App(e)
    }
}

enum PostProblem {
    ChannelDenied,
    RenderFailed,
    TokenUnavailable,
}
impl From<PostProblem> for Problem {
    fn from(e: PostProblem) -> Self {
        match e {
            PostProblem::ChannelDenied => Self::App(AppError::Bot(BotError::InvalidSettings)),
            PostProblem::RenderFailed => Self::NoRender,
            PostProblem::TokenUnavailable => Self::NoToken,
        }
    }
}

#[derive(Default)]
struct Poster {
    no_channel: Cell<bool>,
    no_render: Cell<bool>,
    no_token: Cell<bool>,
    no_answer: Cell<bool>,
    sent: RefCell<Vec<String>>,
}

impl SettlementPublisher for Poster {
    type Error = PostProblem;
    type Post = String;
    async fn check_posting(&self) -> Result<(), PostProblem> {
        if self.no_channel.get() {
            return Err(PostProblem::ChannelDenied);
        }
        Ok(())
    }
    fn prepare(&self, s: &Settlement, late: bool) -> Result<String, PostProblem> {
        if self.no_render.get() {
            return Err(PostProblem::RenderFailed);
        }
        if self.no_token.get() {
            return Err(PostProblem::TokenUnavailable);
        }
        let mark = if late { "遅れて投稿 " } else { "" };
        Ok(format!("{mark}{}", s.id.as_str()))
    }
    async fn send(&self, post: String) -> SendResult {
        self.sent.borrow_mut().push(post);
        if self.no_answer.get() {
            return SendResult::Unknown;
        }
        SendResult::Answered(PostOutcome::Sent {
            message_id: Some(MessageId::parse("400000000000000001").unwrap()),
        })
    }
}

struct World {
    store: Memory,
    clock: Clock,
    poster: Poster,
}

impl World {
    fn new(events: Vec<LedgerEvent>) -> Self {
        Self {
            store: Memory::new(events),
            clock: Clock {
                now: Cell::new(5000),
                next: Cell::new(1),
                fail_at: Cell::new(None),
            },
            poster: Poster::default(),
        }
    }
    fn with_expense() -> Self {
        Self::new(vec![expense(1, "1201", &[member(1), member(2)])])
    }
    fn flow(&self) -> Settlements<'_, Memory, Clock, Poster, Problem> {
        Settlements::new(&self.store, &self.clock, &self.poster, self.store.actor)
    }
    fn start(&self) -> SessionId {
        match block_on(self.flow().start()).unwrap() {
            SettlementScreen::Preview { id, .. } => id,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn 案を出すと保留中の確認を10分の期限で保存し_案の画面を出す() {
    let w = World::with_expense();
    let id = w.start();
    let plans = w.store.plans.borrow();
    let saved = &plans[&id];
    assert_eq!(saved.status, SettlementStatus::Pending);
    assert_eq!(saved.expires, at(5000 + 600_000));
    assert_eq!(saved.plan.targets, [EventSeq::new(1).unwrap()]);
}

#[test]
fn 案は出した人が期限内にだけ見られ_知らない画面は出さない() {
    let mut w = World::with_expense();
    let id = w.start();
    let view = |w: &World, v| block_on(w.flow().view(&id, v, 0));
    assert!(matches!(
        view(&w, Some(PlanView::Targets)),
        Ok(Some(SettlementScreen::Targets { .. }))
    ));
    assert_eq!(view(&w, None), Ok(None));
    w.clock.now.set(5000 + 600_000);
    assert_eq!(
        view(&w, Some(PlanView::Preview)),
        Err(Problem::App(AppError::Settlement(
            SettlementError::Unavailable
        )))
    );
    w.clock.now.set(5000);
    w.store.actor = actor(2);
    assert_eq!(
        view(&w, None),
        Err(Problem::App(AppError::Settlement(
            SettlementError::Unavailable
        )))
    );
}

#[test]
fn 確定すると精算を台帳に入れて一度だけ投稿し_やり直しは同じ精算を出す() {
    let w = World::with_expense();
    let id = w.start();
    let screen = block_on(w.flow().confirm(&id)).unwrap();
    match screen {
        SettlementScreen::Result {
            settlement, post, ..
        } => {
            assert_eq!(settlement.id.as_str(), "S-1");
            assert_eq!(post, Delivery::Sent);
        }
        other => panic!("{other:?}"),
    }
    // やり直しでは、公開する場所を確かめ直さず、投稿もしない。
    w.poster.no_channel.set(true);
    assert!(matches!(
        block_on(w.flow().confirm(&id)),
        Ok(SettlementScreen::Result { .. })
    ));
    assert_eq!(*w.poster.sent.borrow(), ["S-1"]);
}

#[test]
fn ほかの人は確定した精算をやり直せないが_見ることはできる() {
    let mut w = World::with_expense();
    let id = w.start();
    block_on(w.flow().confirm(&id)).unwrap();
    w.store.actor = actor(2);
    assert_eq!(
        block_on(w.flow().confirm(&id)),
        Err(Problem::App(AppError::InteractionUnavailable))
    );
    assert!(matches!(
        block_on(w.flow().result(&id, 1)),
        Ok(SettlementScreen::Result { page: 1, .. })
    ));
}

#[test]
fn 確定の前に公開する場所と案を確かめる() {
    let w = World::with_expense();
    let id = w.start();
    w.poster.no_channel.set(true);
    assert_eq!(
        block_on(w.flow().confirm(&id)),
        Err(Problem::App(AppError::Bot(BotError::InvalidSettings)))
    );
    w.poster.no_channel.set(false);
    // 案を出したあとに記録が増えた。
    w.store
        .events
        .borrow_mut()
        .push(expense(2, "1", &[member(1), member(2)]));
    assert_eq!(
        block_on(w.flow().confirm(&id)),
        Err(Problem::App(AppError::Settlement(SettlementError::Stale)))
    );
    // 精算する記録がない案は確定しない。
    let empty = World::new(vec![]);
    let id = empty.start();
    assert_eq!(
        block_on(empty.flow().confirm(&id)),
        Err(Problem::App(AppError::Settlement(SettlementError::Empty)))
    );
    assert!(empty.store.settlements.borrow().is_empty());
}

#[test]
fn 書き込みに失敗したら_台帳が変わったか書けたかわからないかを答える() {
    let w = World::with_expense();
    let id = w.start();
    w.store.fail_commit.set(true);
    assert_eq!(
        block_on(w.flow().confirm(&id)),
        Err(Problem::App(AppError::Storage(StorageError::WriteUnknown)))
    );
    assert!(w.poster.sent.borrow().is_empty());
}

#[test]
fn 投稿の中身か送り先がそろわなければ送る役を取らず_そろえば一度だけ送る() {
    let w = World::with_expense();
    let id = w.start();
    w.poster.no_render.set(true);
    assert_eq!(block_on(w.flow().confirm(&id)), Err(Problem::NoRender));
    assert_eq!(w.store.posts.borrow()[&id].delivery, Delivery::Pending);
    w.poster.no_render.set(false);
    w.poster.no_token.set(true);
    assert_eq!(block_on(w.flow().confirm(&id)), Err(Problem::NoToken));
    assert_eq!(w.store.posts.borrow()[&id].delivery, Delivery::Pending);
    w.poster.no_token.set(false);
    for _ in 0..2 {
        match block_on(w.flow().confirm(&id)).unwrap() {
            SettlementScreen::Result { post, .. } => assert_eq!(post, Delivery::Sent),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(*w.poster.sent.borrow(), ["S-1"]);
}

#[test]
fn 投稿の応答がなければ_確定した精算を示し_1分以内は二度送らず_その後は送り直す() {
    let w = World::with_expense();
    let id = w.start();
    w.poster.no_answer.set(true);
    for _ in 0..2 {
        match block_on(w.flow().confirm(&id)).unwrap() {
            SettlementScreen::Result {
                settlement, post, ..
            } => assert_eq!((settlement.id.as_str(), post), ("S-1", Delivery::Sending)),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(*w.poster.sent.borrow(), ["S-1"]);
    // 1分たてば送り直し、1時間たっていれば遅れたと示す。
    w.clock.now.set(5000 + 60_000);
    block_on(w.flow().confirm(&id)).unwrap();
    w.poster.no_answer.set(false);
    w.clock.now.set(5000 + 3_600_000);
    for _ in 0..2 {
        block_on(w.flow().confirm(&id)).unwrap();
    }
    assert_eq!(*w.poster.sent.borrow(), ["S-1", "S-1", "遅れて投稿 S-1"]);
}

#[test]
fn 破棄と計算し直し() {
    let w = World::with_expense();
    let id = w.start();
    assert_eq!(
        block_on(w.flow().discard(&id)),
        Ok(SettlementScreen::Discarded)
    );
    assert_eq!(
        w.store.plans.borrow()[&id].status,
        SettlementStatus::Discarded
    );
    // 破棄した案は確定しない。
    assert_eq!(
        block_on(w.flow().confirm(&id)),
        Err(Problem::App(AppError::Settlement(
            SettlementError::Unavailable
        )))
    );
    // 計算し直すと、新しい名前の案を出す。
    match block_on(w.flow().recalculate(&id)).unwrap() {
        SettlementScreen::Preview { id: next, .. } => assert_ne!(next, id),
        other => panic!("{other:?}"),
    }
    // 確定済みの案を計算し直そうとしたら、確定した精算を出す。
    let next = w.start();
    block_on(w.flow().confirm(&next)).unwrap();
    assert!(matches!(
        block_on(w.flow().recalculate(&next)),
        Ok(SettlementScreen::Result { .. })
    ));
    // ほかの人の案は閉じられない。
    let mut w = w;
    w.store.actor = actor(2);
    assert_eq!(
        block_on(w.flow().discard(&next)),
        Err(Problem::App(AppError::Settlement(
            SettlementError::Unavailable
        )))
    );
}

#[test]
fn 精算案のidを発行できなければ確認を保存しない() {
    let w = World::with_expense();
    w.clock.fail_at.set(Some(1));
    assert_eq!(
        block_on(w.flow().start()),
        Err(Problem::App(AppError::IdUnavailable))
    );
    assert_eq!(w.store.plans.borrow().len(), 0);
}
