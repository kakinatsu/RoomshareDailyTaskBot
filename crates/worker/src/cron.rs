use crate::{
    clock,
    discord::{billing_delivery, record_delivery, settlement_delivery},
    wiring::{self, AccountingStore},
};
use roomshare_application::error::invalid_data;
use roomshare_application::ids::GuildId;
use roomshare_application::post::{due, Occasion, UnsentTarget, RETRY_PERIOD};
use roomshare_application::record::delivery::RecordPostStore;
use roomshare_application::settlement::flow::{publish, SettlementStore};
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
        let since = now.checked_sub(RETRY_PERIOD).ok_or_else(invalid_data)?;
        for target in due(store.unsent_posts(since).await?, now) {
            outcome = outcome.and(send_again(&store, guild, target, &env).await);
        }
        outcome
    }
    .await;
    if let Err(error) = result {
        console_log!("scheduled failed: {}", error.text());
        wasm_bindgen::throw_str(error.text());
    }
}

async fn send_again(
    store: &impl AccountingStore,
    guild: GuildId,
    target: UnsentTarget,
    env: &Env,
) -> UiResult<()> {
    let occasion = Occasion::Scheduled;
    match target {
        UnsentTarget::Record(record) => {
            record_delivery::deliver_record(store, guild, &record, env, occasion).await
        }
        UnsentTarget::Settlement(id) => {
            let settlement = SettlementStore::settlement(store, &id)
                .await?
                .ok_or_else(invalid_data)?;
            let now = clock::instant(clock::now())?;
            let delivery = settlement_delivery::Delivery { env };
            publish::<_, _, Problem>(store, &delivery, &settlement, now, occasion).await
        }
    }
}
