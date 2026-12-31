//! 定期支払いのボタン・モーダル（`v1:b:`）の入口。
use crate::{
    clock::{instant, now},
    configuration::var,
    discord::{billing_delivery::Delivery, interaction, record_http},
    wiring::AccountingStore,
};
use roomshare_application::billing::flow::{
    AmountOpening, AmountSubmission, BillingFrontend, BillingRuntime, BillingScope,
    BillingSessionKind, Billings, DraftEditTarget, ScheduleInput,
};
use roomshare_application::billing::*;
use roomshare_application::ids::{IdUnavailable, SessionId};
use roomshare_application::record::flow::Scope;
use roomshare_application::record::{AppResult, FormSession, RecordForm};
use roomshare_domain::time::Timestamp;
use roomshare_presentation::billing as view;
use roomshare_presentation::billing::route::BillingRoute;
use roomshare_presentation::discord::route::{RouteInput, RouteInteractionKind};
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record as ui;
use serde_json::{json, Value};
use worker::*;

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

struct Frontend;

impl BillingFrontend for Frontend {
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
    fn catch_up_postponed(&self, error: Problem) {
        console_log!("billing catch-up postponed: {}", error.text());
    }
}

fn billings<'a, S>(
    store: &'a S,
    delivery: &'a Delivery<'a, S>,
    scope: BillingScope,
) -> Billings<'a, S, Runtime, Frontend, Delivery<'a, S>> {
    Billings {
        store,
        runtime: &Runtime,
        frontend: &Frontend,
        delivery,
        scope,
    }
}

pub(crate) async fn intercept_draft(
    store: &impl AccountingStore,
    env: &Env,
    scope: Scope,
) -> UiResult<Option<Value>> {
    let delivery = Delivery {
        store,
        env,
        guild: scope.guild,
    };
    billings(
        store,
        &delivery,
        BillingScope {
            guild: scope.guild,
            actor: scope.actor,
            channel: scope.channel,
        },
    )
    .intercept_draft()
    .await?
    .as_ref()
    .map(view::screen)
    .transpose()
}

pub(crate) async fn respond(
    store: impl AccountingStore + 'static,
    v: Value,
    kind: RouteInteractionKind,
    env: Env,
    ctx: Context,
    owned: bool,
    scope: BillingScope,
) -> Result<Response> {
    let route = v["data"]["custom_id"].as_str().unwrap_or("").to_string();
    let data = v["data"].clone();
    if let Ok(BillingRoute::AmountOpen(sid)) = BillingRoute::parse(&route, kind) {
        let delivery = Delivery {
            store: &store,
            guild: scope.guild,
            env: &env,
        };
        let result = async {
            match billings(&store, &delivery, scope)
                .open_amount(&readable(sid)?)
                .await?
            {
                AmountOpening::Modal(form) => {
                    Ok(json!({"type":9,"data":view::amount_modal(&form)?}))
                }
                AmountOpening::Blocked(block) => {
                    Ok(interaction::callback(4, view::blocked(&block)?))
                }
            }
        }
        .await;
        return Response::from_json(
            &result.unwrap_or_else(|e: Problem| interaction::callback(4, ui::problem(e.text()))),
        );
    }
    if let Ok(BillingRoute::Open(sid)) = BillingRoute::parse(&route, kind) {
        let delivery = Delivery {
            store: &store,
            guild: scope.guild,
            env: &env,
        };
        let result = async {
            let s = billings(&store, &delivery, scope)
                .open_session(&readable(sid)?)
                .await?;
            view::modal(&s)
        }
        .await;
        return Response::from_json(&match result {
            Ok(modal) => json!({"type":9,"data":modal}),
            Err(e) => interaction::callback(4, ui::problem(e.text())),
        });
    }
    if !owned && view::route::requires_owned(&route, kind) {
        return Response::from_json(&interaction::callback(
            4,
            ui::problem(ja!("interaction.open_menu")),
        ));
    }
    let app = var(&env, "DISCORD_APPLICATION_ID");
    let token = v["token"].as_str().unwrap_or("").to_string();
    ctx.wait_until(async move {
        let screen = work(&store, &route, kind, &data, scope, &env)
            .await
            .unwrap_or_else(|e| view::problem_screen(&route, e.text()));
        interaction::patch(&app, &token, &screen, now().saturating_add(10000)).await;
    });
    Response::from_json(&interaction::callback(if owned { 6 } else { 5 }, json!({})))
}

fn readable(input: RouteInput<SessionId>) -> UiResult<SessionId> {
    input.into_result().map_err(|_| view::unavailable())
}

async fn work(
    store: &impl AccountingStore,
    route: &str,
    kind: RouteInteractionKind,
    data: &Value,
    scope: BillingScope,
    env: &Env,
) -> UiResult<Value> {
    let delivery = Delivery {
        store,
        env,
        guild: scope.guild,
    };
    let flow = billings(store, &delivery, scope);
    let screen = match BillingRoute::parse(route, kind).map_err(|_| view::unavailable())? {
        BillingRoute::Quit => roomshare_application::billing::flow::BillingScreen::QuitSkip,
        BillingRoute::List(page) => flow.list(page).await?,
        BillingRoute::New => flow.new_rule().await?,
        BillingRoute::Kind(kind) => flow.start_kind(kind).await?,
        BillingRoute::Occurrences(no, page) => flow.occurrences(no, page).await?,
        BillingRoute::Occurrence(no, month, page) => {
            flow.occurrence_detail(no, month, page.unwrap_or(0)).await?
        }
        BillingRoute::AmountSubmit(sid) => {
            let sid = readable(sid)?;
            let amount = view::texts(data, &["amount"])?
                .into_iter()
                .next()
                .ok_or_else(view::unavailable)?;
            return match flow.prepare_amount_submit(&sid, amount).await? {
                AmountSubmission::Blocked(block) => view::blocked(&block),
                AmountSubmission::Ready(form) => {
                    record_http::submit_billing(
                        store,
                        env,
                        Scope {
                            guild: scope.guild,
                            actor: scope.actor,
                            channel: scope.channel,
                        },
                        &sid,
                        form,
                    )
                    .await
                }
            };
        }
        BillingRoute::Register(no, month) => flow.start_registration(no, month).await?,
        BillingRoute::Skip(no, month, source) => flow.start_skip(no, month, source).await?,
        BillingRoute::SkipConfirm(sid) => flow.confirm_skip(&readable(sid)?).await?,
        BillingRoute::Detail(no, page) => flow.detail(no, page.unwrap_or(0)).await?,
        BillingRoute::End(no) => flow.start_end(no).await?,
        BillingRoute::Create(sid) => flow.create(&readable(sid)?).await?,
        BillingRoute::EndConfirm(sid) => flow.confirm_end(&readable(sid)?).await?,
        BillingRoute::Discard(sid) => flow.discard(&readable(sid)?).await?,
        BillingRoute::EndPage(sid, page) => flow.end_page(&sid, page).await?,
        BillingRoute::PreviewPage(sid, page) => flow.preview_page(&sid, page).await?,
        BillingRoute::Resume(sid) => flow.resume_draft(&sid, DraftEditTarget::People).await?,
        BillingRoute::Edit(sid, target) => flow.resume_draft(&sid, target).await?,
        BillingRoute::Open(..) | BillingRoute::AmountOpen(..) => return Err(view::unavailable()),
        BillingRoute::Submit(sid) => {
            let sid = readable(sid)?;
            let session = flow.open_session(&sid).await?;
            match session.stage {
                BillingStage::End(_) => {
                    let texts = view::texts(data, &["last_month"])?;
                    let last = texts.first().ok_or_else(view::unavailable)?;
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
                        return Err(view::unavailable());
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
                        return Err(view::unavailable());
                    };
                    flow.submit_people(&sid, form).await?
                }
                BillingStage::Confirm | BillingStage::EndConfirm(..) => {
                    return Err(view::unavailable());
                }
            }
        }
    };
    view::screen(&screen)
}
