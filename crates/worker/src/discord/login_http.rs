use crate::{clock, configuration::web_ui, random, wiring};
use roomshare_application::ids::GuildId;
use roomshare_application::login::LinkKey;
use roomshare_application::record::AppResult;
use roomshare_domain::member::DiscordUserId;
use roomshare_presentation::error::Text;
use roomshare_presentation::login::{self, LoginRoute};
use roomshare_presentation::record::{self as ui, WebUi};
use serde_json::Value;
use worker::{Env, Result};

pub(crate) fn command(env: &Env) -> Value {
    match web_ui(env) {
        WebUi::Open => login::confirm_log_out(),
        WebUi::Closed => ui::problem(ja!("login.not_open")),
    }
}

/// `origin` は、この要求が届いた Worker 自身のオリジン。WebUI も同じ場所にある。
pub(crate) async fn respond(
    route: LoginRoute,
    env: &Env,
    guild: GuildId,
    actor: DiscordUserId,
    origin: &str,
) -> Result<Value> {
    if web_ui(env) == WebUi::Closed {
        return Ok(ui::problem(ja!("login.not_open")));
    }
    let logins = wiring::logins(env, guild)?;
    let screen: AppResult<Value> = async {
        match route {
            LoginRoute::Link => {
                let key = LinkKey::new(random::session("web_link")?);
                let now = clock::instant(clock::now())?;
                logins.issue_link(actor, &key, now).await?;
                Ok(login::link(origin, &key))
            }
            LoginRoute::LogOutEveryone => {
                logins.log_out_everyone().await?;
                Ok(login::logged_out())
            }
            LoginRoute::Keep => Ok(login::kept()),
        }
    }
    .await;
    Ok(screen.unwrap_or_else(|error| ui::problem(error.text())))
}
