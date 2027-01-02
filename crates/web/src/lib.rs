//! Web の窓口。ログインと送信元の確認を入口でまとめて済ませ、確かめた人の要求だけを各操作へ渡す。

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        reason = "試験は前提が崩れたらその場で止まってよい"
    )
)]

pub mod bill;
mod cookie;
pub mod entry;
pub mod ledger;
pub mod recurring;
pub mod setup;
pub mod tasks;
#[cfg(test)]
mod types;
pub mod value;

use bill::{BillToPreview, RegisterBill, SkipBill};
use entry::{CancelExpense, CorrectExpense, CorrectionToPreview, NotRecorded, RegisterExpense};
use roomshare_application::billing::delivery::{BillingRequestPublisher, BillingRulePublisher};
use roomshare_application::billing::entry::{skip, SkipStore, Target};
use roomshare_application::billing::setup::{create, end, SetupStore};
use roomshare_application::billing::table::{Billings, Plan};
use roomshare_application::error::{
    invalid_data, AppError, ChangeError, MembersError, StorageError,
};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::login::{LinkKey, LoginKey, LoginStore, Logins, LOGIN_LIFETIME};
use roomshare_application::member::MemberDirectory;
use roomshare_application::record::delivery::RecordPublisher;
use roomshare_application::record::entry::{submit, EntryStore, Submission};
use roomshare_application::record::overview::Overview;
use roomshare_application::record::query::{AccountingReadStore, BalanceRow};
use roomshare_application::record::{AppResult, Change};
use roomshare_application::task::board::{Extent, TaskReadStore};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::{RecordFamily, RecordKey};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::task::TaskId;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, SettlementId};
use serde::Serialize;
use setup::{CreateRule, EndRule, RuleInput};
use value::People;

/// タスクの画面に、はじめから出す終わったものの数。
const RECENTLY_FINISHED: Extent = Extent::Latest(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Other,
}

/// ブラウザーから来た要求。
#[derive(Clone, Copy, Debug)]
pub struct Incoming<'a> {
    pub method: Method,
    pub path: &'a str,
    /// アドレスの `?` の後ろ。
    pub query: &'a str,
    /// この WebUI 自身のオリジン。
    pub own_origin: &'a str,
    /// ブラウザーが示した送信元（`Origin`）。
    pub origin: Option<&'a str>,
    pub cookie: Option<&'a str>,
    pub body: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Done,
    /// 求められた内容（JSON）。
    Found(String),
    /// 記録しなかった。その理由（JSON）。
    NotRecorded(String),
    BadRequest,
    /// ログインした。この `Set-Cookie` を返す。
    LoggedIn {
        set_cookie: String,
    },
    /// リンクが使えない（期限切れ・使用済み・置き換え済み・無効化済みを区別しない）。
    LinkUnusable,
    LoginRequired,
    ForeignOrigin,
    NotFound,
    Failed(AppError),
}

impl Reply {
    pub fn status(&self) -> u16 {
        match self {
            Self::Done | Self::LoggedIn { .. } => 204,
            Self::Found(_) => 200,
            Self::BadRequest => 400,
            Self::LinkUnusable | Self::LoginRequired => 401,
            Self::ForeignOrigin => 403,
            Self::NotFound => 404,
            Self::NotRecorded(_) => 409,
            Self::Failed(_) => 503,
        }
    }
}

/// 確かめた操作者のために開いた、保存先と Discord の名簿。
pub struct Sources<A, T, D, P> {
    pub actor: DiscordUserId,
    pub accounting: A,
    pub tasks: T,
    pub directory: D,
    pub publisher: P,
}

/// `new_login` は、ログインが成立したときにブラウザーへ渡す鍵。
/// `sources` は、確かめた操作者のために保存先を開く。
pub async fn respond<
    S: LoginStore,
    A: SkipStore + SetupStore,
    T: TaskReadStore,
    D: MemberDirectory,
    P: RecordPublisher<Error = AppError> + BillingRequestPublisher + BillingRulePublisher,
>(
    request: Incoming<'_>,
    logins: &Logins<S>,
    new_login: LoginKey,
    now: Timestamp,
    sources: impl FnOnce(DiscordUserId) -> AppResult<Sources<A, T, D, P>>,
) -> Reply {
    answer(request, logins, new_login, now, sources)
        .await
        .unwrap_or_else(Reply::Failed)
}

async fn answer<
    S: LoginStore,
    A: SkipStore + SetupStore,
    T: TaskReadStore,
    D: MemberDirectory,
    P: RecordPublisher<Error = AppError> + BillingRequestPublisher + BillingRulePublisher,
>(
    request: Incoming<'_>,
    logins: &Logins<S>,
    new_login: LoginKey,
    now: Timestamp,
    sources: impl FnOnce(DiscordUserId) -> AppResult<Sources<A, T, D, P>>,
) -> Result<Reply, AppError> {
    if request.method != Method::Get && request.origin != Some(request.own_origin) {
        return Ok(Reply::ForeignOrigin);
    }
    if (request.method, request.path) == (Method::Post, "/api/login") {
        let Some(link) = LinkKey::parse(request.body) else {
            return Ok(Reply::LinkUnusable);
        };
        return Ok(if logins.log_in(&link, &new_login, now).await? {
            Reply::LoggedIn {
                set_cookie: cookie::set(&new_login, LOGIN_LIFETIME),
            }
        } else {
            Reply::LinkUnusable
        });
    }
    let Some(login) = request.cookie.and_then(cookie::login) else {
        return Ok(Reply::LoginRequired);
    };
    match logins.actor(&login, now).await? {
        Some(actor) => operate(request, now, || sources(actor)).await,
        None => Ok(Reply::LoginRequired),
    }
}

/// ログイン中の人の要求。
async fn operate<
    A: SkipStore + SetupStore,
    T: TaskReadStore,
    D: MemberDirectory,
    P: RecordPublisher<Error = AppError> + BillingRequestPublisher + BillingRulePublisher,
>(
    request: Incoming<'_>,
    now: Timestamp,
    sources: impl FnOnce() -> AppResult<Sources<A, T, D, P>>,
) -> Result<Reply, AppError> {
    match (request.method, request.path) {
        (Method::Get, "/api/session") => Ok(Reply::Done),
        (Method::Get, "/api/ledger") => {
            let Some(search) = ledger::search(request.query) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&sources()?, now).await?;
            found(&ledger::list(
                &book.overview,
                &book.balances,
                recurring::waiting(&book.billings())?,
                &book.people,
                &search,
            )?)
        }
        (Method::Get, "/api/record") => {
            let Some(key) = id(request.query).as_deref().and_then(RecordKey::parse) else {
                return Ok(Reply::NotFound);
            };
            let book = Book::read(&sources()?, now).await?;
            match book.overview.record(&key) {
                Some(record) => found(&ledger::record(&book.overview, record, &book.people)?),
                None => Ok(Reply::NotFound),
            }
        }
        (Method::Get, "/api/recurring/new") => {
            let sources = sources()?;
            let current = sources.accounting.members_version().await?;
            found(&setup::start(current, sources.actor, now)?)
        }
        (Method::Post, "/api/recurring/new/preview") => {
            let Ok(input) = serde_json::from_str::<RuleInput>(request.body) else {
                return Ok(Reply::BadRequest);
            };
            let store = sources()?.accounting;
            let members = store.members_version().await?;
            let rules = store.billing_rules().await?;
            found(&input.preview(&members, &balances(&store).await?, &rules, now)?)
        }
        (Method::Post, "/api/recurring/new") => {
            let request: Option<CreateRule> = serde_json::from_str(request.body).ok();
            let Some(creating) = request.and_then(|request| request.creating()) else {
                return Ok(Reply::BadRequest);
            };
            let Sources {
                accounting,
                publisher,
                ..
            } = sources()?;
            match create(&accounting, &publisher, &creating, now).await {
                Ok(no) => {
                    let unsent = accounting.unsent_billing_posts().await?;
                    let posted = unsent.iter().all(|(unsent, _)| *unsent != no);
                    found(&setup::saved(no, posted))
                }
                Err(error) => refused(error),
            }
        }
        (Method::Get, "/api/recurring/end") => {
            let Some(rule) = rule(request.query) else {
                return Ok(Reply::NotFound);
            };
            let last = match value(request.query, "last") {
                None => None,
                Some(_) => match month_of(request.query, "last") {
                    Some(last) => Some(last),
                    None => return Ok(Reply::NotFound),
                },
            };
            let sources = sources()?;
            let mut book = Book::read(&sources, now).await?;
            if let Some(plan) = book.plans.iter_mut().find(|plan| plan.rule.no == rule) {
                plan.existing = sources.accounting.billing_months(rule).await?;
            }
            let billings = book.billings();
            let Some(plan) = billings.plan(rule) else {
                return Ok(Reply::NotFound);
            };
            found_or_missing(setup::to_end(&billings, plan, last)?.as_ref())
        }
        (Method::Post, "/api/recurring/end") => {
            let request: Option<EndRule> = serde_json::from_str(request.body).ok();
            let Some(ending) = request.and_then(|request| request.ending()) else {
                return Ok(Reply::BadRequest);
            };
            let Sources {
                accounting,
                publisher,
                ..
            } = sources()?;
            match end(&accounting, &publisher, &ending, now).await {
                Ok(()) => {
                    let unsent = accounting.unsent_billing_ending_posts().await?;
                    let posted = unsent.iter().all(|(post, _)| post.rule != ending.rule);
                    found(&setup::saved(ending.rule, posted))
                }
                Err(error) => refused(error),
            }
        }
        (Method::Get, "/api/expense/new") => {
            let sources = sources()?;
            let current = sources.accounting.members_version().await?;
            found(&entry::start(current, sources.actor, now)?)
        }
        (Method::Get, "/api/expense/past") => {
            let title = value(request.query, "title").unwrap_or_default();
            let book = Book::read(&sources()?, now).await?;
            found(&entry::past(&book.overview, &book.people, &title)?)
        }
        (Method::Post, "/api/expense/preview") => {
            let Ok(input) = serde_json::from_str(request.body) else {
                return Ok(Reply::BadRequest);
            };
            let store = sources()?.accounting;
            found(&entry::preview(&input, &balances(&store).await?, None)?)
        }
        (Method::Post, "/api/expense") => {
            let request: Option<RegisterExpense> = serde_json::from_str(request.body).ok();
            let submission = request.and_then(|request| request.submission());
            submitted(submission, sources, now).await
        }
        (Method::Get, "/api/expense/change") => {
            let Some(key) = id(request.query).as_deref().and_then(RecordKey::parse) else {
                return Ok(Reply::NotFound);
            };
            let store = sources()?.accounting;
            let Some(change) = changeable(&store, &key).await? else {
                return Ok(Reply::NotFound);
            };
            let version = store.members_version().await?.version;
            let balances = balances(&store).await?;
            found(&entry::to_change(&change, version, &balances, now)?)
        }
        (Method::Post, "/api/expense/correct/preview") => {
            let Ok(request) = serde_json::from_str::<CorrectionToPreview>(request.body) else {
                return Ok(Reply::BadRequest);
            };
            let store = sources()?.accounting;
            let change = match RecordKey::parse(&request.record) {
                Some(key) => changeable(&store, &key).await?,
                None => None,
            };
            let Some(change) = change else {
                return Ok(Reply::NotFound);
            };
            let now = balances(&store).await?;
            found(&entry::preview(&request.input, &now, Some(&change))?)
        }
        (Method::Post, "/api/expense/correct") => {
            let request: Option<CorrectExpense> = serde_json::from_str(request.body).ok();
            let submission = request.and_then(|request| request.submission());
            submitted(submission, sources, now).await
        }
        (Method::Post, "/api/expense/cancel") => {
            let request: Option<CancelExpense> = serde_json::from_str(request.body).ok();
            let submission = request.and_then(|request| request.submission());
            submitted(submission, sources, now).await
        }
        (Method::Get, "/api/settlement") => {
            let Some(id) = id(request.query).and_then(|id| SettlementId::parse(&id).ok()) else {
                return Ok(Reply::NotFound);
            };
            let book = Book::read(&sources()?, now).await?;
            match book.overview.settlement(&id) {
                Some(settlement) => found(&ledger::settlement(
                    &book.overview,
                    settlement,
                    &book.balances,
                    &book.people,
                )?),
                None => Ok(Reply::NotFound),
            }
        }
        (Method::Get, "/api/recurring") => {
            let Some(month) = recurring::month(request.query, now) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&sources()?, now).await?;
            found(&recurring::table(&book.billings(), &book.people, month)?)
        }
        (Method::Get, "/api/recurring/occurrence") => {
            let (Some(rule), Some(month)) = (rule(request.query), month(request.query)) else {
                return Ok(Reply::NotFound);
            };
            let sources = sources()?;
            let book = Book::read(&sources, now).await?;
            let version = sources.accounting.members_version().await?.version;
            let detail =
                recurring::occurrence(&book.billings(), &book.people, rule, month, version)?;
            found_or_missing(detail.as_ref())
        }
        (Method::Post, "/api/recurring/register/preview") => {
            let request: Option<BillToPreview> = serde_json::from_str(request.body).ok();
            let Some((request, (rule, month))) = request.and_then(|request| {
                let occurrence = request.occurrence()?;
                Some((request, occurrence))
            }) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&sources()?, now).await?;
            let billings = book.billings();
            let Some(plan) = billings.plan(rule) else {
                return Ok(Reply::NotFound);
            };
            let Some(occurrence) = billings.starting(plan, month)? else {
                return Ok(Reply::NotFound);
            };
            let target = Target::of(&billings, plan, &occurrence);
            let past = book.overview.occurrences(rule);
            let last = past.iter().find(|past| past.occurrence.month < month);
            found(&bill::preview(
                &target,
                request.input.as_ref(),
                &book.balances,
                last.map(|past| &past.amount),
            )?)
        }
        (Method::Post, "/api/recurring/register") => {
            let request: Option<RegisterBill> = serde_json::from_str(request.body).ok();
            let submission = request.and_then(|request| request.submission());
            submitted(submission, sources, now).await
        }
        (Method::Post, "/api/recurring/skip") => {
            let request: Option<SkipBill> = serde_json::from_str(request.body).ok();
            let Some(skipping) = request.and_then(|request| request.skipping()) else {
                return Ok(Reply::BadRequest);
            };
            let sources = sources()?;
            match skip(&sources.accounting, &sources.publisher, &skipping, now).await {
                Ok(()) => {
                    let book = Book::read(&sources, now).await?;
                    found(&entry::skipped(
                        &book.overview,
                        &book.balances,
                        &book.people,
                        skipping.seen.rule,
                        skipping.seen.month,
                    )?)
                }
                Err(error) => refused(error),
            }
        }
        (Method::Get, "/api/recurring/rule") => {
            let Some(rule) = rule(request.query) else {
                return Ok(Reply::NotFound);
            };
            let book = Book::read(&sources()?, now).await?;
            let detail = recurring::rule(&book.billings(), &book.people, rule)?;
            found_or_missing(detail.as_ref())
        }
        (Method::Get, "/api/menu") => found(&tasks::Menu {
            open_tasks: sources()?.tasks.open_count().await?,
        }),
        (Method::Get, "/api/tasks") => {
            let sources = sources()?;
            let open = sources.tasks.all_open().await?;
            let finished = sources.tasks.finished(RECENTLY_FINISHED).await?;
            let people = sources
                .people(tasks::people_in_board(&open, &finished))
                .await?;
            found(&tasks::board(&open, &finished, &people, now)?)
        }
        (Method::Get, "/api/tasks/finished") => {
            let sources = sources()?;
            let finished = sources.tasks.finished(Extent::All).await?;
            let people = sources
                .people(tasks::people_in_board(&[], &finished))
                .await?;
            found(&tasks::finished(&finished, &people)?)
        }
        (Method::Get, "/api/task") => {
            let Some(id) = id(request.query).as_deref().and_then(TaskId::parse) else {
                return Ok(Reply::NotFound);
            };
            let sources = sources()?;
            let history = sources.tasks.whole_history(&id).await?;
            let people = sources.people(tasks::people_in_history(&history)).await?;
            found_or_missing(tasks::detail(&history, &people, now)?.as_ref())
        }
        _unknown => Ok(Reply::NotFound),
    }
}

/// 立替への操作を1回だけ記録し、結果を返す。`None` は、要求が読めなかった。
async fn submitted<
    A: SkipStore + SetupStore,
    T,
    D: MemberDirectory,
    P: RecordPublisher<Error = AppError> + BillingRequestPublisher + BillingRulePublisher,
>(
    submission: Option<Submission>,
    sources: impl FnOnce() -> AppResult<Sources<A, T, D, P>>,
    now: Timestamp,
) -> Result<Reply, AppError> {
    let Some(submission) = submission else {
        return Ok(Reply::BadRequest);
    };
    let sources = sources()?;
    match submit(&sources.accounting, &sources.publisher, &submission, now).await {
        Ok(key) => {
            let book = Book::read(&sources, now).await?;
            let (overview, balances) = (&book.overview, &book.balances);
            found(&entry::recorded(overview, balances, &book.people, &key)?)
        }
        Err(error) => refused(error),
    }
}

/// 確かに記録していないなら、その理由を返す。
fn refused(error: AppError) -> Result<Reply, AppError> {
    match NotRecorded::of(error) {
        Some(reason) => Ok(Reply::NotRecorded(json(&reason)?)),
        None => Err(error),
    }
}

/// 訂正・取消できる立替なら、その今の内容。
async fn changeable<A: EntryStore>(store: &A, key: &RecordKey) -> AppResult<Option<Change>> {
    match store.change_target(key, ChangeIntent::Correct).await {
        Ok(change) => Ok(Some(change).filter(|c| c.family() == RecordFamily::Expense)),
        Err(
            AppError::Change(ChangeError::Cancelled)
            | AppError::Storage(StorageError::ReceiptReadFailed),
        ) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn balances<A: AccountingReadStore>(store: &A) -> AppResult<Vec<BalanceRow>> {
    let (members, events) = (store.members().await?, store.events().await?);
    BalanceRow::of(&store.book()?, members, &events)
}

impl<A: AccountingReadStore, T, D: MemberDirectory, P> Sources<A, T, D, P> {
    async fn people(&self, shown: Vec<Actor>) -> AppResult<People> {
        // タスクは会計とは独立なので、会計メンバーがまだいなくても見られる。
        let members = match self.accounting.members().await {
            Err(AppError::Members(MembersError::None)) => vec![],
            read => read?,
        };
        Ok(People::read(members, shown, &self.directory).await)
    }
}

/// 1回の要求で読む台帳と、定期支払いの設定。
struct Book {
    overview: Overview,
    balances: Vec<BalanceRow>,
    people: People,
    plans: Vec<Plan>,
    now: Timestamp,
}

impl Book {
    async fn read<A: AccountingReadStore, T, D: MemberDirectory, P>(
        sources: &Sources<A, T, D, P>,
        now: Timestamp,
    ) -> AppResult<Self> {
        let store = &sources.accounting;
        let members = store.members().await?;
        let events = store.events().await?;
        let skips = store.billing_skips().await?;
        let mut plans = vec![];
        for rule in store.billing_rules().await? {
            plans.push(Plan {
                existing: match rule.ending {
                    Some(_) => store.billing_months(rule.no).await?,
                    None => vec![],
                },
                rule,
            });
        }
        let actors = events
            .iter()
            .map(LedgerEvent::actor)
            .chain(skips.iter().map(|skip| Actor::Member(skip.actor)));
        Ok(Self {
            people: People::read(members.clone(), actors, &sources.directory).await,
            balances: BalanceRow::of(&store.book()?, members, &events)?,
            overview: Overview::new(events, skips)?,
            plans,
            now,
        })
    }

    fn billings(&self) -> Billings<'_> {
        Billings {
            plans: &self.plans,
            overview: &self.overview,
            now: self.now,
        }
    }
}

fn found_or_missing(content: Option<&impl Serialize>) -> Result<Reply, AppError> {
    content.map_or(Ok(Reply::NotFound), found)
}

fn found(content: &impl Serialize) -> Result<Reply, AppError> {
    json(content).map(Reply::Found)
}

fn json(content: &impl Serialize) -> AppResult<String> {
    serde_json::to_string(content).map_err(|_| invalid_data())
}

fn value(query: &str, wanted: &str) -> Option<String> {
    form_urlencoded::parse(query.as_bytes())
        .find(|(name, _)| name == wanted)
        .map(|(_, value)| value.into_owned())
}

fn id(query: &str) -> Option<String> {
    value(query, "id")
}

fn rule(query: &str) -> Option<BillingRuleNo> {
    bill::rule_of(&value(query, "rule")?)
}

fn month(query: &str) -> Option<BillingMonth> {
    month_of(query, "month")
}

fn month_of(query: &str, name: &str) -> Option<BillingMonth> {
    BillingMonth::parse(&value(query, name)?).ok()
}
