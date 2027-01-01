use crate::clock;
use crate::discord::{
    accounting_channel::{accepted_if_2xx, AccountingChannel},
    client,
};
use roomshare_application::billing::{delivery::BillingRequestStore, BillingStore};
use roomshare_application::error::{invalid_data, AppError, StorageError};
use roomshare_application::ids::{GuildId, MessageId};
use roomshare_application::post::{is_late, Occasion};
use roomshare_application::record::delivery::{PostOutcome, RecordPostStore, RecordPublisher};
use roomshare_application::record::query::AccountingReadStore;
use roomshare_application::record::Delivery as DeliveryStatus;
use roomshare_domain::ledger::RecordKey;
use roomshare_presentation::delivery::posted_late;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record as ui;
use worker::Env;

pub(crate) struct Delivery<'a, S> {
    pub(crate) store: &'a S,
    pub(crate) guild: GuildId,
    pub(crate) env: &'a Env,
}

impl<S: RecordPostStore + AccountingReadStore + BillingStore + BillingRequestStore> RecordPublisher
    for Delivery<'_, S>
{
    type Error = Problem;

    async fn check_posting(&self) -> UiResult<()> {
        Ok(client::check_posting(self.env).await?)
    }

    async fn publish(&self, record: &RecordKey) -> UiResult<()> {
        deliver_record(self.store, self.guild, record, self.env, Occasion::Asked).await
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
    occasion: Occasion,
) -> UiResult<()> {
    let now = clock::instant(clock::now())?;
    let channel = AccountingChannel::from_env(env)?;
    let events = store.events().await?;
    let rows = store.deliveries(record_id).await?;
    let mut parent = ParentPost::NotSent;
    for (index, row) in rows.iter().enumerate() {
        let e = events
            .iter()
            .find(|e| e.seq() == row.event_seq)
            .ok_or(Problem::App(AppError::Storage(StorageError::InvalidData)))?;
        if row.state.delivery == DeliveryStatus::Sent {
            if index == 0 {
                parent = ParentPost::sent(row.message_id);
            }
            continue;
        }
        let Some(claim) = row.state.claim(now, occasion) else {
            return Ok(());
        };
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
        let payload = if index == 0 {
            ui::public_post(r, e.actor())?
        } else {
            ui::change_post(r, e.actor())?
        };
        let payload = if is_late(r.at, now) {
            posted_late(payload)
        } else {
            payload
        };
        let payload = match reply_to {
            Some(parent) => match channel.reply_to(guild, parent, payload).await {
                Some(reply) => reply,
                None => return Ok(()),
            },
            None => payload,
        };
        if !store
            .claim_event(&row.confirmation, record_id, &claim)
            .await?
        {
            return Ok(());
        }
        let outcome = match channel.post(&payload).await {
            Ok((status, body)) => accepted_if_2xx(status, &body),
            // 届いたか分からない。送信中のまま残し、時間を置いて送り直す。
            Err(_error) => return Ok(()),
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
