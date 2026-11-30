//! Native Worker 試験の行と本文の DTO。D1 には保存しない。
use super::entry_kind;
use crate::record::{fixtures::receipt_from_json, invalid, read};
use crate::settlement::fixtures::settlement_from_json;
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::record::AppResult;
use roomshare_domain::ledger::{EntryKind, RecordNo};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventRow {
    pub guild: String,
    pub seq: u64,
    /// 記録の内部の名前（表示の E-n・A-n やイベントの番号とは別）。精算なら `None`。
    pub record_id: Option<String>,
    /// 記録の番号（E-n・A-n の n）。精算なら `None`。
    pub record_no: Option<u64>,
    pub confirmation: String,
    pub actor: String,
    pub kind: String,
    pub recorded_at: u64,
    pub occurred_at: u64,
    pub body: String,
}

impl EventRow {
    /// 行を読む。列と本文が食い違えば誤り。
    pub fn decode(&self) -> AppResult<LedgerEvent> {
        let kind = read(entry_kind(&self.kind))?;
        let seq = read(EventSeq::new(self.seq))?;
        if self.occurred_at != self.recorded_at {
            return Err(invalid());
        }
        match kind {
            EntryKind::SettlementConfirmed => {
                let s = settlement_from_json(&self.body)?;
                if self.record_id.is_some()
                    || self.record_no.is_some()
                    || s.actor.to_string() != self.actor
                    || s.at.as_unix_millis() != Some(self.recorded_at)
                    || s.confirmation.as_str() != self.confirmation
                {
                    return Err(invalid());
                }
                LedgerEvent::of_settlement(seq, s)
            }
            EntryKind::Record(..) => {
                let r = receipt_from_json(&self.body)?;
                if self.record_no.is_none()
                    || r.no().map(RecordNo::get) != self.record_no
                    || self.record_id.as_deref() != Some(r.record().as_str())
                    || r.confirmation.as_str() != self.confirmation
                    || r.at.as_unix_millis() != Some(self.recorded_at)
                    || kind != EntryKind::Record(r.family(), r.step())
                {
                    return Err(invalid());
                }
                LedgerEvent::of_record(
                    seq,
                    if self.actor == "recurring" {
                        roomshare_domain::Actor::Recurring
                    } else {
                        roomshare_domain::Actor::Member(read(DiscordUserId::parse(&self.actor))?)
                    },
                    r,
                )
            }
        }
    }
}

/// サーバー `guild` の台帳の行の並びを読む。ほかのサーバーの行が混じっていれば誤り。
pub fn decode(guild: &str, rows: &[EventRow]) -> AppResult<Vec<LedgerEvent>> {
    rows.iter()
        .map(|row| {
            if row.guild != guild {
                return Err(invalid());
            }
            row.decode()
        })
        .collect()
}
