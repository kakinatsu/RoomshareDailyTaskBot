use crate::error_text::{Problem, UiResult};
use crate::{
    application::{instant, now},
    discord, http, presentation as ui,
};
use roomshare_application::billing::*;
use roomshare_application::draft::{CONFIRMATION_LIFETIME, DRAFT_LIFETIME};
use roomshare_application::ids::{ChannelId, MessageId, SessionId};
use roomshare_application::record::flow::RecordStore;
use roomshare_application::record::{Definition, FormSession, RecordForm, Stage};
use roomshare_domain::billing::*;
use roomshare_domain::time::Timestamp;
use roomshare_persistence::record::d1::D1Accounting;
use roomshare_presentation::billing as view;
use roomshare_presentation::discord::{
    danger_button, embed_message, message_rows, primary_button, COLOR_CONFIRM, COLOR_DANGER,
};
use serde_json::{json, Value};
use worker::*;

fn unavailable() -> Problem {
    Problem::Ui(ja!("draft.unavailable"))
}
fn rule_no(text: &str) -> UiResult<BillingRuleNo> {
    text.parse()
        .ok()
        .and_then(BillingRuleNo::new)
        .ok_or_else(unavailable)
}
fn session_id(text: &str) -> UiResult<SessionId> {
    SessionId::parse(text).ok_or_else(unavailable)
}

async fn session(
    store: &D1Accounting,
    sid: &str,
    channel: ChannelId,
    now: Timestamp,
) -> UiResult<BillingSession> {
    let s = store.billing_session(&session_id(sid)?).await?;
    if s.channel != channel || s.expires <= now {
        return Err(unavailable());
    }
    Ok(s)
}
async fn prepare(
    store: &D1Accounting,
    channel: ChannelId,
    guard: Option<roomshare_application::draft::DraftGuard>,
    input: BillingInput,
    stage: BillingStage,
    now: Timestamp,
) -> UiResult<BillingSession> {
    let (version, members) = store.billing_roster().await?;
    let s = BillingSession {
        id: crate::random::session("billing_session").map_err(|_| unavailable())?,
        guild: store.guild(),
        actor: store.actor(),
        channel,
        expires: now
            .checked_add(CONFIRMATION_LIFETIME)
            .ok_or_else(unavailable)?,
        guard,
        input,
        members,
        stage,
        roster_version: version,
    };
    match s.stage {
        BillingStage::Confirm => {
            view::confirmation(&s, now)?;
        }
        BillingStage::Schedule
        | BillingStage::People
        | BillingStage::Ratio
        | BillingStage::Amounts
        | BillingStage::End(_) => {
            view::modal(&s)?;
        }
        BillingStage::EndConfirm(..) => {}
    }
    store.put_billing_session(&s).await?;
    Ok(s)
}
async fn draft_choice(
    store: &D1Accounting,
    channel: ChannelId,
    now: Timestamp,
) -> UiResult<Option<Value>> {
    if let Some(d) = store.billing_draft().await?.filter(|d| d.usable(now)) {
        let s = prepare(
            store,
            channel,
            Some(d.guard),
            d.input,
            BillingStage::People,
            now,
        )
        .await?;
        return Ok(Some(embed_message(
            ja!("billing.draft_choice"),
            "",
            COLOR_CONFIRM,
            vec![
                vec![primary_button(
                    ja!("billing.resume"),
                    &format!("v1:b:resume:{}", s.id),
                )],
                vec![danger_button(
                    ja!("draft.discard"),
                    &format!("v1:b:discard:{}", s.id),
                )],
            ],
        )));
    }
    if store.stored_draft().await?.is_some_and(|d| {
        d.edited_at()
            .checked_add(DRAFT_LIFETIME)
            .is_some_and(|t| now < t)
    }) {
        return Ok(Some(embed_message(
            ja!("billing.draft_choice"),
            ja!("draft.already_exists"),
            COLOR_CONFIRM,
            vec![vec![primary_button(ja!("billing.resume"), "v1:r:resume")]],
        )));
    }
    Ok(None)
}
pub async fn intercept_draft(store: &D1Accounting, channel: ChannelId) -> UiResult<Option<Value>> {
    if store
        .billing_draft()
        .await?
        .is_some_and(|d| d.usable(instant(now()).unwrap_or(Timestamp::from_signed_unix_millis(0))))
    {
        return draft_choice(store, channel, instant(now())?).await;
    }
    Ok(None)
}
pub async fn respond(
    store: D1Accounting,
    v: Value,
    env: Env,
    ctx: Context,
    owned: bool,
) -> Result<Response> {
    let route = v["data"]["custom_id"]
        .as_str()
        .unwrap_or("")
        .strip_prefix("v1:b:")
        .unwrap_or("")
        .to_string();
    let Some(channel) = v["channel_id"].as_str().and_then(ChannelId::parse) else {
        return Response::error("Invalid channel", 400);
    };
    let data = v["data"].clone();
    let kind = v["type"].as_u64().unwrap_or(0);
    if kind == 3 && route.starts_with("amountopen:") {
        let result = async {
            let form = store.session(&session_id(&route[11..])?).await?;
            if form.channel != channel || form.expires <= instant(now())? {
                return Err(unavailable());
            }
            let o = form.input.recurring().ok_or_else(unavailable)?;
            if let Some(screen) = registration_blocked(&store, o).await? {
                return Ok(http::callback(4, screen));
            }
            Ok(json!({"type":9,"data":view::amount_modal(&form)?}))
        }
        .await;
        return Response::from_json(
            &result.unwrap_or_else(|e: Problem| http::callback(4, ui::problem(e.text()))),
        );
    }
    if kind == 3 && route.starts_with("o:") {
        let result = async {
            let s = session(&store, &route[2..], channel, instant(now())?).await?;
            view::modal(&s)
        }
        .await;
        return Response::from_json(&match result {
            Ok(modal) => json!({"type":9,"data":modal}),
            Err(e) => http::callback(4, ui::problem(e.text())),
        });
    }
    if kind == 3
        && !owned
        && (route.starts_with("create:")
            || route.starts_with("end_confirm:")
            || route.starts_with("discard:")
            || route.starts_with("skipconfirm:"))
    {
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
            .unwrap_or_else(|e| {
                let retry = route
                    .strip_prefix("amountsubmit:")
                    .map(|sid| format!("amountopen:{sid}"))
                    .or_else(|| route.strip_prefix("m:").map(|sid| format!("o:{sid}")))
                    .unwrap_or_else(|| route.clone());
                embed_message(
                    ja!("message.error_title"),
                    e.text(),
                    COLOR_DANGER,
                    vec![vec![
                        ui::button(ja!("result.recheck"), &format!("v1:b:{retry}")),
                        ui::button(ja!("billing.back"), "v1:b:list:0"),
                    ]],
                )
            });
        http::patch(&app, &token, &screen, now() + 10000).await;
    });
    Response::from_json(&http::callback(
        if owned && kind == 3 { 6 } else { 5 },
        json!({}),
    ))
}

async fn detail(store: &D1Accounting, no: BillingRuleNo, page: usize) -> UiResult<Value> {
    let rule = store
        .rules()
        .await?
        .into_iter()
        .find(|r| r.no == no)
        .ok_or_else(unavailable)?;
    let occurrences = store.occurrences(no).await?;
    let events = store.events().await?;
    let skips = store.billing_skips().await?;
    let mut recent = vec![];
    for (month, key) in &occurrences {
        let r = events
            .iter()
            .rev()
            .filter_map(|e| e.receipt())
            .find(|r| r.record() == key)
            .ok_or_else(unavailable)?;
        recent.push((
            *month,
            r.clone(),
            occurrence_state(
                &events,
                key,
                skips
                    .iter()
                    .any(|s| s.occurrence.rule == no && s.occurrence.month == *month),
            )
            .ok_or_else(unavailable)?,
        ));
    }
    let months = store.billing_months(no).await?;
    let mut waiting = vec![];
    for month in &months {
        if !occurrences.iter().any(|(m, _)| m == month) {
            waiting.push((*month, store.billing_state(no, *month).await?.0));
        }
    }
    let next = rule.next(&months).map_err(|_| unavailable())?;
    view::detail(
        &rule,
        next,
        &recent,
        &waiting,
        store.billing_post_status(no).await?,
        page,
    )
}
async fn ending(store: &D1Accounting, s: &BillingSession, page: usize) -> UiResult<Value> {
    let BillingStage::EndConfirm(no, last) = s.stage else {
        return Err(unavailable());
    };
    let after = store
        .occurrences(no)
        .await?
        .into_iter()
        .filter(|(m, _)| *m > last)
        .map(|(m, _)| m)
        .collect::<Vec<_>>();
    view::end_confirmation(s, &after, page)
}
async fn work(
    store: &D1Accounting,
    route: &str,
    kind: u64,
    data: &Value,
    channel: ChannelId,
    env: &Env,
) -> UiResult<Value> {
    let now = instant(now())?;
    if route == "quit" {
        return Ok(ui::message(
            ja!("billing.quit_result"),
            vec![ui::button(ja!("billing.back"), "v1:b:list:0")],
        ));
    }
    if let Some(page) = route.strip_prefix("list:") {
        let mut rows = vec![];
        for r in store.rules().await? {
            let months = store.billing_months(r.no).await?;
            let next = r.next(&months).map_err(|_| unavailable())?;
            rows.push((r, next));
        }
        return view::list(&rows, page.parse().map_err(|_| unavailable())?);
    }
    if route == "new" {
        return Ok(draft_choice(store, channel, now)
            .await?
            .unwrap_or_else(view::choose_kind));
    }
    if route == "fixed" || route == "variable" {
        if let Some(choice) = draft_choice(store, channel, now).await? {
            return Ok(choice);
        }
        let RecordForm::Expense(expense) =
            RecordForm::new_expense(&store.billing_roster().await?.1, store.actor())
        else {
            return Err(unavailable());
        };
        let s = prepare(
            store,
            channel,
            None,
            BillingInput {
                kind: if route == "variable" {
                    BillingKind::Variable
                } else {
                    BillingKind::Fixed
                },
                expense,
                interval: "1".into(),
                ..BillingInput::default()
            },
            BillingStage::Schedule,
            now,
        )
        .await?;
        return Ok(view::ready(&s));
    }
    if let Some(code) = route.strip_prefix("occurrences:") {
        let (no, page) = code.split_once(':').ok_or_else(unavailable)?;
        let no = rule_no(no)?;
        let months = store.billing_months(no).await?;
        let page = page
            .parse::<usize>()
            .map_err(|_| unavailable())?
            .min(months.len().saturating_sub(1) / 5);
        let rule = store
            .rules()
            .await?
            .into_iter()
            .find(|r| r.no == no)
            .ok_or_else(unavailable)?;
        let mut rows = vec![];
        for month in months.iter().rev().skip(page * 5).take(5) {
            rows.push((
                rule.occurrence(*month).map_err(|_| unavailable())?,
                store.billing_state(no, *month).await?.0,
            ));
        }
        return view::occurrences(no, &rule.terms.form().title, &rows, months.len(), page);
    }
    if let Some(code) = route
        .strip_prefix("occurrence:")
        .or_else(|| route.strip_prefix("occurrencetext:"))
    {
        let (code, page) = if route.starts_with("occurrencetext:") {
            let (code, page) = code.rsplit_once(':').ok_or_else(unavailable)?;
            (code, page.parse().map_err(|_| unavailable())?)
        } else {
            (code, 0)
        };
        let o = parse_occurrence(store, code).await?;
        let rule = store
            .rules()
            .await?
            .into_iter()
            .find(|r| r.no == o.rule)
            .ok_or_else(unavailable)?;
        let (state, key) = store.billing_state(o.rule, o.month).await?;
        return view::occurrence_detail(&rule, o, state, key.as_ref().map(|k| k.as_str()), page);
    }
    if let Some(sid) = route.strip_prefix("amountsubmit:") {
        if kind != 5 {
            return Err(unavailable());
        }
        let sid = session_id(sid)?;
        let form = store.session(&sid).await?;
        let o = form.input.recurring().ok_or_else(unavailable)?;
        if let Some(screen) = registration_blocked(store, o).await? {
            return Ok(screen);
        }
        let amount = view::texts(data, &["amount"])?;
        let mut input = match &form.input {
            RecordForm::Recurring(_, f) => f.clone(),
            RecordForm::Expense(_) | RecordForm::Adjustment(_) => return Err(unavailable()),
        };
        input.amount = amount.first().ok_or_else(unavailable)?.clone();
        return http::submit_billing(store, env, channel, &sid, form.input.with_expense(input))
            .await;
    }
    if let Some(code) = route.strip_prefix("register:") {
        let o = parse_occurrence(store, code).await?;
        if let Some(screen) = registration_blocked(store, o).await? {
            return Ok(screen);
        }
        if let Some(choice) = draft_choice(store, channel, now).await? {
            return Ok(choice);
        }
        let rule = store
            .rules()
            .await?
            .into_iter()
            .find(|r| r.no == o.rule)
            .ok_or_else(unavailable)?;
        let form = rule
            .registration(o.month, store.billing_state(o.rule, o.month).await?.0)
            .map_err(|_| unavailable())?;
        let form = FormSession {
            id: crate::random::session("billing_amount").map_err(|_| unavailable())?,
            guild: store.guild(),
            actor: store.actor(),
            channel,
            expires: now
                .checked_add(CONFIRMATION_LIFETIME)
                .ok_or_else(unavailable)?,
            guard: None,
            members: store.billing_roster().await?.1,
            input: form,
            definition: Definition::V2,
            stage: Stage::Basic,
            allowed_splits: vec![
                roomshare_domain::expense::SplitMethod::Equal,
                roomshare_domain::expense::SplitMethod::Ratio,
                roomshare_domain::expense::SplitMethod::Amounts,
            ],
            change: None,
        };
        view::amount_modal(&form)?;
        store.put_session(&form).await?;
        return Ok(message_rows(
            &ja!(
                "billing.amount_ready",
                period = view::occurrence_period(o)?,
                title = rule.terms.form().title
            ),
            vec![
                vec![primary_button(
                    ja!("form.open"),
                    &format!("v1:b:amountopen:{}", form.id),
                )],
                vec![ui::button(ja!("preparation.leave"), "v1:n:account")],
            ],
        ));
    }
    if let Some(code) = route
        .strip_prefix("skip:")
        .or_else(|| route.strip_prefix("skipdetail:"))
    {
        let o = parse_occurrence(store, code).await?;
        if !store.billing_state(o.rule, o.month).await?.0.allows_skip() {
            if let Some(screen) = resolved_occurrence(store, o).await? {
                return Ok(screen);
            }
        }
        let id = crate::random::session("billing_skip").map_err(|_| unavailable())?;
        let detail = route.starts_with("skipdetail:");
        store
            .prepare_billing_skip(&id, channel, o, detail, now)
            .await?;
        let rule = store
            .rules()
            .await?
            .into_iter()
            .find(|r| r.no == o.rule)
            .ok_or_else(unavailable)?;
        return view::skip_confirmation(&rule, o, id.as_str(), detail);
    }
    if let Some(code) = route.strip_prefix("skipconfirm:") {
        let id = session_id(code)?;
        let c = store.billing_skip_confirmation(&id, channel).await?;
        let o = parse_occurrence(store, &format!("{}:{}", c.rule, c.month)).await?;
        match store.confirm_billing_skip(&id, channel, now).await {
            Ok(_) => {}
            Err(e) => {
                if let Some(screen) = resolved_occurrence(store, o).await? {
                    return Ok(screen);
                }
                return Err(e.into());
            }
        }
        deliver_requests(store, env).await?;
        return Ok(ui::message(
            ja!("billing.skip_result"),
            vec![ui::button(
                ja!("expense.detail"),
                &format!("v1:b:detail:{}", o.rule.get()),
            )],
        ));
    }
    if let Some(no) = route.strip_prefix("detail:") {
        return detail(store, rule_no(no)?, 0).await;
    }
    if let Some(code) = route.strip_prefix("detailtext:") {
        let (no, page) = code.split_once(':').ok_or_else(unavailable)?;
        return detail(
            store,
            rule_no(no)?,
            page.parse().map_err(|_| unavailable())?,
        )
        .await;
    }
    if let Some(no) = route.strip_prefix("end:") {
        let no = rule_no(no)?;
        let rule = store
            .rules()
            .await?
            .into_iter()
            .find(|r| r.no == no)
            .ok_or_else(unavailable)?;
        if rule.ending.is_some() {
            return Err(unavailable());
        }
        let s = prepare(
            store,
            channel,
            None,
            BillingInput {
                first_month: rule.terms.schedule().first_month.to_string(),
                ..BillingInput::default()
            },
            BillingStage::End(no),
            now,
        )
        .await?;
        return Ok(view::ready(&s));
    }
    let (action, code) = route.split_once(':').ok_or_else(unavailable)?;
    let (sid, page) = if action == "endtext" || action == "previewtext" {
        let (sid, page) = code.split_once(':').ok_or_else(unavailable)?;
        (sid, page.parse().map_err(|_| unavailable())?)
    } else {
        (code, 0)
    };
    // 確定済みの再送は、確認の期限を再検査する前に保存済みの結果へ戻す。
    let s = store.billing_session(&session_id(sid)?).await?;
    if s.channel != channel {
        return Err(unavailable());
    }
    match action {
        "create" => {
            if store.created_billing(&s.id).await?.is_none() {
                discord::check_posting(env).await?;
                let schedule = s.input.schedule().map_err(|_| unavailable())?;
                let prepared = s
                    .expires
                    .checked_sub(CONFIRMATION_LIFETIME)
                    .ok_or_else(unavailable)?;
                if !schedule
                    .first_run
                    .is_previous_month(prepared)
                    .map_err(|_| unavailable())?
                    && schedule
                        .first_run
                        .is_previous_month(now)
                        .map_err(|_| unavailable())?
                {
                    let next = prepare(
                        store,
                        channel,
                        s.guard.clone(),
                        s.input.clone(),
                        BillingStage::Confirm,
                        now,
                    )
                    .await?;
                    return view::confirmation(&next, now);
                }
            }
            let no = store.create_billing(&s, now).await?;
            deliver_rules(store, env).await?;
            Ok(ui::message(
                ja!("billing.create_result"),
                vec![ui::button(
                    ja!("expense.detail"),
                    &format!("v1:b:detail:{}", no.get()),
                )],
            ))
        }
        "end_confirm" => {
            store.end_billing(&s, now).await?;
            Ok(ui::message(
                ja!("billing.ended_result"),
                vec![ui::button(ja!("billing.back"), "v1:b:list:0")],
            ))
        }
        "discard" => {
            if s.expires <= now {
                return Err(unavailable());
            }
            store
                .discard_billing(s.guard.as_ref().ok_or_else(unavailable)?, &s.id, now)
                .await?;
            Ok(ui::message(
                ja!("draft.discarded"),
                vec![primary_button(ja!("billing.new"), "v1:b:new")],
            ))
        }
        "endtext" => ending(store, &s, page).await,
        "previewtext" => view::confirmation_page(&s, now, page),
        "resume" | "schedule" | "people" => {
            let d = store
                .billing_draft()
                .await?
                .filter(|d| d.usable(now) && Some(&d.guard) == s.guard.as_ref())
                .ok_or_else(unavailable)?;
            let next = prepare(
                store,
                channel,
                Some(d.guard),
                d.input,
                if action == "schedule" {
                    BillingStage::Schedule
                } else {
                    BillingStage::People
                },
                now,
            )
            .await?;
            Ok(view::ready(&next))
        }
        "m" => {
            if kind != 5 || s.expires <= now {
                return Err(unavailable());
            }
            if let BillingStage::End(no) = s.stage {
                let texts = view::texts(data, &["last_month"])?;
                let last = BillingMonth::parse(texts.first().ok_or_else(unavailable)?)
                    .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
                store
                    .rules()
                    .await?
                    .into_iter()
                    .find(|r| r.no == no)
                    .ok_or_else(unavailable)?
                    .end(last)
                    .map_err(|e| {
                        Problem::Ui(match e {
                            BillingError::Ended => ja!("billing.already_ended"),
                            BillingError::Unavailable
                            | BillingError::Month
                            | BillingError::Interval
                            | BillingError::Date
                            | BillingError::Range => ja!("billing.invalid_ending"),
                        })
                    })?;
                let next = prepare(
                    store,
                    channel,
                    None,
                    s.input.clone(),
                    BillingStage::EndConfirm(no, last),
                    now,
                )
                .await?;
                return ending(store, &next, 0).await;
            }
            let mut input = s.input.clone();
            match s.stage {
                BillingStage::Schedule => {
                    let values = if input.kind == BillingKind::Variable {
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
                    let [title, amount, interval, month, date] = values.as_slice() else {
                        return Err(unavailable());
                    };
                    input.expense.title = title.clone();
                    input.expense.amount = amount.clone();
                    input.interval = interval.clone();
                    input.first_month = month.clone();
                    input.first_run = date.clone();
                    input
                        .schedule()
                        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
                }
                BillingStage::People | BillingStage::Ratio | BillingStage::Amounts => {
                    let RecordForm::Expense(form) = view::parse_people(&s, data)? else {
                        return Err(unavailable());
                    };
                    input.expense = form;
                }
                BillingStage::Confirm | BillingStage::End(_) | BillingStage::EndConfirm(..) => {
                    return Err(unavailable())
                }
            }
            let stage = if s.stage == BillingStage::Schedule {
                BillingStage::People
            } else {
                match RecordForm::Expense(input.expense.clone()).numbers_stage() {
                    Stage::Ratio if s.stage == BillingStage::People => BillingStage::Ratio,
                    Stage::Amounts if s.stage == BillingStage::People => BillingStage::Amounts,
                    Stage::Basic
                    | Stage::Details
                    | Stage::Reason
                    | Stage::CancelOther
                    | Stage::Replace
                    | Stage::Ratio
                    | Stage::Amounts => {
                        input.validate(&s.members)?;
                        BillingStage::Confirm
                    }
                }
            };
            let draft = store.save_billing_draft(&s, &input, now).await?;
            let next = prepare(store, channel, Some(draft.guard), input, stage, now).await?;
            if stage == BillingStage::Confirm {
                view::confirmation(&next, now)
            } else {
                Ok(view::ready(&next))
            }
        }
        _ => Err(unavailable()),
    }
}

pub(crate) async fn deliver_rules(store: &D1Accounting, env: &Env) -> UiResult<()> {
    let channel = http::var(env, "ACCOUNTING_CHANNEL_ID");
    if ChannelId::parse(&channel).is_none() {
        return Err(Problem::Ui(ja!("delivery.invalid_channel")));
    }
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
        .to_string();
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

async fn parse_occurrence(store: &D1Accounting, text: &str) -> UiResult<BillingOccurrence> {
    let (no, month) = text.split_once(':').ok_or_else(unavailable)?;
    let no = rule_no(no)?;
    let rule = store
        .rules()
        .await?
        .into_iter()
        .find(|r| r.no == no)
        .ok_or_else(unavailable)?;
    let month = BillingMonth::parse(month).map_err(|_| unavailable())?;
    if rule.terms.kind() != BillingKind::Variable
        || !store.billing_months(no).await?.contains(&month)
    {
        return Err(unavailable());
    }
    rule.occurrence(month).map_err(|_| unavailable())
}
async fn resolved_occurrence(
    store: &D1Accounting,
    o: BillingOccurrence,
) -> UiResult<Option<Value>> {
    let (state, key) = store.billing_state(o.rule, o.month).await?;
    match (state, key) {
        (OccurrenceState::Pending, _) => Ok(None),
        (OccurrenceState::Registered, Some(key)) => Ok(Some(embed_message(
            ja!("message.error_title"),
            ja!("billing.already_registered"),
            COLOR_CONFIRM,
            vec![
                vec![ui::button(
                    ja!("expense.detail"),
                    &format!("v1:e:detail:{}", key.as_str()),
                )],
                vec![danger_button(
                    ja!("change.cancel"),
                    &format!("v1:r:change:{}:cancel", key.as_str()),
                )],
            ],
        ))),
        (OccurrenceState::Registered, None) => Err(unavailable()),
        (OccurrenceState::Cancelled, _) => Ok(Some(embed_message(
            ja!("message.error_title"),
            ja!("billing.cancelled"),
            COLOR_DANGER,
            vec![view::occurrence_buttons(o, false, false)],
        ))),
        (OccurrenceState::NoCharge, _) => Ok(Some(embed_message(
            ja!("message.error_title"),
            ja!("billing.no_charge"),
            COLOR_CONFIRM,
            vec![vec![ui::button(
                ja!("expense.detail"),
                &format!("v1:b:detail:{}", o.rule.get()),
            )]],
        ))),
    }
}
async fn registration_blocked(
    store: &D1Accounting,
    o: BillingOccurrence,
) -> UiResult<Option<Value>> {
    if let Some(screen) = resolved_occurrence(store, o).await? {
        return Ok(Some(screen));
    }
    let rule = store
        .rules()
        .await?
        .into_iter()
        .find(|r| r.no == o.rule)
        .ok_or_else(unavailable)?;
    match rule.registration(o.month, store.billing_state(o.rule, o.month).await?.0) {
        Ok(_) => Ok(None),
        Err(BillingError::Ended) => {
            let month = rule.ending.ok_or_else(unavailable)?;
            let month = ja!("billing.month", month = month.month(), year = month.year());
            Ok(Some(embed_message(
                ja!("message.error_title"),
                &ja!("billing.ended_request", month = month),
                COLOR_CONFIRM,
                vec![view::occurrence_buttons(o, false, false)],
            )))
        }
        Err(
            BillingError::Month
            | BillingError::Interval
            | BillingError::Date
            | BillingError::Range
            | BillingError::Unavailable,
        ) => Err(unavailable()),
    }
}
pub(crate) async fn deliver_requests(store: &D1Accounting, env: &Env) -> UiResult<()> {
    let pending = store.billing_requests().await?;
    if pending.is_empty() {
        return Ok(());
    }
    let channel = http::var(env, "ACCOUNTING_CHANNEL_ID");
    if ChannelId::parse(&channel).is_none() {
        return Err(Problem::Ui(ja!("delivery.invalid_channel")));
    }
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
        .to_string();
    let rules = store.rules().await?;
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
            view::request(rule, o, &store.billing_roster().await?.1)?
        } else {
            let skip = if state == OccurrenceState::NoCharge {
                store
                    .billing_skips()
                    .await?
                    .into_iter()
                    .find(|s| s.occurrence == o)
            } else {
                None
            };
            let line = match (skip, key) {
                (Some(skip), _) => {
                    skipped = true;
                    ja!(
                        "billing.request_skipped",
                        actor = format!("<@{}>", skip.actor),
                        at = ui::seconds(skip.at)
                    )
                }
                (None, Some(key)) => {
                    let events = store.events().await?;
                    let event = events
                        .iter()
                        .find(|e| {
                            e.receipt()
                                .is_some_and(|r| r.record() == &key && r.change().is_none())
                        })
                        .ok_or_else(unavailable)?;
                    let r = event.receipt().ok_or_else(unavailable)?;
                    let amount = match &r.preview {
                        roomshare_application::record::Preview::Expense { expense, .. } => {
                            ui::grouped_number(&expense.terms().amount().as_integer().to_string())
                        }
                        roomshare_application::record::Preview::Adjustment { .. } => {
                            return Err(unavailable())
                        }
                    };
                    ja!(
                        "billing.request_registered",
                        actor = ui::actor(event.actor()),
                        amount = amount,
                        at = ui::seconds(r.at)
                    )
                }
                (None, None) => return Err(unavailable()),
            };
            view::resolved_request(rule, o, skipped, &line)?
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
