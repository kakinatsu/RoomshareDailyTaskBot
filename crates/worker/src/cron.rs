use crate::{
    clock,
    discord::{billing_delivery, record_delivery},
    wiring,
};
use roomshare_application::billing::delivery::BillingPostStore;
use worker::*;

pub(crate) async fn run(event: ScheduledEvent, env: Env) {
    console_log!(
        "scheduled trigger={} cron={}",
        event.schedule(),
        event.cron()
    );
    let result = async {
        let (store, guild) = wiring::recurring_accounting(&env)?;
        let now = clock::instant(clock::now())?;
        roomshare_application::billing::run_due(&store, now).await?;
        billing_delivery::deliver_rules(&store, &env).await?;
        billing_delivery::deliver_endings(&store, guild, &env).await?;
        billing_delivery::deliver_requests(&store, &env).await?;
        for record in store.pending_recurring_records().await? {
            record_delivery::deliver_record(&store, guild, &record, &env).await?;
        }
        Ok::<(), roomshare_presentation::error::Problem>(())
    }
    .await;
    if let Err(error) = result {
        console_log!("scheduled failed: {}", error.text());
        wasm_bindgen::throw_str(error.text());
    }
}
