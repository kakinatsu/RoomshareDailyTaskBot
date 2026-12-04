use crate::configuration::var;
use roomshare_application::error::invalid_data;
use roomshare_application::ids::GuildId;
use roomshare_application::record::AppResult;
use roomshare_domain::member::DiscordUserId;
use roomshare_persistence::{
    member::d1::D1Members, record::d1::D1Accounting, task::d1::D1TaskStore,
};
use worker::{Env, Result};

pub(crate) fn accounting(env: &Env, guild: GuildId, actor: DiscordUserId) -> Result<D1Accounting> {
    Ok(D1Accounting::new(env.d1("FAKE_DB")?, guild, actor))
}

pub(crate) fn members(env: &Env, guild: GuildId) -> Result<D1Members> {
    Ok(D1Members::new(env.d1("FAKE_DB")?, guild))
}

pub(crate) fn tasks(env: &Env, guild: GuildId, actor: DiscordUserId) -> Result<D1TaskStore> {
    Ok(D1TaskStore::new(env.d1("FAKE_DB")?, guild, actor))
}

pub(crate) fn recurring_accounting(env: &Env) -> AppResult<D1Accounting> {
    let guild = GuildId::parse(&var(env, "DISCORD_GUILD_ID")).ok_or_else(invalid_data)?;
    // 定時処理の保存は Actor::Recurring を使う。アダプターの利用者コンテキストは公開投稿の読み出しにだけ必要。
    let context =
        DiscordUserId::parse(&var(env, "DISCORD_APPLICATION_ID")).ok_or_else(invalid_data)?;
    accounting(env, guild, context).map_err(|_| invalid_data())
}
