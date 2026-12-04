use worker::Env;

pub(crate) fn var(env: &Env, key: &str) -> String {
    env.var(key).map(|v| v.to_string()).unwrap_or_default()
}
