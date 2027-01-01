//! Web の窓口。ログインと送信元の確認を入口でまとめて済ませ、確かめた人の要求だけを各操作へ渡す。

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        reason = "試験は前提が崩れたらその場で止まってよい"
    )
)]

mod cookie;
pub mod entry;
pub mod ledger;
pub mod recurring;
pub mod tasks;
#[cfg(test)]
mod types;
pub mod value;

use entry::NotRecorded;
use roomshare_application::billing::table::{Billings, Plan};
use roomshare_application::error::{invalid_data, AppError, MembersError};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::login::{LinkKey, LoginKey, LoginStore, Logins, LOGIN_LIFETIME};
use roomshare_application::member::MemberDirectory;
use roomshare_application::record::delivery::RecordPublisher;
use roomshare_application::record::entry::{register, EntryStore};
use roomshare_application::record::overview::Overview;
use roomshare_application::record::query::{AccountingReadStore, BalanceRow};
use roomshare_application::record::AppResult;
use roomshare_application::task::board::{Extent, TaskReadStore};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::task::TaskId;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, SettlementId};
use serde::Serialize;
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
    A: AccountingReadStore + EntryStore,
    T: TaskReadStore,
    D: MemberDirectory,
    P: RecordPublisher<Error = AppError>,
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
    A: AccountingReadStore + EntryStore,
    T: TaskReadStore,
    D: MemberDirectory,
    P: RecordPublisher<Error = AppError>,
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
    A: AccountingReadStore + EntryStore,
    T: TaskReadStore,
    D: MemberDirectory,
    P: RecordPublisher<Error = AppError>,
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
            let (members, events) = (store.members().await?, store.events().await?);
            let now = BalanceRow::of(&store.book()?, members, &events)?;
            found(&entry::preview(&input, &now)?)
        }
        (Method::Post, "/api/expense") => {
            let Some(registration) = serde_json::from_str(request.body)
                .ok()
                .and_then(|request| entry::registration(&request))
            else {
                return Ok(Reply::BadRequest);
            };
            let sources = sources()?;
            let (store, publisher) = (&sources.accounting, &sources.publisher);
            match register(store, publisher, &registration, now).await {
                Ok(key) => {
                    let book = Book::read(&sources, now).await?;
                    let (overview, balances) = (&book.overview, &book.balances);
                    found(&entry::recorded(overview, balances, &book.people, &key)?)
                }
                Err(error) => match NotRecorded::of(error) {
                    Some(reason) => Ok(Reply::NotRecorded(json(&reason)?)),
                    None => Err(error),
                },
            }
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
            let book = Book::read(&sources()?, now).await?;
            let detail = recurring::occurrence(&book.billings(), &book.people, rule, month)?;
            found_or_missing(detail.as_ref())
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
    BillingRuleNo::new(value(query, "rule")?.parse().ok()?)
}

fn month(query: &str) -> Option<BillingMonth> {
    BillingMonth::parse(&value(query, "month")?).ok()
}
