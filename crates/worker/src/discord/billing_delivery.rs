use crate::{configuration::var, discord::client};
use roomshare_application::billing::{
    delivery::{
        BillingPostOutcome, BillingPostStore, BillingRequestOutcome, BillingRequestPhase,
        BillingRequestStore, BillingResultDelivery, BillingResultView,
    },
    flow::PostDelivery,
    BillingRequestPost, BillingStore,
};
use roomshare_application::ids::{ChannelId, FailureResponseId, GuildId, MessageId};
use roomshare_application::record::{delivery::PostOutcome, query::AccountingReadStore};
use roomshare_domain::billing::OccurrenceState;
use roomshare_presentation::billing as view;
use roomshare_presentation::error::{Problem, UiResult};
use serde_json::{json, Value};
use worker::{Env, Method};

pub(crate) struct Delivery<'a, S> {
    pub(crate) store: &'a S,
    pub(crate) guild: GuildId,
    pub(crate) env: &'a Env,
}

impl<S: BillingStore + BillingPostStore + BillingRequestStore + AccountingReadStore> PostDelivery
    for Delivery<'_, S>
{
    type Error = Problem;

    async fn check_posting(&self) -> UiResult<()> {
        Ok(client::check_posting(self.env).await?)
    }
    async fn deliver_rules(&self) -> UiResult<()> {
        deliver_rules(self.store, self.env).await
    }
    async fn deliver_endings(&self) -> UiResult<()> {
        deliver_endings(self.store, self.guild, self.env).await
    }
    async fn deliver_requests(&self) -> UiResult<()> {
        deliver_requests(self.store, self.env).await
    }
}

fn billing_post_outcome(status: u16, response: &Value) -> BillingPostOutcome {
    let id = response["id"].as_str();
    if (200..300).contains(&status) {
        BillingPostOutcome::Sent {
            message_id: id.and_then(MessageId::parse),
        }
    } else {
        BillingPostOutcome::Failed {
            response_id: id.and_then(FailureResponseId::parse),
        }
    }
}

fn delivery_settings(env: &Env) -> UiResult<(String, String)> {
    let channel = var(env, "ACCOUNTING_CHANNEL_ID");
    if ChannelId::parse(&channel).is_none() {
        return Err(Problem::Ui(ja!("delivery.invalid_channel")));
    }
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
        .to_string();
    Ok((channel, token))
}

pub(crate) async fn deliver_rules(
    store: &(impl BillingStore + BillingPostStore),
    env: &Env,
) -> UiResult<()> {
    let (channel, token) = delivery_settings(env)?;
    let pending = store.pending_billing_posts().await?;
    if pending.is_empty() {
        return Ok(());
    }
    for rule in store
        .rules()
        .await?
        .into_iter()
        .filter(|r| pending.contains(&r.no))
    {
        let body = view::created(&rule)?;
        if !store.claim_billing_post(rule.no).await? {
            continue;
        }
        let result = client::json_request(
            Method::Post,
            &format!("channels/{channel}/messages"),
            &token,
            Some(&body),
        )
        .await;
        if let Ok((status, body)) = result {
            store
                .billing_post_delivered(rule.no, billing_post_outcome(status, &body))
                .await?;
        }
    }
    Ok(())
}

pub(crate) async fn deliver_endings(
    store: &(impl BillingStore + BillingPostStore),
    guild: GuildId,
    env: &Env,
) -> UiResult<()> {
    let pending = store.pending_billing_ending_posts().await?;
    if pending.is_empty() {
        return Ok(());
    }
    let (channel, token) = delivery_settings(env)?;
    let rules = store.rules().await?;
    for post in pending {
        let rule = rules
            .iter()
            .find(|r| r.no == post.rule)
            .ok_or_else(view::unavailable)?;
        // 描画に失敗した場合は未配送のまま残す。
        let mut body = view::ended(rule, &post)?;
        if let Some(parent) = post.parent_message_id.as_ref() {
            let result = client::json_request(
                Method::Get,
                &format!("channels/{channel}/messages/{parent}"),
                &token,
                None,
            )
            .await;
            match result {
                Ok((404, _)) => {}
                Ok((200, _)) => {
                    body["message_reference"] = json!({
                        "message_id": parent.to_string(),
                        "channel_id": channel,
                        "guild_id": guild.to_string(),
                        "fail_if_not_exists": true
                    });
                    body["allowed_mentions"]["replied_user"] = json!(false);
                }
                _ => continue,
            }
        }
        if !store.claim_billing_ending_post(post.rule).await? {
            continue;
        }
        let result = client::json_request(
            Method::Post,
            &format!("channels/{channel}/messages"),
            &token,
            Some(&body),
        )
        .await;
        if let Ok((status, response)) = result {
            let outcome = if (200..300).contains(&status) {
                PostOutcome::Sent {
                    message_id: response["id"].as_str().and_then(MessageId::parse),
                }
            } else {
                PostOutcome::Failed
            };
            store
                .billing_ending_post_delivered(post.rule, outcome)
                .await?;
        }
    }
    Ok(())
}

pub(crate) async fn deliver_requests(
    store: &(impl BillingStore + BillingRequestStore + AccountingReadStore),
    env: &Env,
) -> UiResult<()> {
    let pending = store.billing_requests().await?;
    if pending.is_empty() {
        return Ok(());
    }
    let (channel, token) = delivery_settings(env)?;
    let rules = store.rules().await?;
    let mut roster = None;
    let mut skips = None;
    let mut events = None;
    for row in pending {
        let rule = rules
            .iter()
            .find(|r| r.no == row.occurrence.rule)
            .ok_or_else(view::unavailable)?;
        let o = row.occurrence;
        if row.post == BillingRequestPost::Unpublished
            && rule.ending.is_some_and(|last| o.month > last)
        {
            continue;
        }
        let (state, key) = store.request_state(o.rule, o.month).await?;
        let (mut body, result_view) = if state == OccurrenceState::Pending {
            let roster = match &roster {
                Some(roster) => roster,
                None => roster.insert(store.request_members().await?),
            };
            (
                view::request(rule, o, roster)?,
                BillingResultView::PendingOrRegistered,
            )
        } else {
            let skip = if state == OccurrenceState::NoCharge {
                let skips = match &skips {
                    Some(skips) => skips,
                    None => skips.insert(store.billing_skips().await?),
                };
                skips.iter().find(|s| s.occurrence == o)
            } else {
                None
            };
            let (resolution, result_view) = match (skip, key) {
                (Some(skip), Some(_) | None) => (
                    view::RequestResolution::Skipped(skip),
                    BillingResultView::NoCharge,
                ),
                (None, Some(key)) => {
                    let events = match &events {
                        Some(events) => events,
                        None => events.insert(store.events().await?),
                    };
                    let event = events
                        .iter()
                        .find(|e| {
                            e.receipt()
                                .is_some_and(|r| r.record() == &key && r.change().is_none())
                        })
                        .ok_or_else(view::unavailable)?;
                    (
                        view::RequestResolution::Registered(event),
                        BillingResultView::PendingOrRegistered,
                    )
                }
                (None, None) => return Err(view::unavailable()),
            };
            (view::request_result(rule, o, resolution)?, result_view)
        };
        let (phase, method, endpoint) = match row.post {
            BillingRequestPost::Unpublished => (
                BillingRequestPhase::Publish,
                Method::Post,
                format!("channels/{channel}/messages"),
            ),
            BillingRequestPost::Published { message_id } => {
                body["allowed_mentions"] = json!({"parse":[]});
                let Some(id) = message_id else {
                    continue;
                };
                (
                    BillingRequestPhase::UpdateResult,
                    Method::Patch,
                    format!("channels/{channel}/messages/{id}"),
                )
            }
        };
        if !store.claim_billing_request(o, phase).await? {
            continue;
        }
        if let Ok((status, response)) =
            client::json_request(method, &endpoint, &token, Some(&body)).await
        {
            let delivered = match phase {
                BillingRequestPhase::Publish => {
                    BillingRequestOutcome::Publish(billing_post_outcome(status, &response))
                }
                BillingRequestPhase::UpdateResult => BillingRequestOutcome::UpdateResult {
                    delivery: if (200..300).contains(&status) {
                        BillingResultDelivery::Updated
                    } else {
                        BillingResultDelivery::Failed
                    },
                    view: result_view,
                },
            };
            store.billing_request_sent(o, delivered).await?;
        }
    }
    Ok(())
}
