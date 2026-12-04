#![cfg_attr(
    not(target_arch = "wasm32"),
    expect(
        unused_macros,
        reason = "ja! は wasm だけで作る入口（http・精算・会計メンバー）で使う"
    )
)]
include!(concat!(env!("OUT_DIR"), "/ja.rs"));
#[cfg(target_arch = "wasm32")]
mod billing_delivery;
#[cfg(target_arch = "wasm32")]
mod billing_http;
#[cfg(target_arch = "wasm32")]
mod clock;
#[cfg(target_arch = "wasm32")]
mod configuration;
#[cfg(target_arch = "wasm32")]
mod discord;
#[cfg(target_arch = "wasm32")]
mod http;
#[cfg(target_arch = "wasm32")]
mod member_http;
#[cfg(target_arch = "wasm32")]
mod operation_http;
pub mod permissions;
#[cfg(target_arch = "wasm32")]
mod random;
#[cfg(target_arch = "wasm32")]
mod record_delivery;
#[cfg(target_arch = "wasm32")]
mod settlement_delivery;
#[cfg(target_arch = "wasm32")]
mod settlement_http;
#[cfg(target_arch = "wasm32")]
mod task_delivery;
#[cfg(target_arch = "wasm32")]
mod task_http;

#[cfg(target_arch = "wasm32")]
use worker::*;

#[cfg(target_arch = "wasm32")]
#[event(fetch)]
async fn handle(request: Request, env: Env, ctx: Context) -> Result<Response> {
    if request.path() == "/health" && request.method() == Method::Get {
        return Response::ok("roomshare tasks + accounting");
    }
    if request.path() != "/interactions" || request.method() != Method::Post {
        return Response::error("Not found", 404);
    }
    http::respond(request, env, ctx).await
}

#[cfg(target_arch = "wasm32")]
#[event(scheduled)]
async fn scheduled(event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    console_log!(
        "scheduled trigger={} cron={}",
        event.schedule(),
        event.cron()
    );
    let result = async {
        let guild = roomshare_application::ids::GuildId::parse(&configuration::var(
            &env,
            "DISCORD_GUILD_ID",
        ))
        .ok_or_else(roomshare_application::error::invalid_data)?;
        // 定時処理の保存は Actor::Recurring を使う。アダプターの利用者コンテキストは公開投稿の読み出しにだけ必要。
        let context = roomshare_domain::member::DiscordUserId::parse(&configuration::var(
            &env,
            "DISCORD_APPLICATION_ID",
        ))
        .ok_or_else(roomshare_application::error::invalid_data)?;
        let store = roomshare_persistence::record::d1::D1Accounting::new(
            env.d1("FAKE_DB")
                .map_err(|_| roomshare_application::error::invalid_data())?,
            guild,
            context,
        );
        let now = clock::instant(clock::now())?;
        roomshare_application::billing::run_due(&store, now).await?;
        billing_delivery::deliver_rules(&store, &env).await?;
        billing_delivery::deliver_endings(&store, &env).await?;
        billing_delivery::deliver_requests(&store, &env).await?;
        for record in store.pending_recurring_records().await? {
            record_delivery::deliver_record(&store, &record, &env).await?;
        }
        Ok::<(), roomshare_presentation::error::Problem>(())
    }
    .await;
    if let Err(error) = result {
        console_log!("scheduled failed: {}", error.text());
        wasm_bindgen::throw_str(error.text());
    }
}
