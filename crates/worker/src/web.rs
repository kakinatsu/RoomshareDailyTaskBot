//! Workers の要求と応答を、Web の窓口の型につなぐ。
use crate::discord::billing_delivery::{deliver_endings, deliver_requests, deliver_rules};
use crate::discord::member_http::Directory;
use crate::discord::{client, record_delivery::deliver_record};
use crate::wiring::AccountingStore;
use crate::{clock, configuration::var, random, wiring};
use roomshare_application::billing::delivery::{BillingRequestPublisher, BillingRulePublisher};
use roomshare_application::error::{invalid_data, AppError};
use roomshare_application::ids::GuildId;
use roomshare_application::login::LoginKey;
use roomshare_application::post::Occasion;
use roomshare_application::record::delivery::RecordPublisher;
use roomshare_application::record::AppResult;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::time::Timestamp;
use roomshare_presentation::error::{Problem, Text};
use roomshare_web::{Incoming, Reply, Sources};
use worker::{console_log, Env, Method, Request, Response, Result};

/// 受け取る本文の上限（バイト）。
const BODY_LIMIT: usize = 16 * 1024;

pub(crate) async fn respond(mut request: Request, env: Env) -> Result<Response> {
    let reply = match read(&mut request).await? {
        Some(body) => answer(&request, &body, &env)
            .await
            .unwrap_or_else(Reply::Failed),
        None => return Response::error("Content too large", 413),
    };
    if let Reply::Failed(error) = &reply {
        console_log!("web failed: {}", error.text());
    }
    let mut response = match &reply {
        Reply::Found(content) | Reply::NotRecorded(content) => {
            let mut response = Response::ok(content)?;
            response
                .headers_mut()
                .set("Content-Type", "application/json; charset=utf-8")?;
            response
        }
        Reply::Done
        | Reply::LoggedIn { .. }
        | Reply::BadRequest
        | Reply::LinkUnusable
        | Reply::LoginRequired
        | Reply::ForeignOrigin
        | Reply::NotFound
        | Reply::Failed(_) => Response::empty()?,
    }
    .with_status(reply.status());
    let headers = response.headers_mut();
    headers.set("Cache-Control", "no-store")?;
    if let Reply::LoggedIn { set_cookie } = &reply {
        headers.set("Set-Cookie", set_cookie)?;
    }
    Ok(response)
}

async fn read(request: &mut Request) -> Result<Option<String>> {
    let declared = request
        .headers()
        .get("Content-Length")?
        .and_then(|length| length.parse::<usize>().ok());
    if declared.is_some_and(|length| length > BODY_LIMIT) {
        return Ok(None);
    }
    let body = request.text().await?;
    Ok((body.len() <= BODY_LIMIT).then_some(body))
}

async fn answer(request: &Request, body: &str, env: &Env) -> AppResult<Reply> {
    let platform = |_: worker::Error| -> AppError { invalid_data() };
    let guild = GuildId::parse(&var(env, "DISCORD_GUILD_ID")).ok_or_else(invalid_data)?;
    let logins = wiring::logins(env, guild).map_err(platform)?;
    let url = request.url().map_err(platform)?;
    let headers = request.headers();
    let (origin, cookie) = (
        headers.get("Origin").map_err(platform)?,
        headers.get("Cookie").map_err(platform)?,
    );
    let now: Timestamp = clock::instant(clock::now())?;
    let incoming = Incoming {
        method: match request.method() {
            Method::Get => roomshare_web::Method::Get,
            Method::Post => roomshare_web::Method::Post,
            Method::Head
            | Method::Put
            | Method::Patch
            | Method::Delete
            | Method::Options
            | Method::Connect
            | Method::Trace
            | Method::Report => roomshare_web::Method::Other,
        },
        path: url.path(),
        query: url.query().unwrap_or_default(),
        own_origin: &url.origin().ascii_serialization(),
        origin: origin.as_deref(),
        cookie: cookie.as_deref(),
        body,
    };
    let new_login = LoginKey::new(random::session("web_login")?);
    let sources = |actor| {
        Ok(Sources {
            actor,
            accounting: wiring::accounting(env, guild, actor).map_err(platform)?,
            tasks: wiring::tasks(env, guild, actor).map_err(platform)?,
            directory: Directory { env, guild },
            publisher: Publisher {
                store: wiring::accounting(env, guild, actor).map_err(platform)?,
                guild,
                env,
            },
        })
    };
    Ok(roomshare_web::respond(incoming, &logins, new_login, now, sources).await)
}

/// 記録を Discord に公開する。送れなかったものは、あとで自動で送り直す。
struct Publisher<'a, S> {
    store: S,
    guild: GuildId,
    env: &'a Env,
}

impl<S: AccountingStore> RecordPublisher for Publisher<'_, S> {
    type Error = AppError;

    async fn check_posting(&self) -> AppResult<()> {
        client::check_posting(self.env).await
    }

    async fn publish(&self, record: &RecordKey) -> AppResult<()> {
        deliver_record(&self.store, self.guild, record, self.env, Occasion::Asked)
            .await
            .map_err(unsent)
    }
}

/// 送れなかったことを残し、操作は止めない。
fn unsent(problem: Problem) -> AppError {
    console_log!("web post failed: {}", problem.text());
    invalid_data()
}

impl<S: AccountingStore> BillingRequestPublisher for Publisher<'_, S> {
    async fn update_requests(&self) -> AppResult<()> {
        let sent = deliver_requests(&self.store, self.env).await;
        sent.map_err(unsent)
    }
}

impl<S: AccountingStore> BillingRulePublisher for Publisher<'_, S> {
    async fn publish_rules(&self) -> AppResult<()> {
        let sent = deliver_rules(&self.store, self.env).await;
        sent.map_err(unsent)
    }

    async fn publish_endings(&self) -> AppResult<()> {
        let sent = deliver_endings(&self.store, self.guild, self.env).await;
        sent.map_err(unsent)
    }
}
