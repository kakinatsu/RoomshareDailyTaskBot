use crate::{configuration::var, discord::client};
use roomshare_application::ids::MessageId;
use roomshare_application::record::delivery::PostOutcome;
use roomshare_application::settlement::flow::PostDelivery;
use roomshare_application::settlement::Settlement;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::settlement as view;
use serde_json::Value;
use worker::{Env, Method};

pub(crate) struct Delivery<'a> {
    pub(crate) env: &'a Env,
}

impl PostDelivery for Delivery<'_> {
    type Error = Problem;
    type Post = Value;
    async fn check_posting(&self) -> UiResult<()> {
        Ok(client::check_posting(self.env).await?)
    }
    fn render(&self, settlement: &Settlement) -> UiResult<Value> {
        view::public_post(settlement)
    }
    async fn send(&self, post: Value) -> UiResult<PostOutcome> {
        let sent = client::json_request(
            Method::Post,
            &format!(
                "channels/{}/messages",
                var(self.env, "ACCOUNTING_CHANNEL_ID")
            ),
            &self
                .env
                .secret("DISCORD_BOT_TOKEN")
                .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
                .to_string(),
            Some(&post),
        )
        .await;
        let message_id = sent
            .as_ref()
            .ok()
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, v)| v["id"].as_str())
            .and_then(MessageId::parse);
        Ok(match message_id {
            Some(id) => PostOutcome::Sent {
                message_id: Some(id),
            },
            None => PostOutcome::Failed,
        })
    }
}
