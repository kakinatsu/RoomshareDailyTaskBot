//! 精算のボタン（`v1:s:`）の入口。
use crate::{
    clock::{instant, now},
    discord, http,
};
use roomshare_application::ids::SessionId;
use roomshare_application::record::AppResult;
use roomshare_application::settlement::flow::{
    PlanView, SettlementFrontend, SettlementRuntime, Settlements,
};
use roomshare_application::settlement::Settlement;
use roomshare_domain::time::Timestamp;
use roomshare_persistence::record::d1::D1Accounting;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record as ui;
use roomshare_presentation::settlement as view;
use serde_json::{json, Value};
use worker::*;

pub(crate) async fn respond(
    application: D1Accounting,
    route: &str,
    env: Env,
    ctx: Context,
    app: String,
    token: String,
    owned: bool,
) -> Result<Response> {
    let route = route.to_string();
    // Public L06 details may be opened by any guild participant. Mutations need an owned screen.
    if !owned && !route.starts_with("result:") {
        return Response::from_json(&http::callback(
            4,
            ui::problem(ja!("interaction.open_menu")),
        ));
    }
    let initial = http::callback(if owned { 6 } else { 5 }, json!({}));
    ctx.wait_until(async move {
        let screen = work(&application, &route, &env).await.unwrap_or_else(|e| {
            use roomshare_presentation::discord::{embed_message, primary_button, COLOR_DANGER};
            let mut buttons = vec![primary_button(ja!("settlement.recalculate"), "v1:s:new")];
            if route.starts_with("result:") || route.starts_with("confirm:") {
                buttons.push(ui::button(ja!("result.recheck"), &format!("v1:s:{route}")));
            }
            embed_message(
                ja!("message.error_title"),
                e.text(),
                COLOR_DANGER,
                vec![
                    buttons,
                    vec![ui::button(ja!("menu.back_to_account"), "v1:n:account")],
                ],
            )
        });
        http::patch(&app, &token, &screen, now().saturating_add(10000)).await;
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

struct Frontend<'a> {
    env: &'a Env,
}

impl SettlementFrontend for Frontend<'_> {
    type Error = Problem;
    type Post = Value;
    async fn check_posting(&self) -> UiResult<()> {
        Ok(discord::check_posting(self.env).await?)
    }
    fn render(&self, settlement: &Settlement) -> UiResult<Value> {
        view::public_post(settlement)
    }
    async fn send(&self, post: Value) -> UiResult<Option<String>> {
        let sent = discord::json_request(
            Method::Post,
            &format!(
                "channels/{}/messages",
                http::var(self.env, "ACCOUNTING_CHANNEL_ID")
            ),
            &self
                .env
                .secret("DISCORD_BOT_TOKEN")
                .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
                .to_string(),
            Some(&post),
        )
        .await;
        Ok(sent
            .as_ref()
            .ok()
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, v)| v["id"].as_str())
            .map(String::from))
    }
}

async fn work(a: &D1Accounting, route: &str, env: &Env) -> UiResult<Value> {
    let frontend = Frontend { env };
    let settlements = Settlements {
        store: a,
        runtime: &Runtime,
        frontend: &frontend,
        actor: a.actor(),
    };
    let screen = if route == "new" {
        settlements.start().await?
    } else {
        let mut parts = route.split(':');
        let action = parts.next().unwrap_or("");
        let id = SessionId::parse(parts.next().unwrap_or(""))
            .ok_or(Problem::Ui(ja!("interaction.unsupported")))?;
        let page = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        match action {
            "result" => settlements.result(&id, page).await?,
            "confirm" => settlements.confirm(&id).await?,
            "discard" => settlements.discard(&id).await?,
            "recalculate" => settlements.recalculate(&id).await?,
            _ => {
                let view = match action {
                    "preview" => Some(PlanView::Preview),
                    "targets" => Some(PlanView::Targets),
                    _ => None,
                };
                settlements
                    .view(&id, view, page)
                    .await?
                    .ok_or(Problem::Ui(ja!("interaction.unsupported")))?
            }
        }
    };
    view::screen(&a.book()?, &screen)
}
