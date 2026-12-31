use crate::clock;
use crate::discord::{
    accounting_channel::{accepted_if_2xx, AccountingChannel},
    client, unsent_delivery,
};
use crate::wiring::AccountingStore;
use roomshare_application::billing::{
    delivery::{
        BillingPostOutcome, BillingPostStore, BillingRequestClaim, BillingRequestOutcome,
        BillingRequestStore, BillingResultDelivery, BillingResultView,
    },
    flow::BillingPublisher,
    BillingRequestPost, BillingStore,
};
use roomshare_application::ids::{FailureResponseId, GuildId, MessageId};
use roomshare_application::post::{is_late, Claim, Occasion};
use roomshare_application::record::query::AccountingReadStore;
use roomshare_domain::billing::OccurrenceState;
use roomshare_presentation::billing as view;
use roomshare_presentation::delivery::posted_late;
use roomshare_presentation::error::{Problem, UiResult};
use serde_json::{json, Value};
use worker::Env;

/// 別の設定や回の操作のついでにも呼ばれるので、止まった投稿は時間を置いてから送り直す。
const SCHEDULED: Occasion = Occasion::Scheduled;

/// Discord の「不明なメッセージ」。チャンネルの設定違いによる 404 とは区別する。
fn message_gone(status: u16, body: &Value) -> bool {
    status == 404 && body["code"] == 10008
}

/// 登録依頼に対してすること。
enum RequestWork {
    Publish { claim: Claim, late: bool },
    UpdateResult(MessageId),
}

pub(crate) struct Delivery<'a, S> {
    pub(crate) store: &'a S,
    pub(crate) guild: GuildId,
    pub(crate) env: &'a Env,
}

impl<S: AccountingStore> BillingPublisher for Delivery<'_, S> {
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
    async fn deliver_unsent(&self) -> UiResult<()> {
        unsent_delivery::deliver_unsent(self.store, self.guild, self.env).await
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

pub(crate) async fn deliver_rules(
    store: &(impl BillingStore + BillingPostStore),
    env: &Env,
) -> UiResult<()> {
    let now = clock::instant(clock::now())?;
    let unsent: Vec<_> = store
        .unsent_billing_posts()
        .await?
        .into_iter()
        .filter_map(|(no, state)| Some((no, state.claim(now, SCHEDULED)?, state.is_late(now))))
        .collect();
    if unsent.is_empty() {
        return Ok(());
    }
    let channel = AccountingChannel::from_env(env)?;
    let rules = store.rules().await?;
    for (no, claim, late) in unsent {
        let Some(rule) = rules.iter().find(|r| r.no == no) else {
            continue;
        };
        let body = view::created(rule)?;
        let body = if late { posted_late(body) } else { body };
        if !store.claim_billing_post(no, &claim).await? {
            continue;
        }
        if let Ok((status, body)) = channel.post(&body).await {
            store
                .billing_post_delivered(no, billing_post_outcome(status, &body))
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
    let now = clock::instant(clock::now())?;
    let unsent: Vec<_> = store
        .unsent_billing_ending_posts()
        .await?
        .into_iter()
        .filter_map(|(post, state)| Some((post, state.claim(now, SCHEDULED)?)))
        .collect();
    if unsent.is_empty() {
        return Ok(());
    }
    let channel = AccountingChannel::from_env(env)?;
    let rules = store.rules().await?;
    for (post, claim) in unsent {
        let rule = rules
            .iter()
            .find(|r| r.no == post.rule)
            .ok_or_else(view::unavailable)?;
        // 描画に失敗した場合は未配送のまま残す。
        let body = view::ended(rule, &post)?;
        let body = if is_late(post.at, now) {
            posted_late(body)
        } else {
            body
        };
        let body = match post.parent_message_id.as_ref() {
            Some(parent) => match channel.reply_to(guild, parent, body).await {
                Some(reply) => reply,
                None => continue,
            },
            None => body,
        };
        if !store.claim_billing_ending_post(post.rule, &claim).await? {
            continue;
        }
        if let Ok((status, response)) = channel.post(&body).await {
            store
                .billing_ending_post_delivered(post.rule, accepted_if_2xx(status, &response))
                .await?;
        }
    }
    Ok(())
}

pub(crate) async fn deliver_requests(
    store: &(impl BillingStore + BillingRequestStore + AccountingReadStore),
    env: &Env,
) -> UiResult<()> {
    let now = clock::instant(clock::now())?;
    let unsent: Vec<_> = store
        .billing_requests()
        .await?
        .into_iter()
        .filter_map(|row| {
            let work = match row.post {
                BillingRequestPost::Unpublished(state) => RequestWork::Publish {
                    claim: state.claim(now, SCHEDULED)?,
                    late: state.is_late(now),
                },
                BillingRequestPost::Published { message_id } => {
                    RequestWork::UpdateResult(message_id?)
                }
            };
            Some((row.occurrence, work))
        })
        .collect();
    if unsent.is_empty() {
        return Ok(());
    }
    let channel = AccountingChannel::from_env(env)?;
    let rules = store.rules().await?;
    let mut roster = None;
    let mut skips = None;
    let mut events = None;
    for (o, work) in unsent {
        let rule = rules
            .iter()
            .find(|r| r.no == o.rule)
            .ok_or_else(view::unavailable)?;
        if matches!(work, RequestWork::Publish { .. })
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
        let (claim, published) = match work {
            RequestWork::Publish { claim, late } => {
                if late {
                    body = posted_late(body);
                }
                (BillingRequestClaim::Publish(claim), None)
            }
            RequestWork::UpdateResult(id) => {
                body["allowed_mentions"] = json!({"parse":[]});
                (BillingRequestClaim::UpdateResult, Some(id))
            }
        };
        if !store.claim_billing_request(o, &claim).await? {
            continue;
        }
        let answer = match published {
            None => channel.post(&body).await,
            Some(id) => channel.edit(&id, &body).await,
        };
        if let Ok((status, response)) = answer {
            let delivered = match claim {
                BillingRequestClaim::Publish(_) => {
                    BillingRequestOutcome::Publish(billing_post_outcome(status, &response))
                }
                BillingRequestClaim::UpdateResult => BillingRequestOutcome::UpdateResult {
                    // 投稿が消えていれば、直すものはもうない。
                    delivery: if (200..300).contains(&status) || message_gone(status, &response) {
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
