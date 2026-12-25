//! 通常タスクの入口（Discord の操作）。
//!
//! ここは各層を組み合わせ、Discord への応答の時間の決まり（3 秒以内の応答、フォームは 2 秒以内に開く）を守る。
use crate::{
    clock::{now, timestamp},
    configuration::var,
    discord::interaction::{callback, patch},
    discord::task_delivery::Delivery,
};
use futures_util::{
    future::{select, Either},
    pin_mut,
};
use roomshare_application::ids::{ChannelId, GuildId, InteractionId, MessageId, SessionId};
use roomshare_application::task::{
    delivery::TaskPostStore, FormScope, Runtime, TaskProblem, TaskStore, Tasks,
};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::{Duration as Length, Timestamp};
use roomshare_presentation::discord::route::RouteInteractionKind;
use roomshare_presentation::task::{self as ui, TaskRoute};
use serde_json::{json, Value};
use std::time::Duration;
use worker::*;

/// フォームを使える長さの上限。
const FORM_LIFETIME_MAX_MS: u64 = 600_000;

struct WorkerRuntime<'a> {
    env: &'a Env,
}

impl Runtime for WorkerRuntime<'_> {
    fn now(&self) -> Timestamp {
        timestamp(now())
    }
    fn fresh_session(
        &self,
    ) -> std::result::Result<SessionId, roomshare_application::ids::IdUnavailable> {
        crate::random::session("task_session")
    }
    fn form_lifetime(&self) -> Length {
        Length::from_millis(
            var(self.env, "FORM_SESSION_TTL_MS")
                .parse::<u64>()
                .unwrap_or(FORM_LIFETIME_MAX_MS)
                .min(FORM_LIFETIME_MAX_MS),
        )
    }
}

type Handler<'a, S> = Tasks<'a, S, WorkerRuntime<'a>, Delivery<'a, S>>;

pub(crate) async fn respond(
    v: Value,
    kind: RouteInteractionKind,
    env: Env,
    ctx: Context,
    owned: bool,
    started: u64,
) -> Result<Response> {
    // 入口（interaction.rs）が形を確かめた後の値。
    let (Some(guild), Some(actor), Some(channel), Some(interaction)) = (
        v["guild_id"].as_str().and_then(GuildId::parse),
        v["member"]["user"]["id"]
            .as_str()
            .and_then(DiscordUserId::parse),
        v["channel_id"].as_str().and_then(ChannelId::parse),
        v["id"].as_str().and_then(InteractionId::parse),
    ) else {
        return Response::error("Invalid envelope", 400);
    };
    let scope = FormScope {
        guild,
        actor,
        channel,
    };
    let app = var(&env, "DISCORD_APPLICATION_ID");
    let token = v["token"].as_str().unwrap_or_default().to_string();
    let id = v["data"]["custom_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let route = id.strip_prefix("v1:t:").unwrap_or_default().to_string();
    let store = crate::wiring::tasks(&env, guild, actor)?;
    if kind == RouteInteractionKind::MessageComponent && route == "menu" {
        return Response::from_json(&callback(if owned { 7 } else { 4 }, ui::menu()));
    }
    // 公開のボタンは、この Bot がタスクのチャンネルに出した投稿のものだけを受ける。
    let public = !owned
        && v["message"]["author"]["bot"] == true
        && v["message"]["author"]["id"] == app
        && (v["message"]["application_id"].is_null() || v["message"]["application_id"] == app)
        && v["channel_id"] == var(&env, "TASK_CHANNEL_ID")
        && v["message"]["id"]
            .as_str()
            .and_then(MessageId::parse)
            .is_some();
    if kind == RouteInteractionKind::MessageComponent
        && !owned
        && !(public
            && (route.starts_with("a:complete:")
                || route.starts_with("prepare:edit:")
                || route.starts_with("detail:")))
    {
        return Response::from_json(&callback(4, ui::open_menu()));
    }
    if kind == RouteInteractionKind::MessageComponent && route.starts_with("open:") {
        let Some(sid) = route.strip_prefix("open:").and_then(SessionId::parse) else {
            return Response::error("Invalid session", 400);
        };
        let runtime = WorkerRuntime { env: &env };
        let delivery = Delivery {
            store: &store,
            env: &env,
        };
        let tasks = Tasks::new(&store, &runtime, &delivery, scope);
        let work = tasks.form(&sid);
        let timer = Delay::from(Duration::from_millis(
            (started.saturating_add(2000)).saturating_sub(now()),
        ));
        pin_mut!(work, timer);
        let response = match select(timer, work).await {
            Either::Right((Ok(f), _))
                if now() < started.saturating_add(2000) && timestamp(now()) < f.expires =>
            {
                callback(9, ui::modal(&f))
            }
            Either::Right((Ok(_), _)) => callback(
                if owned { 7 } else { 4 },
                ui::problem_screen(&TaskProblem::Expired),
            ),
            Either::Right((Err(e), _)) => callback(4, ui::problem_screen(&e)),
            Either::Left(_) => callback(4, ui::open_retry(&id)),
        };
        return Response::from_json(&response);
    }
    // D1 や業務の処理は、先に応答を返してから行う。
    let initial = if kind == RouteInteractionKind::ModalSubmit {
        callback(if owned { 6 } else { 5 }, json!({}))
    } else if route.starts_with("prepare:") {
        callback(if owned { 7 } else { 4 }, ui::progress(&id))
    } else {
        callback(if owned { 6 } else { 5 }, json!({}))
    };
    let data = v["data"].clone();
    ctx.wait_until(async move {
        let runtime = WorkerRuntime { env: &env };
        let delivery = Delivery {
            store: &store,
            env: &env,
        };
        let tasks = Tasks::new(&store, &runtime, &delivery, scope);
        let screen = work(
            &tasks,
            &route,
            kind == RouteInteractionKind::ModalSubmit,
            &data,
            interaction,
        )
        .await;
        patch(&app, &token, &screen, now().saturating_add(10_000)).await;
    });
    Response::from_json(&initial)
}

async fn work<S: TaskStore + TaskPostStore>(
    tasks: &Handler<'_, S>,
    route: &str,
    modal: bool,
    data: &Value,
    interaction: InteractionId,
) -> Value {
    let Some(route) = TaskRoute::parse(route, modal) else {
        return ui::problem_screen(&TaskProblem::Malformed);
    };
    let result = match route {
        TaskRoute::List(page) => tasks.list(page).await,
        TaskRoute::History(page) => tasks.history(page).await,
        TaskRoute::Detail(id, page) => tasks.detail(&id, page).await,
        TaskRoute::FromRecord(seq) => tasks.detail_of_record(seq).await,
        TaskRoute::Reason(seq) => tasks.reason(seq).await,
        TaskRoute::PrepareNew => tasks.prepare_new().await,
        TaskRoute::PrepareChange { task, seen, cancel } => {
            tasks.prepare_change(&task, seen, cancel).await
        }
        TaskRoute::Submit(sid) => tasks.submit(&sid, ui::parse(data)).await,
        TaskRoute::ConfirmCancel(sid) => tasks.confirm_cancel(&sid).await,
        TaskRoute::Toggle { to, task, expected } => {
            tasks.toggle(interaction, &task, expected, to).await
        }
        TaskRoute::Undo(original) => tasks.undo(&original).await,
        TaskRoute::Retry(key) => tasks.retry(&key).await,
        TaskRoute::Resync(id) => tasks.resync(&id).await,
    };
    match result {
        Ok(screen) => ui::screen(&screen),
        Err(problem) => ui::problem_screen(&problem),
    }
}
