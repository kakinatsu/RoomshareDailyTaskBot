use crate::{
    clock,
    discord::{billing_delivery, unsent_delivery},
    wiring,
};
use roomshare_presentation::error::{Problem, UiResult};
use worker::*;

/// 定期支払いを処理する時（JST）。止まった投稿は毎時送り直す。
const BILLING_HOUR: u32 = 18;

pub(crate) async fn run(event: ScheduledEvent, env: Env) {
    console_log!(
        "scheduled trigger={} cron={}",
        event.schedule(),
        event.cron()
    );
    let result: UiResult<()> = async {
        let (store, guild) = wiring::recurring_accounting(&env)?;
        let now = clock::instant(clock::now())?;
        // どこかで失敗しても、残りの投稿は止めない。
        let mut outcome = Ok(());
        if now.jst_datetime().is_some_and(|t| t.hour == BILLING_HOUR) {
            let billed = roomshare_application::billing::run_due(&store, now).await;
            outcome = outcome.and(billed.map(drop).map_err(Problem::from));
        }
        outcome = outcome.and(billing_delivery::deliver_rules(&store, &env).await);
        outcome = outcome.and(billing_delivery::deliver_endings(&store, guild, &env).await);
        outcome = outcome.and(billing_delivery::deliver_requests(&store, &env).await);
        outcome.and(unsent_delivery::deliver_unsent(&store, guild, &env).await)
    }
    .await;
    if let Err(error) = result {
        console_log!("scheduled failed: {}", error.text());
        wasm_bindgen::throw_str(error.text());
    }
}
