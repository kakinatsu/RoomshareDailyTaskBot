use crate::{clock::now, discord};
use ed25519_dalek::{Signature, VerifyingKey};
use futures_util::{
    future::{select, Either},
    pin_mut,
};
use roomshare_application::draft::{DraftGuard, RequestKey};
use roomshare_application::error::{invalid_data, AppError, StorageError};
use roomshare_application::ids::{ChannelId, GuildId, IdUnavailable, SessionId};
use roomshare_application::record::flow::{
    Entry, Frontend, Opening, Records, Runtime, Scope, Submission,
};
use roomshare_application::record::*;
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::{Duration as Length, Timestamp};
use roomshare_persistence::record::d1::D1Accounting;
use roomshare_presentation::amount::mixed;
use roomshare_presentation::error::{Problem, Text, UiResult};
use roomshare_presentation::record::route::{BrowseRoute, DraftMutation, RecordRoute};
use roomshare_presentation::{history, record as ui};
use serde_json::{json, Value};
use std::time::Duration;
use worker::*;

pub(crate) fn var(env: &Env, key: &str) -> String {
    env.var(key).map(|v| v.to_string()).unwrap_or_default()
}
fn millis(env: &Env, key: &str, default: u64) -> u64 {
    var(env, key).parse().unwrap_or(default)
}
/// Discord の ID（snowflake）の形か。先頭の 0 は認めない（`DiscordUserId::parse` と同じ形にそろえる）。
pub(crate) fn snowflake(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 20
        && !v.starts_with('0')
        && v.bytes().all(|c| c.is_ascii_digit())
        && v.parse::<u64>().is_ok()
}
fn segment(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 256
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
enum OpenPayload {
    Modal(Value),
    Expired(Entry),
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
    let stamp = request
        .headers()
        .get("X-Signature-Timestamp")?
        .unwrap_or_default();
    let signature = request
        .headers()
        .get("X-Signature-Ed25519")?
        .unwrap_or_default();
    let body = request.bytes().await?;
    let key = hex::decode(var(&env, "DISCORD_PUBLIC_KEY"))
        .ok()
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
        .and_then(|v| VerifyingKey::from_bytes(&v).ok());
    let sig = hex::decode(signature)
        .ok()
        .and_then(|v| Signature::from_slice(&v).ok());
    let mut signed = stamp.as_bytes().to_vec();
    signed.extend(&body);
    let valid = stamp
        .parse::<u64>()
        .is_ok_and(|s| s.abs_diff(started / 1000) <= 300)
        && stamp.bytes().all(|b| b.is_ascii_digit())
        && key
            .zip(sig)
            .is_some_and(|(k, s)| k.verify_strict(&signed, &s).is_ok());
    if !valid {
        return Response::error("Invalid signature", 401);
    }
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
    let kind = v["type"].as_u64().unwrap_or(0);
    if ![2, 3, 5].contains(&kind) {
        return Response::error("Unsupported interaction", 400);
    }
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
    if kind == 3 && v["data"]["component_type"] == 3 {
        let Some(destination) = history::selection(&v["data"]) else {
            return Response::error("Invalid history selection", 400);
        };
        v["data"]["custom_id"] = json!(destination);
        v["data"]["component_type"] = json!(2);
    }
    let data = &v["data"];
    if kind == 2 && data["name"] == "config-repair" {
        return crate::operation_http::respond(v, env, ctx).await;
    }
    if kind == 2 && crate::member_http::COMMANDS.contains(&data["name"].as_str().unwrap_or("")) {
        return crate::member_http::respond(v, env, ctx).await;
    }
    if kind == 2 {
        return Response::from_json(&callback(
            4,
            if data["name"] == "menu" {
                ui::menu()
            } else if data["name"] == "task" {
                roomshare_presentation::task::menu()
            } else if data["name"] == "pay" {
                ui::account()
            } else {
                ui::problem(ja!("interaction.open_menu"))
            },
        ));
    }
    if kind == 3 && data["component_type"] != 2 {
        return Response::error("Invalid component", 400);
    }
    let id = data["custom_id"].as_str().unwrap_or("");
    if !id.is_ascii() || id.len() > 100 {
        return Response::error("Invalid custom_id", 400);
    }
    if id.starts_with("v1:t:") {
        return crate::task_http::respond(v, env, ctx, is_owned, started).await;
    }
    if kind == 3 {
        let screen = match id {
            "v1:n:home" => Some(ui::menu()),
            "v1:n:account" => Some(ui::account()),
            "v1:n:temporary" => Some(ui::temporary()),
            _ => None,
        };
        if let Some(screen) = screen {
            return Response::from_json(&callback(update_kind, screen));
        }
    }
    let application = D1Accounting::new(env.d1("FAKE_DB")?, guild_id, actor_id);
    if id.starts_with("v1:b:") {
        return crate::billing_http::respond(application, v, env, ctx, is_owned).await;
    }
    if ui::route::intercept_billing_draft(id) {
        match crate::billing_http::intercept_draft(&application, &env, channel_id).await {
            Ok(Some(screen)) => return Response::from_json(&callback(update_kind, screen)),
            Ok(None) => {}
            Err(error) => {
                return Response::from_json(&callback(update_kind, ui::problem(error.text())))
            }
        }
    }
    if let Some(route) = id.strip_prefix("v1:s:").filter(|_| kind == 3) {
        return crate::settlement_http::respond(application, route, env, ctx, app, token, is_owned)
            .await;
    }
    let context = RecordContext::new(
        application,
        &env,
        Scope {
            guild: guild_id,
            actor: actor_id,
            channel: channel_id,
        },
    );
    let route = RecordRoute::parse(id, kind);
    if let RecordRoute::Browse(route) = route {
        let initial = callback(if is_owned { 6 } else { 5 }, json!({}));
        ctx.wait_until(async move {
            let frontend = context.frontend();
            let records = context.records(&frontend);
            let application = &context.store;
            let work = async {
                match route {
                    BrowseRoute::Balances => Ok(ui::balances(
                        &application
                            .balances()
                            .await?
                            .into_iter()
                            .map(|(m, a)| (m, ui::grouped_number(&mixed(a.as_rational(), true))))
                            .collect::<Vec<_>>(),
                    )),
                    BrowseRoute::History(page) => history::accounting_history_with_skips(
                        &application.events().await?,
                        &application.billing_skips().await?,
                        page,
                    ),
                    BrowseRoute::Event(cid, page) => {
                        let events = application.events().await?;
                        let e =
                            events
                                .iter()
                                .find(|e| e.confirmation() == cid)
                                .ok_or(Problem::App(AppError::Storage(
                                    StorageError::ReceiptReadFailed,
                                )))?;
                        ui::change_event_detail(
                            e.receipt().ok_or(Problem::App(invalid_data()))?,
                            page,
                        )
                    }
                    BrowseRoute::Preview(cid, page) => {
                        ui::screen(records.preview(&cid, page).await?)
                    }
                    BrowseRoute::CancelPick(sid) => ui::screen(records.pick_cancel(&sid).await?),
                    BrowseRoute::Replace(sid) => ui::screen(records.replace(&sid).await?),
                    BrowseRoute::Detail(record, page) => history::expense_detail_events_page(
                        &application.events().await?,
                        &record,
                        page,
                    ),
                    BrowseRoute::Unsupported => Err(Problem::Ui(ja!("interaction.unsupported"))),
                }
            };
            let screen = work.await.unwrap_or_else(|e| ui::problem(e.text()));
            patch(&app, &token, &screen, now().saturating_add(10000)).await;
        });
        return Response::from_json(&initial);
    }
    if let RecordRoute::Prepare(entry) = route {
        if !is_owned && !matches!(&entry, Entry::Resume) {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.open_menu"))));
        }
        let initial = callback(
            if matches!(&entry, Entry::Known(..)) {
                update_kind
            } else {
                4
            },
            ui::progress(&ui::entry_code(&entry), ""),
        );
        schedule_prepare(&ctx, context, app, token, entry, started);
        return Response::from_json(&initial);
    }
    if let RecordRoute::Open(session_id) = route {
        let response = {
            let frontend = context.frontend();
            let records = context.records(&frontend);
            let read = async {
                match records.open(&session_id).await? {
                    Opening::Form(s) => Ok::<_, Problem>(OpenPayload::Modal(ui::modal(&s)?)),
                    Opening::Expired(entry) => Ok(OpenPayload::Expired(entry)),
                }
            };
            let timer = Delay::from(Duration::from_millis(
                (started.saturating_add(2000)).saturating_sub(now()),
            ));
            pin_mut!(read, timer);
            match select(timer, read).await {
                Either::Right((result, _)) if now() < started.saturating_add(2000) => Some(result),
                Either::Left(_) | Either::Right(_) => None,
            }
        };
        let response = match response {
            Some(Ok(OpenPayload::Modal(modal))) => callback(9, modal),
            Some(Ok(OpenPayload::Expired(entry))) => {
                let initial = callback(
                    update_kind,
                    ui::progress(&ui::entry_code(&entry), ja!("preparation.resume_expired")),
                );
                schedule_prepare(&ctx, context, app, token, entry, started);
                initial
            }
            Some(Err(e)) => callback(4, ui::problem(e.text())),
            None => callback(4, ui::open_retry(session_id.as_str())),
        };
        console_log!(
            "stage=open elapsed_ms={} session_reads=1 callback={}",
            now().saturating_sub(started),
            response["type"]
        );
        return Response::from_json(&response);
    }
    if let RecordRoute::Submit(sid) = route {
        if !ui::wire_fields_valid(data) {
            return Response::error("Invalid modal structure", 400);
        }
        // A deferred submit can never later send a Modal callback.
        let initial = callback(if is_owned { 6 } else { 5 }, json!({}));
        let submitted = data.clone();
        ctx.wait_until(async move {
            let frontend = context.frontend();
            let screen = match submit(&context.records(&frontend), &sid, &submitted).await {
                Ok(s) => s,
                Err(e) => ui::problem(e.text()),
            };
            patch(&app, &token, &screen, now().saturating_add(10000)).await;
        });
        return Response::from_json(&initial);
    }
    if matches!(route, RecordRoute::InvalidMutation) {
        return Response::from_json(&callback(
            4,
            ui::problem(if is_owned {
                ja!("interaction.unsupported")
            } else {
                ja!("interaction.open_menu")
            }),
        ));
    }
    if let RecordRoute::Mutate {
        action,
        guard,
        request,
    } = route
    {
        if !is_owned {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.open_menu"))));
        }
        let replace = action == DraftMutation::Replace;
        let request_text = request
            .map(|r| r.to_string())
            .unwrap_or_else(|| v["id"].as_str().unwrap_or_default().to_string());
        let (Ok(request_number), Some(request_key)) = (
            request_text.parse::<u64>(),
            RequestKey::parse(&request_text),
        ) else {
            return Response::error("Invalid request key", 400);
        };
        let retry_id = ui::route::mutation_retry_id(action, &guard, &request_text);
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&request_number.to_be_bytes());
        bytes[8..].copy_from_slice(b"replace1");
        let new_id = RequestKey::from(&SessionId::from_bytes(bytes));
        let replacement_entry = Entry::Known(DraftGuard::first(new_id.clone()), Stage::Basic);
        let initial = if replace {
            callback(
                update_kind,
                ui::progress(&ui::entry_code(&replacement_entry), ""),
            )
        } else {
            callback(6, json!({}))
        };
        ctx.wait_until(async move {
            let frontend = context.frontend();
            let records = context.records(&frontend);
            let work = async {
                ui::screen(if replace {
                    records
                        .replace_with_new(&guard, &request_key, &new_id)
                        .await?
                } else {
                    records.discard(&guard, &request_key).await?
                })
            };
            let timer = Delay::from(Duration::from_millis(
                (started.saturating_add(8500)).saturating_sub(now()),
            ));
            pin_mut!(work, timer);
            let screen = match select(timer, work).await {
                Either::Right((Ok(s), _)) => s,
                Either::Right((Err(e), _)) => ui::recheck(e.text(), &retry_id),
                Either::Left(_) => ui::recheck_timeout(&retry_id),
            };
            patch(&app, &token, &screen, started.saturating_add(10000)).await;
        });
        return Response::from_json(&initial);
    }
    if let RecordRoute::Confirm(cid) = route {
        if !is_owned {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.open_menu"))));
        }
        let initial = callback(6, json!({}));
        ctx.wait_until(async move {
            let frontend = context.frontend();
            let screen = match context
                .records(&frontend)
                .confirm(&cid)
                .await
                .map(ui::screen)
            {
                Ok(Ok(s)) => s,
                Ok(Err(e)) | Err(e) => ui::confirm_recheck(e.text(), &cid),
            };
            patch(&app, &token, &screen, now().saturating_add(10000)).await;
        });
        return Response::from_json(&initial);
    }
    Response::from_json(&callback(4, ui::problem(ja!("interaction.unsupported"))))
}

struct RecordRuntime {
    env: Env,
}

impl Runtime for RecordRuntime {
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(now()).unwrap_or(Timestamp::from_signed_unix_millis(i64::MAX))
    }
    fn fresh_session(&self) -> std::result::Result<SessionId, IdUnavailable> {
        crate::random::session("record_session")
    }
    fn fresh_record(&self) -> std::result::Result<RecordKey, IdUnavailable> {
        let id = crate::random::session("record_key")?;
        RecordKey::parse(id.as_str()).ok_or(IdUnavailable)
    }
    fn form_lifetime(&self) -> Length {
        Length::from_millis(millis(&self.env, "FORM_SESSION_TTL_MS", 600000).clamp(1, 600000))
    }
}

struct RecordFrontend<'a> {
    store: &'a D1Accounting,
    env: &'a Env,
}

impl Frontend for RecordFrontend<'_> {
    type Error = Problem;

    fn check_form(&self, s: &FormSession) -> UiResult<()> {
        ui::modal(s).map(|_| ())
    }
    async fn check_publishing(&self) -> UiResult<()> {
        Ok(discord::check_posting(self.env).await?)
    }
    async fn publish(&self, record: &RecordKey) -> UiResult<()> {
        deliver_record(self.store, record.as_str(), self.env).await
    }
    fn preset_reason(&self, preset: ReasonPreset) -> String {
        ui::preset_reason(preset)
    }
}

/// 1 回の依頼で使う、立替・残高調整の手順の部品。
struct RecordContext {
    store: D1Accounting,
    runtime: RecordRuntime,
    scope: Scope,
}

impl RecordContext {
    fn new(store: D1Accounting, env: &Env, scope: Scope) -> Self {
        Self {
            store,
            runtime: RecordRuntime { env: env.clone() },
            scope,
        }
    }

    fn frontend(&self) -> RecordFrontend<'_> {
        RecordFrontend {
            store: &self.store,
            env: &self.runtime.env,
        }
    }

    fn records<'a>(
        &'a self,
        frontend: &'a RecordFrontend<'a>,
    ) -> Records<'a, D1Accounting, RecordRuntime, RecordFrontend<'a>> {
        Records::new(&self.store, &self.runtime, frontend, self.scope)
    }
}

fn schedule_prepare(
    ctx: &Context,
    context: RecordContext,
    app: String,
    token: String,
    entry: Entry,
    started: u64,
) {
    ctx.wait_until(async move {
        let code = ui::entry_code(&entry);
        let frontend = context.frontend();
        let records = context.records(&frontend);
        let work = async { ui::screen(records.prepare(&entry).await?) };
        let timer = Delay::from(Duration::from_millis(
            (started.saturating_add(8500)).saturating_sub(now()),
        ));
        pin_mut!(work, timer);
        let screen = match select(timer, work).await {
            Either::Right((Ok(s), _)) => s,
            Either::Right((Err(e), _)) => ui::progress(&code, e.text()),
            Either::Left(_) => ui::progress(&code, ja!("preparation.timeout")),
        };
        patch(&app, &token, &screen, started.saturating_add(10000)).await;
    });
}

/// フォームの送信。準備を確かめてから値を読み、手順に渡す。
async fn submit(
    records: &Records<'_, D1Accounting, RecordRuntime, RecordFrontend<'_>>,
    sid: &SessionId,
    data: &Value,
) -> UiResult<Value> {
    let s = records.submitted_form(sid).await?;
    let input = ui::parse(&s, data)?;
    let reason = match s.stage {
        Stage::Reason | Stage::CancelOther => ui::reason_text(data),
        Stage::Basic | Stage::Ratio | Stage::Amounts | Stage::Details | Stage::Replace => None,
    };
    ui::screen(records.submit(s, Submission { input, reason }).await?)
}

pub(crate) async fn submit_billing(
    store: &D1Accounting,
    env: &Env,
    channel: ChannelId,
    sid: &SessionId,
    input: RecordForm,
) -> UiResult<Value> {
    let runtime = RecordRuntime { env: env.clone() };
    let frontend = RecordFrontend { store, env };
    let records = Records::new(
        store,
        &runtime,
        &frontend,
        Scope {
            guild: store.guild(),
            actor: store.actor(),
            channel,
        },
    );
    let session = records.submitted_form(sid).await?;
    ui::screen(
        records
            .submit(
                session,
                Submission {
                    input,
                    reason: None,
                },
            )
            .await?,
    )
}

pub(crate) async fn deliver_record(
    application: &D1Accounting,
    record_id: &str,
    env: &Env,
) -> UiResult<()> {
    let channel = var(env, "ACCOUNTING_CHANNEL_ID");
    if !snowflake(&channel) {
        return Err(Problem::Ui(ja!("delivery.invalid_channel")));
    }
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
        .to_string();
    let events = application.events().await?;
    let rows = application.deliveries(record_id).await?;
    let mut parent: Option<String> = None;
    for (index, row) in rows.iter().enumerate() {
        let e = events
            .iter()
            .find(|e| e.seq().get() == row.event_seq)
            .ok_or(Problem::App(AppError::Storage(StorageError::InvalidData)))?;
        if index == 0 {
            parent = row.message_id.clone();
            if row.delivery == Delivery::Sent && parent.is_none() {
                // Before 0004 the message ID was not persisted. Discover only a matching Bot post.
                let mut before = String::new();
                for _ in 0..10 {
                    let path = format!("channels/{channel}/messages?limit=100{before}");
                    let Ok((200, body)) =
                        discord::json_request(Method::Get, &path, &token, None).await
                    else {
                        return Ok(());
                    };
                    let Some(messages) = body.as_array() else {
                        return Ok(());
                    };
                    for m in messages {
                        if m["author"]["id"] == var(env, "DISCORD_APPLICATION_ID")
                            && m["author"]["bot"] == true
                            && m["components"].as_array().is_some_and(|rs| {
                                let buttons = rs
                                    .iter()
                                    .filter_map(|r| r["components"].as_array())
                                    .flatten()
                                    .collect::<Vec<_>>();
                                buttons.len() == 1
                                    && buttons[0]["custom_id"] == format!("v1:e:detail:{record_id}")
                            })
                        {
                            if let Some(id) = m["id"].as_str().filter(|s| snowflake(s)) {
                                parent = Some(id.into());
                                break;
                            }
                        }
                    }
                    if parent.is_some() || messages.len() < 100 {
                        break;
                    }
                    let Some(last) = messages
                        .last()
                        .and_then(|m| m["id"].as_str())
                        .filter(|s| snowflake(s))
                    else {
                        break;
                    };
                    before = format!("&before={last}");
                }
                if let Some(id) = &parent {
                    application.remember_parent(&row.confirmation, id).await?;
                }
            }
        }
        if row.delivery == Delivery::Sent {
            continue;
        }
        if row.delivery != Delivery::Pending {
            return Ok(());
        }
        if index > 0 && parent.is_none() {
            return Ok(());
        }
        let r = e.receipt().ok_or(Problem::App(invalid_data()))?;
        // Render before claiming: a rendering failure must leave the delivery pending.
        let mut payload = if index == 0 {
            ui::public_post(r, e.actor())?
        } else {
            ui::change_post(r, e.actor())?
        };
        if let (true, Some(id)) = (index > 0, parent.as_ref()) {
            let result = discord::json_request(
                Method::Get,
                &format!("channels/{channel}/messages/{id}"),
                &token,
                None,
            )
            .await;
            match result {
                Ok((404, _)) => {} // Confirmed deletion: independent related notice retains E-number.
                Ok((200, _)) => {
                    payload["message_reference"] = json!({"message_id":id,"channel_id":channel,"guild_id":application.guild().to_string(),"fail_if_not_exists":true});
                    payload["allowed_mentions"]["replied_user"] = json!(false);
                }
                _ => return Ok(()),
            }
        }
        if !application
            .claim_event(&row.confirmation, record_id)
            .await?
        {
            return Ok(());
        }
        let result = discord::json_request(
            Method::Post,
            &format!("channels/{channel}/messages"),
            &token,
            Some(&payload),
        )
        .await;
        let (sent, message) = match &result {
            Ok((status, body)) if (200..300).contains(status) => {
                (true, body["id"].as_str().filter(|s| snowflake(s)))
            }
            // A transport failure may have delivered: keep 'sending', never blindly retry.
            Err(_) => return Ok(()),
            _ => (false, None),
        };
        application
            .event_delivered(&row.confirmation, sent, message)
            .await?;
        if !sent {
            return Ok(());
        }
        if index == 0 {
            parent = message.map(str::to_owned);
        }
    }
    crate::billing_http::deliver_requests(application, env).await?;
    Ok(())
}
pub(crate) async fn patch(app: &str, token: &str, screen: &Value, deadline: u64) {
    if now() >= deadline {
        return;
    }
    let screen = if ui::validate_message(screen).is_ok() {
        screen.clone()
    } else {
        ui::problem(ja!("message.over_limit"))
    };
    let result = discord::send(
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
        let status = discord::send(
            Method::Post,
            &format!("webhooks/{app}/{token}"),
            None,
            Some(&fallback),
        )
        .await;
        console_log!("stage=followup status={}", status.unwrap_or(0));
    }
}
