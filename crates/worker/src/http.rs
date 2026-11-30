use crate::{
    application::*,
    discord,
    error_text::{Problem, Text, UiResult},
    presentation as ui,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use futures_util::{
    future::{select, Either},
    pin_mut,
};
use roomshare_application::ids::{ChannelId, GuildId, IdUnavailable, SessionId};
use roomshare_application::record::flow::{Frontend, Runtime};
use roomshare_domain::change::{ChangeIntent, ReasonPreset};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::Revision;
use roomshare_domain::time::{Duration as Length, Timestamp};
use roomshare_persistence::record::d1::D1Accounting;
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
fn history_selection(data: &Value) -> Option<String> {
    let values = data["values"].as_array()?;
    if values.len() != 1 {
        return None;
    }
    let route = values.first()?.as_str()?;
    if !route.is_ascii() || route.len() > 100 {
        return None;
    }
    let parts = route.split(':').collect::<Vec<_>>();
    let valid_rule = |rule: &str| {
        rule.parse::<u64>()
            .ok()
            .and_then(roomshare_domain::billing::BillingRuleNo::new)
            .is_some_and(|n| n.get().to_string() == rule)
    };
    let valid_occurrence = |rule: &str, month: &str| {
        valid_rule(rule)
            && roomshare_domain::billing::BillingMonth::parse(month)
                .is_ok_and(|m| m.to_string() == month)
    };
    // メニューごとに閲覧先だけを許す。値を汎用のボタン経路として受け付けない。
    match data["custom_id"].as_str()? {
        "v1:b:list:pick" => {
            return matches!(parts.as_slice(), ["v1", "b", "detail", rule] if valid_rule(rule))
                .then(|| route.to_string());
        }
        "v1:b:detail:pick" => {
            let valid = match parts.as_slice() {
                ["v1", "b", "occurrence", rule, month] => valid_occurrence(rule, month),
                ["v1", "e", "detail", record] => segment(record),
                _ => false,
            };
            return valid.then(|| route.to_string());
        }
        "v1:b:occurrences:pick" => {
            return matches!(parts.as_slice(), ["v1", "b", "occurrence", rule, month] if valid_occurrence(rule, month))
                .then(|| route.to_string());
        }
        _ => {}
    }
    let task_selection = match (data["custom_id"].as_str()?, parts.as_slice()) {
        ("v1:t:list:pick", ["v1", "t", "detail", task, "0"]) => {
            task.strip_prefix("T-").and_then(SessionId::parse).is_some()
        }
        ("v1:t:history:pick", ["v1", "t", "from", seq]) => seq
            .parse::<u64>()
            .is_ok_and(|n| n > 0 && n.to_string() == *seq),
        ("v1:e:history:pick", _) => false,
        _ => return None,
    };
    if task_selection {
        return Some(route.to_string());
    }
    let valid = match parts.as_slice() {
        ["v1", "e", "detail", record, seq] => {
            segment(record)
                && seq
                    .parse::<u64>()
                    .is_ok_and(|n| n > 0 && n.to_string() == *seq)
        }
        ["v1", "s", "result", confirmation, "0"] => SessionId::parse(confirmation).is_some(),
        ["v1", "b", "occurrence", rule, month, index] => {
            if !index
                .parse::<u8>()
                .is_ok_and(|n| (1..=10).contains(&n) && n.to_string() == *index)
            {
                return None;
            }
            let valid = rule
                .parse::<u64>()
                .ok()
                .and_then(roomshare_domain::billing::BillingRuleNo::new)
                .is_some_and(|n| n.get().to_string() == *rule)
                && roomshare_domain::billing::BillingMonth::parse(month)
                    .is_ok_and(|m| m.to_string() == *month);
            return valid.then(|| format!("v1:b:occurrence:{rule}:{month}"));
        }
        ["v1", "b", "occurrence", rule, month] => {
            rule.parse::<u64>()
                .ok()
                .and_then(roomshare_domain::billing::BillingRuleNo::new)
                .is_some_and(|n| n.get().to_string() == *rule)
                && roomshare_domain::billing::BillingMonth::parse(month)
                    .is_ok_and(|m| m.to_string() == *month)
        }
        _ => false,
    };
    valid.then(|| route.to_string())
}
pub(crate) fn ref_id(id: &str) -> bool {
    URL_SAFE_NO_PAD
        .decode(id)
        .is_ok_and(|b| b.len() == 16 && URL_SAFE_NO_PAD.encode(b) == id)
}
fn parse_guard(code: &str) -> Option<DraftGuard> {
    let (id, rev) = code.split_once(':')?;
    if !ref_id(id)
        || rev.starts_with('0')
        || rev.is_empty()
        || !rev.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(DraftGuard::new(
        RequestKey::parse(id)?,
        Revision::new(rev.parse().ok()?)?,
    ))
}
fn record_key(id: &str) -> Option<RecordKey> {
    let recurring = id
        .strip_prefix("billing_")
        .and_then(|s| s.split_once('_'))
        .is_some_and(|(no, month)| {
            no.parse::<u64>()
                .ok()
                .and_then(roomshare_domain::billing::BillingRuleNo::new)
                .is_some_and(|n| n.get().to_string() == no)
                && roomshare_domain::billing::BillingMonth::parse(month)
                    .is_ok_and(|m| m.to_string() == month)
        });
    (ref_id(id) || recurring)
        .then(|| RecordKey::parse(id))
        .flatten()
}
fn parse_entry(code: &str) -> Option<Entry> {
    match code {
        "new" => Some(Entry::New),
        "adjust" => Some(Entry::Adjustment(None)),
        _ if code.starts_with("adjust:") => {
            let id = code.strip_prefix("adjust:")?;
            record_key(id).map(|id| Entry::Adjustment(Some(id)))
        }
        "resume" => Some(Entry::Resume),
        _ if code.starts_with("change:") => {
            let (id, mode) = code[7..].split_once(':')?;
            let intent = match mode {
                "correct" => ChangeIntent::Correct,
                "cancel" => ChangeIntent::Cancel,
                _ => return None,
            };
            Some(Entry::Change(record_key(id)?, intent))
        }
        _ => {
            let (g, stage) = code.strip_prefix("d:")?.rsplit_once(':')?;
            let stage = match stage {
                "basic" => Stage::Basic,
                "ratio" => Stage::Ratio,
                "amounts" => Stage::Amounts,
                "details" => Stage::Details,
                "reason" => Stage::Reason,
                _ => return None,
            };
            Some(Entry::Known(parse_guard(g)?, stage))
        }
    }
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

pub async fn respond(mut request: Request, env: Env, ctx: Context) -> Result<Response> {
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
        || ![app.as_str(), &guild, &actor, &channel]
            .into_iter()
            .all(snowflake)
        || !segment(&token)
        || !snowflake(v["id"].as_str().unwrap_or(""))
    {
        return Response::error("Invalid envelope", 400);
    }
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
        let Some(destination) = history_selection(&v["data"]) else {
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
    // 入口で Discord の ID の形を確かめてあるので、ここでは読めないことはない。
    let (Some(guild_id), Some(actor_id)) = (GuildId::parse(&guild), DiscordUserId::parse(&actor))
    else {
        return Response::error("Invalid envelope", 400);
    };
    let application = D1Accounting::new(env.d1("FAKE_DB")?, guild_id, actor_id);
    if id.starts_with("v1:b:") {
        return crate::billing_http::respond(application, v, env, ctx, is_owned).await;
    }
    if id.starts_with("v1:r:") && !id.ends_with(":cancel") {
        if let Some(channel) = ChannelId::parse(&channel) {
            match crate::billing_http::intercept_draft(&application, &env, channel).await {
                Ok(Some(screen)) => return Response::from_json(&callback(update_kind, screen)),
                Ok(None) => {}
                Err(error) => {
                    return Response::from_json(&callback(update_kind, ui::problem(error.text())))
                }
            }
        }
    }
    if kind == 3 && id.starts_with("v1:s:") {
        return crate::settlement_http::respond(
            application,
            &id[5..],
            env,
            ctx,
            app,
            token,
            is_owned,
        )
        .await;
    }
    let Some(context) = RecordContext::new(application, &env, &guild, &actor, &channel)? else {
        return Response::error("Invalid envelope", 400);
    };
    if kind == 3 && id.starts_with("v1:e:") {
        let route = id[5..].to_string();
        let initial = callback(if is_owned { 6 } else { 5 }, json!({}));
        ctx.wait_until(async move {
            let records = context.records();
            let application = &context.store;
            let work = async {
                if route == "balances" {
                    Ok(ui::balances(
                        &application
                            .balances()
                            .await?
                            .into_iter()
                            .map(|(m, a)| (m, ui::grouped_number(&mixed(a.as_rational(), true))))
                            .collect::<Vec<_>>(),
                    ))
                } else if let Some(page) = route
                    .strip_prefix("history:")
                    .and_then(|p| p.parse::<usize>().ok())
                {
                    ui::accounting_history_with_skips(
                        &application.events().await?,
                        &application.billing_skips().await?,
                        page,
                    )
                } else if let Some((cid, page)) = route
                    .strip_prefix("event:")
                    .and_then(|s| s.rsplit_once(':'))
                    .and_then(|(c, p)| p.parse::<usize>().ok().map(|p| (c, p)))
                {
                    let events = application.events().await?;
                    let e = events
                        .iter()
                        .find(|e| e.confirmation() == cid)
                        .ok_or(Problem::App(AppError::Storage(
                            StorageError::ReceiptReadFailed,
                        )))?;
                    ui::change_event_detail(e.receipt().ok_or(Problem::App(invalid_data()))?, page)
                } else if let Some((cid, page)) = route
                    .strip_prefix("preview:")
                    .and_then(|s| s.split_once(':'))
                    .and_then(|(c, p)| p.parse::<usize>().ok().map(|p| (c, p)))
                {
                    ui::screen(records.preview(cid, page).await?)
                } else if let Some(sid) = route
                    .strip_prefix("cancel_pick:")
                    .and_then(SessionId::parse)
                {
                    ui::screen(records.pick_cancel(&sid).await?)
                } else if let Some(sid) = route.strip_prefix("replace:").and_then(SessionId::parse)
                {
                    ui::screen(records.replace(&sid).await?)
                } else if let Some(record_id) = route
                    .strip_prefix("detail:")
                    .map(|s| s.split(':').next().unwrap_or(""))
                    .filter(|s| segment(s))
                {
                    let page = route
                        .split(":text:")
                        .nth(1)
                        .and_then(|p| p.parse::<usize>().ok())
                        .unwrap_or(0);
                    ui::expense_detail_events_page(&application.events().await?, record_id, page)
                } else {
                    Err(Problem::Ui(ja!("interaction.unsupported")))
                }
            };
            let screen = work.await.unwrap_or_else(|e| ui::problem(e.text()));
            patch(&app, &token, &screen, now() + 10000).await;
        });
        return Response::from_json(&initial);
    }
    if let Some(entry) = id
        .strip_prefix("v1:r:")
        .filter(|_| kind == 3)
        .and_then(parse_entry)
    {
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
    if let Some(session_id) = id
        .strip_prefix("v1:o:")
        .filter(|_| kind == 3)
        .and_then(SessionId::parse)
    {
        let response = {
            let records = context.records();
            let read = async {
                match records.open(&session_id).await? {
                    Opening::Form(s) => Ok::<_, Problem>(OpenPayload::Modal(ui::modal(&s)?)),
                    Opening::Expired(entry) => Ok(OpenPayload::Expired(entry)),
                }
            };
            let timer = Delay::from(Duration::from_millis(
                (started + 2000).saturating_sub(now()),
            ));
            pin_mut!(read, timer);
            match select(timer, read).await {
                Either::Right((result, _)) if now() < started + 2000 => Some(result),
                _ => None,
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
            now() - started,
            response["type"]
        );
        return Response::from_json(&response);
    }
    if let Some(sid) = id
        .strip_prefix("v1:m:")
        .filter(|_| kind == 5)
        .and_then(SessionId::parse)
    {
        if !ui::wire_fields_valid(data) {
            return Response::error("Invalid modal structure", 400);
        }
        // A deferred submit can never later send a Modal callback.
        let initial = callback(if is_owned { 6 } else { 5 }, json!({}));
        let submitted = data.clone();
        ctx.wait_until(async move {
            let screen = match submit(&context.records(), &sid, &submitted).await {
                Ok(s) => s,
                Err(e) => ui::problem(e.text()),
            };
            patch(&app, &token, &screen, now() + 10000).await;
        });
        return Response::from_json(&initial);
    }
    if kind == 3 && (id.starts_with("v1:u:discard:") || id.starts_with("v1:u:replace:")) {
        if !is_owned {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.open_menu"))));
        }
        let replace = id.starts_with("v1:u:replace:");
        let parts: Vec<_> = id[13..].split(':').collect();
        if ![2, 3].contains(&parts.len()) || (parts.len() == 3 && !snowflake(parts[2])) {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.unsupported"))));
        }
        let Some(guard) = parse_guard(&format!("{}:{}", parts[0], parts[1])) else {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.unsupported"))));
        };
        let request_text = if parts.len() == 3 {
            parts[2]
        } else {
            v["id"].as_str().unwrap_or_default()
        };
        let (Ok(request_number), Some(request_key)) =
            (request_text.parse::<u64>(), RequestKey::parse(request_text))
        else {
            return Response::error("Invalid request key", 400);
        };
        let operation = if replace { "replace" } else { "discard" };
        let retry_id = format!("v1:u:{operation}:{}:{request_text}", ui::guard_code(&guard));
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
            let records = context.records();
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
                (started + 8500).saturating_sub(now()),
            ));
            pin_mut!(work, timer);
            let screen = match select(timer, work).await {
                Either::Right((Ok(s), _)) => s,
                Either::Right((Err(e), _)) => ui::message(
                    e.text(),
                    vec![
                        ui::button(ja!("result.recheck"), &retry_id),
                        ui::button(ja!("menu.back_to_home"), "v1:n:home"),
                    ],
                ),
                _ => ui::message(
                    ja!("preparation.timeout"),
                    vec![
                        ui::button(ja!("result.recheck"), &retry_id),
                        ui::button(ja!("menu.back_to_home"), "v1:n:home"),
                    ],
                ),
            };
            patch(&app, &token, &screen, started + 10000).await;
        });
        return Response::from_json(&initial);
    }
    if kind == 3 && id.starts_with("v1:u:confirm:") && id.len() < 100 {
        if !is_owned {
            return Response::from_json(&callback(4, ui::problem(ja!("interaction.open_menu"))));
        }
        let cid = id[13..].to_string();
        let initial = callback(6, json!({}));
        ctx.wait_until(async move {
            let screen = match context.records().confirm(&cid).await.map(ui::screen) {
                Ok(Ok(s)) => s,
                Ok(Err(e)) | Err(e) => ui::message(
                    e.text(),
                    vec![
                        ui::button(ja!("result.recheck"), &format!("v1:u:confirm:{cid}")),
                        ui::button(ja!("menu.back_to_home"), "v1:n:home"),
                    ],
                ),
            };
            patch(&app, &token, &screen, now() + 10000).await;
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

struct RecordFrontend {
    store: D1Accounting,
    env: Env,
}

impl Frontend for RecordFrontend {
    type Error = Problem;

    fn check_form(&self, s: &FormSession) -> UiResult<()> {
        ui::modal(s).map(|_| ())
    }
    async fn check_publishing(&self) -> UiResult<()> {
        Ok(discord::check_posting(&self.env).await?)
    }
    async fn publish(&self, record: &RecordKey) -> UiResult<()> {
        deliver_record(&self.store, record.as_str(), &self.env).await
    }
    fn preset_reason(&self, preset: ReasonPreset) -> String {
        ui::preset_reason(preset)
    }
    async fn before_prepare(&self) {
        Delay::from(Duration::from_millis(
            millis(&self.env, "FAKE_PREPARE_DELAY_MS", 0).min(10000),
        ))
        .await;
    }
}

/// 1 回の依頼で使う、立替・残高調整の手順の部品。
struct RecordContext {
    store: D1Accounting,
    runtime: RecordRuntime,
    frontend: RecordFrontend,
    scope: Scope,
}

impl RecordContext {
    /// 依頼の場所と人。形が誤っていれば `None`（封筒の検査で、すでに確かめてある）。
    fn new(
        store: D1Accounting,
        env: &Env,
        guild: &str,
        actor: &str,
        channel: &str,
    ) -> Result<Option<Self>> {
        let (Some(guild_id), Some(actor_id), Some(channel_id)) = (
            GuildId::parse(guild),
            DiscordUserId::parse(actor),
            ChannelId::parse(channel),
        ) else {
            return Ok(None);
        };
        Ok(Some(Self {
            frontend: RecordFrontend {
                store: D1Accounting::new(env.d1("FAKE_DB")?, guild_id, actor_id),
                env: env.clone(),
            },
            store,
            runtime: RecordRuntime { env: env.clone() },
            scope: Scope {
                guild: guild_id,
                actor: actor_id,
                channel: channel_id,
            },
        }))
    }

    fn records(&self) -> Records<'_, D1Accounting, RecordRuntime, RecordFrontend> {
        Records::new(&self.store, &self.runtime, &self.frontend, self.scope)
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
        let records = context.records();
        let work = async { ui::screen(records.prepare(&entry).await?) };
        let timer = Delay::from(Duration::from_millis(
            (started + 8500).saturating_sub(now()),
        ));
        pin_mut!(work, timer);
        let screen = match select(timer, work).await {
            Either::Right((Ok(s), _)) => s,
            Either::Right((Err(e), _)) => ui::progress(&code, e.text()),
            _ => ui::progress(&code, ja!("preparation.timeout")),
        };
        patch(&app, &token, &screen, started + 10000).await;
    });
}

/// フォームの送信。準備を確かめてから値を読み、手順に渡す。
async fn submit(
    records: &Records<'_, D1Accounting, RecordRuntime, RecordFrontend>,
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
    let frontend = RecordFrontend {
        store: D1Accounting::new(
            env.d1("FAKE_DB")
                .map_err(|_| Problem::App(invalid_data()))?,
            store.guild(),
            store.actor(),
        ),
        env: env.clone(),
    };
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
