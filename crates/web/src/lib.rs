//! Web の窓口。ログインと送信元の確認を入口でまとめて済ませ、確かめた人の要求だけを各操作へ渡す。

mod cookie;

use roomshare_application::error::AppError;
use roomshare_application::login::{LinkKey, LoginKey, LoginStore, Logins, LOGIN_LIFETIME};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;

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
            Self::LinkUnusable | Self::LoginRequired => 401,
            Self::ForeignOrigin => 403,
            Self::NotFound => 404,
            Self::Failed(_) => 503,
        }
    }
}

/// `new_login` は、ログインが成立したときにブラウザーへ渡す鍵。
pub async fn respond<S: LoginStore>(
    request: Incoming<'_>,
    logins: &Logins<S>,
    new_login: LoginKey,
    now: Timestamp,
) -> Reply {
    answer(request, logins, new_login, now)
        .await
        .unwrap_or_else(Reply::Failed)
}

async fn answer<S: LoginStore>(
    request: Incoming<'_>,
    logins: &Logins<S>,
    new_login: LoginKey,
    now: Timestamp,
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
        Some(actor) => Ok(operate(request, actor)),
        None => Ok(Reply::LoginRequired),
    }
}

/// ログイン中の人の要求。
fn operate(request: Incoming<'_>, _actor: DiscordUserId) -> Reply {
    match (request.method, request.path) {
        (Method::Get, "/api/session") => Reply::Done,
        _unknown => Reply::NotFound,
    }
}
