//! 通常タスクの入口（Discord の操作）と、公開投稿の整理（Discord の API）。
//!
//! ここは各層を組み合わせ、Discord への応答の時間の決まり（3 秒以内の応答、フォームは 2 秒以内に開く）を守る。
use crate::{
    clock::now,
    configuration::var,
    discord,
    http::{callback, patch},
};
use futures_util::{
    future::{select, Either},
    pin_mut,
};
use roomshare_application::ids::{ChannelId, GuildId, InteractionId, MessageId, SessionId};
use roomshare_application::task::{
    FormScope, PostDelivery, Runtime, StoreError, TaskProblem, TaskStore, Tasks,
};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::task::{TaskId, TaskState};
use roomshare_domain::time::{Duration as Length, Timestamp};
use roomshare_persistence::task::d1::D1TaskStore;
use roomshare_presentation::task::{self as ui, TaskRoute};
use serde_json::{json, Value};
use std::time::Duration;
use worker::*;

/// フォームを使える長さの上限。
const FORM_LIFETIME_MAX_MS: u64 = 600_000;

fn timestamp(ms: u64) -> Timestamp {
    Timestamp::from_unix_millis(ms).unwrap_or(Timestamp::from_signed_unix_millis(i64::MAX))
}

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

struct Delivery<'a> {
    store: &'a D1TaskStore,
    env: &'a Env,
}

impl PostDelivery for Delivery<'_> {
    async fn reconcile(&self, task: &TaskId) {
        // 失敗しても、整理待ちのまま残る（詳細と結果の画面に出る）。
        let _ = reconcile(self.store, self.env, task).await;
    }
}

type Handler<'a> = Tasks<'a, D1TaskStore, WorkerRuntime<'a>, Delivery<'a>>;

pub(crate) async fn respond(
    v: Value,
    env: Env,
    ctx: Context,
    owned: bool,
    started: u64,
) -> Result<Response> {
    // 入口（http.rs）が形を確かめた後の値。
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
    let kind = v["type"].as_u64().unwrap_or_default();
    let route = id.strip_prefix("v1:t:").unwrap_or_default().to_string();
    let store = D1TaskStore::new(env.d1("FAKE_DB")?, guild, actor);
    if kind == 3 && route == "menu" {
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
    if kind == 3
        && !owned
        && !(public
            && (route.starts_with("a:complete:")
                || route.starts_with("prepare:edit:")
                || route.starts_with("detail:")))
    {
        return Response::from_json(&callback(4, ui::open_menu()));
    }
    if kind == 3 && route.starts_with("open:") {
        let Some(sid) = route.strip_prefix("open:").and_then(SessionId::parse) else {
            return Response::error("Invalid session", 400);
        };
        let runtime = WorkerRuntime { env: &env };
        let delivery = Delivery {
            store: &store,
            env: &env,
        };
        let tasks: Handler = Tasks::new(&store, &runtime, &delivery, scope);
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
    let initial = if kind == 5 {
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
        let tasks: Handler = Tasks::new(&store, &runtime, &delivery, scope);
        let screen = work(&tasks, &route, kind == 5, &data, interaction).await;
        patch(&app, &token, &screen, now().saturating_add(10_000)).await;
    });
    Response::from_json(&initial)
}

async fn work(
    tasks: &Handler<'_>,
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

/// 公開投稿を整理できなかった（整理待ちのまま残る）。
struct Undelivered;

impl From<StoreError> for Undelivered {
    fn from(_: StoreError) -> Self {
        Self
    }
}

/// 公開投稿の副作用は、タスクごとに 1 本ずつ行う。再試行で、前の内容を持ち越さない。
async fn reconcile(
    store: &D1TaskStore,
    env: &Env,
    id: &TaskId,
) -> std::result::Result<(), Undelivered> {
    let lock = crate::random::session("task_lock").map_err(|_| Undelivered)?;
    if !store.claim(id, &lock, timestamp(now())).await? {
        return Ok(());
    }
    let result = sync_locked(store, env, id, &lock).await;
    let _ = store.release(id, &lock).await;
    result
}

async fn api(
    env: &Env,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> std::result::Result<(u16, Value), Undelivered> {
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| Undelivered)?
        .to_string();
    discord::json_request(method, path, &token, body)
        .await
        .map_err(|_| Undelivered)
}

async fn renew(
    store: &D1TaskStore,
    id: &TaskId,
    lock: &SessionId,
) -> std::result::Result<(), Undelivered> {
    if store.renew(id, lock, timestamp(now())).await? {
        Ok(())
    } else {
        Err(Undelivered)
    }
}

fn channel_text(channel: Option<ChannelId>) -> String {
    channel.map(|c| c.to_string()).unwrap_or_default()
}

async fn sync_locked(
    store: &D1TaskStore,
    env: &Env,
    id: &TaskId,
    lock: &SessionId,
) -> std::result::Result<(), Undelivered> {
    for _ in 0..4 {
        renew(store, id, lock).await?;
        let t = store.task(id).await?.ok_or(Undelivered)?;
        let p = store.post(id).await?.ok_or(Undelivered)?;
        if !p.dirty {
            return Ok(());
        }
        let channel = ChannelId::parse(&var(env, "TASK_CHANNEL_ID")).ok_or(Undelivered)?;
        // 投稿の応答（ID の保存）が失われたら、ほかの副作用より先に、目印から投稿を見つけ直す。
        if p.uncertain {
            let mut before: Option<MessageId> = None;
            let mut found = None;
            for _ in 0..10 {
                renew(store, id, lock).await?;
                let suffix = before.map(|b| format!("&before={b}")).unwrap_or_default();
                let (status, body) = api(
                    env,
                    Method::Get,
                    &format!(
                        "channels/{}/messages?limit=100{suffix}",
                        channel_text(p.channel)
                    ),
                    None,
                )
                .await?;
                if status != 200 {
                    return Err(Undelivered);
                }
                let messages = body.as_array().ok_or(Undelivered)?;
                found = messages
                    .iter()
                    .find(|m| {
                        ui::identifies_public_post(m, id, &var(env, "DISCORD_APPLICATION_ID"))
                    })
                    .and_then(|m| m["id"].as_str())
                    .map(String::from);
                if found.is_some() || messages.len() < 100 {
                    break;
                }
                before = Some(
                    messages
                        .last()
                        .and_then(|m| m["id"].as_str())
                        .and_then(MessageId::parse)
                        .ok_or(Undelivered)?,
                );
            }
            let message = found
                .as_deref()
                .and_then(MessageId::parse)
                .ok_or(Undelivered)?;
            store.record_message(id, lock, message).await?;
            continue;
        }
        if let Some(message) = p.message {
            if t.state() != TaskState::Open || p.channel != Some(channel) {
                renew(store, id, lock).await?;
                let (status, _) = api(
                    env,
                    Method::Delete,
                    &format!("channels/{}/messages/{message}", channel_text(p.channel)),
                    None,
                )
                .await?;
                if status != 404 && !(200..300).contains(&status) {
                    return Err(Undelivered);
                }
                store.forget_deleted(id, lock).await?;
                continue;
            }
        }
        if t.state() == TaskState::Open {
            match p.message {
                None => {
                    let attempt =
                        crate::random::session("task_post_attempt").map_err(|_| Undelivered)?;
                    let mut payload = ui::public_post(&t);
                    payload["nonce"] = json!(attempt.as_str());
                    payload["enforce_nonce"] = json!(true);
                    store
                        .begin_post(id, lock, &attempt, channel, timestamp(now()))
                        .await?;
                    renew(store, id, lock).await?;
                    let (status, body) = api(
                        env,
                        Method::Post,
                        &format!("channels/{channel}/messages"),
                        Some(&payload),
                    )
                    .await?;
                    if !(200..300).contains(&status) {
                        if (400..500).contains(&status) {
                            store.post_refused(id, lock).await?;
                        }
                        return Err(Undelivered);
                    }
                    let message = body["id"]
                        .as_str()
                        .and_then(MessageId::parse)
                        .ok_or(Undelivered)?;
                    store.record_message(id, lock, message).await?;
                }
                Some(message) if p.published != Some(t.revision()) => {
                    renew(store, id, lock).await?;
                    let (status, _) = api(
                        env,
                        Method::Patch,
                        &format!("channels/{}/messages/{message}", channel_text(p.channel)),
                        Some(&ui::public_post(&t)),
                    )
                    .await?;
                    if status == 404 {
                        store.forget_missing(id, lock).await?;
                        continue;
                    }
                    if !(200..300).contains(&status) {
                        return Err(Undelivered);
                    }
                }
                Some(_) => {}
            }
        }
        store.published(id, lock, t.revision()).await?;
    }
    Ok(())
}
