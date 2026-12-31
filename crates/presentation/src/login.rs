//! WebUI のログインの画面（使い捨てのリンク、全員のログインの無効化）。
use crate::discord::{danger_button, message, secondary_button};
use roomshare_application::login::LinkKey;
use serde_json::{json, Value};

/// 全員のログインを無効にするコマンド。
pub const LOG_OUT_COMMAND: &str = "web-logout";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginRoute {
    Link,
    LogOutEveryone,
    Keep,
}

impl LoginRoute {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "v1:w:link" => Some(Self::Link),
            "v1:w:logout" => Some(Self::LogOutEveryone),
            "v1:w:keep" => Some(Self::Keep),
            _other => None,
        }
    }

    pub fn custom_id(self) -> &'static str {
        match self {
            Self::Link => "v1:w:link",
            Self::LogOutEveryone => "v1:w:logout",
            Self::Keep => "v1:w:keep",
        }
    }
}

/// `origin` は WebUI のオリジン。鍵は `#` より後ろに置き、サーバーへ自動では送られないようにする。
pub fn link(origin: &str, key: &LinkKey) -> Value {
    message(
        ja!("login.link"),
        vec![json!({
            "type": 2,
            "style": 5,
            "label": ja!("login.open"),
            "url": format!("{origin}/login#{}", key.reveal()),
        })],
    )
}

pub fn confirm_log_out() -> Value {
    message(
        ja!("login.confirm_log_out"),
        vec![
            danger_button(
                ja!("login.log_out_everyone"),
                LoginRoute::LogOutEveryone.custom_id(),
            ),
            secondary_button(ja!("login.keep"), LoginRoute::Keep.custom_id()),
        ],
    )
}

pub fn logged_out() -> Value {
    message(ja!("login.logged_out"), vec![])
}

pub fn kept() -> Value {
    message(ja!("login.kept"), vec![])
}
