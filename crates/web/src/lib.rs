//! Web の窓口。ログインと送信元の確認を入口でまとめて済ませ、確かめた人の要求だけを各操作へ渡す。

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        reason = "試験は前提が崩れたらその場で止まってよい"
    )
)]

mod cookie;
pub mod ledger;
pub mod recurring;
#[cfg(test)]
mod types;
pub mod value;

use roomshare_application::billing::table::{Billings, Plan};
use roomshare_application::error::{invalid_data, AppError};
use roomshare_application::login::{LinkKey, LoginKey, LoginStore, Logins, LOGIN_LIFETIME};
use roomshare_application::record::overview::Overview;
use roomshare_application::record::query::{AccountingReadStore, BalanceRow};
use roomshare_application::record::{AppResult, Member};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;
use roomshare_domain::SettlementId;
use serde::Serialize;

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
            Self::Failed(_) => 503,
        }
    }
}

/// `new_login` は、ログインが成立したときにブラウザーへ渡す鍵。
/// `accounting` は、確かめた操作者の会計の保存先を開く。
pub async fn respond<S: LoginStore, A: AccountingReadStore>(
    request: Incoming<'_>,
    logins: &Logins<S>,
    new_login: LoginKey,
    now: Timestamp,
    accounting: impl FnOnce(DiscordUserId) -> AppResult<A>,
) -> Reply {
    answer(request, logins, new_login, now, accounting)
        .await
        .unwrap_or_else(Reply::Failed)
}

async fn answer<S: LoginStore, A: AccountingReadStore>(
    request: Incoming<'_>,
    logins: &Logins<S>,
    new_login: LoginKey,
    now: Timestamp,
    accounting: impl FnOnce(DiscordUserId) -> AppResult<A>,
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
        Some(actor) => operate(request, now, || accounting(actor)).await,
        None => Ok(Reply::LoginRequired),
    }
}

/// ログイン中の人の要求。
async fn operate<A: AccountingReadStore>(
    request: Incoming<'_>,
    now: Timestamp,
    accounting: impl FnOnce() -> AppResult<A>,
) -> Result<Reply, AppError> {
    match (request.method, request.path) {
        (Method::Get, "/api/session") => Ok(Reply::Done),
        (Method::Get, "/api/ledger") => {
            let Some(search) = ledger::search(request.query) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&accounting()?, now).await?;
            found(&ledger::list(
                &book.overview,
                &book.balances,
                recurring::waiting(&book.billings())?,
                &book.members,
                &search,
            )?)
        }
        (Method::Get, "/api/record") => {
            let Some(key) = id(request.query).as_deref().and_then(RecordKey::parse) else {
                return Ok(Reply::NotFound);
            };
            let book = Book::read(&accounting()?, now).await?;
            match book.overview.record(&key) {
                Some(record) => found(&ledger::record(&book.overview, record, &book.members)?),
                None => Ok(Reply::NotFound),
            }
        }
        (Method::Get, "/api/settlement") => {
            let Some(id) = id(request.query).and_then(|id| SettlementId::parse(&id).ok()) else {
                return Ok(Reply::NotFound);
            };
            let book = Book::read(&accounting()?, now).await?;
            match book.overview.settlement(&id) {
                Some(settlement) => found(&ledger::settlement(
                    &book.overview,
                    settlement,
                    &book.balances,
                    &book.members,
                )?),
                None => Ok(Reply::NotFound),
            }
        }
        (Method::Get, "/api/recurring") => {
            let Some(month) = recurring::month(request.query, now) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&accounting()?, now).await?;
            found(&recurring::table(&book.billings(), &book.members, month)?)
        }
        (Method::Get, "/api/recurring/occurrence") => {
            let (Some(rule), Some(month)) = (rule(request.query), month(request.query)) else {
                return Ok(Reply::NotFound);
            };
            let book = Book::read(&accounting()?, now).await?;
            let detail = recurring::occurrence(&book.billings(), &book.members, rule, month)?;
            found_or_missing(detail.as_ref())
        }
        (Method::Get, "/api/recurring/rule") => {
            let Some(rule) = rule(request.query) else {
                return Ok(Reply::NotFound);
            };
            let book = Book::read(&accounting()?, now).await?;
            let detail = recurring::rule(&book.billings(), &book.members, rule)?;
            found_or_missing(detail.as_ref())
        }
        _unknown => Ok(Reply::NotFound),
    }
}

/// 1回の要求で読む台帳と、定期支払いの設定。
struct Book {
    overview: Overview,
    balances: Vec<BalanceRow>,
    members: Vec<Member>,
    plans: Vec<Plan>,
    now: Timestamp,
}

impl Book {
    async fn read<A: AccountingReadStore>(store: &A, now: Timestamp) -> AppResult<Self> {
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
        Ok(Self {
            balances: BalanceRow::of(&store.book()?, members.clone(), &events)?,
            members,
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
    serde_json::to_string(content)
        .map(Reply::Found)
        .map_err(|_| invalid_data())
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
