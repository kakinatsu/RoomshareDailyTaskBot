#![cfg_attr(
    not(target_arch = "wasm32"),
    expect(
        unused_macros,
        reason = "ja! の参照は wasm32 向けにだけコンパイルされる"
    )
)]
include!(concat!(env!("OUT_DIR"), "/ja.rs"));
#[cfg(target_arch = "wasm32")]
mod clock;
#[cfg(target_arch = "wasm32")]
mod configuration;
#[cfg(target_arch = "wasm32")]
mod cron;
pub mod discord;
#[cfg(target_arch = "wasm32")]
mod random;
#[cfg(target_arch = "wasm32")]
mod router;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
mod wiring;

#[cfg(target_arch = "wasm32")]
use worker::*;

#[cfg(target_arch = "wasm32")]
#[event(fetch)]
async fn handle(request: Request, env: Env, ctx: Context) -> Result<Response> {
    router::respond(request, env, ctx).await
}

#[cfg(target_arch = "wasm32")]
#[event(scheduled)]
async fn scheduled(event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    cron::run(event, env).await;
}
