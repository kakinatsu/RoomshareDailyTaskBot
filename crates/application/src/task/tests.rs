//! 手順を、D1 と同じ条件で書く記憶の中の保存先で確かめる。
use super::*;
use roomshare_domain::task::TaskEventKind as Kind;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// 保存先も配信も待たないので、1 回で終わる。
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("the in-memory store never waits"),
    }
}

#[derive(Default)]
struct Memory {
    tasks: RefCell<BTreeMap<String, Task>>,
    /// 鍵ごとの操作。D1 と同じく、操作した人で絞って読む。
    operations: RefCell<HashMap<OperationKey, (DiscordUserId, Operation)>>,
    records: RefCell<Vec<TaskRecord>>,
    forms: RefCell<BTreeMap<String, TaskForm>>,
    posts: RefCell<BTreeMap<String, bool>>,
    /// 次の記録の書き込みを、書いたかどうか分からない失敗にする。
    fail_apply: Cell<bool>,
    /// 操作を読むと、規則に合わない（`Invalid`）か、読めない（`Unreadable`）。
    broken_operations: Cell<Option<StoreError>>,
    actor: Cell<Option<DiscordUserId>>,
}

impl Memory {
    fn me(&self) -> DiscordUserId {
        self.actor.get().unwrap()
    }
    fn revision(&self, task: &TaskId) -> Option<Revision> {
        self.tasks.borrow().get(task.as_str()).map(Task::revision)
    }
}

impl TaskStore for Memory {
    async fn open_task_count(&self) -> Result<u64, StoreError> {
        Ok(self
            .tasks
            .borrow()
            .values()
            .filter(|t| t.state() == TaskState::Open)
            .count()
            .try_into()
            .unwrap())
    }
    async fn record_count(&self, task: Option<&TaskId>) -> Result<u64, StoreError> {
        Ok(self
            .records
            .borrow()
            .iter()
            .filter(|r| task.is_none_or(|t| r.event().after().id() == t))
            .count()
            .try_into()
            .unwrap())
    }
    async fn task(&self, id: &TaskId) -> Result<Option<Task>, StoreError> {
        Ok(self.tasks.borrow().get(id.as_str()).cloned())
    }
    async fn open_tasks(&self, _: Page) -> Result<Vec<Task>, StoreError> {
        Ok(self
            .tasks
            .borrow()
            .values()
            .filter(|t| t.state() == TaskState::Open)
            .cloned()
            .collect())
    }
    async fn records(&self, task: Option<&TaskId>, _: Page) -> Result<Vec<TaskRecord>, StoreError> {
        Ok(self
            .records
            .borrow()
            .iter()
            .rev()
            .filter(|r| task.is_none_or(|t| r.event().after().id() == t))
            .cloned()
            .collect())
    }
    async fn record(&self, key: &OperationKey) -> Result<Option<TaskRecord>, StoreError> {
        Ok(self
            .records
            .borrow()
            .iter()
            .find(|r| r.key() == key)
            .cloned())
    }
    async fn record_key(&self, seq: RecordSeq) -> Result<Option<OperationKey>, StoreError> {
        Ok(self
            .records
            .borrow()
            .iter()
            .find(|r| r.seq() == seq)
            .map(|r| r.key().clone()))
    }
    async fn record_task(&self, seq: RecordSeq) -> Result<Option<TaskId>, StoreError> {
        Ok(self
            .records
            .borrow()
            .iter()
            .find(|r| r.seq() == seq)
            .map(|r| r.event().after().id().clone()))
    }
    async fn operation(&self, key: &OperationKey) -> Result<Option<Operation>, StoreError> {
        if let Some(e) = self.broken_operations.get() {
            return Err(e);
        }
        Ok(self
            .operations
            .borrow()
            .get(key)
            .filter(|(actor, _)| *actor == self.me())
            .map(|(_, op)| op.clone()))
    }
    async fn submit(&self, request: &TaskRequest, _: Timestamp) -> Result<(), StoreError> {
        let mut operations = self.operations.borrow_mut();
        let entry = operations.entry(request.key()).or_insert((
            self.me(),
            Operation {
                request: request.clone(),
                state: OperationState::Pending,
            },
        ));
        if matches!(entry.1.state, OperationState::Awaiting { .. }) {
            entry.1.state = OperationState::Pending;
        }
        Ok(())
    }
    async fn hold(
        &self,
        request: &TaskRequest,
        confirmation: &SessionId,
        _: Timestamp,
    ) -> Result<(), StoreError> {
        self.operations
            .borrow_mut()
            .entry(request.key())
            .or_insert((
                self.me(),
                Operation {
                    request: request.clone(),
                    state: OperationState::Awaiting {
                        confirmation: confirmation.clone(),
                    },
                },
            ));
        Ok(())
    }
    async fn apply(
        &self,
        request: &TaskRequest,
        kind: TaskEventKind,
        at: Timestamp,
        before: Option<&Task>,
        after: &Task,
    ) -> Result<(), StoreError> {
        if self.fail_apply.replace(false) {
            return Err(StoreError::WriteUnknown);
        }
        let key = request.key();
        let pending = self
            .operations
            .borrow()
            .get(&key)
            .is_some_and(|(_, op)| op.state == OperationState::Pending);
        if !pending || self.revision(&request.task) != before.map(Task::revision) {
            return Ok(());
        }
        let seq = RecordSeq::new(u64::try_from(self.records.borrow().len()).unwrap() + 1).unwrap();
        let reason = match kind {
            Kind::Cancel => Some(CancelReason::parse(request.reason()).unwrap()),
            Kind::Create
            | Kind::Edit
            | Kind::Complete
            | Kind::Reopen
            | Kind::Undo
            | Kind::UndoCreate => None,
        };
        let event =
            TaskEvent::restore(request.actor, kind, at, before.cloned(), after.clone()).unwrap();
        self.records
            .borrow_mut()
            .push(TaskRecord::restore(seq, request.key(), reason, event).unwrap());
        self.tasks
            .borrow_mut()
            .insert(after.id().as_str().into(), after.clone());
        self.posts
            .borrow_mut()
            .insert(after.id().as_str().into(), true);
        if let Some((_, op)) = self.operations.borrow_mut().get_mut(&key) {
            op.state = OperationState::Applied;
        }
        Ok(())
    }
    async fn settle(
        &self,
        key: &OperationKey,
        task: &TaskId,
        read: Option<Revision>,
        settlement: Settlement,
    ) -> Result<(), StoreError> {
        if self.revision(task) != read {
            return Ok(());
        }
        if let Some((_, op)) = self.operations.borrow_mut().get_mut(key) {
            if op.state == OperationState::Pending {
                op.state = match settlement {
                    Settlement::Unchanged => OperationState::Unchanged,
                    Settlement::Rejected(r) => OperationState::Rejected(r),
                };
            }
        }
        Ok(())
    }
    async fn put_form(&self, form: &TaskForm) -> Result<(), StoreError> {
        self.forms
            .borrow_mut()
            .insert(form.id.as_str().into(), form.clone());
        Ok(())
    }
    async fn form(&self, id: &SessionId) -> Result<Option<TaskForm>, StoreError> {
        Ok(self.forms.borrow().get(id.as_str()).cloned())
    }
    async fn post_pending(&self, task: &TaskId) -> Result<Option<bool>, StoreError> {
        Ok(self.posts.borrow().get(task.as_str()).copied())
    }
    async fn mark_post_stale(&self, task: &TaskId) -> Result<(), StoreError> {
        if let Some(dirty) = self.posts.borrow_mut().get_mut(task.as_str()) {
            *dirty = true;
        }
        Ok(())
    }
}

struct Clock {
    now: Cell<i64>,
    next: Cell<u8>,
    fail_at: Cell<Option<u8>>,
}

impl Runtime for Clock {
    fn now(&self) -> Timestamp {
        Timestamp::from_signed_unix_millis(self.now.get())
    }
    fn fresh_session(&self) -> Result<SessionId, IdUnavailable> {
        let n = self.next.get();
        self.next.set(n + 1);
        if self.fail_at.get() == Some(n) {
            return Err(IdUnavailable);
        }
        Ok(SessionId::from_bytes([n; 16]))
    }
    fn form_lifetime(&self) -> Duration {
        Duration::from_millis(600_000)
    }
}

/// 公開投稿を、呼ばれたら整理済みにする。
struct Posts<'a>(&'a Memory);

impl TaskPostReconciler for Posts<'_> {
    async fn reconcile(&self, task: &TaskId) {
        if let Some(dirty) = self.0.posts.borrow_mut().get_mut(task.as_str()) {
            *dirty = false;
        }
    }
}

const START: i64 = 1_795_000_000_000;

fn user(id: &str) -> DiscordUserId {
    DiscordUserId::parse(id).unwrap()
}
fn scope(actor: &str) -> FormScope {
    FormScope {
        guild: GuildId::parse("100000000000000002").unwrap(),
        actor: user(actor),
        channel: ChannelId::parse("100000000000000004").unwrap(),
    }
}
const ME: &str = "100000000000000003";
const OTHER: &str = "100000000000000009";

struct World {
    store: Memory,
    clock: Clock,
}

impl World {
    fn new() -> Self {
        Self {
            store: Memory::default(),
            clock: Clock {
                now: Cell::new(START),
                next: Cell::new(1),
                fail_at: Cell::new(None),
            },
        }
    }
    fn as_user<T>(
        &self,
        actor: &str,
        f: impl FnOnce(&Tasks<'_, Memory, Clock, Posts<'_>>) -> T,
    ) -> T {
        self.store.actor.set(Some(user(actor)));
        let posts = Posts(&self.store);
        f(&Tasks::new(&self.store, &self.clock, &posts, scope(actor)))
    }
    fn run(
        &self,
        f: impl AsyncFnOnce(&Tasks<'_, Memory, Clock, Posts<'_>>) -> TaskResult<TaskScreen>,
    ) -> TaskResult<TaskScreen> {
        self.as_user(ME, |t| block_on(f(t)))
    }
    fn later(&self, ms: i64) {
        self.clock.now.set(self.clock.now.get() + ms);
    }
}

fn input(title: &str) -> TaskInput {
    TaskInput {
        title: title.into(),
        description: String::new(),
        deadline: "11/25".into(),
        assignees: vec![ME.into()],
    }
}

fn ready_form(screen: TaskResult<TaskScreen>) -> TaskForm {
    match screen {
        Ok(TaskScreen::Ready {
            form,
            problem: None,
        }) => form,
        other => panic!("not ready: {other:?}"),
    }
}

fn outcome(screen: TaskResult<TaskScreen>) -> Outcome {
    match screen {
        Ok(TaskScreen::Outcome(o)) => o,
        other => panic!("not an outcome: {other:?}"),
    }
}

/// 作ったタスクの結果と、そのフォーム。
fn create(w: &World, title: &str) -> (Outcome, TaskForm) {
    let form = ready_form(w.run(async |t| t.prepare_new().await));
    let done =
        outcome(w.run(async |t| t.submit(&form.id, Ok(FormFields::Task(input(title)))).await));
    (done, form)
}

#[test]
fn 一覧のページ番号は十万ページまで受け付ける() {
    assert_eq!(Page::new(100_000).map(Page::get), Some(100_000));
    assert_eq!(Page::new(100_001), None);
}

#[test]
fn creating_records_once_and_a_resent_form_returns_the_same_result() {
    let w = World::new();
    let (first, form) = create(&w, "風呂掃除");
    assert_eq!(first.result, OutcomeKind::Applied(Kind::Create));
    assert_eq!(first.task.revision(), Revision::FIRST);
    assert_eq!(first.task.id().as_str(), format!("T-{}", form.root));
    // 結果を出す前に公開投稿を整理する。
    assert!(!first.post_pending);
    let key = OriginalKey::Form(form.root.clone());
    assert_eq!(first.undo.as_ref().map(|(k, _)| k), Some(&key));
    // 同じフォームを送り直しても、記録は増えない。期限の後でもよい。
    w.later(600_000);
    let again = outcome(w.run(async |t| {
        t.submit(&form.id, Ok(FormFields::Task(input("別の件名"))))
            .await
    }));
    assert_eq!(again.task, first.task);
    assert_eq!(w.store.records.borrow().len(), 1);
    // 元に戻せる時間を過ぎたので、ボタンは出さない。
    assert_eq!(again.undo, None);
}

#[test]
fn invalid_input_returns_the_form_with_the_reason_and_records_nothing() {
    let w = World::new();
    let form = ready_form(w.run(async |t| t.prepare_new().await));
    let mut bad = input("");
    bad.description = "説明は残す".into();
    let screen = w.run(async |t| t.submit(&form.id, Ok(FormFields::Task(bad.clone()))).await);
    let Ok(TaskScreen::Ready {
        form: again,
        problem,
    }) = screen
    else {
        panic!("{screen:?}")
    };
    assert_eq!(problem, Some(Rejection::Input(InputError::Title)));
    assert_ne!(again.id, form.id);
    assert_eq!(again.root, form.root);
    assert_eq!(again.input, bad);
    assert!(w.store.operations.borrow().is_empty());
}

#[test]
fn forms_are_checked_for_owner_expiry_and_shape_before_anything_is_written() {
    let w = World::new();
    let form = ready_form(w.run(async |t| t.prepare_new().await));
    let task = Ok(FormFields::Task(input("件名")));
    assert_eq!(
        w.as_user(OTHER, |t| block_on(t.submit(&form.id, task.clone()))),
        Err(TaskProblem::Unavailable)
    );
    let unknown = SessionId::from_bytes([99; 16]);
    assert_eq!(
        w.run(async |t| t.submit(&unknown, task.clone()).await),
        Err(TaskProblem::Missing)
    );
    assert_eq!(
        w.run(async |t| t
            .submit(&form.id, Ok(FormFields::Reason("理由".into())))
            .await),
        Err(TaskProblem::Malformed)
    );
    assert_eq!(
        w.run(async |t| t.submit(&form.id, Err(MalformedFields)).await),
        Err(TaskProblem::Malformed)
    );
    w.later(600_000);
    // 期限切れは、値の形より先に分かる。
    assert_eq!(
        w.run(async |t| t.submit(&form.id, Err(MalformedFields)).await),
        Err(TaskProblem::Expired)
    );
    assert!(w.store.operations.borrow().is_empty());
}

#[test]
fn cancelling_waits_for_confirmation_and_a_resent_reason_shows_the_same_confirmation() {
    let w = World::new();
    let (created, _) = create(&w, "風呂掃除");
    let id = created.task.id().clone();
    let form = ready_form(w.run(async |t| t.prepare_change(&id, Revision::FIRST, true).await));
    assert_eq!(form.stage, FormStage::Cancel(Revision::FIRST));
    let reason = Ok(FormFields::Reason("今回は不要".into()));
    let Ok(TaskScreen::CancelConfirmation(confirm)) =
        w.run(async |t| t.submit(&form.id, reason.clone()).await)
    else {
        panic!()
    };
    assert_eq!(confirm.reason, "今回は不要");
    assert_eq!(confirm.input.title, "風呂掃除");
    // 送り直すと、最初の理由と同じ確認に戻る。
    let Ok(TaskScreen::CancelConfirmation(again)) = w.run(async |t| {
        t.submit(&form.id, Ok(FormFields::Reason("別の理由".into())))
            .await
    }) else {
        panic!()
    };
    assert_eq!(again, confirm);
    assert_eq!(w.store.records.borrow().len(), 1);
    let done = outcome(w.run(async |t| t.confirm_cancel(&confirm.id).await));
    assert_eq!(done.result, OutcomeKind::Applied(Kind::Cancel));
    assert_eq!(done.task.state(), TaskState::Cancelled);
    assert_eq!(done.undo, None);
    let record = w.store.records.borrow().last().cloned().unwrap();
    assert_eq!(
        record.reason().map(CancelReason::as_str),
        Some("今回は不要")
    );
    // 確定の後に押し直しても、同じ結果。
    let replay = outcome(w.run(async |t| t.confirm_cancel(&confirm.id).await));
    assert_eq!(replay.task, done.task);
    assert_eq!(w.store.records.borrow().len(), 2);
}

#[test]
fn an_empty_cancel_reason_returns_the_form() {
    let w = World::new();
    let (created, _) = create(&w, "風呂掃除");
    let id = created.task.id().clone();
    let form = ready_form(w.run(async |t| t.prepare_change(&id, Revision::FIRST, true).await));
    let screen = w.run(async |t| t.submit(&form.id, Ok(FormFields::Reason(" ".into()))).await);
    assert!(matches!(
        screen,
        Ok(TaskScreen::Ready {
            problem: Some(Rejection::Reason),
            ..
        })
    ));
}

#[test]
fn preparing_a_change_from_an_old_version_points_back_to_the_task() {
    let w = World::new();
    let (created, _) = create(&w, "風呂掃除");
    let id = created.task.id().clone();
    let interaction = InteractionId::parse("200000000000000010").unwrap();
    let done = outcome(w.run(async |t| {
        t.toggle(interaction, &id, Revision::FIRST, Toggle::Complete)
            .await
    }));
    assert_eq!(done.result, OutcomeKind::Applied(Kind::Complete));
    assert_eq!(
        w.run(async |t| t.prepare_change(&id, Revision::FIRST, false).await),
        Err(TaskProblem::Stale(id.clone()))
    );
    // 完了済みに、別の操作でもう一度完了を押しても、版は増えない。
    let second = InteractionId::parse("200000000000000011").unwrap();
    let again = outcome(w.run(async |t| {
        t.toggle(second, &id, Revision::FIRST, Toggle::Complete)
            .await
    }));
    assert_eq!(again.result, OutcomeKind::Unchanged);
    assert_eq!(again.task.revision(), done.task.revision());
    // 古い版からの再開は通らない。
    let third = InteractionId::parse("200000000000000012").unwrap();
    let stale =
        outcome(w.run(async |t| t.toggle(third, &id, Revision::FIRST, Toggle::Reopen).await));
    assert_eq!(stale.result, OutcomeKind::Rejected(Rejection::Stale));
}

#[test]
fn only_the_person_who_did_it_can_undo() {
    let w = World::new();
    let (created, form) = create(&w, "風呂掃除");
    let original = OriginalKey::Form(form.root);
    assert_eq!(
        w.as_user(OTHER, |t| block_on(t.undo(&original))),
        Err(TaskProblem::Unavailable)
    );
    let undone = outcome(w.run(async |t| t.undo(&original).await));
    assert_eq!(undone.result, OutcomeKind::Applied(Kind::UndoCreate));
    assert_eq!(undone.task.state(), TaskState::Cancelled);
    assert_eq!(
        undone.task.revision(),
        created.task.revision().next().unwrap()
    );
    assert_eq!(undone.undo, None);
}

#[test]
fn a_lost_write_offers_a_retry_that_finishes_the_same_operation() {
    let w = World::new();
    let form = ready_form(w.run(async |t| t.prepare_new().await));
    w.store.fail_apply.set(true);
    let screen = w.run(async |t| {
        t.submit(&form.id, Ok(FormFields::Task(input("件名"))))
            .await
    });
    let key = OperationKey::Original(OriginalKey::Form(form.root.clone()));
    assert_eq!(screen, Ok(TaskScreen::Retry(key.clone())));
    assert!(w.store.records.borrow().is_empty());
    let done = outcome(w.run(async |t| t.retry(&key).await));
    assert_eq!(done.result, OutcomeKind::Applied(Kind::Create));
    assert_eq!(done.task.content().title.as_str(), "件名");
    // ほかの人は、この操作を再確認できない。
    assert_eq!(
        w.as_user(OTHER, |t| block_on(t.retry(&key))),
        Err(TaskProblem::Unavailable)
    );
}

#[test]
fn details_history_and_reasons_read_the_records() {
    let w = World::new();
    let (created, _) = create(&w, "風呂掃除");
    let id = created.task.id().clone();
    let Ok(TaskScreen::Detail(d)) = w.run(async |t| t.detail(&id, Page::FIRST).await) else {
        panic!()
    };
    assert_eq!(d.records.len(), 1);
    assert!(!d.post_pending);
    let seq = d.records[0].seq();
    assert!(matches!(
        w.run(async |t| t.detail_of_record(seq).await),
        Ok(TaskScreen::Detail(_))
    ));
    assert!(matches!(
        w.run(async |t| t.reason(seq).await),
        Ok(TaskScreen::Reason(_))
    ));
    let missing = TaskId::parse("T-none").unwrap();
    assert_eq!(
        w.run(async |t| t.detail(&missing, Page::FIRST).await),
        Err(TaskProblem::Missing)
    );
    // 出し直すと、整理待ちにしてから整理する。
    let Ok(TaskScreen::Detail(d)) = w.run(async |t| t.resync(&id).await) else {
        panic!()
    };
    assert!(!d.post_pending);
}

#[test]
fn a_resent_form_whose_stored_operation_breaks_the_rules_is_not_overwritten() {
    let w = World::new();
    let form = ready_form(w.run(async |t| t.prepare_new().await));
    w.store.broken_operations.set(Some(StoreError::Invalid));
    assert_eq!(
        w.run(async |t| t
            .submit(&form.id, Ok(FormFields::Task(input("件名"))))
            .await),
        Err(TaskProblem::Store(StoreError::Invalid))
    );
    assert!(w.store.operations.borrow().is_empty());
    // 読めないだけなら、新しい送信として受ける（受け付けの後の読み直しも失敗するので、再確認になる）。
    w.store.broken_operations.set(Some(StoreError::Unreadable));
    let screen = w.run(async |t| {
        t.submit(&form.id, Ok(FormFields::Task(input("件名"))))
            .await
    });
    assert!(matches!(screen, Ok(TaskScreen::Retry(_))), "{screen:?}");
    assert_eq!(w.store.operations.borrow().len(), 1);
}

#[test]
fn 通常タスク準備のどのid発行で失敗してもフォームを保存しない() {
    for occurrence in [1, 2] {
        let w = World::new();
        w.clock.fail_at.set(Some(occurrence));
        assert_eq!(
            w.run(async |t| t.prepare_new().await),
            Err(TaskProblem::IdUnavailable)
        );
        assert_eq!(*w.store.forms.borrow(), BTreeMap::new());
    }
}

#[test]
fn 総件数は未完了と全履歴とタスク別履歴を区別して画面へ渡す() {
    let w = World::new();
    let (first, _) = create(&w, "掃除");
    create(&w, "買い物");
    outcome(w.run(async |t| {
        t.toggle(
            InteractionId::parse("99").unwrap(),
            first.task.id(),
            Revision::FIRST,
            Toggle::Complete,
        )
        .await
    }));
    let list = w.run(async |t| t.list(Page::FIRST).await).unwrap();
    assert_eq!(
        list,
        TaskScreen::List {
            tasks: w
                .store
                .tasks
                .borrow()
                .values()
                .filter(|t| t.state() == TaskState::Open)
                .cloned()
                .collect(),
            total: 1,
            page: Page::FIRST
        }
    );
    let history = w.run(async |t| t.history(Page::FIRST).await).unwrap();
    assert_eq!(
        history,
        TaskScreen::History {
            records: w.store.records.borrow().iter().rev().cloned().collect(),
            total: 3,
            page: Page::FIRST
        }
    );
    let expected = Detail {
        task: w
            .store
            .tasks
            .borrow()
            .get(first.task.id().as_str())
            .unwrap()
            .clone(),
        records: w
            .store
            .records
            .borrow()
            .iter()
            .rev()
            .filter(|r| r.event().after().id() == first.task.id())
            .cloned()
            .collect(),
        total: 2,
        page: Page::FIRST,
        post_pending: false,
    };
    assert_eq!(
        w.run(async |t| t.detail(first.task.id(), Page::FIRST).await),
        Ok(TaskScreen::Detail(expected))
    );
}
