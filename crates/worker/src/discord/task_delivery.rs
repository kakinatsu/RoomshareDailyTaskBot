use crate::{
    clock::{now, timestamp},
    configuration::var,
    discord::client,
};
use roomshare_application::ids::{ChannelId, MessageId, SessionId};
use roomshare_application::task::{
    delivery::TaskPostStore, StoreError, TaskPostReconciler, TaskStore,
};
use roomshare_domain::task::{TaskId, TaskState};
use roomshare_presentation::task as ui;
use serde_json::{json, Value};
use worker::{Env, Method};

pub(crate) struct Delivery<'a, S> {
    pub(crate) store: &'a S,
    pub(crate) env: &'a Env,
}

impl<S: TaskStore + TaskPostStore> TaskPostReconciler for Delivery<'_, S> {
    async fn reconcile(&self, task: &TaskId) {
        // 失敗しても、整理待ちのまま残る（詳細と結果の画面に出る）。
        let _ = reconcile(self.store, self.env, task).await;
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
    store: &(impl TaskStore + TaskPostStore),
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
    client::json_request(method, path, &token, body)
        .await
        .map_err(|_| Undelivered)
}

async fn renew(
    store: &impl TaskPostStore,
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
    store: &(impl TaskStore + TaskPostStore),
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
