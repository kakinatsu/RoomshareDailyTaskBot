use roomshare_application::login::LoginKey;
use roomshare_domain::time::Duration;

/// `__Host-` で始まる名前の Cookie は、この WebUI のホストが HTTPS で置いたものしか届かない。
const NAME: &str = "__Host-login";

pub(crate) fn set(key: &LoginKey, lifetime: Duration) -> String {
    format!(
        "{NAME}={}; Max-Age={}; Path=/; Secure; HttpOnly; SameSite=Strict",
        key.reveal(),
        lifetime.as_millis() / 1000
    )
}

/// `Cookie` ヘッダーからログインの鍵を読む。
pub(crate) fn login(header: &str) -> Option<LoginKey> {
    header
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == NAME)
        .and_then(|(_, value)| LoginKey::parse(value))
}
