use crate::{
    clock,
    discord::{record_delivery, settlement_delivery},
    wiring::AccountingStore,
};
use roomshare_application::error::invalid_data;
use roomshare_application::ids::GuildId;
use roomshare_application::post::{due, Occasion, UnsentTarget, RETRY_PERIOD};
use roomshare_application::record::delivery::RecordPostStore;
use roomshare_application::settlement::flow::{publish, SettlementStore};
use roomshare_presentation::error::{Problem, UiResult};
use worker::Env;

/// 送れていない記録と精算の投稿を送る。どれかで失敗しても、残りは止めない。
pub(crate) async fn deliver_unsent(
    store: &impl AccountingStore,
    guild: GuildId,
    env: &Env,
) -> UiResult<()> {
    let now = clock::instant(clock::now())?;
    let since = now.checked_sub(RETRY_PERIOD).ok_or_else(invalid_data)?;
    let mut outcome = Ok(());
    for target in due(RecordPostStore::unsent_posts(store, since).await?, now) {
        outcome = outcome.and(send_again(store, guild, target, env).await);
    }
    outcome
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
