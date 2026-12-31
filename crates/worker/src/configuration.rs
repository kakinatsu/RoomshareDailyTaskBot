use roomshare_presentation::record::WebUi;
use worker::Env;

pub(crate) fn var(env: &Env, key: &str) -> String {
    env.var(key).map(|v| v.to_string()).unwrap_or_default()
}

/// WebUI を使えるようにしているか。はっきり開けた環境でだけ使える。
pub(crate) fn web_ui(env: &Env) -> WebUi {
    if var(env, "WEB_UI") == "open" {
        WebUi::Open
    } else {
        WebUi::Closed
    }
}
