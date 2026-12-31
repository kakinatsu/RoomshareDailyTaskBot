use crate::d1::number;
use crate::record::millis;
use roomshare_application::error::{invalid_data, StorageError};
use roomshare_application::ids::GuildId;
use roomshare_application::login::{LinkKey, LoginKey, LoginStore};
use roomshare_application::record::AppResult;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::Timestamp;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use worker::wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement};

#[derive(Deserialize)]
struct OwnerRow {
    actor: String,
}

pub struct D1Logins {
    db: D1Database,
    guild: String,
}

impl D1Logins {
    pub fn new(db: D1Database, guild: GuildId) -> Self {
        Self {
            db,
            guild: guild.to_string(),
        }
    }

    fn prepare(&self, sql: &str, values: &[JsValue]) -> AppResult<D1PreparedStatement> {
        self.db
            .prepare(sql)
            .bind(values)
            .map_err(|_| StorageError::WriteStartFailed.into())
    }
}

/// 鍵そのものは保存しない。保存した内容が漏れても、ログインには使えない。
fn hash(secret: &str) -> JsValue {
    format!("{:x}", Sha256::digest(secret)).into()
}

impl LoginStore for D1Logins {
    async fn save_link(
        &self,
        actor: DiscordUserId,
        key: &LinkKey,
        expires: Timestamp,
    ) -> AppResult<()> {
        self.prepare(
            "INSERT INTO web_login_links(guild,actor,key_hash,expires) VALUES(?1,?2,?3,?4) ON CONFLICT(guild,actor) DO UPDATE SET key_hash=excluded.key_hash,expires=excluded.expires",
            &[
                self.guild.as_str().into(),
                actor.to_string().into(),
                hash(key.reveal()),
                number(millis(expires)?)?,
            ],
        )?
        .run()
        .await
        .map_err(|_| StorageError::WriteUnknown)?;
        Ok(())
    }

    async fn exchange(
        &self,
        link: &LinkKey,
        login: &LoginKey,
        now: Timestamp,
        expires: Timestamp,
    ) -> AppResult<bool> {
        let (guild, link, now) = (
            JsValue::from(self.guild.as_str()),
            hash(link.reveal()),
            number(millis(now)?)?,
        );
        self.db
            .batch(vec![
                self.prepare(
                    "INSERT INTO web_logins(key_hash,guild,actor,expires) SELECT ?1,guild,actor,?2 FROM web_login_links WHERE guild=?3 AND key_hash=?4 AND expires>?5",
                    &[
                        hash(login.reveal()),
                        number(millis(expires)?)?,
                        guild.clone(),
                        link.clone(),
                        now.clone(),
                    ],
                )?,
                self.prepare(
                    "DELETE FROM web_login_links WHERE guild=?1 AND (key_hash=?2 OR expires<=?3)",
                    &[guild.clone(), link, now.clone()],
                )?,
                self.prepare(
                    "DELETE FROM web_logins WHERE guild=?1 AND expires<=?2",
                    &[guild, now.clone()],
                )?,
            ])
            .await
            .map_err(|_| StorageError::WriteUnknown)?;
        // 替えられたかは、書いた後のログインの有無で分かる。
        Ok(self.find(login, now).await?.is_some())
    }

    async fn owner(&self, login: &LoginKey, now: Timestamp) -> AppResult<Option<DiscordUserId>> {
        self.find(login, number(millis(now)?)?).await
    }

    async fn clear(&self) -> AppResult<()> {
        let guild = [JsValue::from(self.guild.as_str())];
        self.db
            .batch(vec![
                self.prepare("DELETE FROM web_login_links WHERE guild=?1", &guild)?,
                self.prepare("DELETE FROM web_logins WHERE guild=?1", &guild)?,
            ])
            .await
            .map_err(|_| StorageError::WriteUnknown)?;
        Ok(())
    }
}

impl D1Logins {
    async fn find(&self, login: &LoginKey, now: JsValue) -> AppResult<Option<DiscordUserId>> {
        self.db
            .prepare("SELECT actor FROM web_logins WHERE guild=?1 AND key_hash=?2 AND expires>?3")
            .bind(&[self.guild.as_str().into(), hash(login.reveal()), now])
            .map_err(|_| StorageError::ReadFailed)?
            .first::<OwnerRow>(None)
            .await
            .map_err(|_| StorageError::ReadFailed)?
            .map(|row| DiscordUserId::parse(&row.actor).ok_or_else(invalid_data))
            .transpose()
    }
}
