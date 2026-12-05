use crate::{
    configuration::var,
    discord::client::{self, snowflake},
};
use roomshare_application::billing::{delivery::BillingRequestStore, BillingStore};
use roomshare_application::error::{invalid_data, AppError, StorageError};
use roomshare_application::ids::{GuildId, MessageId};
use roomshare_application::record::Delivery as DeliveryStatus;
use roomshare_application::record::{
    delivery::{PostOutcome, RecordPostStore},
    flow::PostDelivery,
    query::AccountingReadStore,
};
use roomshare_domain::ledger::RecordKey;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record as ui;
use serde_json::json;
use worker::{Env, Method};

pub(crate) struct Delivery<'a, S> {
    pub(crate) store: &'a S,
    pub(crate) guild: GuildId,
    pub(crate) env: &'a Env,
}

impl<S: RecordPostStore + AccountingReadStore + BillingStore + BillingRequestStore> PostDelivery
    for Delivery<'_, S>
{
    type Error = Problem;

    async fn check_publishing(&self) -> UiResult<()> {
        Ok(client::check_posting(self.env).await?)
    }

    async fn publish(&self, record: &RecordKey) -> UiResult<()> {
        deliver_record(self.store, self.guild, record, self.env).await
    }
}

enum ParentPost {
    NotSent,
    SentWithId(MessageId),
    SentWithoutId,
}

impl ParentPost {
    fn sent(id: Option<MessageId>) -> Self {
        match id {
            Some(id) => Self::SentWithId(id),
            None => Self::SentWithoutId,
        }
    }
}

pub(crate) async fn deliver_record(
    store: &(impl RecordPostStore + AccountingReadStore + BillingStore + BillingRequestStore),
    guild: GuildId,
    record_id: &RecordKey,
    env: &Env,
) -> UiResult<()> {
    let channel = var(env, "ACCOUNTING_CHANNEL_ID");
    if !snowflake(&channel) {
        return Err(Problem::Ui(ja!("delivery.invalid_channel")));
    }
    let token = env
        .secret("DISCORD_BOT_TOKEN")
        .map_err(|_| Problem::Ui(ja!("delivery.invalid_bot_settings")))?
        .to_string();
    let events = store.events().await?;
    let rows = store.deliveries(record_id).await?;
    let mut parent = ParentPost::NotSent;
    for (index, row) in rows.iter().enumerate() {
        let e = events
            .iter()
            .find(|e| e.seq() == row.event_seq)
            .ok_or(Problem::App(AppError::Storage(StorageError::InvalidData)))?;
        match row.delivery {
            DeliveryStatus::Sent => {
                if index == 0 {
                    parent = ParentPost::sent(row.message_id);
                }
                continue;
            }
            DeliveryStatus::Pending => {}
            DeliveryStatus::Sending | DeliveryStatus::Failed => return Ok(()),
        }
        let reply_to = if index == 0 {
            None
        } else {
            match &parent {
                ParentPost::NotSent => return Ok(()),
                ParentPost::SentWithId(id) => Some(id),
                ParentPost::SentWithoutId => None,
            }
        };
        let r = e.receipt().ok_or(Problem::App(invalid_data()))?;
        // Render before claiming: a rendering failure must leave the delivery pending.
        let mut payload = if index == 0 {
            ui::public_post(r, e.actor())?
        } else {
            ui::change_post(r, e.actor())?
        };
        if let Some(id) = reply_to {
            let result = client::json_request(
                Method::Get,
                &format!("channels/{channel}/messages/{id}"),
                &token,
                None,
            )
            .await;
            match result {
                Ok((404, _body)) => {}
                Ok((200, _body)) => {
                    payload["message_reference"] = json!({"message_id":id.to_string(),"channel_id":channel,"guild_id":guild.to_string(),"fail_if_not_exists":true});
                    payload["allowed_mentions"]["replied_user"] = json!(false);
                }
                Ok((_status, _body)) => return Ok(()),
                Err(_error) => return Ok(()),
            }
        }
        if !store.claim_event(&row.confirmation, record_id).await? {
            return Ok(());
        }
        let result = client::json_request(
            Method::Post,
            &format!("channels/{channel}/messages"),
            &token,
            Some(&payload),
        )
        .await;
        let outcome = match &result {
            Ok((status, body)) if (200..300).contains(status) => PostOutcome::Sent {
                message_id: body["id"].as_str().and_then(MessageId::parse),
            },
            // A transport failure may have delivered: keep 'sending', never blindly retry.
            Err(_error) => return Ok(()),
            Ok((_status, _body)) => PostOutcome::Failed,
        };
        store.event_delivered(&row.confirmation, outcome).await?;
        match outcome {
            PostOutcome::Sent { message_id } => {
                if index == 0 {
                    parent = ParentPost::sent(message_id);
                }
            }
            PostOutcome::Failed => return Ok(()),
        }
    }
    crate::discord::billing_delivery::deliver_requests(store, env).await?;
    Ok(())
}
