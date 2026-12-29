use crate::{configuration::var, discord::client};
use roomshare_application::ids::{ChannelId, GuildId, MessageId};
use roomshare_application::record::delivery::PostOutcome;
use roomshare_presentation::error::{Problem, UiResult};
use serde_json::{json, Value};
use worker::{Env, Method, Result};

/// 会計の公開投稿を送る先。
pub(crate) struct AccountingChannel {
    id: ChannelId,
    token: String,
}

impl AccountingChannel {
    pub(crate) fn from_env(env: &Env) -> UiResult<Self> {
        let id = ChannelId::parse(&var(env, "ACCOUNTING_CHANNEL_ID"))
            .ok_or(Problem::Ui(ja!("delivery.invalid_channel")))?;
        let token = env
            .secret("DISCORD_BOT_TOKEN")
            .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
            .to_string();
        Ok(Self { id, token })
    }

    /// 新しく投稿し、応答の HTTP ステータスと本文を返す。何を成功とするかは、呼ぶ側が決める。
    /// 応答がなければ、同じ nonce で1回だけ送り直す。前の投稿が届いていれば、Discord は新しく作らずにそれを返す。
    /// `Err` のときは、届いたかもしれない。
    pub(crate) async fn post(&self, payload: &Value) -> Result<(u16, Value)> {
        let path = format!("channels/{}/messages", self.id);
        let Ok(nonce) = crate::random::session("accounting_post") else {
            return client::json_request(Method::Post, &path, &self.token, Some(payload)).await;
        };
        let mut payload = payload.clone();
        payload["nonce"] = json!(nonce.as_str());
        payload["enforce_nonce"] = json!(true);
        let send = || client::json_request(Method::Post, &path, &self.token, Some(&payload));
        match send().await {
            Ok(answer) => Ok(answer),
            Err(_no_answer) => send().await,
        }
    }

    pub(crate) async fn edit(&self, message: &MessageId, payload: &Value) -> Result<(u16, Value)> {
        let path = format!("channels/{}/messages/{message}", self.id);
        client::json_request(Method::Patch, &path, &self.token, Some(payload)).await
    }

    /// `parent` への返信にした `payload`。`parent` が削除されていれば、返信にせずそのまま返す。
    /// `parent` があるか確かめられなければ `None`。
    pub(crate) async fn reply_to(
        &self,
        guild: GuildId,
        parent: &MessageId,
        mut payload: Value,
    ) -> Option<Value> {
        let path = format!("channels/{}/messages/{parent}", self.id);
        match client::json_request(Method::Get, &path, &self.token, None).await {
            Ok((404, _body)) => Some(payload),
            Ok((200, _body)) => {
                payload["message_reference"] = json!({
                    "message_id": parent.to_string(),
                    "channel_id": self.id.to_string(),
                    "guild_id": guild.to_string(),
                    "fail_if_not_exists": true
                });
                payload["allowed_mentions"]["replied_user"] = json!(false);
                Some(payload)
            }
            Ok((_status, _body)) => None,
            Err(_error) => None,
        }
    }
}

/// 2xx を送信済みとする。投稿 ID を読めない応答でも、送信済みとする。
pub(crate) fn accepted_if_2xx(status: u16, body: &Value) -> PostOutcome {
    if (200..300).contains(&status) {
        PostOutcome::Sent {
            message_id: body["id"].as_str().and_then(MessageId::parse),
        }
    } else {
        PostOutcome::Failed
    }
}
