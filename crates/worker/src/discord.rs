use crate::error::*;
use serde_json::Value;
use worker::*;

// 応答の本文（投稿の ID、名簿、メッセージなど）を使う呼び出し側のために、本文も返す。
pub async fn json_request(
    method: Method,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> Result<(u16, Value)> {
    let headers = Headers::new();
    headers.set("Content-Type", "application/json")?;
    headers.set("Authorization", &format!("Bot {token}"))?;
    let request = Request::new_with_init(
        &format!("https://discord.com/api/v10/{path}"),
        RequestInit::new()
            .with_method(method)
            .with_redirect(RequestRedirect::Manual)
            .with_headers(headers)
            .with_body(body.map(|b| b.to_string().into())),
    )?;
    let signal = AbortSignal::from(web_sys::AbortSignal::timeout_with_u32(1500));
    let mut response = Fetch::Request(request).send_with_signal(&signal).await?;
    let status = response.status_code();
    let body = if status == 204 {
        Value::Null
    } else {
        response.json::<Value>().await.unwrap_or(Value::Null)
    };
    Ok((status, body))
}

pub async fn check_posting(env: &Env) -> crate::application::AppResult<()> {
    let get_var = |key| {
        env.var(key)
            .map(|v| v.to_string())
            .map_err(|_| AppError::Bot(BotError::InvalidSettings))
    };
    let guild = get_var("DISCORD_GUILD_ID")?;
    let bot = get_var("DISCORD_APPLICATION_ID")?;
    let channel = get_var("ACCOUNTING_CHANNEL_ID")?;
    if [&guild, &bot, &channel]
        .iter()
        .any(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(AppError::Bot(BotError::InvalidSettings));
    }
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| AppError::Bot(BotError::InvalidSettings))?
        .to_string();
    let read = async |path: &str| -> crate::application::AppResult<Value> {
        let headers = Headers::new();
        headers
            .set("Authorization", &format!("Bot {token}"))
            .map_err(|_| AppError::Bot(BotError::InvalidSettings))?;
        let request = Request::new_with_init(
            &format!("https://discord.com/api/v10/{path}"),
            RequestInit::new()
                .with_headers(headers)
                .with_redirect(RequestRedirect::Manual),
        )
        .map_err(|_| AppError::Bot(BotError::InvalidSettings))?;
        let signal = AbortSignal::from(web_sys::AbortSignal::timeout_with_u32(1500));
        let mut response = Fetch::Request(request)
            .send_with_signal(&signal)
            .await
            .map_err(|_| AppError::Bot(BotError::PermissionsRetry))?;
        if response.status_code() != 200 {
            return Err(AppError::Bot(BotError::PermissionsRetry));
        }
        response
            .json::<Value>()
            .await
            .map_err(|_| AppError::Bot(BotError::PermissionsUnavailable))
    };
    let destination = read(&format!("channels/{channel}")).await?;
    let member = read(&format!("guilds/{guild}/members/{bot}")).await?;
    let roles = read(&format!("guilds/{guild}/roles")).await?;
    if !crate::permissions::can_post(&guild, &bot, &member, &roles, &destination) {
        return Err(AppError::Bot(BotError::PermissionsRequired));
    }
    Ok(())
}

// 送り先は discord.com に固定する。`path` には、形を確かめた ID とトークンだけを入れる。
pub async fn send(
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> Result<u16> {
    let headers = Headers::new();
    headers.set("Content-Type", "application/json")?;
    if let Some(token) = token {
        headers.set("Authorization", &format!("Bot {token}"))?;
    }
    let request = Request::new_with_init(
        &format!("https://discord.com/api/v10/{path}"),
        RequestInit::new()
            .with_method(method)
            .with_redirect(RequestRedirect::Manual)
            .with_headers(headers)
            .with_body(body.map(|b| b.to_string().into())),
    )?;
    let signal = AbortSignal::from(web_sys::AbortSignal::timeout_with_u32(1500));
    Ok(Fetch::Request(request)
        .send_with_signal(&signal)
        .await?
        .status_code())
}
