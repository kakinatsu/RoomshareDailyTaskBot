use crate::{
    clock::now,
    configuration::var,
    discord::client::{self, snowflake},
    discord::record_delivery,
    wiring::AccountingStore,
};
use futures_util::{
    future::{select, Either},
    pin_mut,
};
use roomshare_application::billing::flow::BillingScope;
use roomshare_application::billing::{delivery::BillingRequestStore, BillingStore};
use roomshare_application::draft::{DraftGuard, RequestKey};
use roomshare_application::error::AppError;
use roomshare_application::ids::{ChannelId, GuildId, IdUnavailable, SessionId};
use roomshare_application::record::delivery::RecordPostStore;
use roomshare_application::record::flow::{
    Entry, Frontend, Opening, RecordStore, Records, Runtime, Scope, Submission,
};
use roomshare_application::record::query::{AccountingQueries, AccountingReadStore};
use roomshare_application::record::*;
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::{Duration as Length, Timestamp};
use roomshare_presentation::discord::route::{RouteInput, RouteInteractionKind};
use roomshare_presentation::error::{Problem, Text, UiResult};
use roomshare_presentation::record::route::{
    segment, BrowseRoute, DraftMutation, MutationInput, RecordRoute,
};
use roomshare_presentation::{history, record as ui};
use serde_json::{json, Value};
use std::time::Duration;
use worker::*;

fn millis(env: &Env, key: &str, default: u64) -> u64 {
    var(env, key).parse().unwrap_or(default)
}
enum OpenPayload {
    Modal(Value),
    Expired(Entry),
}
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
            ui::menu()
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
    let context = RecordContext::new(application, &env, scope);
    let route = RecordRoute::parse(id, kind);
    if let Ok(RecordRoute::Browse(route)) = route {
        let initial = callback(if is_owned { 6 } else { 5 }, json!({}));
        ctx.wait_until(async move {
            let delivery = context.delivery();
            let records = context.records(&delivery);
            let queries = AccountingQueries::new(&context.store);
            let work = async {
                match route.map_err(|_| Problem::Ui(ja!("interaction.unsupported")))? {
                    BrowseRoute::Balances => Ok(ui::balances(&queries.balances().await?)),
                    BrowseRoute::History(page) => {
                        history::accounting_history(&queries.history(page).await?)
                    }
                    BrowseRoute::Event(cid, page) => ui::change_event_detail(
                        &queries.change_detail(cid.as_option()).await?,
                        page,
                    ),
                    BrowseRoute::Preview(cid, page) => {
                        let cid = match &cid {
                            RouteInput::Valid(cid) => cid.as_str(),
                            RouteInput::Malformed { raw } => raw.as_str(),
                        };
                        ui::screen(records.preview(cid, page).await?)
                    }
                    BrowseRoute::CancelPick(sid) => ui::screen(records.pick_cancel(&sid).await?),
                    BrowseRoute::Replace(sid) => ui::screen(records.replace(&sid).await?),
                    BrowseRoute::Detail(record, page) => history::expense_detail(
                        &queries.record_detail(record.as_option()).await?,
                        page,
                    ),
                }
            };
            let screen = work.await.unwrap_or_else(|e| ui::problem(e.text()));
            patch(&app, &token, &screen, now().saturating_add(10000)).await;
        });
        return Response::from_json(&initial);
    }
    if let Ok(RecordRoute::Prepare(entry)) = route {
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
    if let Ok(RecordRoute::Open(session_id)) = route {
        let response = {
            let delivery = context.delivery();
            let records = context.records(&delivery);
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
    if let Ok(RecordRoute::Submit(sid)) = route {
        if !ui::wire_fields_valid(data) {
            return Response::error("Invalid modal structure", 400);
        }
        // A deferred submit can never later send a Modal callback.
        let initial = callback(if is_owned { 6 } else { 5 }, json!({}));
        let submitted = data.clone();
        ctx.wait_until(async move {
            let delivery = context.delivery();
            let screen = match submit(&context.records(&delivery), &sid, &submitted).await {
                Ok(s) => s,
                Err(e) => ui::problem(e.text()),
            };
            patch(&app, &token, &screen, now().saturating_add(10000)).await;
        });
        return Response::from_json(&initial);
    }
    if matches!(
        route,
        Ok(RecordRoute::Mutate {
            input: RouteInput::Malformed { .. },
            ..
        })
    ) {
        return Response::from_json(&callback(
            4,
            ui::problem(if is_owned {
                ja!("interaction.unsupported")
            } else {
                ja!("interaction.open_menu")
            }),
        ));
    }
    if let Ok(RecordRoute::Mutate {
        action,
        input: RouteInput::Valid(MutationInput { guard, request }),
    }) = route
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
            let delivery = context.delivery();
            let records = context.records(&delivery);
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
    if let Ok(RecordRoute::Confirm(cid)) = route {
        if !is_owned {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.open_menu"))));
        }
        let initial = callback(6, json!({}));
        ctx.wait_until(async move {
            let delivery = context.delivery();
            let cid = match &cid {
                RouteInput::Valid(cid) => cid.as_str(),
                RouteInput::Malformed { raw } => raw.as_str(),
            };
            let screen = match context
                .records(&delivery)
                .confirm(cid)
                .await
                .map(ui::screen)
            {
                Ok(Ok(s)) => s,
                Ok(Err(e)) | Err(e) => ui::confirm_recheck(e.text(), cid),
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

struct RecordFrontend;

impl Frontend for RecordFrontend {
    type Error = Problem;

    fn check_form(&self, s: &FormSession) -> UiResult<()> {
        ui::modal(s).map(|_| ())
    }
    fn preset_reason(&self, preset: ReasonPreset) -> String {
        ui::preset_reason(preset)
    }
}

type RecordFlow<'a, S> =
    Records<'a, S, RecordRuntime, RecordFrontend, record_delivery::Delivery<'a, S>>;

/// 1 回の依頼で使う、立替・残高調整の手順の部品。
struct RecordContext<S> {
    store: S,
    runtime: RecordRuntime,
    scope: Scope,
}

impl<S: AccountingStore> RecordContext<S> {
    fn new(store: S, env: &Env, scope: Scope) -> Self {
        Self {
            store,
            runtime: RecordRuntime { env: env.clone() },
            scope,
        }
    }

    fn delivery(&self) -> record_delivery::Delivery<'_, S> {
        record_delivery::Delivery {
            store: &self.store,
            guild: self.scope.guild,
            env: &self.runtime.env,
        }
    }

    fn records<'a>(&'a self, delivery: &'a record_delivery::Delivery<'a, S>) -> RecordFlow<'a, S> {
        Records::new(
            &self.store,
            &self.runtime,
            &RecordFrontend,
            delivery,
            self.scope,
        )
    }
}

fn schedule_prepare(
    ctx: &Context,
    context: RecordContext<impl AccountingStore + 'static>,
    app: String,
    token: String,
    entry: Entry,
    started: u64,
) {
    ctx.wait_until(async move {
        let code = ui::entry_code(&entry);
        let delivery = context.delivery();
        let records = context.records(&delivery);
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
async fn submit<
    S: RecordStore + RecordPostStore + AccountingReadStore + BillingStore + BillingRequestStore,
>(
    records: &RecordFlow<'_, S>,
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
    store: &(impl RecordStore
          + RecordPostStore
          + AccountingReadStore
          + BillingStore
          + BillingRequestStore),
    env: &Env,
    scope: Scope,
    sid: &SessionId,
    input: RecordForm,
) -> UiResult<Value> {
    let runtime = RecordRuntime { env: env.clone() };
    let delivery = record_delivery::Delivery {
        store,
        env,
        guild: scope.guild,
    };
    let records = Records::new(store, &runtime, &RecordFrontend, &delivery, scope);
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

pub(crate) async fn patch(app: &str, token: &str, screen: &Value, deadline: u64) {
    if now() >= deadline {
        return;
    }
    let screen = if ui::validate_message(screen).is_ok() {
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
