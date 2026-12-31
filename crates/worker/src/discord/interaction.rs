use crate::{
    clock::now,
    configuration::{var, web_ui},
    discord::client::{self, snowflake},
};
use roomshare_application::billing::flow::BillingScope;
use roomshare_application::error::AppError;
use roomshare_application::ids::{ChannelId, GuildId};
use roomshare_application::record::flow::Scope;
use roomshare_domain::member::DiscordUserId;
use roomshare_presentation::discord::route::{MenuRoute, RouteInteractionKind};
use roomshare_presentation::discord::validation;
use roomshare_presentation::error::Text;
use roomshare_presentation::login::{LoginRoute, LOG_OUT_COMMAND};
use roomshare_presentation::record::route::segment;
use roomshare_presentation::{history, record as ui};
use serde_json::{json, Value};
use worker::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Invocation {
    Command,
    Route(RouteInteractionKind),
}

async fn command(v: Value, env: Env, ctx: Context) -> Result<Response> {
    let data = &v["data"];
    if data["name"] == "config-repair" {
        return crate::discord::operation_http::respond(v, env, ctx).await;
    }
    if crate::discord::member_http::COMMANDS.contains(&data["name"].as_str().unwrap_or("")) {
        return crate::discord::member_http::respond(v, env, ctx).await;
    }
    Response::from_json(&callback(
        4,
        if data["name"] == "menu" {
            ui::menu(web_ui(&env))
        } else if data["name"] == LOG_OUT_COMMAND {
            crate::discord::login_http::command(&env)
        } else if data["name"] == "task" {
            roomshare_presentation::task::menu()
        } else if data["name"] == "pay" {
            ui::account()
        } else {
            ui::problem(ja!("interaction.open_menu"))
        },
    ))
}

pub(crate) fn callback(kind: u8, mut data: Value) -> Value {
    if kind == 4 || kind == 5 {
        data["flags"] = json!(64);
    }
    json!({"type":kind,"data":data})
}

fn owned(v: &Value, app: &str, actor: &str) -> Result<bool, ()> {
    let m = &v["message"];
    if m.is_null() {
        return Ok(false);
    }
    let flags = m["flags"].as_u64().unwrap_or(0);
    let owner = m["interaction_metadata"]["user"]["id"]
        .as_str()
        .or_else(|| m["interaction"]["user"]["id"].as_str());
    if owner.is_some_and(|o| o != actor) {
        return Err(());
    }
    Ok(flags & 64 != 0
        && m["application_id"] == app
        && m["author"]["bot"] == true
        && owner == Some(actor))
}

pub(crate) async fn respond(mut request: Request, env: Env, ctx: Context) -> Result<Response> {
    let started = now();
    let Some(body) = super::signature::verified_body(&mut request, &env, started).await? else {
        return Response::error("Invalid signature", 401);
    };
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return Response::error("Invalid JSON", 400);
    };
    if v["type"] == 1 {
        return Response::from_json(&json!({"type":1}));
    }
    let app = var(&env, "DISCORD_APPLICATION_ID");
    let guild = v["guild_id"].as_str().unwrap_or("").to_string();
    let actor = v["member"]["user"]["id"].as_str().unwrap_or("").to_string();
    let channel = v["channel_id"].as_str().unwrap_or("").to_string();
    let token = v["token"].as_str().unwrap_or("").to_string();
    if v["application_id"] != app
        || guild != var(&env, "DISCORD_GUILD_ID")
        || !snowflake(&app)
        || !segment(&token)
        || !snowflake(v["id"].as_str().unwrap_or(""))
    {
        return Response::error("Invalid envelope", 400);
    }
    let (Some(guild_id), Some(actor_id), Some(channel_id)) = (
        GuildId::parse(&guild),
        DiscordUserId::parse(&actor),
        ChannelId::parse(&channel),
    ) else {
        return Response::error("Invalid envelope", 400);
    };
    let kind = match v["type"].as_u64().unwrap_or(0) {
        2 => Invocation::Command,
        raw => match RouteInteractionKind::parse(raw) {
            Ok(kind) => Invocation::Route(kind),
            Err(_) => return Response::error("Unsupported interaction", 400),
        },
    };
    let is_owned = match owned(&v, &app, &actor) {
        Ok(o) => o,
        Err(_) => {
            return Response::from_json(&callback(
                4,
                ui::problem(AppError::InteractionUnavailable.text()),
            ))
        }
    };
    let update_kind = if is_owned { 7 } else { 4 };
    let mut v = v;
    if kind == Invocation::Route(RouteInteractionKind::MessageComponent)
        && v["data"]["component_type"] == 3
    {
        let Some(destination) = history::selection(&v["data"]) else {
            return Response::error("Invalid history selection", 400);
        };
        v["data"]["custom_id"] = json!(destination);
        v["data"]["component_type"] = json!(2);
    }
    let kind = match kind {
        Invocation::Command => return command(v, env, ctx).await,
        Invocation::Route(kind) => kind,
    };
    let data = &v["data"];
    if kind == RouteInteractionKind::MessageComponent && data["component_type"] != 2 {
        return Response::error("Invalid component", 400);
    }
    let id = data["custom_id"].as_str().unwrap_or("");
    if !id.is_ascii() || id.len() > 100 {
        return Response::error("Invalid custom_id", 400);
    }
    if id.starts_with("v1:t:") {
        return crate::discord::task_http::respond(v, kind, env, ctx, is_owned, started).await;
    }
    if kind == RouteInteractionKind::MessageComponent {
        let screen = MenuRoute::parse(id).map(|route| match route {
            MenuRoute::Home => ui::menu(web_ui(&env)),
            MenuRoute::Account => ui::account(),
            MenuRoute::Temporary => ui::temporary(),
        });
        if let Some(screen) = screen {
            return Response::from_json(&callback(update_kind, screen));
        }
        if let Some(route) = LoginRoute::parse(id) {
            let origin = request.url()?.origin().ascii_serialization();
            let screen =
                crate::discord::login_http::respond(route, &env, guild_id, actor_id, &origin)
                    .await?;
            return Response::from_json(&callback(update_kind, screen));
        }
    }
    let application = crate::wiring::accounting(&env, guild_id, actor_id)?;
    let scope = Scope {
        guild: guild_id,
        actor: actor_id,
        channel: channel_id,
    };
    if id.starts_with("v1:b:") {
        return crate::discord::billing_http::respond(
            application,
            v,
            kind,
            env,
            ctx,
            is_owned,
            BillingScope {
                guild: guild_id,
                actor: actor_id,
                channel: channel_id,
            },
        )
        .await;
    }
    if ui::route::intercept_billing_draft(id) {
        match crate::discord::billing_http::intercept_draft(&application, &env, scope).await {
            Ok(Some(screen)) => return Response::from_json(&callback(update_kind, screen)),
            Ok(None) => {}
            Err(error) => {
                return Response::from_json(&callback(update_kind, ui::problem(error.text())))
            }
        }
    }
    if let Some(route) = id
        .strip_prefix("v1:s:")
        .filter(|_| kind == RouteInteractionKind::MessageComponent)
    {
        return crate::discord::settlement_http::respond(
            application,
            route,
            env,
            ctx,
            actor_id,
            token,
            is_owned,
        )
        .await;
    }
    crate::discord::record_http::RecordRequest::new(
        application,
        &env,
        scope,
        Reply {
            app,
            token,
            owned: is_owned,
            started,
        },
    )
    .respond(&v, kind, &ctx)
    .await
}

/// 応答の宛先と、受信時刻（ミリ秒）。
pub(crate) struct Reply {
    pub(crate) app: String,
    pub(crate) token: String,
    pub(crate) owned: bool,
    pub(crate) started: u64,
}

pub(crate) async fn patch(app: &str, token: &str, screen: &Value, deadline: u64) {
    if now() >= deadline {
        return;
    }
    let screen = if validation::validate_message(screen).is_ok() {
        screen.clone()
    } else {
        ui::problem(ja!("message.over_limit"))
    };
    let result = client::send(
        Method::Patch,
        &format!("webhooks/{app}/{token}/messages/@original"),
        None,
        Some(&screen),
    )
    .await;
    console_log!(
        "stage=edit status={}",
        result.as_ref().copied().unwrap_or(0)
    );
    if result.is_ok_and(|status| status == 404) && now() < deadline {
        let mut fallback = screen;
        fallback["flags"] = json!(64);
        let status = client::send(
            Method::Post,
            &format!("webhooks/{app}/{token}"),
            None,
            Some(&fallback),
        )
        .await;
        console_log!("stage=followup status={}", status.unwrap_or(0));
    }
}
