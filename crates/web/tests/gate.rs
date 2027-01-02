#![allow(
    clippy::unwrap_used,
    clippy::unimplemented,
    clippy::arithmetic_side_effects,
    reason = "試験は前提が崩れたらその場で止まってよい"
)]
use roomshare_application::billing::delivery::{
    BillingPostOutcome, BillingPostStore, BillingRequestPublisher, BillingRulePublisher,
};
use roomshare_application::billing::entry::{SkipStore, Skipping, Target};
use roomshare_application::billing::setup::{Ending, NewRule, SetupStore};
use roomshare_application::billing::{BillingEndingPost, BillingRule, BillingSkip};
use roomshare_application::error::{AppError, StorageError};
use roomshare_application::ids::{ConfirmationId, SessionId};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::login::{LinkKey, LoginKey, LoginStore, Logins};
use roomshare_application::member::{MemberDirectory, ProfileUnavailable};
use roomshare_application::post::{Claim, PostState};
use roomshare_application::record::delivery::PostOutcome;
use roomshare_application::record::delivery::RecordPublisher;
use roomshare_application::record::entry::{EntryStore, MembersVersion, Premise};
use roomshare_application::record::query::AccountingReadStore;
use roomshare_application::record::{AppResult, Change, Member, Receipt};
use roomshare_application::task::board::{Extent, Finished, TaskReadStore};
use roomshare_application::task::{StoreError, TaskRecord};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::{DiscordProfile, DiscordUserId};
use roomshare_domain::task::{Task, TaskId};
use roomshare_domain::time::Timestamp;
use roomshare_domain::BookId;
use roomshare_web::{respond, Incoming, Method, Reply, Sources};
use std::cell::RefCell;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

const SITE: &str = "https://web.example";
const MINUTE: u64 = 60_000;

#[derive(Default)]
struct Memory {
    links: RefCell<Vec<(DiscordUserId, String, Timestamp)>>,
    logins: RefCell<Vec<(DiscordUserId, String, Timestamp)>>,
}

impl LoginStore for Memory {
    async fn save_link(
        &self,
        actor: DiscordUserId,
        key: &LinkKey,
        expires: Timestamp,
    ) -> AppResult<()> {
        let mut links = self.links.borrow_mut();
        links.retain(|l| l.0 != actor);
        links.push((actor, key.reveal().into(), expires));
        Ok(())
    }
    async fn exchange(
        &self,
        link: &LinkKey,
        login: &LoginKey,
        now: Timestamp,
        expires: Timestamp,
    ) -> AppResult<bool> {
        let mut links = self.links.borrow_mut();
        let Some(at) = links.iter().position(|l| l.1 == link.reveal() && l.2 > now) else {
            return Ok(false);
        };
        let (actor, ..) = links.remove(at);
        self.logins
            .borrow_mut()
            .push((actor, login.reveal().into(), expires));
        Ok(true)
    }
    async fn owner(&self, login: &LoginKey, now: Timestamp) -> AppResult<Option<DiscordUserId>> {
        Ok(self
            .logins
            .borrow()
            .iter()
            .find(|l| l.1 == login.reveal() && l.2 > now)
            .map(|l| l.0))
    }
    async fn clear(&self) -> AppResult<()> {
        self.links.borrow_mut().clear();
        self.logins.borrow_mut().clear();
        Ok(())
    }
}

/// 記録のない台帳。
struct EmptyBook;

impl AccountingReadStore for EmptyBook {
    fn book(&self) -> AppResult<BookId> {
        Ok(BookId::parse("test").unwrap())
    }
    async fn members(&self) -> AppResult<Vec<Member>> {
        Ok(vec![])
    }
    async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        Ok(vec![])
    }
    async fn billing_skips(&self) -> AppResult<Vec<BillingSkip>> {
        Ok(vec![])
    }
    async fn billing_rules(&self) -> AppResult<Vec<BillingRule>> {
        Ok(vec![])
    }
    async fn billing_months(&self, _: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        Ok(vec![])
    }
}

impl EntryStore for EmptyBook {
    async fn members_version(&self) -> AppResult<MembersVersion> {
        Ok(MembersVersion {
            version: 0,
            members: vec![],
        })
    }
    async fn recorded(&self, _: &ConfirmationId) -> AppResult<Option<Receipt>> {
        Ok(None)
    }
    async fn change_target(&self, _: &RecordKey, _: ChangeIntent) -> AppResult<Change> {
        Err(StorageError::ReceiptReadFailed.into())
    }
    async fn billing_target(
        &self,
        _: BillingRuleNo,
        _: BillingMonth,
        _: Timestamp,
    ) -> AppResult<Option<Target>> {
        Ok(None)
    }
    async fn record(&self, receipt: &Receipt, _: &Premise) -> AppResult<Receipt> {
        Ok(receipt.clone())
    }
}

impl SkipStore for EmptyBook {
    async fn skipped(&self, _: &SessionId) -> AppResult<Option<(BillingRuleNo, BillingMonth)>> {
        Ok(None)
    }
    async fn skip(&self, _: &Skipping, _: &str, _: Timestamp) -> AppResult<bool> {
        Ok(false)
    }
}

impl SetupStore for EmptyBook {
    async fn rule_made_by(&self, _: &SessionId) -> AppResult<Option<BillingRuleNo>> {
        Ok(None)
    }
    async fn add_rule(&self, _: NewRule<'_>) -> AppResult<Option<BillingRuleNo>> {
        Ok(None)
    }
    async fn rule_ended_by(
        &self,
        _: &SessionId,
    ) -> AppResult<Option<(BillingRuleNo, BillingMonth)>> {
        Ok(None)
    }
    async fn close_rule(&self, _: &Ending, _: Timestamp) -> AppResult<bool> {
        Ok(false)
    }
}

impl BillingPostStore for EmptyBook {
    async fn unsent_billing_posts(&self) -> AppResult<Vec<(BillingRuleNo, PostState)>> {
        Ok(vec![])
    }
    async fn claim_billing_post(&self, _: BillingRuleNo, _: &Claim) -> AppResult<bool> {
        Ok(false)
    }
    async fn billing_post_delivered(
        &self,
        _: BillingRuleNo,
        _: BillingPostOutcome,
    ) -> AppResult<()> {
        Ok(())
    }
    async fn unsent_billing_ending_posts(&self) -> AppResult<Vec<(BillingEndingPost, PostState)>> {
        Ok(vec![])
    }
    async fn claim_billing_ending_post(&self, _: BillingRuleNo, _: &Claim) -> AppResult<bool> {
        Ok(false)
    }
    async fn billing_ending_post_delivered(
        &self,
        _: BillingRuleNo,
        _: PostOutcome,
    ) -> AppResult<()> {
        Ok(())
    }
}

struct NoPosts;

impl BillingRulePublisher for NoPosts {
    async fn publish_rules(&self) -> AppResult<()> {
        Ok(())
    }
    async fn publish_endings(&self) -> AppResult<()> {
        Ok(())
    }
}

impl BillingRequestPublisher for NoPosts {
    async fn update_requests(&self) -> AppResult<()> {
        Ok(())
    }
}

impl RecordPublisher for NoPosts {
    type Error = AppError;
    async fn check_posting(&self) -> AppResult<()> {
        Ok(())
    }
    async fn publish(&self, _: &RecordKey) -> AppResult<()> {
        Ok(())
    }
}

/// タスクのない保存先。
struct NoTasks;

impl TaskReadStore for NoTasks {
    async fn open_count(&self) -> Result<u64, StoreError> {
        Ok(0)
    }
    async fn all_open(&self) -> Result<Vec<Task>, StoreError> {
        Ok(vec![])
    }
    async fn finished(&self, _: Extent) -> Result<Vec<Finished>, StoreError> {
        Ok(vec![])
    }
    async fn whole_history(&self, _: &TaskId) -> Result<Vec<TaskRecord>, StoreError> {
        Ok(vec![])
    }
}

struct NoOne;

impl MemberDirectory for NoOne {
    async fn profile(
        &self,
        _: DiscordUserId,
    ) -> Result<Option<DiscordProfile>, ProfileUnavailable> {
        Ok(None)
    }
}

/// この試験の保存先は待たないので、1回で終わる。
fn run<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unimplemented!("待つ保存先は使わない"),
    }
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap()
}
fn secret(n: u8) -> SessionId {
    SessionId::from_bytes([n; 16])
}
fn person(n: u8) -> DiscordUserId {
    DiscordUserId::parse(&format!("10000000000000000{n}")).unwrap()
}

struct Site {
    logins: Logins<Memory>,
}

impl Site {
    fn new() -> Self {
        Self {
            logins: Logins {
                store: Memory::default(),
            },
        }
    }
    fn issue(&self, who: u8, link: u8, now: u64) {
        run(self
            .logins
            .issue_link(person(who), &LinkKey::new(secret(link)), at(now)))
        .unwrap();
    }
    fn ask(&self, request: Incoming<'_>, new_login: u8, now: u64) -> Reply {
        run(respond(
            request,
            &self.logins,
            LoginKey::new(secret(new_login)),
            at(now),
            |actor| {
                Ok(Sources {
                    actor,
                    accounting: EmptyBook,
                    tasks: NoTasks,
                    directory: NoOne,
                    publisher: NoPosts,
                })
            },
        ))
    }
    fn log_in(&self, link: u8, new_login: u8, now: u64) -> Reply {
        let body = secret(link);
        self.ask(
            Incoming {
                body: body.as_str(),
                ..post("/api/login")
            },
            new_login,
            now,
        )
    }
    fn open(&self, login: u8, now: u64) -> Reply {
        let cookie = format!("theme=dark; __Host-login={}", secret(login));
        self.ask(
            Incoming {
                cookie: Some(&cookie),
                ..get("/api/session")
            },
            99,
            now,
        )
    }
}

fn get(path: &str) -> Incoming<'_> {
    Incoming {
        method: Method::Get,
        path,
        query: "",
        own_origin: SITE,
        origin: None,
        cookie: None,
        body: "",
    }
}
fn post(path: &str) -> Incoming<'_> {
    Incoming {
        method: Method::Post,
        origin: Some(SITE),
        ..get(path)
    }
}

#[test]
fn リンクは5分だけ有効() {
    let site = Site::new();
    site.issue(1, 1, 0);
    assert_eq!(site.log_in(1, 11, 5 * MINUTE), Reply::LinkUnusable);
    assert_eq!(
        site.log_in(1, 11, 5 * MINUTE - 1),
        Reply::LoggedIn {
            set_cookie: format!(
                "__Host-login={}; Max-Age=86400; Path=/; Secure; HttpOnly; SameSite=Strict",
                secret(11)
            )
        }
    );
}

#[test]
fn リンクは1回だけ使え_新しく出すと前のものは使えない() {
    let site = Site::new();
    site.issue(1, 1, 0);
    site.issue(1, 2, 0);
    assert_eq!(site.log_in(1, 11, 1), Reply::LinkUnusable);
    assert_eq!(site.log_in(2, 11, 1).status(), 204);
    assert_eq!(site.log_in(2, 12, 1), Reply::LinkUnusable);
    assert_eq!(site.open(12, 1), Reply::LoginRequired);
}

#[test]
fn ログインは24時間で切れ_使い続けても延びない() {
    let site = Site::new();
    site.issue(1, 1, 0);
    site.log_in(1, 11, 0);
    for hour in 0..24 {
        assert_eq!(site.open(11, hour * 60 * MINUTE), Reply::Done);
    }
    assert_eq!(site.open(11, 24 * 60 * MINUTE - 1), Reply::Done);
    assert_eq!(site.open(11, 24 * 60 * MINUTE), Reply::LoginRequired);
}

#[test]
fn 二つの端末で同時に使え_片方で入り直してももう片方は切れない() {
    let site = Site::new();
    for (link, login) in [(1, 11), (2, 12), (3, 13)] {
        site.issue(1, link, 0);
        site.log_in(link, login, 0);
    }
    for login in [11, 12, 13] {
        assert_eq!(site.open(login, 1), Reply::Done);
    }
}

#[test]
fn 全員の無効化は_ログインと未使用のリンクをどちらも止め_その後は入り直せる() {
    let site = Site::new();
    site.issue(1, 1, 0);
    site.log_in(1, 11, 0);
    site.issue(2, 2, 0);
    run(site.logins.log_out_everyone()).unwrap();
    assert_eq!(site.open(11, 1), Reply::LoginRequired);
    assert_eq!(site.log_in(2, 12, 1), Reply::LinkUnusable);
    site.issue(1, 3, 1);
    assert_eq!(site.log_in(3, 13, 2).status(), 204);
    assert_eq!(site.open(13, 3), Reply::Done);
}

#[test]
fn ほかのサイトや送信元の分からない書き込みは_リンクを使う前に断る() {
    let site = Site::new();
    site.issue(1, 1, 0);
    let key = secret(1);
    for origin in [None, Some("https://evil.example"), Some("null")] {
        let request = Incoming {
            origin,
            body: key.as_str(),
            ..post("/api/login")
        };
        assert_eq!(site.ask(request, 11, 1), Reply::ForeignOrigin, "{origin:?}");
    }
    assert_eq!(site.log_in(1, 11, 1).status(), 204);
}

#[test]
fn ログインしていなければ_あるパスもないパスも同じ応答を返す() {
    let site = Site::new();
    for path in ["/api/session", "/api/unknown"] {
        for cookie in [None, Some("__Host-login=x"), Some("other=1")] {
            let request = Incoming {
                cookie,
                ..get(path)
            };
            assert_eq!(site.ask(request, 11, 0), Reply::LoginRequired);
        }
    }
    site.issue(1, 1, 0);
    site.log_in(1, 11, 0);
    let cookie = format!("__Host-login={}", secret(11));
    let request = Incoming {
        cookie: Some(&cookie),
        ..get("/api/unknown")
    };
    assert_eq!(site.ask(request, 99, 1), Reply::NotFound);
}

#[test]
fn 読めない条件は断り_ない記録や設定は見つからないと返す() {
    let site = Site::new();
    site.issue(1, 1, 0);
    site.log_in(1, 2, 0);
    let cookie = format!("__Host-login={}", secret(2));
    let ask = |path, query| {
        let request = Incoming {
            query,
            cookie: Some(&cookie),
            ..get(path)
        };
        site.ask(request, 99, 0).status()
    };
    for (path, query, expected) in [
        ("/api/ledger", "", 200),
        (
            "/api/ledger",
            "title=%E9%9B%BB%E6%B0%97&kind=recurring&payer=M-1&from=2026-12-01&to=2026-12-31",
            200,
        ),
        // 空の欄は、決めていないのと同じ。
        ("/api/ledger", "title=&kind=&payer=&from=&to=", 200),
        ("/api/ledger", "kind=unknown", 400),
        ("/api/ledger", "payer=1", 400),
        ("/api/ledger", "from=2026-02-30", 400),
        ("/api/ledger", "page=2", 400),
        ("/api/record", "", 404),
        ("/api/record", "id=none", 404),
        ("/api/settlement", "id=1", 404),
        ("/api/settlement", "id=S-1", 404),
        ("/api/recurring", "", 200),
        ("/api/recurring", "month=2026-12", 200),
        ("/api/recurring", "month=2026-13", 400),
        // 前の4か月を並べられない。
        ("/api/recurring", "month=0001-01", 400),
        ("/api/recurring/occurrence", "rule=1", 404),
        ("/api/recurring/occurrence", "rule=1&month=2026-12", 404),
        ("/api/recurring/rule", "rule=0", 404),
        ("/api/recurring/rule", "rule=1", 404),
        ("/api/menu", "", 200),
        ("/api/tasks", "", 200),
        ("/api/tasks/finished", "", 200),
        ("/api/task", "", 404),
        ("/api/task", "id=none", 404),
    ] {
        assert_eq!(ask(path, query), expected, "{path}?{query}");
    }
}
