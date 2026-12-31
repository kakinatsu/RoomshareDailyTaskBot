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
#[cfg(test)]
mod types;
pub mod value;

use roomshare_application::error::{invalid_data, AppError};
use roomshare_application::login::{LinkKey, LoginKey, LoginStore, Logins, LOGIN_LIFETIME};
use roomshare_application::record::overview::Overview;
use roomshare_application::record::query::{AccountingReadStore, BalanceRow};
use roomshare_application::record::{AppResult, Member};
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
        Some(actor) => operate(request, || accounting(actor)).await,
        None => Ok(Reply::LoginRequired),
    }
}

/// ログイン中の人の要求。
async fn operate<A: AccountingReadStore>(
    request: Incoming<'_>,
    accounting: impl FnOnce() -> AppResult<A>,
) -> Result<Reply, AppError> {
    match (request.method, request.path) {
        (Method::Get, "/api/session") => Ok(Reply::Done),
        (Method::Get, "/api/ledger") => {
            let Some(search) = ledger::search(request.query) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&accounting()?).await?;
            found(&ledger::list(
                &book.overview,
                ledger::balances(&book.balances),
                &book.members,
                &search,
            )?)
        }
        (Method::Get, "/api/record") => {
            let Some(key) = id(request.query).as_deref().and_then(RecordKey::parse) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&accounting()?).await?;
            match book.overview.record(&key) {
                Some(record) => found(&ledger::record(&book.overview, record, &book.members)?),
                None => Ok(Reply::NotFound),
            }
        }
        (Method::Get, "/api/settlement") => {
            let Some(id) = id(request.query).and_then(|id| SettlementId::parse(&id).ok()) else {
                return Ok(Reply::BadRequest);
            };
            let book = Book::read(&accounting()?).await?;
            match book.overview.settlement(&id) {
                Some(settlement) => found(&ledger::settlement(
                    &book.overview,
                    settlement,
                    ledger::balances(&book.balances),
                    &book.members,
                )?),
                None => Ok(Reply::NotFound),
            }
        }
        _unknown => Ok(Reply::NotFound),
    }
}

/// 1回の要求で読む台帳。
struct Book {
    overview: Overview,
    balances: Vec<BalanceRow>,
    members: Vec<Member>,
}

impl Book {
    async fn read<A: AccountingReadStore>(store: &A) -> AppResult<Self> {
        let members = store.members().await?;
        let events = store.events().await?;
        let skips = store.billing_skips().await?;
        Ok(Self {
            balances: BalanceRow::of(&store.book()?, members.clone(), &events)?,
            members,
            overview: Overview::new(events, skips)?,
        })
    }
}

fn found(content: &impl Serialize) -> Result<Reply, AppError> {
    serde_json::to_string(content)
        .map(Reply::Found)
        .map_err(|_| invalid_data())
}

fn id(query: &str) -> Option<String> {
    form_urlencoded::parse(query.as_bytes())
        .find(|(name, _)| name == "id")
        .map(|(_, value)| value.into_owned())
}
