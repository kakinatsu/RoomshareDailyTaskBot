use roomshare_application::error::*;
use roomshare_application::record::AppResult;
use serde_json::Value;
use worker::*;

/// Discord の ID（snowflake）の形か。先頭の 0 は認めない（`DiscordUserId::parse` と同じ形にそろえる）。
pub(crate) fn snowflake(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 20
        && !v.starts_with('0')
        && v.bytes().all(|c| c.is_ascii_digit())
        && v.parse::<u64>().is_ok()
}
// 送り先は discord.com に固定する。`path` には、形を確かめた ID とトークンだけを入れる。
fn request(path: &str, token: Option<&str>, init: &mut RequestInit) -> Result<Request> {
    if let Some(token) = token {
        init.headers.set("Authorization", &format!("Bot {token}"))?;
    }
    Request::new_with_init(
        &format!("https://discord.com/api/v10/{path}"),
        init.with_redirect(RequestRedirect::Manual),
    )
}

fn json_request_init(method: Method, body: Option<&Value>) -> Result<RequestInit> {
    let mut init = RequestInit::new();
    init.headers.set("Content-Type", "application/json")?;
    init.with_method(method)
        .with_body(body.map(|b| b.to_string().into()));
    Ok(init)
}

async fn send_request(request: Request) -> Result<Response> {
    let signal = AbortSignal::from(web_sys::AbortSignal::timeout_with_u32(1500));
    Fetch::Request(request).send_with_signal(&signal).await
}

// 応答の本文（投稿の ID、名簿、メッセージなど）を使う呼び出し側のために、本文も返す。
pub(crate) async fn json_request(
    method: Method,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> Result<(u16, Value)> {
    let request = request(path, Some(token), &mut json_request_init(method, body)?)?;
    let mut response = send_request(request).await?;
    let status = response.status_code();
    let body = if status == 204 {
        Value::Null
    } else {
        response.json::<Value>().await.unwrap_or(Value::Null)
    };
    Ok((status, body))
}

pub(crate) struct PermissionData {
    pub(crate) channel: Value,
    pub(crate) member: Value,
    pub(crate) roles: Value,
}

// パース失敗時の扱いが異なるため、読み取りとエラー変換は呼び出し側に残す。
pub(crate) async fn permission_data<E>(
    guild: &str,
    bot: &str,
    channel: &str,
    mut read: impl AsyncFnMut(&str) -> std::result::Result<Value, E>,
) -> std::result::Result<PermissionData, E> {
    let channel = read(&format!("channels/{channel}")).await?;
    let member = read(&format!("guilds/{guild}/members/{bot}")).await?;
    let roles = read(&format!("guilds/{guild}/roles")).await?;
    Ok(PermissionData {
        channel,
        member,
        roles,
    })
}

pub(crate) async fn check_posting(env: &Env) -> AppResult<()> {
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
    let read = async |path: &str| -> AppResult<Value> {
        let request = request(path, Some(&token), &mut RequestInit::new())
            .map_err(|_| AppError::Bot(BotError::InvalidSettings))?;
        let mut response = send_request(request)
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
    let data = permission_data(&guild, &bot, &channel, read).await?;
    if !crate::discord::permissions::can_post(
        &guild,
        &bot,
        &data.member,
        &data.roles,
        &data.channel,
    ) {
        return Err(AppError::Bot(BotError::PermissionsRequired));
    }
    Ok(())
}

pub(crate) async fn send(
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> Result<u16> {
    let request = request(path, token, &mut json_request_init(method, body)?)?;
    Ok(send_request(request).await?.status_code())
}
