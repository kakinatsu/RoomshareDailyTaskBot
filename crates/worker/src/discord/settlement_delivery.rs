use crate::discord::{accounting_channel::AccountingChannel, client};
use roomshare_application::ids::MessageId;
use roomshare_application::record::delivery::PostOutcome;
use roomshare_application::settlement::flow::{SendResult, SettlementPublisher};
use roomshare_application::settlement::Settlement;
use roomshare_presentation::delivery::posted_late;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::settlement as view;
use serde_json::Value;
use worker::Env;

pub(crate) struct Delivery<'a> {
    pub(crate) env: &'a Env,
}

impl SettlementPublisher for Delivery<'_> {
    type Error = Problem;
    type Post = (AccountingChannel, Value);
    async fn check_posting(&self) -> UiResult<()> {
        Ok(client::check_posting(self.env).await?)
    }
    fn prepare(&self, settlement: &Settlement, late: bool) -> UiResult<Self::Post> {
        let payload = view::public_post(settlement)?;
        let payload = if late { posted_late(payload) } else { payload };
        Ok((AccountingChannel::from_env(self.env)?, payload))
    }
    async fn send(&self, (channel, payload): Self::Post) -> SendResult {
        match channel.post(&payload).await {
            Err(_error) => SendResult::Unknown,
            Ok((200, body)) => {
                SendResult::Answered(match body["id"].as_str().and_then(MessageId::parse) {
                    Some(id) => PostOutcome::Sent {
                        message_id: Some(id),
                    },
                    None => PostOutcome::Failed,
                })
            }
            Ok((_status, _body)) => SendResult::Answered(PostOutcome::Failed),
        }
    }
}
