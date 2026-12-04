//! 定期支払いのボタン・モーダル（`v1:b:`）の入口と公開配送。
use crate::{
    clock::{instant, now},
    discord, http,
};
use roomshare_application::billing::flow::{
    AmountOpening, AmountSubmission, BillingFrontend, BillingRuntime, BillingScope,
    BillingSessionKind, Billings, ScheduleInput,
};
use roomshare_application::billing::*;
use roomshare_application::ids::{ChannelId, IdUnavailable, MessageId, SessionId};
use roomshare_application::record::{AppResult, FormSession, RecordForm};
use roomshare_domain::billing::*;
use roomshare_domain::time::Timestamp;
use roomshare_persistence::record::d1::D1Accounting;
use roomshare_presentation::billing as view;
use roomshare_presentation::billing::route::BillingRoute;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record as ui;
use serde_json::{json, Value};
use worker::*;

fn unavailable() -> Problem {
    Problem::Ui(ja!("draft.unavailable"))
}
struct Runtime;

impl BillingRuntime for Runtime {
    fn now(&self) -> AppResult<Timestamp> {
        instant(now())
    }
    fn fresh_session(
        &self,
        kind: BillingSessionKind,
    ) -> std::result::Result<SessionId, IdUnavailable> {
        crate::random::session(match kind {
            BillingSessionKind::Session => "billing_session",
            BillingSessionKind::Amount => "billing_amount",
            BillingSessionKind::Skip => "billing_skip",
        })
    }
}

struct Frontend<'a> {
    store: &'a D1Accounting,
    env: &'a Env,
}

impl BillingFrontend for Frontend<'_> {
    type Error = Problem;

    fn check_session(&self, session: &BillingSession, now: Timestamp) -> UiResult<()> {
        match session.stage {
            BillingStage::Confirm => {
                view::confirmation(session, now)?;
            }
            BillingStage::Schedule
            | BillingStage::People
            | BillingStage::Ratio
            | BillingStage::Amounts
            | BillingStage::End(_) => {
                view::modal(session)?;
            }
            BillingStage::EndConfirm(..) => {}
        }
        Ok(())
    }
    fn check_amount_form(&self, session: &FormSession) -> UiResult<()> {
        view::amount_modal(session).map(|_| ())
    }
    async fn check_posting(&self) -> UiResult<()> {
        Ok(discord::check_posting(self.env).await?)
    }
    async fn deliver_rules(&self) -> UiResult<()> {
        deliver_rules(self.store, self.env).await
    }
    async fn deliver_endings(&self) -> UiResult<()> {
        deliver_endings(self.store, self.env).await
    }
    async fn deliver_requests(&self) -> UiResult<()> {
        deliver_requests(self.store, self.env).await
    }
}

fn billings<'a>(
    store: &'a D1Accounting,
    frontend: &'a Frontend<'a>,
    channel: ChannelId,
) -> Billings<'a, D1Accounting, Runtime, Frontend<'a>> {
    Billings {
        store,
        runtime: &Runtime,
        frontend,
        scope: BillingScope {
            guild: store.guild(),
            actor: store.actor(),
            channel,
        },
    }
}

pub(crate) async fn intercept_draft(
    store: &D1Accounting,
    env: &Env,
    channel: ChannelId,
) -> UiResult<Option<Value>> {
    let frontend = Frontend { store, env };
    billings(store, &frontend, channel)
        .intercept_draft()
        .await?
        .as_ref()
        .map(view::screen)
        .transpose()
}

pub(crate) async fn respond(
    store: D1Accounting,
    v: Value,
    env: Env,
    ctx: Context,
    owned: bool,
) -> Result<Response> {
    let route = v["data"]["custom_id"].as_str().unwrap_or("").to_string();
    let Some(channel) = v["channel_id"].as_str().and_then(ChannelId::parse) else {
        return Response::error("Invalid channel", 400);
    };
    let data = v["data"].clone();
    let kind = v["type"].as_u64().unwrap_or(0);
    if let Ok(BillingRoute::AmountOpen(sid)) = BillingRoute::parse(&route, kind) {
        let frontend = Frontend {
            store: &store,
            env: &env,
        };
        let result = async {
            match billings(&store, &frontend, channel)
                .open_amount(&sid?)
                .await?
            {
                AmountOpening::Modal(form) => {
                    Ok(json!({"type":9,"data":view::amount_modal(&form)?}))
                }
                AmountOpening::Blocked(block) => Ok(http::callback(4, view::blocked(&block)?)),
            }
        }
        .await;
        return Response::from_json(
            &result.unwrap_or_else(|e: Problem| http::callback(4, ui::problem(e.text()))),
        );
    }
    if let Ok(BillingRoute::Open(sid)) = BillingRoute::parse(&route, kind) {
        let frontend = Frontend {
            store: &store,
            env: &env,
        };
        let result = async {
            let s = billings(&store, &frontend, channel)
                .open_session(&sid?)
                .await?;
            view::modal(&s)
        }
        .await;
        return Response::from_json(&match result {
            Ok(modal) => json!({"type":9,"data":modal}),
            Err(e) => http::callback(4, ui::problem(e.text())),
        });
    }
    if !owned && view::route::requires_owned(&route, kind) {
        return Response::from_json(&http::callback(
            4,
            ui::problem(ja!("interaction.open_menu")),
        ));
    }
    let app = http::var(&env, "DISCORD_APPLICATION_ID");
    let token = v["token"].as_str().unwrap_or("").to_string();
    ctx.wait_until(async move {
        let screen = work(&store, &route, kind, &data, channel, &env)
            .await
            .unwrap_or_else(|e| view::problem_screen(&route, e.text()));
        http::patch(&app, &token, &screen, now().saturating_add(10000)).await;
    });
    Response::from_json(&http::callback(if owned { 6 } else { 5 }, json!({})))
}

async fn work(
    store: &D1Accounting,
    route: &str,
    kind: u64,
    data: &Value,
    channel: ChannelId,
    env: &Env,
) -> UiResult<Value> {
    let frontend = Frontend { store, env };
    let flow = billings(store, &frontend, channel);
    let screen = match BillingRoute::parse(route, kind)? {
        BillingRoute::Quit => roomshare_application::billing::flow::BillingScreen::QuitSkip,
        BillingRoute::List(page) => flow.list(page).await?,
        BillingRoute::New => flow.new_rule().await?,
        BillingRoute::Kind(kind) => flow.start_kind(kind).await?,
        BillingRoute::Occurrences(no, page) => flow.occurrences(no, page).await?,
        BillingRoute::Occurrence(no, month, page) => {
            flow.occurrence_detail(no, month, page).await?
        }
        BillingRoute::AmountSubmit(sid) => {
            let amount = view::texts(data, &["amount"])?
                .into_iter()
                .next()
                .ok_or_else(unavailable)?;
            return match flow.prepare_amount_submit(&sid, amount).await? {
                AmountSubmission::Blocked(block) => view::blocked(&block),
                AmountSubmission::Ready(form) => {
                    http::submit_billing(store, env, channel, &sid, form).await
                }
            };
        }
        BillingRoute::Register(no, month) => flow.start_registration(no, month).await?,
        BillingRoute::Skip(no, month, source) => flow.start_skip(no, month, source).await?,
        BillingRoute::SkipConfirm(sid) => flow.confirm_skip(&sid).await?,
        BillingRoute::Detail(no, page) => flow.detail(no, page).await?,
        BillingRoute::End(no) => flow.start_end(no).await?,
        BillingRoute::Create(sid) => flow.create(&sid).await?,
        BillingRoute::EndConfirm(sid) => flow.confirm_end(&sid).await?,
        BillingRoute::Discard(sid) => flow.discard(&sid).await?,
        BillingRoute::EndPage(sid, page) => flow.end_page(&sid, page).await?,
        BillingRoute::PreviewPage(sid, page) => flow.preview_page(&sid, page).await?,
        BillingRoute::Resume(sid, target) => flow.resume_draft(&sid, target).await?,
        BillingRoute::Open(_) | BillingRoute::AmountOpen(_) => return Err(unavailable()),
        BillingRoute::Submit(sid) => {
            let session = flow.open_session(&sid).await?;
            match session.stage {
                BillingStage::End(_) => {
                    let texts = view::texts(data, &["last_month"])?;
                    let last = texts.first().ok_or_else(unavailable)?;
                    flow.submit_end_month(&sid, last).await?
                }
                BillingStage::Schedule => {
                    let values = if session.input.kind == BillingKind::Variable {
                        let mut values =
                            view::texts(data, &["title", "interval", "first_month", "first_run"])?;
                        values.insert(1, String::new());
                        values
                    } else {
                        view::texts(
                            data,
                            &["title", "amount", "interval", "first_month", "first_run"],
                        )?
                    };
                    let [title, amount, interval, first_month, first_run] = values.as_slice()
                    else {
                        return Err(unavailable());
                    };
                    flow.submit_schedule(
                        &sid,
                        ScheduleInput {
                            title: title.clone(),
                            amount: amount.clone(),
                            interval: interval.clone(),
                            first_month: first_month.clone(),
                            first_run: first_run.clone(),
                        },
                    )
                    .await?
                }
                BillingStage::People | BillingStage::Ratio | BillingStage::Amounts => {
                    let RecordForm::Expense(form) = view::parse_people(&session, data)? else {
                        return Err(unavailable());
                    };
                    flow.submit_people(&sid, form).await?
                }
                BillingStage::Confirm | BillingStage::EndConfirm(..) => {
                    return Err(unavailable());
                }
            }
        }
    };
    view::screen(&screen)
}

fn delivery_settings(env: &Env) -> UiResult<(String, String)> {
    let channel = http::var(env, "ACCOUNTING_CHANNEL_ID");
    if ChannelId::parse(&channel).is_none() {
        return Err(Problem::Ui(ja!("delivery.invalid_channel")));
    }
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
        .to_string();
    Ok((channel, token))
}

pub(crate) async fn deliver_rules(store: &D1Accounting, env: &Env) -> UiResult<()> {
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
        let result = discord::json_request(
            Method::Post,
            &format!("channels/{channel}/messages"),
            &token,
            Some(&body),
        )
        .await;
        if let Ok((status, body)) = result {
            store
                .billing_post_delivered(
                    rule.no,
                    (200..300).contains(&status),
                    body["id"]
                        .as_str()
                        .filter(|id| MessageId::parse(id).is_some()),
                )
                .await?;
        }
    }
    Ok(())
}

pub(crate) async fn deliver_endings(store: &D1Accounting, env: &Env) -> UiResult<()> {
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
            .ok_or_else(unavailable)?;
        // 描画に失敗した場合は未配送のまま残す。
        let mut body = view::ended(rule, &post)?;
        if let Some(parent) = post.parent_message_id.as_ref() {
            let result = discord::json_request(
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
                        "guild_id": store.guild().to_string(),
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
        let result = discord::json_request(
            Method::Post,
            &format!("channels/{channel}/messages"),
            &token,
            Some(&body),
        )
        .await;
        if let Ok((status, response)) = result {
            let sent = (200..300).contains(&status);
            store
                .billing_ending_post_delivered(
                    post.rule,
                    sent,
                    sent.then(|| {
                        response["id"]
                            .as_str()
                            .filter(|id| MessageId::parse(id).is_some())
                    })
                    .flatten(),
                )
                .await?;
        }
    }
    Ok(())
}

pub(crate) async fn deliver_requests(store: &D1Accounting, env: &Env) -> UiResult<()> {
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
            .ok_or_else(unavailable)?;
        let o = row.occurrence;
        let result = row.delivery == roomshare_application::record::Delivery::Sent;
        if !result && rule.ending.is_some_and(|last| o.month > last) {
            continue;
        }
        let (state, key) = store.billing_state(o.rule, o.month).await?;
        let mut skipped = false;
        let mut body = if state == OccurrenceState::Pending {
            let roster = match &roster {
                Some(roster) => roster,
                None => roster.insert(store.billing_roster().await?.1),
            };
            view::request(rule, o, roster)?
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
            let resolution = match (skip, key) {
                (Some(skip), Some(_) | None) => {
                    skipped = true;
                    view::RequestResolution::Skipped(skip)
                }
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
                        .ok_or_else(unavailable)?;
                    view::RequestResolution::Registered(event)
                }
                (None, None) => return Err(unavailable()),
            };
            view::request_result(rule, o, resolution)?
        };
        if result {
            body["allowed_mentions"] = json!({"parse":[]});
        }
        let endpoint = if result {
            let Some(id) = row.message_id.as_ref().map(ToString::to_string) else {
                continue;
            };
            format!("channels/{channel}/messages/{id}")
        } else {
            format!("channels/{channel}/messages")
        };
        if !store.claim_billing_request(o, result).await? {
            continue;
        }
        if let Ok((status, response)) = discord::json_request(
            if result { Method::Patch } else { Method::Post },
            &endpoint,
            &token,
            Some(&body),
        )
        .await
        {
            store
                .billing_request_sent(
                    o,
                    result,
                    (200..300).contains(&status),
                    response["id"]
                        .as_str()
                        .filter(|id| MessageId::parse(id).is_some()),
                    skipped,
                )
                .await?;
        }
    }
    Ok(())
}
