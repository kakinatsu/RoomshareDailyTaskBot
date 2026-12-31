//! 定期支払いの手順を、記憶の中の保存先で確かめる。
#![allow(
    clippy::wildcard_enum_match_arm,
    reason = "試験では期待しない画面を中身付きで落とす"
)]
use super::*;
use crate::draft::ConfirmationId;
use crate::record::{calculate, ReceiptKind};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::expense::ShareSplit;
use roomshare_domain::ledger::RecordNo;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::MemberId;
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
        DiscordUserId::parse(&format!("100{n}")),
        roomshare_domain::member::Participation::Active,
    )
}
fn actor(n: u64) -> DiscordUserId {
    DiscordUserId::parse(&format!("100{n}")).unwrap()
}
fn guild() -> GuildId {
    GuildId::parse("1").unwrap()
}
fn channel(n: u64) -> ChannelId {
    ChannelId::parse(&n.to_string()).unwrap()
}
fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}
fn month(text: &str) -> BillingMonth {
    BillingMonth::parse(text).unwrap()
}
fn rule_no(n: u64) -> BillingRuleNo {
    BillingRuleNo::new(n).unwrap()
}
fn jst(year: i32, month: u32, day: u32, hour: u32) -> Timestamp {
    // テスト用の固定時刻（JST = UTC+9）。
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + i64::from(hour) * 3_600 - 9 * 3_600;
    Timestamp::from_unix_millis(u64::try_from(secs * 1_000).unwrap()).unwrap()
}
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[derive(Default)]
struct State {
    roster_version: u64,
    members: Vec<Member>,
    rules: Vec<BillingRule>,
    post_status: BTreeMap<BillingRuleNo, Delivery>,
    occurrence_months: BTreeMap<BillingRuleNo, Vec<BillingMonth>>,
    occurrence_records: BTreeMap<BillingRuleNo, Vec<(BillingMonth, RecordKey)>>,
    events: Vec<LedgerEvent>,
    skips: Vec<BillingSkip>,
    skip_confirmations_by_occ: BTreeMap<(BillingRuleNo, BillingMonth), SessionId>,
    sessions: BTreeMap<SessionId, BillingSession>,
    record_sessions: BTreeMap<SessionId, FormSession>,
    slot_version: u64,
    billing_draft: Option<BillingDraft>,
    other_edited_at: Option<Timestamp>,
    submissions: BTreeMap<SessionId, BillingDraft>,
    discards: BTreeMap<SessionId, DraftGuard>,
    created_requests: BTreeMap<SessionId, BillingRuleNo>,
    ended_requests: BTreeMap<SessionId, BillingRuleNo>,
    skip_confirmations: BTreeMap<SessionId, SkipConfirmation>,
    create_retries_left: usize,
    race_roster_on_create: bool,
    race_discard_duplicate: bool,
    race_end_duplicate: bool,
    race_skip_registered: Option<(BillingRuleNo, BillingMonth, RecordKey)>,
    lose_draft_reply: bool,
    fail_draft_unknown: bool,
    lose_end_reply: bool,
    fail_end_unknown: bool,
    lose_skip_reply: bool,
    fail_skip_unknown: bool,
    fail_due_unknown: bool,
}

struct FakeStore {
    state: RefCell<State>,
}

impl FakeStore {
    fn new() -> Self {
        Self {
            state: RefCell::new(State {
                members: vec![member(1), member(2)],
                ..State::default()
            }),
        }
    }
    fn add_rule(&self, rule: BillingRule) {
        let mut s = self.state.borrow_mut();
        s.post_status.insert(rule.no, Delivery::Sent);
        s.rules.push(rule);
    }
    fn add_occurrence(&self, no: BillingRuleNo, m: BillingMonth) {
        let mut s = self.state.borrow_mut();
        let entry = s.occurrence_months.entry(no).or_default();
        if !entry.contains(&m) {
            entry.push(m);
            entry.sort();
        }
    }
    fn add_registered_occurrence(&self, no: BillingRuleNo, m: BillingMonth, seq: u64) -> RecordKey {
        self.add_occurrence(no, m);
        let mut s = self.state.borrow_mut();
        let key = RecordKey::parse(&format!("rec-{seq}")).unwrap();
        let input = RecordForm::Expense(ExpenseForm {
            title: "電気代".into(),
            amount: "1200".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            ..ExpenseForm::default()
        });
        let preview = calculate(&input, &s.members).unwrap();
        let receipt = Receipt {
            recurring: None,
            kind: ReceiptKind::Registered {
                record: key.clone(),
                no: RecordNo::new(seq),
            },
            confirmation: ConfirmationId::restore(&format!("c-{seq}")).unwrap(),
            guard: None,
            preview,
            at: at(1000 + seq),
            delivery: Delivery::Sent,
        };
        s.events
            .push(LedgerEvent::of_record(EventSeq::new(seq).unwrap(), actor(1), receipt).unwrap());
        s.occurrence_records
            .entry(no)
            .or_default()
            .push((m, key.clone()));
        key
    }
}

impl BillingStore for FakeStore {
    async fn rules(&self) -> AppResult<Vec<BillingRule>> {
        BillingFlowStore::rules(self).await
    }
    async fn occurrence_months(&self, rule: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        BillingFlowStore::occurrence_months(self, rule).await
    }
    async fn occurrences(&self, rule: BillingRuleNo) -> AppResult<Vec<(BillingMonth, RecordKey)>> {
        self.occurrence_records(rule).await
    }
    async fn record_due(
        &self,
        rule: BillingRuleNo,
        month: BillingMonth,
        _now: Timestamp,
    ) -> AppResult<()> {
        if std::mem::take(&mut self.state.borrow_mut().fail_due_unknown) {
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        self.add_occurrence(rule, month);
        Ok(())
    }
}

impl BillingFlowStore for FakeStore {
    async fn roster(&self) -> AppResult<BillingRoster> {
        let s = self.state.borrow();
        Ok(BillingRoster {
            version: s.roster_version,
            members: s.members.clone(),
        })
    }
    async fn rules(&self) -> AppResult<Vec<BillingRule>> {
        Ok(self.state.borrow().rules.clone())
    }
    async fn rule_post_status(&self, rule: BillingRuleNo) -> AppResult<Delivery> {
        self.state
            .borrow()
            .post_status
            .get(&rule)
            .copied()
            .ok_or_else(invalid_data)
    }
    async fn occurrence_months(&self, rule: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        Ok(self
            .state
            .borrow()
            .occurrence_months
            .get(&rule)
            .cloned()
            .unwrap_or_default())
    }
    async fn occurrence_records(
        &self,
        rule: BillingRuleNo,
    ) -> AppResult<Vec<(BillingMonth, RecordKey)>> {
        Ok(self
            .state
            .borrow()
            .occurrence_records
            .get(&rule)
            .cloned()
            .unwrap_or_default())
    }
    async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        Ok(self.state.borrow().events.clone())
    }
    async fn skips(&self) -> AppResult<Vec<BillingSkip>> {
        Ok(self.state.borrow().skips.clone())
    }
    async fn is_skipped(&self, rule: BillingRuleNo, month: BillingMonth) -> AppResult<bool> {
        Ok(self
            .state
            .borrow()
            .skips
            .iter()
            .any(|s| s.occurrence.rule == rule && s.occurrence.month == month))
    }
    async fn session(&self, id: &SessionId) -> AppResult<BillingSession> {
        self.state
            .borrow()
            .sessions
            .get(id)
            .cloned()
            .ok_or(AppError::Draft(DraftError::Unavailable))
    }
    async fn put_session(&self, session: &BillingSession) -> AppResult<()> {
        self.state
            .borrow_mut()
            .sessions
            .insert(session.id.clone(), session.clone());
        Ok(())
    }
    async fn record_session(&self, id: &SessionId) -> AppResult<FormSession> {
        self.state
            .borrow()
            .record_sessions
            .get(id)
            .cloned()
            .ok_or(AppError::Draft(DraftError::Unavailable))
    }
    async fn put_record_session(&self, session: &FormSession) -> AppResult<()> {
        self.state
            .borrow_mut()
            .record_sessions
            .insert(session.id.clone(), session.clone());
        Ok(())
    }
    async fn draft_slot(&self) -> AppResult<DraftSlot> {
        let s = self.state.borrow();
        Ok(DraftSlot {
            version: s.slot_version,
            billing: s.billing_draft.clone(),
            other_edited_at: s.other_edited_at,
        })
    }
    async fn submitted_draft(&self, session: &SessionId) -> AppResult<Option<BillingDraft>> {
        Ok(self.state.borrow().submissions.get(session).cloned())
    }
    async fn save_draft(&self, request: &SaveBillingDraftRequest) -> AppResult<SaveDraftOutcome> {
        let mut s = self.state.borrow_mut();
        if s.fail_draft_unknown {
            s.fail_draft_unknown = false;
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        if s.slot_version != request.expected_slot_version()
            || s.roster_version != request.expected_roster_version()
        {
            return Ok(SaveDraftOutcome::Conflict);
        }
        s.slot_version += 1;
        let draft = BillingDraft {
            guard: request.guard().clone(),
            edited_at: request.edited_at(),
            input: request.input().clone(),
        };
        s.billing_draft = Some(draft.clone());
        s.other_edited_at = None;
        s.submissions.insert(request.session().clone(), draft);
        if s.lose_draft_reply {
            s.lose_draft_reply = false;
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        Ok(SaveDraftOutcome::Saved)
    }
    async fn discarded_guard(&self, request: &SessionId) -> AppResult<Option<DraftGuard>> {
        Ok(self.state.borrow().discards.get(request).cloned())
    }
    async fn discard_draft(&self, request: &DiscardBillingRequest) -> AppResult<DiscardOutcome> {
        let mut s = self.state.borrow_mut();
        if s.race_discard_duplicate {
            s.race_discard_duplicate = false;
            s.discards
                .insert(request.request().clone(), request.guard().clone());
            s.billing_draft = None;
            return Ok(DiscardOutcome::Conflict);
        }
        if s.billing_draft
            .as_ref()
            .is_none_or(|d| &d.guard != request.guard())
        {
            return Ok(DiscardOutcome::Conflict);
        }
        s.slot_version += 1;
        s.billing_draft = None;
        s.discards
            .insert(request.request().clone(), request.guard().clone());
        Ok(DiscardOutcome::Discarded)
    }
    async fn created_rule(&self, request: &SessionId) -> AppResult<Option<BillingRuleNo>> {
        Ok(self.state.borrow().created_requests.get(request).copied())
    }
    async fn create_rule(&self, request: &CreateBillingRequest) -> AppResult<CreateRuleOutcome> {
        let mut s = self.state.borrow_mut();
        if s.race_roster_on_create {
            s.race_roster_on_create = false;
            s.roster_version += 1;
            return Ok(CreateRuleOutcome::Retry);
        }
        if s.create_retries_left > 0 {
            s.create_retries_left -= 1;
            return Ok(CreateRuleOutcome::Retry);
        }
        if s.roster_version != request.expected_roster_version() {
            return Ok(CreateRuleOutcome::Retry);
        }
        let next_no = s.rules.iter().map(|r| r.no.get()).max().unwrap_or(0) + 1;
        let no = BillingRuleNo::new(next_no).unwrap();
        s.rules.push(BillingRule {
            no,
            terms: request.terms().clone(),
            ending: None,
        });
        s.post_status.insert(no, Delivery::Pending);
        s.created_requests.insert(request.request().clone(), no);
        s.billing_draft = None;
        s.slot_version += 1;
        Ok(CreateRuleOutcome::Created(no))
    }
    async fn ended_rule(&self, request: &SessionId) -> AppResult<Option<BillingRuleNo>> {
        Ok(self.state.borrow().ended_requests.get(request).copied())
    }
    async fn end_rule(&self, request: &EndBillingRequest) -> AppResult<EndRuleOutcome> {
        let mut s = self.state.borrow_mut();
        if s.fail_end_unknown {
            s.fail_end_unknown = false;
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        if s.race_end_duplicate {
            s.race_end_duplicate = false;
            if let Some(rule) = s.rules.iter_mut().find(|r| r.no == request.rule()) {
                rule.ending = Some(request.last_month());
            }
            s.ended_requests
                .insert(request.request().clone(), request.rule());
            return Ok(EndRuleOutcome::Conflict);
        }
        let Some(rule) = s.rules.iter_mut().find(|r| r.no == request.rule()) else {
            return Ok(EndRuleOutcome::Conflict);
        };
        if rule.ending.is_some() {
            return Ok(EndRuleOutcome::Conflict);
        }
        rule.ending = Some(request.last_month());
        s.ended_requests
            .insert(request.request().clone(), request.rule());
        if s.lose_end_reply {
            s.lose_end_reply = false;
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        Ok(EndRuleOutcome::Ended)
    }
    async fn put_skip_confirmation(&self, request: &PrepareSkipRequest) -> AppResult<()> {
        self.state.borrow_mut().skip_confirmations.insert(
            request.id().clone(),
            SkipConfirmation {
                id: request.id().clone(),
                channel: request.channel(),
                rule: request.occurrence().rule,
                month: request.occurrence().month,
                expires: request.expires(),
                source: request.source(),
            },
        );
        Ok(())
    }
    async fn skip_confirmation(
        &self,
        id: &SessionId,
        ch: ChannelId,
    ) -> AppResult<Option<SkipConfirmation>> {
        Ok(self
            .state
            .borrow()
            .skip_confirmations
            .get(id)
            .filter(|c| c.channel == ch)
            .cloned())
    }
    async fn skip_confirmation_for(
        &self,
        occurrence: BillingOccurrence,
    ) -> AppResult<Option<SessionId>> {
        Ok(self
            .state
            .borrow()
            .skip_confirmations_by_occ
            .get(&(occurrence.rule, occurrence.month))
            .cloned())
    }
    async fn confirm_skip(&self, request: &ConfirmSkipRequest) -> AppResult<ConfirmSkipOutcome> {
        let mut s = self.state.borrow_mut();
        if s.fail_skip_unknown {
            s.fail_skip_unknown = false;
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        if let Some((no, m, key)) = s.race_skip_registered.take() {
            let input = RecordForm::Expense(ExpenseForm {
                title: "電気代".into(),
                amount: "1200".into(),
                payer: "M-1".into(),
                participants: vec!["M-1".into(), "M-2".into()],
                split: Some(SplitMethod::Share(ShareSplit::Equal)),
                ..ExpenseForm::default()
            });
            let preview = calculate(&input, &s.members).unwrap();
            let seq = u64::try_from(s.events.len() + 1).unwrap();
            let receipt = Receipt {
                recurring: None,
                kind: ReceiptKind::Registered {
                    record: key.clone(),
                    no: RecordNo::new(seq),
                },
                confirmation: ConfirmationId::restore("race-c").unwrap(),
                guard: None,
                preview,
                at: request.now(),
                delivery: Delivery::Sent,
            };
            s.events.push(
                LedgerEvent::of_record(EventSeq::new(seq).unwrap(), actor(2), receipt).unwrap(),
            );
            s.occurrence_records.entry(no).or_default().push((m, key));
            return Ok(ConfirmSkipOutcome::Conflict);
        }
        let o = request.occurrence();
        let order = u64::try_from(s.skips.len() + 1).unwrap();
        s.skips.push(BillingSkip {
            after: None,
            order,
            occurrence: o,
            title: request.title().into(),
            actor: actor(1),
            at: request.now(),
        });
        s.skip_confirmations_by_occ
            .insert((o.rule, o.month), request.confirmation().clone());
        if s.lose_skip_reply {
            s.lose_skip_reply = false;
            return Err(AppError::Storage(StorageError::WriteUnknown));
        }
        Ok(ConfirmSkipOutcome::Skipped)
    }
}

struct FakeRuntime {
    now: Cell<Timestamp>,
    next_id: Cell<u8>,
}

impl FakeRuntime {
    fn new(now: Timestamp) -> Self {
        Self {
            now: Cell::new(now),
            next_id: Cell::new(1),
        }
    }
    fn set(&self, now: Timestamp) {
        self.now.set(now);
    }
}

impl BillingRuntime for FakeRuntime {
    fn now(&self) -> AppResult<Timestamp> {
        Ok(self.now.get())
    }
    fn fresh_session(&self, _kind: BillingSessionKind) -> Result<SessionId, IdUnavailable> {
        let n = self.next_id.get();
        self.next_id.set(n.wrapping_add(1));
        Ok(SessionId::from_bytes([n; 16]))
    }
}

struct FakeFrontend;

impl BillingFrontend for FakeFrontend {
    type Error = AppError;

    fn check_session(&self, _session: &BillingSession, _now: Timestamp) -> AppResult<()> {
        Ok(())
    }
    fn check_amount_form(&self, _session: &FormSession) -> AppResult<()> {
        Ok(())
    }
    fn catch_up_postponed(&self, _error: AppError) {}
}

#[derive(Default)]
struct Poster {
    delivered_rules: Cell<usize>,
    delivered_endings: Cell<usize>,
    delivered_requests: Cell<usize>,
    delivered_unsent: Cell<usize>,
    checked_posting: Cell<usize>,
    no_channel: Cell<bool>,
}

impl BillingPublisher for Poster {
    type Error = AppError;

    async fn check_posting(&self) -> AppResult<()> {
        self.checked_posting.set(self.checked_posting.get() + 1);
        if self.no_channel.get() {
            return Err(AppError::Bot(crate::error::BotError::InvalidSettings));
        }
        Ok(())
    }
    async fn deliver_rules(&self) -> AppResult<()> {
        self.delivered_rules.set(self.delivered_rules.get() + 1);
        Ok(())
    }
    async fn deliver_endings(&self) -> AppResult<()> {
        self.delivered_endings.set(self.delivered_endings.get() + 1);
        Ok(())
    }
    async fn deliver_requests(&self) -> AppResult<()> {
        self.delivered_requests
            .set(self.delivered_requests.get() + 1);
        Ok(())
    }
    async fn deliver_unsent(&self) -> AppResult<()> {
        self.delivered_unsent.set(self.delivered_unsent.get() + 1);
        Ok(())
    }
}

fn flow<'a>(
    store: &'a FakeStore,
    runtime: &'a FakeRuntime,
    delivery: &'a Poster,
    ch: ChannelId,
) -> Billings<'a, FakeStore, FakeRuntime, FakeFrontend, Poster> {
    Billings {
        store,
        runtime,
        frontend: &FakeFrontend,
        delivery,
        scope: BillingScope {
            guild: guild(),
            actor: actor(1),
            channel: ch,
        },
    }
}

fn variable_input() -> BillingInput {
    BillingInput {
        kind: BillingKind::Variable,
        expense: ExpenseForm {
            title: "電気代".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            ..ExpenseForm::default()
        },
        interval: "1".into(),
        first_month: "2026-11".into(),
        first_run: "2026-11-25".into(),
    }
}

fn variable_rule(no: u64, members: &[Member]) -> BillingRule {
    BillingRule {
        no: rule_no(no),
        terms: variable_input().validate(members).unwrap(),
        ending: None,
    }
}

#[test]
fn 固定型は予定と分担の入力を経て確認画面から作成し公開配送を呼ぶ() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(schedule_session) =
        block_on(b.start_kind(BillingKind::Fixed)).unwrap()
    else {
        panic!("expected Ready");
    };
    assert_eq!(schedule_session.stage, BillingStage::Schedule);

    let BillingScreen::Ready(people_session) = block_on(b.submit_schedule(
        &schedule_session.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "100000".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People Ready");
    };
    assert_eq!(people_session.stage, BillingStage::People);

    let BillingScreen::Confirmation {
        session: confirm_session,
        ..
    } = block_on(b.submit_people(
        &people_session.id,
        ExpenseForm {
            title: "家賃".into(),
            amount: "100000".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            ..ExpenseForm::default()
        },
    ))
    .unwrap()
    else {
        panic!("expected Confirmation");
    };
    assert_eq!(confirm_session.stage, BillingStage::Confirm);

    let created = block_on(b.create(&confirm_session.id)).unwrap();
    assert_eq!(created, BillingScreen::Created { rule: rule_no(1) });
    assert_eq!(delivery.checked_posting.get(), 1);
    assert_eq!(delivery.delivered_rules.get(), 1);
    assert_eq!(store.state.borrow().rules.len(), 1);
    assert!(store.state.borrow().billing_draft.is_none());
}

/// 初回 2026-11-25 18:00 の設定を `now` に作り、作られた回と、依頼・記録の配送を呼んだ回数を返す。
fn create_at(
    store: &FakeStore,
    kind: BillingKind,
    now: Timestamp,
) -> (BillingScreen, Vec<BillingMonth>, [usize; 2]) {
    let runtime = FakeRuntime::new(now);
    let delivery = Poster::default();
    let b = flow(store, &runtime, &delivery, channel(10));
    let input = variable_input();
    let BillingScreen::Ready(schedule) = block_on(b.start_kind(kind)).unwrap() else {
        panic!("expected Schedule");
    };
    let BillingScreen::Ready(people) = block_on(b.submit_schedule(
        &schedule.id,
        ScheduleInput {
            title: input.expense.title.clone(),
            amount: "1000".into(),
            interval: input.interval,
            first_month: input.first_month,
            first_run: input.first_run,
        },
    ))
    .unwrap() else {
        panic!("expected People");
    };
    let form = ExpenseForm {
        amount: "1000".into(),
        ..input.expense
    };
    let BillingScreen::Confirmation { session, .. } =
        block_on(b.submit_people(&people.id, form)).unwrap()
    else {
        panic!("expected Confirmation");
    };
    let screen = block_on(b.create(&session.id)).unwrap();
    let months = block_on(BillingFlowStore::occurrence_months(store, rule_no(1))).unwrap();
    (
        screen,
        months,
        [
            delivery.delivered_requests.get(),
            delivery.delivered_unsent.get(),
        ],
    )
}

#[test]
fn 作成した直後に予定日時を過ぎた回だけを作り方式に合う配送を呼ぶ() {
    for (kind, delivered) in [
        (BillingKind::Variable, [1, 0]),
        (BillingKind::Fixed, [0, 1]),
    ] {
        for (now, months) in [
            (jst(2026, 11, 25, 17), vec![]),
            (jst(2026, 11, 25, 18), vec![month("2026-11")]),
            (
                jst(2027, 1, 24, 12),
                vec![month("2026-11"), month("2026-12")],
            ),
        ] {
            assert_eq!(
                create_at(&FakeStore::new(), kind, now),
                (
                    BillingScreen::Created { rule: rule_no(1) },
                    months,
                    delivered
                )
            );
        }
    }
}

#[test]
fn 作成した直後に回を保存できなくても作成は成功とし配送は呼ぶ() {
    for (kind, delivered) in [
        (BillingKind::Variable, [1, 0]),
        (BillingKind::Fixed, [0, 1]),
    ] {
        let store = FakeStore::new();
        store.state.borrow_mut().fail_due_unknown = true;
        assert_eq!(
            create_at(&store, kind, jst(2026, 11, 25, 18)),
            (
                BillingScreen::Created { rule: rule_no(1) },
                vec![],
                delivered
            )
        );
    }
}

#[test]
fn 公開先が使えないと定期設定も配送予約も作らない() {
    let store = FakeStore::new();
    let now = jst(2026, 11, 20, 12);
    let runtime = FakeRuntime::new(now);
    let channel = channel(10);
    let members = store.state.borrow().members.clone();
    let id = SessionId::from_bytes([1; 16]);
    let session = BillingSession {
        id: id.clone(),
        guild: guild(),
        actor: actor(1),
        channel,
        expires: now.checked_add(CONFIRMATION_LIFETIME).unwrap(),
        guard: None,
        input: variable_input(),
        members,
        stage: BillingStage::Confirm,
        roster_version: 0,
    };
    block_on(store.put_session(&session)).unwrap();
    let delivery = Poster::default();
    delivery.no_channel.set(true);

    assert_eq!(
        block_on(flow(&store, &runtime, &delivery, channel).create(&id)),
        Err(AppError::Bot(crate::error::BotError::InvalidSettings))
    );
    let state = store.state.borrow();
    assert!(state.rules.is_empty());
    assert!(state.post_status.is_empty());
    assert_eq!(delivery.delivered_rules.get(), 0);
}

#[test]
fn 比率を選んだときは数値入力の段階を挟んで確認へ進む() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    let BillingScreen::Ready(s2) = block_on(b.submit_schedule(
        &s1.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "900".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People");
    };
    let BillingScreen::Ready(ratio_session) = block_on(b.submit_people(
        &s2.id,
        ExpenseForm {
            title: "家賃".into(),
            amount: "900".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Ratio)),
            ..ExpenseForm::default()
        },
    ))
    .unwrap() else {
        panic!("expected Ratio stage");
    };
    assert_eq!(ratio_session.stage, BillingStage::Ratio);

    let mut form = ratio_session.input.expense.clone();
    form.ratios.insert("M-1".into(), "1".into());
    form.ratios.insert("M-2".into(), "2".into());
    let screen = block_on(b.submit_people(&ratio_session.id, form)).unwrap();
    assert!(matches!(screen, BillingScreen::Confirmation { .. }));
}

#[test]
fn 有効な定期下書きがあると新規作成と他機能からの割り込みで再開か破棄を選ばせる() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    block_on(b.submit_schedule(
        &s1.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "1000".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap();

    assert!(matches!(
        block_on(b.new_rule()).unwrap(),
        BillingScreen::DraftChoice { .. }
    ));
    let intercepted = block_on(b.intercept_draft()).unwrap();
    assert!(matches!(
        intercepted,
        Some(BillingScreen::DraftChoice { .. })
    ));
}

#[test]
fn 別の有効な通常立替の下書きがあるときは上書きせず再開を案内する() {
    let store = FakeStore::new();
    let now = jst(2026, 11, 20, 12);
    store.state.borrow_mut().other_edited_at = Some(now);
    let runtime = FakeRuntime::new(now);
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    assert_eq!(
        block_on(b.new_rule()).unwrap(),
        BillingScreen::OtherDraftExists
    );
    assert_eq!(
        block_on(b.start_kind(BillingKind::Fixed)).unwrap(),
        BillingScreen::OtherDraftExists
    );
}

#[test]
fn 下書きの破棄は競合後の再照会と再送で一度だけ成功する() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    let BillingScreen::Ready(s2) = block_on(b.submit_schedule(
        &s1.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "1000".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People");
    };
    store.state.borrow_mut().race_discard_duplicate = true;
    assert_eq!(
        block_on(b.discard(&s2.id)).unwrap(),
        BillingScreen::Discarded
    );
    assert_eq!(
        block_on(b.discard(&s2.id)).unwrap(),
        BillingScreen::Discarded
    );
}

#[test]
fn 確認中に月をまたいで初回予定が前月以前になると作成せず再確認へ戻す() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 30, 23));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    let BillingScreen::Ready(s2) = block_on(b.submit_schedule(
        &s1.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "1000".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People");
    };
    let BillingScreen::Confirmation {
        session: confirm, ..
    } = block_on(b.submit_people(
        &s2.id,
        ExpenseForm {
            title: "家賃".into(),
            amount: "1000".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            ..ExpenseForm::default()
        },
    ))
    .unwrap()
    else {
        panic!("expected Confirmation");
    };

    // 11/30 23:00 から 12/1 00:05 へ月をまたぐ（確認期限10分以内）。
    runtime.set(jst(2026, 12, 1, 0));
    let result = block_on(b.create(&confirm.id)).unwrap();
    assert!(matches!(result, BillingScreen::Confirmation { .. }));
    assert!(store.state.borrow().rules.is_empty());
}

#[test]
fn 作成確定時に名簿の版が変わっていたら候補変更として設定を作らない() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    let BillingScreen::Ready(s2) = block_on(b.submit_schedule(
        &s1.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "1000".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People");
    };
    let BillingScreen::Confirmation {
        session: confirm, ..
    } = block_on(b.submit_people(
        &s2.id,
        ExpenseForm {
            title: "家賃".into(),
            amount: "1000".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            ..ExpenseForm::default()
        },
    ))
    .unwrap()
    else {
        panic!("expected Confirmation");
    };

    store.state.borrow_mut().race_roster_on_create = true;
    let err = block_on(b.create(&confirm.id)).unwrap_err();
    assert_eq!(err, AppError::Form(FormError::CandidatesChanged));
    assert!(store.state.borrow().rules.is_empty());
    assert!(store.state.borrow().billing_draft.is_some());
}

#[test]
fn 作成確定時の番号衝突は再試行し作成済みの再送は期限後でも同じ番号を返す() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    let BillingScreen::Ready(s2) = block_on(b.submit_schedule(
        &s1.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "1000".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People");
    };
    let BillingScreen::Confirmation {
        session: confirm, ..
    } = block_on(b.submit_people(
        &s2.id,
        ExpenseForm {
            title: "家賃".into(),
            amount: "1000".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Share(ShareSplit::Equal)),
            ..ExpenseForm::default()
        },
    ))
    .unwrap()
    else {
        panic!("expected Confirmation");
    };

    store.state.borrow_mut().create_retries_left = 2;
    assert_eq!(
        block_on(b.create(&confirm.id)).unwrap(),
        BillingScreen::Created { rule: rule_no(1) }
    );
    // 確認期限（10分）を過ぎた再送でも、作成済みの結果へ戻る。
    runtime.set(jst(2026, 11, 21, 12));
    assert_eq!(
        block_on(b.create(&confirm.id)).unwrap(),
        BillingScreen::Created { rule: rule_no(1) }
    );
}

#[test]
fn 予定入力の不正な周期や日付は予定不正エラーを返す() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    for (interval, first_month, first_run) in [
        ("0", "2026-11", "2026-11-25"),
        ("13", "2026-11", "2026-11-25"),
        ("1", "2026-13", "2026-11-25"),
        ("1", "2026-11", "2026-02-30"),
    ] {
        let err = block_on(b.submit_schedule(
            &s1.id,
            ScheduleInput {
                title: "家賃".into(),
                amount: "1000".into(),
                interval: interval.into(),
                first_month: first_month.into(),
                first_run: first_run.into(),
            },
        ))
        .unwrap_err();
        assert_eq!(err, AppError::Billing(BillingFlowError::InvalidSchedule));
    }
}

#[test]
fn 終了確認は境界より後の既存立替の対象月を集めて示し確定後の再送も同じ結果へ戻る() {
    let store = FakeStore::new();
    let members = store.state.borrow().members.clone();
    store.add_rule(variable_rule(1, &members));
    store.add_registered_occurrence(rule_no(1), month("2026-11"), 1);
    store.add_registered_occurrence(rule_no(1), month("2026-12"), 2);
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(end_session) = block_on(b.start_end(rule_no(1))).unwrap() else {
        panic!("expected End Ready");
    };
    let BillingScreen::EndConfirmation {
        session: confirm,
        after,
        ..
    } = block_on(b.submit_end_month(&end_session.id, "2026-11")).unwrap()
    else {
        panic!("expected EndConfirmation");
    };
    assert_eq!(after, vec![month("2026-12")]);

    store.state.borrow_mut().race_end_duplicate = true;
    assert_eq!(
        block_on(b.confirm_end(&confirm.id)).unwrap(),
        BillingScreen::Ended
    );
    assert_eq!(delivery.checked_posting.get(), 0);
    assert_eq!(delivery.delivered_endings.get(), 1);
    // 期限後の再送も同じ終了結果に戻り、未配送なら配送を試みる。
    runtime.set(jst(2026, 11, 21, 12));
    assert_eq!(
        block_on(b.confirm_end(&confirm.id)).unwrap(),
        BillingScreen::Ended
    );
    assert_eq!(delivery.delivered_endings.get(), 2);
}

#[test]
fn 終了の保存後に応答が失われても同一確認の再照会で1回目に成功し終了通知配送へ進む() {
    let store = FakeStore::new();
    let members = store.state.borrow().members.clone();
    store.add_rule(variable_rule(1, &members));
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(end_session) = block_on(b.start_end(rule_no(1))).unwrap() else {
        panic!("expected End Ready");
    };
    let BillingScreen::EndConfirmation {
        session: confirm, ..
    } = block_on(b.submit_end_month(&end_session.id, "2026-11")).unwrap()
    else {
        panic!("expected EndConfirmation");
    };

    // 保存されていない結果不明はそのまま WriteUnknown を返し、配送を呼ばない。
    store.state.borrow_mut().fail_end_unknown = true;
    assert_eq!(
        block_on(b.confirm_end(&confirm.id)).unwrap_err(),
        AppError::Storage(StorageError::WriteUnknown)
    );
    assert_eq!(delivery.delivered_endings.get(), 0);

    // 保存は成功したが応答だけ失われた場合は、1回目の処理内で再照会して成功し配送へ進む。
    store.state.borrow_mut().lose_end_reply = true;
    assert_eq!(
        block_on(b.confirm_end(&confirm.id)).unwrap(),
        BillingScreen::Ended
    );
    assert_eq!(delivery.checked_posting.get(), 0);
    assert_eq!(delivery.delivered_endings.get(), 1);
}

#[test]
fn 終了済みの設定と初回より前の終了月は拒む() {
    let store = FakeStore::new();
    let members = store.state.borrow().members.clone();
    store.add_rule(variable_rule(1, &members));
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(end_session) = block_on(b.start_end(rule_no(1))).unwrap() else {
        panic!("expected End Ready");
    };
    assert_eq!(
        block_on(b.submit_end_month(&end_session.id, "2026-10")).unwrap_err(),
        AppError::Billing(BillingFlowError::InvalidEnding)
    );
    store.state.borrow_mut().rules[0].ending = Some(month("2026-11"));
    assert_eq!(
        block_on(b.submit_end_month(&end_session.id, "2026-11")).unwrap_err(),
        AppError::Billing(BillingFlowError::AlreadyEnded)
    );
    assert_eq!(
        block_on(b.start_end(rule_no(1))).unwrap_err(),
        AppError::Draft(DraftError::Unavailable)
    );
}

#[test]
fn 登録待ちの請求回は請求なしの確認と確定を経て依頼整理を呼び再送も冪等になる() {
    let store = FakeStore::new();
    let members = store.state.borrow().members.clone();
    store.add_rule(variable_rule(1, &members));
    store.add_occurrence(rule_no(1), month("2026-11"));
    let runtime = FakeRuntime::new(jst(2026, 11, 25, 19));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::SkipConfirmation {
        confirmation,
        source,
        ..
    } = block_on(b.start_skip(rule_no(1), month("2026-11"), SkipSource::Detail)).unwrap()
    else {
        panic!("expected SkipConfirmation");
    };
    assert_eq!(source, SkipSource::Detail);
    assert_eq!(
        block_on(b.confirm_skip(&confirmation)).unwrap(),
        BillingScreen::SkipResult { rule: rule_no(1) }
    );
    assert_eq!(delivery.delivered_requests.get(), 1);
    assert_eq!(
        block_on(b.confirm_skip(&confirmation)).unwrap(),
        BillingScreen::SkipResult { rule: rule_no(1) }
    );
    assert_eq!(store.state.borrow().skips.len(), 1);
}

#[test]
fn 請求なしの確定で登録と競合して既に登録済みなら最新の立替の案内へ移す() {
    let store = FakeStore::new();
    let members = store.state.borrow().members.clone();
    store.add_rule(variable_rule(1, &members));
    store.add_occurrence(rule_no(1), month("2026-11"));
    let runtime = FakeRuntime::new(jst(2026, 11, 25, 19));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::SkipConfirmation { confirmation, .. } =
        block_on(b.start_skip(rule_no(1), month("2026-11"), SkipSource::Request)).unwrap()
    else {
        panic!("expected SkipConfirmation");
    };
    let rival_key = RecordKey::parse("rival-record").unwrap();
    store.state.borrow_mut().race_skip_registered =
        Some((rule_no(1), month("2026-11"), rival_key.clone()));

    assert_eq!(
        block_on(b.confirm_skip(&confirmation)).unwrap(),
        BillingScreen::Blocked(OccurrenceBlock::AlreadyRegistered { record: rival_key })
    );
    assert!(store.state.borrow().skips.is_empty());
}

#[test]
fn 終了境界より後の回は金額登録を拒んで終了案内を出し請求なしは許す() {
    let store = FakeStore::new();
    let members = store.state.borrow().members.clone();
    let mut r = variable_rule(1, &members);
    r.ending = Some(month("2026-11"));
    store.add_rule(r);
    store.add_occurrence(rule_no(1), month("2026-12"));
    let runtime = FakeRuntime::new(jst(2026, 12, 26, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let blocked = block_on(b.start_registration(rule_no(1), month("2026-12"))).unwrap();
    assert_eq!(
        blocked,
        BillingScreen::Blocked(OccurrenceBlock::Ended {
            occurrence: BillingOccurrence {
                rule: rule_no(1),
                month: month("2026-12"),
                interval: roomshare_domain::billing::IntervalMonths::new(1).unwrap(),
            },
            last: month("2026-11"),
        })
    );
    let skip = block_on(b.start_skip(rule_no(1), month("2026-12"), SkipSource::Detail)).unwrap();
    assert!(matches!(skip, BillingScreen::SkipConfirmation { .. }));
}

#[test]
fn 別チャンネルのセッションではフォームを開けず操作できない() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b1 = flow(&store, &runtime, &delivery, channel(10));
    let b2 = flow(&store, &runtime, &delivery, channel(20));

    let BillingScreen::Ready(s1) = block_on(b1.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    assert_eq!(
        block_on(b2.open_session(&s1.id)).unwrap_err(),
        AppError::Draft(DraftError::Unavailable)
    );
}

#[test]
fn 請求なしの保存後に応答が失われても同一確認の再照会で1回目に成功し見つからなければ結果不明を保つ()
{
    let store = FakeStore::new();
    let members = store.state.borrow().members.clone();
    store.add_rule(variable_rule(1, &members));
    store.add_occurrence(rule_no(1), month("2026-11"));
    let runtime = FakeRuntime::new(jst(2026, 11, 25, 19));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::SkipConfirmation { confirmation, .. } =
        block_on(b.start_skip(rule_no(1), month("2026-11"), SkipSource::Request)).unwrap()
    else {
        panic!("expected SkipConfirmation");
    };

    // 保存されていない結果不明はそのまま WriteUnknown を返す。
    store.state.borrow_mut().fail_skip_unknown = true;
    assert_eq!(
        block_on(b.confirm_skip(&confirmation)).unwrap_err(),
        AppError::Storage(StorageError::WriteUnknown)
    );
    assert_eq!(delivery.delivered_requests.get(), 0);

    // 保存は成功したが応答だけ失われた場合は、1回目の処理内で再照会して成功し依頼整理まで進む。
    store.state.borrow_mut().lose_skip_reply = true;
    assert_eq!(
        block_on(b.confirm_skip(&confirmation)).unwrap(),
        BillingScreen::SkipResult { rule: rule_no(1) }
    );
    assert_eq!(delivery.delivered_requests.get(), 1);
}

#[test]
fn 下書きの保存後に応答が失われても同一送信の再照会で1回目に成功し見つからなければ結果不明を保つ() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(s1) = block_on(b.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Ready");
    };
    let schedule = ScheduleInput {
        title: "家賃".into(),
        amount: "1000".into(),
        interval: "1".into(),
        first_month: "2026-11".into(),
        first_run: "2026-11-25".into(),
    };

    // 保存されていない結果不明はそのまま WriteUnknown を返す。
    store.state.borrow_mut().fail_draft_unknown = true;
    assert_eq!(
        block_on(b.submit_schedule(&s1.id, schedule.clone())).unwrap_err(),
        AppError::Storage(StorageError::WriteUnknown)
    );
    assert!(store.state.borrow().billing_draft.is_none());

    // 保存は成功したが応答だけ失われた場合は、1回目の処理内で再照会して次の段階へ進む。
    store.state.borrow_mut().lose_draft_reply = true;
    let BillingScreen::Ready(next) = block_on(b.submit_schedule(&s1.id, schedule)).unwrap() else {
        panic!("expected People Ready");
    };
    assert_eq!(next.stage, BillingStage::People);
    assert!(store.state.borrow().billing_draft.is_some());
}

#[test]
fn 変動型の分担提出では個別金額を拒み下書きと段階を変えない() {
    let store = FakeStore::new();
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let b = flow(&store, &runtime, &delivery, channel(10));

    let BillingScreen::Ready(v_sched) = block_on(b.start_kind(BillingKind::Variable)).unwrap()
    else {
        panic!("expected Schedule Ready");
    };
    let BillingScreen::Ready(v_people) = block_on(b.submit_schedule(
        &v_sched.id,
        ScheduleInput {
            title: "電気代".into(),
            amount: String::new(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People Ready");
    };
    let before = store.state.borrow().billing_draft.clone();
    let result = block_on(b.submit_people(
        &v_people.id,
        ExpenseForm {
            title: "電気代".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Amounts),
            amounts: [("M-1".into(), "500".into()), ("M-2".into(), "700".into())].into(),
            ..ExpenseForm::default()
        },
    ));
    assert_eq!(result, Err(AppError::from(VariableSplitError::Amounts)));
    assert_eq!(store.state.borrow().billing_draft, before);
    assert_eq!(block_on(b.open_session(&v_people.id)), Ok(v_people));
}

#[test]
fn 固定型の分担提出では個別金額の入力段階へ進める() {
    let runtime = FakeRuntime::new(jst(2026, 11, 20, 12));
    let delivery = Poster::default();
    let store2 = FakeStore::new();
    let b2 = flow(&store2, &runtime, &delivery, channel(10));
    let BillingScreen::Ready(f_sched) = block_on(b2.start_kind(BillingKind::Fixed)).unwrap() else {
        panic!("expected Schedule Ready");
    };
    let BillingScreen::Ready(f_people) = block_on(b2.submit_schedule(
        &f_sched.id,
        ScheduleInput {
            title: "家賃".into(),
            amount: "1200".into(),
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        },
    ))
    .unwrap() else {
        panic!("expected People Ready");
    };
    let BillingScreen::Ready(f_amounts) = block_on(b2.submit_people(
        &f_people.id,
        ExpenseForm {
            title: "家賃".into(),
            amount: "1200".into(),
            payer: "M-1".into(),
            participants: vec!["M-1".into(), "M-2".into()],
            split: Some(SplitMethod::Amounts),
            ..ExpenseForm::default()
        },
    ))
    .unwrap() else {
        panic!("expected Amounts Ready");
    };
    assert_eq!(f_amounts.stage, BillingStage::Amounts);
}
