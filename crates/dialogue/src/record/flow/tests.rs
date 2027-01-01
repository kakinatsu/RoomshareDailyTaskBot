//! 手順を、記憶の中の保存先で確かめる。
#![allow(
    clippy::wildcard_enum_match_arm,
    reason = "試験では期待しない画面を中身付きで落とす"
)]
use super::*;
use crate::draft::ConfirmationStatus;
use roomshare_application::error::AdjustmentError;
use roomshare_application::record::{AdjustmentDraft, Delivery, ReferenceTarget};
use roomshare_domain::adjustment::AdjustmentForm;
use roomshare_domain::expense::{ExpenseForm, ExpenseInputError, ShareSplit};
use roomshare_domain::ledger::RecordNo;
use roomshare_domain::MemberId;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// 保存先も画面の側も待たないので、1 回で終わる。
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
fn key(s: &str) -> RequestKey {
    RequestKey::parse(s).unwrap()
}
fn record(s: &str) -> RecordKey {
    RecordKey::parse(s).unwrap()
}
fn seq(n: u64) -> EventSeq {
    EventSeq::new(n).unwrap()
}
fn expense(amount: &str) -> RecordForm {
    RecordForm::Expense(ExpenseForm {
        title: "牛乳".into(),
        amount: amount.into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    })
}
fn adjustment(amount: &str) -> RecordForm {
    RecordForm::Adjustment(AdjustmentDraft {
        form: AdjustmentForm {
            increase: "M-1".into(),
            decrease: "M-2".into(),
            amount: amount.into(),
            reason: "貸し借り".into(),
        },
        reference: None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    App(AppError),
    /// フォームが画面に収まらない。
    TooLarge,
    /// 公開する場所が使えない。
    NoChannel,
    NoDelivery,
}
impl From<AppError> for Problem {
    fn from(e: AppError) -> Self {
        Self::App(e)
    }
}
fn app_err(e: impl Into<AppError>) -> Problem {
    Problem::App(e.into())
}

struct Ledger {
    appendable: bool,
    heads: BTreeMap<String, EventSeq>,
}
impl History for Ledger {
    fn check_append(&self, _: &Receipt) -> AppResult<()> {
        if self.appendable {
            Ok(())
        } else {
            Err(AppError::Adjustment(AdjustmentError::Shape))
        }
    }
    fn head(&self, record: &RecordKey) -> Option<EventSeq> {
        self.heads.get(record.as_str()).copied()
    }
}

/// 記憶の中の保存先。下書きの状態は丸ごと持つ（D1 は要る行だけを読むが、手順から見た結果は同じ）。
struct Memory {
    members: RefCell<Vec<Member>>,
    drafts: RefCell<Drafts>,
    sessions: RefCell<BTreeMap<String, FormSession>>,
    appendable: Cell<bool>,
    heads: RefCell<BTreeMap<String, EventSeq>>,
    settled: Cell<bool>,
    target: RefCell<Option<Change>>,
    writes: Cell<u32>,
}
impl Default for Memory {
    fn default() -> Self {
        Self {
            members: RefCell::new(vec![member(1), member(2)]),
            drafts: RefCell::default(),
            sessions: RefCell::default(),
            appendable: Cell::new(true),
            heads: RefCell::default(),
            settled: Cell::new(false),
            target: RefCell::default(),
            writes: Cell::new(0),
        }
    }
}

impl RecordStore for Memory {
    type History = Ledger;

    async fn members(&self) -> AppResult<Vec<Member>> {
        Ok(self.members.borrow().clone())
    }
    async fn stored_draft(&self) -> AppResult<Option<Draft>> {
        Ok(self.drafts.borrow().workspace().draft().cloned())
    }
    async fn adopted(&self, session: &RequestKey) -> AppResult<Option<Draft>> {
        Ok(self
            .drafts
            .borrow()
            .workspace()
            .adopted()
            .find(|(k, _)| *k == session)
            .map(|(_, d)| d.clone()))
    }
    async fn receipt(&self, id: &str) -> AppResult<Option<Receipt>> {
        Ok(self
            .drafts
            .borrow()
            .workspace()
            .receipts()
            .find(|(k, _, _)| k.as_str() == id)
            .map(|(_, _, r)| r.clone()))
    }
    async fn receipt_for(&self, guard: &DraftGuard) -> AppResult<Option<Receipt>> {
        Ok(self
            .drafts
            .borrow()
            .workspace()
            .receipts()
            .find(|(_, g, _)| *g == guard)
            .map(|(_, _, r)| r.clone()))
    }
    async fn operation_guard(&self, id: &str) -> AppResult<Option<DraftGuard>> {
        Ok(self
            .drafts
            .borrow()
            .workspace()
            .confirmations()
            .find(|c| c.id().as_str() == id)
            .map(|c| c.guard().clone()))
    }
    async fn operation(&self, id: &str) -> AppResult<Option<Operation>> {
        let drafts = self.drafts.borrow();
        let w = drafts.workspace();
        let Some(c) = w.confirmations().find(|c| c.id().as_str() == id) else {
            return Ok(None);
        };
        let done = w.receipts().any(|(k, _, _)| k.as_str() == id);
        Ok(Some(match c.status() {
            ConfirmationStatus::Pending if !done => Operation::Pending(c.clone()),
            ConfirmationStatus::Pending | ConfirmationStatus::Failed => Operation::Closed,
        }))
    }
    async fn put_cancellation(&self, c: &Confirmation) -> AppResult<()> {
        let mut w = self.drafts.borrow().workspace().clone();
        if !w.confirmations().any(|o| o.id() == c.id()) {
            w.restore_confirmation(c.clone());
        }
        *self.drafts.borrow_mut() = Drafts::from(w);
        Ok(())
    }
    async fn update<T>(
        &self,
        _: Lookup<'_>,
        mut f: impl FnMut(&mut Drafts) -> AppResult<T>,
    ) -> AppResult<T> {
        self.writes.set(self.writes.get() + 1);
        f(&mut self.drafts.borrow_mut())
    }
    async fn session(&self, id: &SessionId) -> AppResult<FormSession> {
        self.sessions
            .borrow()
            .get(id.as_str())
            .cloned()
            .ok_or(AppError::Form(FormError::SessionUnavailable))
    }
    async fn put_session(&self, s: &FormSession) -> AppResult<()> {
        self.sessions
            .borrow_mut()
            .insert(s.id.as_str().into(), s.clone());
        Ok(())
    }
    async fn history(&self) -> AppResult<Ledger> {
        Ok(Ledger {
            appendable: self.appendable.get(),
            heads: self.heads.borrow().clone(),
        })
    }
    async fn is_settled(&self, _: EventSeq) -> AppResult<bool> {
        Ok(self.settled.get())
    }
    async fn adjustment_reference(&self, _: &RecordKey) -> AppResult<Reference> {
        Ok(Reference {
            target: ReferenceTarget::Record(RecordFamily::Expense, RecordNo::new(1).unwrap()),
            original: seq(1),
        })
    }
    async fn change_target(&self, _: &RecordKey, intent: ChangeIntent) -> AppResult<Change> {
        let mut ch = self.target.borrow().clone().unwrap();
        ch.intent = intent;
        Ok(ch)
    }
}

struct Clock {
    now: Cell<u64>,
    ids: Cell<u8>,
    fail_session_at: Cell<Option<u8>>,
    record_error: Cell<Option<IdUnavailable>>,
}
impl Default for Clock {
    fn default() -> Self {
        Self {
            now: Cell::new(1_000),
            ids: Cell::new(0),
            fail_session_at: Cell::new(None),
            record_error: Cell::new(None),
        }
    }
}
impl Runtime for Clock {
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(self.now.get()).unwrap()
    }
    fn fresh_session(&self) -> Result<SessionId, IdUnavailable> {
        self.ids.set(self.ids.get() + 1);
        if self.fail_session_at.get() == Some(self.ids.get()) {
            return Err(IdUnavailable);
        }
        Ok(SessionId::from_bytes([self.ids.get(); 16]))
    }
    fn fresh_record(&self) -> Result<RecordKey, IdUnavailable> {
        if let Some(error) = self.record_error.take() {
            return Err(error);
        }
        Ok(record("fresh"))
    }
    fn form_lifetime(&self) -> Duration {
        Duration::from_millis(600_000)
    }
}

#[derive(Default)]
struct Screen {
    /// この段のフォームは画面に収まらない。
    too_large: Cell<Option<Stage>>,
}

impl Frontend for Screen {
    type Error = Problem;

    fn check_form(&self, s: &FormSession) -> Result<(), Problem> {
        if self.too_large.get() == Some(s.stage) {
            Err(Problem::TooLarge)
        } else {
            Ok(())
        }
    }
    fn preset_reason(&self, preset: ReasonPreset) -> String {
        match preset {
            ReasonPreset::Mistake => "誤登録".into(),
            ReasonPreset::FullRefund => "全額返金".into(),
            ReasonPreset::NoCharge => "今回は請求がなかった".into(),
            ReasonPreset::Other => String::new(),
        }
    }
}

#[derive(Default)]
struct Poster {
    no_channel: Cell<bool>,
    no_delivery: Cell<bool>,
    posting_checks: Cell<u32>,
    published: RefCell<Vec<String>>,
}

enum PostProblem {
    NoChannel,
    NoDelivery,
}

impl From<PostProblem> for Problem {
    fn from(problem: PostProblem) -> Self {
        match problem {
            PostProblem::NoChannel => Self::NoChannel,
            PostProblem::NoDelivery => Self::NoDelivery,
        }
    }
}

impl RecordPublisher for Poster {
    type Error = PostProblem;

    async fn check_posting(&self) -> Result<(), PostProblem> {
        self.posting_checks.set(self.posting_checks.get() + 1);
        if self.no_channel.get() {
            Err(PostProblem::NoChannel)
        } else {
            Ok(())
        }
    }
    async fn publish(&self, record: &RecordKey) -> Result<(), PostProblem> {
        if self.no_delivery.get() {
            return Err(PostProblem::NoDelivery);
        }
        self.published.borrow_mut().push(record.as_str().into());
        Ok(())
    }
}

#[derive(Default)]
struct World {
    store: Memory,
    clock: Clock,
    screen: Screen,
    poster: Poster,
}
const CHANNEL: &str = "10";
impl World {
    fn records(&self) -> Records<'_, Memory, Clock, Screen, Poster> {
        self.records_in(CHANNEL)
    }
    fn records_in(&self, channel: &str) -> Records<'_, Memory, Clock, Screen, Poster> {
        Records::new(
            &self.store,
            &self.clock,
            &self.screen,
            &self.poster,
            Scope {
                guild: GuildId::parse("1").unwrap(),
                actor: DiscordUserId::parse("1").unwrap(),
                channel: ChannelId::parse(channel).unwrap(),
            },
        )
    }
    fn ready(&self, entry: &Entry) -> FormSession {
        match block_on(self.records().prepare(entry)).unwrap() {
            RecordScreen::Ready(s) => s,
            other => panic!("{other:?}"),
        }
    }
    fn submit(&self, s: &FormSession, input: RecordForm) -> Result<RecordScreen<Problem>, Problem> {
        let s = block_on(self.records().submitted_form(&s.id))?;
        block_on(self.records().submit(
            s,
            Submission {
                input,
                reason: None,
            },
        ))
    }
    fn draft_screen(&self, s: &FormSession, input: RecordForm) -> DraftScreen {
        match self.submit(s, input).unwrap() {
            RecordScreen::Draft(d) => *d,
            other => panic!("{other:?}"),
        }
    }
    fn advance(&self, ms: u64) {
        self.clock.now.set(self.clock.now.get() + ms);
    }
    fn correction(&self, before: RecordForm) -> Change {
        Change {
            recurring: None,
            record: record("rec"),
            no: RecordNo::new(1).unwrap(),
            original: seq(1),
            previous: seq(2),
            before: calculate(&before, &self.store.members.borrow()).unwrap(),
            settled: false,
            intent: ChangeIntent::Correct,
            reason: ReasonInput::default(),
        }
    }
}

#[test]
fn 新しい立替の準備は基本の段のフォームを出し_下書きがあれば続けるかを聞く() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    assert_eq!(s.stage, Stage::Basic);
    assert_eq!(s.guard, None);
    assert_eq!(s.expires, Timestamp::from_unix_millis(601_000).unwrap());
    assert_eq!(w.poster.posting_checks.get(), 1);
    w.draft_screen(&s, expense("100"));
    assert!(matches!(
        block_on(w.records().prepare(&Entry::New)).unwrap(),
        RecordScreen::DraftChoice(_)
    ));
    // 下書きを続けるかを聞くときは、公開する場所を確かめない。
    assert_eq!(w.poster.posting_checks.get(), 1);
}

#[test]
fn 送信すると下書きを保存して確認を出し_同じ送信の二度目は同じ下書きになる() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    let first = w.draft_screen(&s, expense("100"));
    let c = first.confirmation.clone().unwrap();
    assert_eq!(first.details.as_ref().unwrap().stage, Stage::Details);
    assert_eq!(first.numbers, None);
    assert_eq!(first.reason, None);
    let again = w.draft_screen(&s, expense("100"));
    assert_eq!(again.draft, first.draft);
    assert_eq!(again.confirmation.unwrap().id(), c.id());
    assert_eq!(
        w.submit(&s, expense("200")),
        Err(app_err(FormError::AlreadySubmitted))
    );
}

fn dated(text: &str) -> RecordForm {
    let RecordForm::Expense(form) = expense("100") else {
        unreachable!()
    };
    RecordForm::Expense(ExpenseForm {
        expense_date: text.into(),
        ..form
    })
}

#[test]
fn 立替日は書き方をそろえて保存し_読めなければ打たれたまま残して確認を出さない() {
    for (typed, saved, problem) in [
        ("2026/12/28", "2026-12-28", None),
        ("　", "", None),
        (
            "昨日",
            "昨日",
            Some(AppError::Expense(ExpenseInputError::ExpenseDate)),
        ),
    ] {
        let w = World::default();
        let s = w.ready(&Entry::New);
        let d = w.draft_screen(&s, dated(typed));
        assert_eq!(d.draft.input(), &dated(saved), "{typed}");
        assert_eq!(d.confirmation.err(), problem, "{typed}");
        assert_eq!(w.draft_screen(&s, dated(typed)).draft, d.draft, "{typed}");
    }
}

#[test]
fn 期限が切れた準備は保存せず_下書きの準備なら同じ段から準備し直す() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    w.advance(600_000);
    assert_eq!(
        w.submit(&s, expense("100")),
        Err(app_err(FormError::ExpiredBeforeSave))
    );
    assert_eq!(
        block_on(w.records().open(&s.id)),
        Err(app_err(FormError::Expired))
    );
    let s = w.ready(&Entry::New);
    let d = w.draft_screen(&s, expense("100")).draft;
    let numbers = w.ready(&Entry::Known(d.guard().clone(), Stage::Basic));
    w.advance(600_000);
    assert_eq!(
        block_on(w.records().open(&numbers.id)),
        Ok(Opening::Expired(Entry::Known(
            d.guard().clone(),
            Stage::Basic
        )))
    );
}

#[test]
fn 候補が変わったら保存せず_別のチャンネルからは開けず送れない() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    assert_eq!(
        block_on(w.records_in("11").open(&s.id)),
        Err(app_err(FormError::OtherChannel(FormUse::Open)))
    );
    assert_eq!(
        block_on(w.records_in("11").submitted_form(&s.id)),
        Err(app_err(FormError::OtherChannel(FormUse::Submit)))
    );
    w.store.members.borrow_mut().push(member(3));
    assert_eq!(
        w.submit(&s, expense("100")),
        Err(app_err(FormError::CandidatesChanged))
    );
    assert_eq!(w.store.drafts.borrow().workspace().draft(), None);
}

#[test]
fn フォームが画面に収まらなければ準備を保存せず_下書きの画面では準備し直す入口を出す() {
    let w = World::default();
    w.screen.too_large.set(Some(Stage::Basic));
    assert_eq!(
        block_on(w.records().prepare(&Entry::New)),
        Err(Problem::TooLarge)
    );
    assert!(w.store.sessions.borrow().is_empty());
    w.screen.too_large.set(None);
    let s = w.ready(&Entry::New);
    w.screen.too_large.set(Some(Stage::Details));
    match w.submit(&s, expense("100")).unwrap() {
        RecordScreen::Progress { entry, problem } => {
            assert!(matches!(entry, Entry::Known(_, Stage::Basic)));
            assert_eq!(problem, Problem::TooLarge);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn 数値が足りない下書きは数値の段から続け_分け方が変わった段は開かない() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    let mut ratio = expense("100");
    if let RecordForm::Expense(f) = &mut ratio {
        f.split = Some(SplitMethod::Share(ShareSplit::Ratio));
    }
    let screen = w.draft_screen(&s, ratio);
    assert!(screen.confirmation.is_err());
    assert_eq!(screen.numbers.as_ref().unwrap().stage, Stage::Ratio);
    assert_eq!(w.ready(&Entry::Resume).stage, Stage::Ratio);
    let g = screen.draft.guard().clone();
    assert_eq!(
        block_on(w.records().prepare(&Entry::Known(g, Stage::Amounts))),
        Err(app_err(DraftError::SplitChanged))
    );
}

#[test]
fn 確定すると公開して受領を返し_二度目は公開する場所を確かめ直さない() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    let c = w.draft_screen(&s, expense("100")).confirmation.unwrap();
    let RecordScreen::Result(r) = block_on(w.records().confirm(c.id().as_str())).unwrap() else {
        panic!()
    };
    assert_eq!(r.record().as_str(), "fresh");
    assert_eq!(*w.poster.published.borrow(), ["fresh"]);
    let checks = w.poster.posting_checks.get();
    let RecordScreen::Result(again) = block_on(w.records().confirm(c.id().as_str())).unwrap()
    else {
        panic!()
    };
    assert_eq!(again, r);
    assert_eq!(w.poster.posting_checks.get(), checks);
    // 公開は、まだ公開していない受領があれば何度でも試す（公開先が、公開済みを飛ばす）。
    assert_eq!(w.poster.published.borrow().len(), 2);
}

#[test]
fn 公開する場所が使えなければ確定しない() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    let c = w.draft_screen(&s, expense("100")).confirmation.unwrap();
    w.poster.no_channel.set(true);
    assert_eq!(
        block_on(w.records().confirm(c.id().as_str())),
        Err(Problem::NoChannel)
    );
    assert_eq!(w.store.drafts.borrow().workspace().receipts().count(), 0);
}

#[test]
fn 公開先の誤りは画面側へ返すが記帳と未配送の受領は残す() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    let confirmation = w.draft_screen(&s, expense("100")).confirmation.unwrap();
    let id = confirmation.id().as_str();
    w.poster.no_delivery.set(true);

    assert_eq!(block_on(w.records().confirm(id)), Err(Problem::NoDelivery));
    let saved = block_on(w.store.receipt(id)).unwrap().unwrap();
    assert_eq!(saved.delivery, Delivery::Pending);
    assert!(w.poster.published.borrow().is_empty());

    let checks = w.poster.posting_checks.get();
    w.poster.no_delivery.set(false);
    assert_eq!(
        block_on(w.records().confirm(id)),
        Ok(RecordScreen::Result(saved))
    );
    assert_eq!(w.poster.posting_checks.get(), checks);
    assert_eq!(*w.poster.published.borrow(), ["fresh"]);
    assert_eq!(w.store.drafts.borrow().workspace().receipts().count(), 1);
}

#[test]
fn 台帳につながらない残高調整は確定しない() {
    let w = World::default();
    let s = w.ready(&Entry::Adjustment(None));
    assert_eq!(s.input, RecordForm::new_adjustment(None));
    let c = w.draft_screen(&s, adjustment("100")).confirmation.unwrap();
    w.store.appendable.set(false);
    assert_eq!(
        block_on(w.records().confirm(c.id().as_str())),
        Err(app_err(AdjustmentError::Shape))
    );
    assert_eq!(w.store.drafts.borrow().workspace().receipts().count(), 0);
    w.store.appendable.set(true);
    assert!(block_on(w.records().confirm(c.id().as_str())).is_ok());
}

#[test]
fn 確定できなかった訂正は_精算されたか元の記録が変わったかを理由にする() {
    for (settled, head, expected) in [
        (true, Some(2), app_err(SettlementError::ClosedChanged)),
        (false, Some(3), app_err(ChangeError::Stale)),
        (false, Some(2), app_err(AdjustmentError::Shape)),
    ] {
        let w = World::default();
        *w.store.target.borrow_mut() = Some(w.correction(adjustment("100")));
        let s = w.ready(&Entry::Change(record("rec"), ChangeIntent::Correct));
        assert_eq!(s.change.as_ref().unwrap().intent, ChangeIntent::Correct);
        let c = w.draft_screen(&s, adjustment("150")).confirmation.unwrap();
        w.store.appendable.set(false);
        w.store.settled.set(settled);
        if let Some(h) = head {
            w.store.heads.borrow_mut().insert("rec".into(), seq(h));
        }
        assert_eq!(
            block_on(w.records().confirm(c.id().as_str())),
            Err(expected)
        );
    }
}

#[test]
fn 下書きがあるときの訂正は_置き換えるかを聞き_置き換えると基本の段を準備する() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    let old = w.draft_screen(&s, expense("100")).draft;
    *w.store.target.borrow_mut() = Some(w.correction(expense("500")));
    let RecordScreen::ChangeDraftChoice { draft, session } = block_on(
        w.records()
            .prepare(&Entry::Change(record("rec"), ChangeIntent::Correct)),
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(draft, old);
    assert_eq!(session.stage, Stage::Replace);
    assert_eq!(session.guard.as_ref(), Some(old.guard()));
    let ready = match block_on(w.records().replace(&session.id)).unwrap() {
        RecordScreen::Ready(r) => r,
        other => panic!("{other:?}"),
    };
    assert_eq!(ready.stage, Stage::Basic);
    assert_eq!(ready.input, expense("500"));
    assert_eq!(ready.change.as_ref().unwrap().record.as_str(), "rec");
    // 置き換えの準備は、フォームとしては送れない。
    assert_eq!(
        block_on(w.records().submitted_form(&session.id)),
        Err(app_err(ConfirmationError::Mismatch))
    );
}

#[test]
fn 取消は理由の選択肢を出し_残高調整では全額返金を出さない() {
    let w = World::default();
    *w.store.target.borrow_mut() = Some(w.correction(adjustment("100")));
    let RecordScreen::CancelChoice(choices) = block_on(
        w.records()
            .prepare(&Entry::Change(record("rec"), ChangeIntent::Cancel)),
    )
    .unwrap() else {
        panic!()
    };
    let presets: Vec<_> = choices.iter().map(|(p, _)| *p).collect();
    assert_eq!(presets, [ReasonPreset::Mistake, ReasonPreset::Other]);
    let (_, mistake) = &choices[0];
    assert_eq!(mistake.change.as_ref().unwrap().reason.text, "誤登録");
    let RecordScreen::CancelConfirmation { confirmation, .. } =
        block_on(w.records().pick_cancel(&mistake.id)).unwrap()
    else {
        panic!()
    };
    // 同じ選択の二度目は、同じ確認を返す。
    let RecordScreen::CancelConfirmation {
        confirmation: again,
        ..
    } = block_on(w.records().pick_cancel(&mistake.id)).unwrap()
    else {
        panic!()
    };
    assert_eq!(again, confirmation);
    let RecordScreen::Result(r) =
        block_on(w.records().confirm(confirmation.id().as_str())).unwrap()
    else {
        panic!()
    };
    assert_eq!(r.record().as_str(), "rec");
    // 確定したあとの選択は、受領を返す。
    assert!(matches!(
        block_on(w.records().pick_cancel(&mistake.id)).unwrap(),
        RecordScreen::Result(_)
    ));
    // 「その他」は理由を書くフォームで、理由がなければ送れない。
    let (_, other) = &choices[1];
    assert_eq!(
        block_on(w.records().pick_cancel(&other.id)),
        Err(app_err(ConfirmationError::Mismatch))
    );
    assert_eq!(
        w.submit(other, adjustment("100")),
        Err(app_err(FormError::MissingReason))
    );
}

#[test]
fn 破棄すると下書きがなくなり_新しい立替に置き換えると基本の段を準備する() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    let d = w.draft_screen(&s, expense("100")).draft;
    let ready = match block_on(
        w.records()
            .replace_with_new(d.guard(), &key("r"), &key("n")),
    )
    .unwrap()
    {
        RecordScreen::Ready(r) => r,
        other => panic!("{other:?}"),
    };
    let fresh = ready.guard.clone().unwrap();
    assert_eq!(fresh, DraftGuard::first(key("n")));
    assert_eq!(
        block_on(w.records().discard(&fresh, &key("x"))),
        Ok(RecordScreen::Discarded)
    );
    assert_eq!(block_on(w.records().draft()), Ok(None));
    assert_eq!(
        block_on(w.records().prepare(&Entry::Resume)),
        Err(app_err(DraftError::NotFound))
    );
}

#[test]
fn 立替の準備でidを発行できなければフォームを保存しない() {
    let w = World::default();
    w.clock.fail_session_at.set(Some(1));
    assert_eq!(
        block_on(w.records().prepare(&Entry::New)),
        Err(app_err(IdUnavailable))
    );
    assert_eq!(*w.store.sessions.borrow(), BTreeMap::new());
    assert_eq!(w.store.writes.get(), 0);
}

#[test]
fn 確認のidを発行できなければ保存済み下書きを保ち_再準備後の確定ではidを発行しない() {
    let w = World::default();
    let s = w.ready(&Entry::New);
    w.clock.record_error.set(Some(IdUnavailable));
    let screen = w.draft_screen(&s, expense("100"));
    assert_eq!(screen.confirmation, Err(AppError::from(IdUnavailable)));
    assert_eq!(
        w.store.drafts.borrow().workspace().confirmations().count(),
        0
    );
    let draft = block_on(w.records().draft()).unwrap().unwrap();
    assert_eq!(draft.input(), &expense("100"));
    let RecordScreen::Draft(screen) = block_on(w.records().draft_screen(&draft, 0)).unwrap() else {
        panic!()
    };
    let c = screen.confirmation.unwrap();
    w.clock.record_error.set(Some(IdUnavailable));
    assert!(matches!(
        block_on(w.records().confirm(c.id().as_str())),
        Ok(RecordScreen::Result(_))
    ));
}

#[test]
fn 下書き保存後のフォームidの失敗は同じ下書きの再準備へ進む() {
    for occurrence in [2, 3] {
        let w = World::default();
        let s = w.ready(&Entry::New);
        w.clock.fail_session_at.set(Some(occurrence));
        let result = w.submit(&s, expense("100"));
        let draft = block_on(w.records().draft()).unwrap().unwrap();
        assert_eq!(
            result,
            Ok(RecordScreen::Progress {
                entry: Entry::Known(draft.guard().clone(), Stage::Basic),
                problem: app_err(IdUnavailable),
            })
        );
        assert_eq!(draft.input(), &expense("100"));
        assert!(matches!(
            block_on(w.records().prepare(&Entry::Resume)),
            Ok(RecordScreen::Ready(_))
        ));
    }
}
