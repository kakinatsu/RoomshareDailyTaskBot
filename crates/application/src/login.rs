//! WebUI のログイン。入口は、Bot が本人だけに出す使い捨てのリンクだけ。

use crate::ids::SessionId;
use crate::record::AppResult;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::time::{Duration, Timestamp};
use std::fmt;

pub const LINK_LIFETIME: Duration = Duration::from_millis(5 * 60 * 1000);
pub const LOGIN_LIFETIME: Duration = Duration::from_millis(24 * 60 * 60 * 1000);

macro_rules! secret_key {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, Eq)]
        pub struct $name(SessionId);

        impl $name {
            pub fn new(random: SessionId) -> Self {
                Self(random)
            }

            pub fn parse(value: &str) -> Option<Self> {
                SessionId::parse(value).map(Self)
            }

            /// 秘密の値。本人のブラウザーと保存層にだけ渡す。
            pub fn reveal(&self) -> &str {
                self.0.as_str()
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(***)"))
            }
        }
    };
}

secret_key!(
    /// 使い捨てのリンクに入れる鍵。
    LinkKey
);
secret_key!(
    /// ログイン中のブラウザーが持つ鍵。
    LoginKey
);

/// すべて、この要求のサーバーのもの。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait LoginStore {
    /// 同じ人の前のリンクは置き換える。
    async fn save_link(
        &self,
        actor: DiscordUserId,
        key: &LinkKey,
        expires: Timestamp,
    ) -> AppResult<()>;
    /// `now` に有効なリンクを消し、同じ人のログインに替える。同じリンクで替えられるのは1回だけ。
    /// 替えられなければ `false`。
    async fn exchange(
        &self,
        link: &LinkKey,
        login: &LoginKey,
        now: Timestamp,
        expires: Timestamp,
    ) -> AppResult<bool>;
    /// `now` に有効なログインの持ち主。
    async fn owner(&self, login: &LoginKey, now: Timestamp) -> AppResult<Option<DiscordUserId>>;
    /// 全員のログインと、まだ使っていないリンクを消す。
    async fn clear(&self) -> AppResult<()>;
}

pub struct Logins<S> {
    pub store: S,
}

impl<S: LoginStore> Logins<S> {
    pub async fn issue_link(
        &self,
        actor: DiscordUserId,
        key: &LinkKey,
        now: Timestamp,
    ) -> AppResult<()> {
        self.store
            .save_link(actor, key, after(now, LINK_LIFETIME)?)
            .await
    }

    /// リンクでログインする。リンクが使えなければ `false`。
    pub async fn log_in(
        &self,
        link: &LinkKey,
        login: &LoginKey,
        now: Timestamp,
    ) -> AppResult<bool> {
        self.store
            .exchange(link, login, now, after(now, LOGIN_LIFETIME)?)
            .await
    }

    /// ログイン中の人。確かめても期限は延びない。
    pub async fn actor(
        &self,
        login: &LoginKey,
        now: Timestamp,
    ) -> AppResult<Option<DiscordUserId>> {
        self.store.owner(login, now).await
    }

    pub async fn log_out_everyone(&self) -> AppResult<()> {
        self.store.clear().await
    }
}

fn after(now: Timestamp, length: Duration) -> AppResult<Timestamp> {
    now.checked_add(length)
        .ok_or_else(crate::error::invalid_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 鍵はデバッグ出力に出ない() {
        let id = SessionId::from_bytes([7; 16]);
        for shown in [
            format!("{:?}", LinkKey::new(id.clone())),
            format!("{:?}", LoginKey::new(id.clone())),
        ] {
            assert!(!shown.contains(id.as_str()), "{shown}");
        }
    }
}
