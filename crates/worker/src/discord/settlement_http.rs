//! 精算のボタン（`v1:s:`）の入口。
use crate::{
    clock::{instant, now},
    discord::interaction,
    discord::settlement_delivery::Delivery,
};
use roomshare_application::ids::SessionId;
use roomshare_application::record::AppResult;
use roomshare_application::settlement::flow::{SettlementRuntime, SettlementStore, Settlements};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;
use roomshare_presentation::discord::route::RouteResult;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record as ui;
use roomshare_presentation::settlement as view;
use roomshare_presentation::settlement::route::{SettlementRoute, SettlementViewAction};
use serde_json::{json, Value};
use worker::*;

pub(crate) async fn respond(
    store: impl SettlementStore + 'static,
    route: &str,
    env: Env,
    ctx: Context,
    actor: DiscordUserId,
    token: String,
    owned: bool,
) -> Result<Response> {
    let route = SettlementRoute::parse(route);
    let app = crate::configuration::var(&env, "DISCORD_APPLICATION_ID");
    // Public L06 details may be opened by any guild participant. Mutations need an owned screen.
    if !owned && !route.as_ref().is_ok_and(SettlementRoute::is_public) {
        return Response::from_json(&interaction::callback(
            4,
            ui::problem(ja!("interaction.open_menu")),
        ));
    }
    let initial = interaction::callback(if owned { 6 } else { 5 }, json!({}));
    ctx.wait_until(async move {
        let screen = work(&store, actor, &route, &env)
            .await
            .unwrap_or_else(|e| view::problem_screen(&route, e.text()));
        interaction::patch(&app, &token, &screen, now().saturating_add(10000)).await;
    });
    Response::from_json(&initial)
}

struct Runtime;

impl SettlementRuntime for Runtime {
    fn now(&self) -> AppResult<Timestamp> {
        instant(now())
    }
    fn fresh_plan(
        &self,
    ) -> std::result::Result<SessionId, roomshare_application::ids::IdUnavailable> {
        crate::random::session("settlement_plan")
    }
}

fn unsupported() -> Problem {
    Problem::Ui(ja!("interaction.unsupported"))
}

async fn work(
    store: &impl SettlementStore,
    actor: DiscordUserId,
    route: &RouteResult<SettlementRoute>,
    env: &Env,
) -> UiResult<Value> {
    let delivery = Delivery { env };
    let settlements = Settlements::<_, _, _, Problem>::new(store, &Runtime, &delivery, actor);
    let screen = match route.as_ref().map_err(|_| unsupported())? {
        SettlementRoute::New => settlements.start().await?,
        SettlementRoute::Result(id, page) => {
            settlements
                .result(id.as_option().ok_or_else(unsupported)?, *page)
                .await?
        }
        SettlementRoute::Confirm(id) => {
            settlements
                .confirm(id.as_option().ok_or_else(unsupported)?)
                .await?
        }
        SettlementRoute::Discard(id) => settlements.discard(id).await?,
        SettlementRoute::Recalculate(id) => settlements.recalculate(id).await?,
        SettlementRoute::View(id, view, page) => {
            let view = match view {
                SettlementViewAction::Known(view) => Some(*view),
                SettlementViewAction::Unsupported(_) => None,
            };
            settlements
                .view(id, view, *page)
                .await?
                .ok_or_else(unsupported)?
        }
    };
    view::screen(&store.book()?, &screen)
}
