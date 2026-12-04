use crate::{
    configuration::var,
    discord::client::{self, snowflake},
};
use roomshare_application::error::{invalid_data, AppError, StorageError};
use roomshare_application::record::flow::PostDelivery;
use roomshare_application::record::Delivery as DeliveryStatus;
use roomshare_domain::ledger::RecordKey;
use roomshare_persistence::record::d1::D1Accounting;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record as ui;
use serde_json::json;
use worker::{Env, Method};

pub(crate) struct Delivery<'a> {
    pub(crate) store: &'a D1Accounting,
    pub(crate) env: &'a Env,
}

impl PostDelivery for Delivery<'_> {
    type Error = Problem;

    async fn check_publishing(&self) -> UiResult<()> {
        Ok(client::check_posting(self.env).await?)
    }

    async fn publish(&self, record: &RecordKey) -> UiResult<()> {
        deliver_record(self.store, record.as_str(), self.env).await
    }
}

pub(crate) async fn deliver_record(
    application: &D1Accounting,
    record_id: &str,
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
    let events = application.events().await?;
    let rows = application.deliveries(record_id).await?;
    let mut parent: Option<String> = None;
    for (index, row) in rows.iter().enumerate() {
        let e = events
            .iter()
            .find(|e| e.seq().get() == row.event_seq)
            .ok_or(Problem::App(AppError::Storage(StorageError::InvalidData)))?;
        if index == 0 {
            parent = row.message_id.clone();
            if row.delivery == DeliveryStatus::Sent && parent.is_none() {
                // Before 0004 the message ID was not persisted. Discover only a matching Bot post.
                let mut before = String::new();
                for _ in 0..10 {
                    let path = format!("channels/{channel}/messages?limit=100{before}");
                    let Ok((200, body)) =
                        client::json_request(Method::Get, &path, &token, None).await
                    else {
                        return Ok(());
                    };
                    let Some(messages) = body.as_array() else {
                        return Ok(());
                    };
                    for m in messages {
                        if m["author"]["id"] == var(env, "DISCORD_APPLICATION_ID")
                            && m["author"]["bot"] == true
                            && m["components"].as_array().is_some_and(|rs| {
                                let buttons = rs
                                    .iter()
                                    .filter_map(|r| r["components"].as_array())
                                    .flatten()
                                    .collect::<Vec<_>>();
                                buttons.len() == 1
                                    && buttons[0]["custom_id"] == format!("v1:e:detail:{record_id}")
                            })
                        {
                            if let Some(id) = m["id"].as_str().filter(|s| snowflake(s)) {
                                parent = Some(id.into());
                                break;
                            }
                        }
                    }
                    if parent.is_some() || messages.len() < 100 {
                        break;
                    }
                    let Some(last) = messages
                        .last()
                        .and_then(|m| m["id"].as_str())
                        .filter(|s| snowflake(s))
                    else {
                        break;
                    };
                    before = format!("&before={last}");
                }
                if let Some(id) = &parent {
                    application.remember_parent(&row.confirmation, id).await?;
                }
            }
        }
        if row.delivery == DeliveryStatus::Sent {
            continue;
        }
        if row.delivery != DeliveryStatus::Pending {
            return Ok(());
        }
        if index > 0 && parent.is_none() {
            return Ok(());
        }
        let r = e.receipt().ok_or(Problem::App(invalid_data()))?;
        // Render before claiming: a rendering failure must leave the delivery pending.
        let mut payload = if index == 0 {
            ui::public_post(r, e.actor())?
        } else {
            ui::change_post(r, e.actor())?
        };
        if let (true, Some(id)) = (index > 0, parent.as_ref()) {
            let result = client::json_request(
                Method::Get,
                &format!("channels/{channel}/messages/{id}"),
                &token,
                None,
            )
            .await;
            match result {
                Ok((404, _)) => {} // Confirmed deletion: independent related notice retains E-number.
                Ok((200, _)) => {
                    payload["message_reference"] = json!({"message_id":id,"channel_id":channel,"guild_id":application.guild().to_string(),"fail_if_not_exists":true});
                    payload["allowed_mentions"]["replied_user"] = json!(false);
                }
                _ => return Ok(()),
            }
        }
        if !application
            .claim_event(&row.confirmation, record_id)
            .await?
        {
            return Ok(());
        }
        let result = client::json_request(
            Method::Post,
            &format!("channels/{channel}/messages"),
            &token,
            Some(&payload),
        )
        .await;
        let (sent, message) = match &result {
            Ok((status, body)) if (200..300).contains(status) => {
                (true, body["id"].as_str().filter(|s| snowflake(s)))
            }
            // A transport failure may have delivered: keep 'sending', never blindly retry.
            Err(_) => return Ok(()),
            _ => (false, None),
        };
        application
            .event_delivered(&row.confirmation, sent, message)
            .await?;
        if !sent {
            return Ok(());
        }
        if index == 0 {
            parent = message.map(str::to_owned);
        }
    }
    crate::discord::billing_delivery::deliver_requests(application, env).await?;
    Ok(())
}
