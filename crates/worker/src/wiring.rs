use crate::configuration::var;
use roomshare_application::billing::delivery::{BillingPostStore, BillingRequestStore};
use roomshare_application::billing::BillingStore;
use roomshare_application::billing::{entry::SkipStore, setup::SetupStore};
use roomshare_application::error::invalid_data;
use roomshare_application::ids::GuildId;
use roomshare_application::login::{LoginStore, Logins};
use roomshare_application::member::MemberStore;
use roomshare_application::record::delivery::RecordPostStore;
use roomshare_application::record::query::AccountingReadStore;
use roomshare_application::record::AppResult;
use roomshare_application::settlement::flow::SettlementStore;
use roomshare_application::task::{board::TaskReadStore, delivery::TaskPostStore, TaskStore};
use roomshare_dialogue::billing::flow::BillingFlowStore;
use roomshare_dialogue::record::flow::RecordStore;
use roomshare_domain::member::DiscordUserId;
use roomshare_persistence::{
    login::d1::D1Logins, member::d1::D1Members, record::d1::D1Accounting, task::d1::D1TaskStore,
};
use worker::{Env, Result};

pub(crate) trait AccountingStore:
    AccountingReadStore
    + SkipStore
    + SetupStore
    + RecordStore
    + RecordPostStore
    + BillingStore
    + BillingFlowStore
    + BillingPostStore
    + BillingRequestStore
    + SettlementStore
{
}

impl<T> AccountingStore for T where
    T: AccountingReadStore
        + SkipStore
        + SetupStore
        + RecordStore
        + RecordPostStore
        + BillingStore
        + BillingFlowStore
        + BillingPostStore
        + BillingRequestStore
        + SettlementStore
{
}

pub(crate) fn accounting(
    env: &Env,
    guild: GuildId,
    actor: DiscordUserId,
) -> Result<impl AccountingStore> {
    Ok(D1Accounting::new(env.d1("DB")?, guild, actor))
}

pub(crate) fn members(env: &Env, guild: GuildId) -> Result<impl MemberStore> {
    Ok(D1Members::new(env.d1("DB")?, guild))
}

pub(crate) fn logins(env: &Env, guild: GuildId) -> Result<Logins<impl LoginStore>> {
    Ok(Logins {
        store: D1Logins::new(env.d1("DB")?, guild),
    })
}

pub(crate) fn tasks(
    env: &Env,
    guild: GuildId,
    actor: DiscordUserId,
) -> Result<impl TaskStore + TaskPostStore + TaskReadStore> {
    Ok(D1TaskStore::new(env.d1("DB")?, guild, actor))
}

pub(crate) fn recurring_accounting(env: &Env) -> AppResult<(impl AccountingStore, GuildId)> {
    let guild = GuildId::parse(&var(env, "DISCORD_GUILD_ID")).ok_or_else(invalid_data)?;
    // 定時処理の保存は Actor::Recurring を使う。アダプターの利用者コンテキストは公開投稿の読み出しにだけ必要。
    let context =
        DiscordUserId::parse(&var(env, "DISCORD_APPLICATION_ID")).ok_or_else(invalid_data)?;
    accounting(env, guild, context)
        .map(|store| (store, guild))
        .map_err(|_| invalid_data())
}
