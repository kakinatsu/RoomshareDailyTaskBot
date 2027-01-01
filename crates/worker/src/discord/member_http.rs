//! `/member`・`/member-join`・`/member-leave`・`/member-rename` の入口。
use crate::clock::{instant, now};
use crate::{
    configuration::var,
    discord::{client, interaction},
};
use roomshare_application::ids::{GuildId, InteractionId};
use roomshare_application::member::{MemberDirectory, MemberRuntime, Members, ProfileUnavailable};
use roomshare_application::record::AppResult;
use roomshare_domain::member::{DiscordProfile, DiscordUserId};
use roomshare_domain::time::Timestamp;
use roomshare_presentation::member as view;
use roomshare_presentation::record as ui;
use serde_json::{json, Value};
use worker::*;

pub(crate) use roomshare_presentation::member::COMMANDS;

pub(crate) struct Directory<'a> {
    pub(crate) env: &'a Env,
    pub(crate) guild: GuildId,
}

impl MemberDirectory for Directory<'_> {
    async fn profile(
        &self,
        account: DiscordUserId,
    ) -> std::result::Result<Option<DiscordProfile>, ProfileUnavailable> {
        let token = var(self.env, "DISCORD_BOT_TOKEN");
        let (status, body) = client::json_request(
            Method::Get,
            &format!("guilds/{}/members/{account}", self.guild),
            &token,
            None,
        )
        .await
        .map_err(|_| ProfileUnavailable)?;
        match status {
            200 => {
                let username = body["user"]["username"]
                    .as_str()
                    .ok_or(ProfileUnavailable)?;
                Ok(Some(DiscordProfile {
                    nick: body["nick"].as_str().map(Into::into),
                    global_name: body["user"]["global_name"].as_str().map(Into::into),
                    username: username.into(),
                    bot: body["user"]["bot"] == true,
                }))
            }
            404 => Ok(None),
            _ => Err(ProfileUnavailable),
        }
    }
}

struct Clock;

impl MemberRuntime for Clock {
    fn now(&self) -> AppResult<Timestamp> {
        instant(now())
    }
}

async fn work(
    env: &Env,
    guild: GuildId,
    actor: DiscordUserId,
    request: InteractionId,
    data: &Value,
) -> String {
    let Ok(store) = crate::wiring::members(env, guild) else {
        return ja!("member.read_failed").into();
    };
    let command = match view::parse(data) {
        Ok(c) => c,
        Err(text) => return text,
    };
    let members = Members {
        store: &store,
        directory: &Directory { env, guild },
        runtime: &Clock,
        request,
        actor,
    };
    view::text(members.run(&command).await)
}

pub(crate) async fn respond(v: Value, env: Env, ctx: Context) -> Result<Response> {
    let app = var(&env, "DISCORD_APPLICATION_ID");
    let token = v["token"].as_str().unwrap_or("").to_string();
    // 入口で Discord の ID の形を確かめてあるので、ここでは読めないことはない。
    let (Some(guild), Some(actor), Some(request)) = (
        v["guild_id"].as_str().and_then(GuildId::parse),
        v["member"]["user"]["id"]
            .as_str()
            .and_then(DiscordUserId::parse),
        v["id"].as_str().and_then(InteractionId::parse),
    ) else {
        return Response::error("Invalid envelope", 400);
    };
    let data = v["data"].clone();
    ctx.wait_until(async move {
        let text = work(&env, guild, actor, request, &data).await;
        interaction::patch(
            &app,
            &token,
            &ui::message(&text, vec![]),
            now().saturating_add(10000),
        )
        .await;
    });
    Response::from_json(&interaction::callback(5, json!({})))
}
