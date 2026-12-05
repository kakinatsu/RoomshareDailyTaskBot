use super::tables::PlanRow;
use crate::d1::number;
use crate::record::d1::D1Accounting;
use crate::record::{invalid, millis, read};
use roomshare_application::error::{AppError, SettlementError, StorageError};
use roomshare_application::ids::SessionId;
use roomshare_application::ledger::{Journal, LedgerEvent};
use roomshare_application::record::{delivery::PostOutcome, AppResult};
use roomshare_application::settlement::flow::{
    PlanMembers, PostStatus, SavedPlan, SettlementStore,
};
use roomshare_application::settlement::{Plan, Settlement};
use roomshare_domain::time::Timestamp;
use roomshare_domain::BookId;
use worker::wasm_bindgen::JsValue;
fn optional(v: Option<u64>) -> AppResult<JsValue> {
    Ok(v.map(number).transpose()?.unwrap_or(JsValue::NULL))
}
impl D1Accounting {
    pub async fn settled(&self, seq: u64) -> AppResult<bool> {
        Ok(self
            .sql(
                "SELECT seq FROM settlement_assignments WHERE guild=?1 AND seq=?2",
                &[self.g(), number(seq)?],
            )?
            .first::<u64>(Some("seq"))
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
            .is_some())
    }
    pub async fn settlement(&self, id: &str) -> AppResult<Option<Settlement>> {
        let tables = self.tables().await?;
        self.decode(&tables)?;
        tables
            .events
            .iter()
            .find(|e| e.confirmation == id && e.kind == "settlement_confirmed")
            .map(|e| tables.settlement(e))
            .transpose()
    }
}
impl SettlementStore for D1Accounting {
    fn book(&self) -> AppResult<BookId> {
        D1Accounting::book(self)
    }
    async fn members(&self) -> AppResult<PlanMembers> {
        let current = crate::member::d1::roster(&self.db, &self.guild).await?;
        if current.roster.is_empty() {
            return Err(AppError::Members(
                roomshare_application::error::MembersError::None,
            ));
        }
        Ok(PlanMembers {
            members: crate::member::accounting(&current.roster),
            version: current.version,
        })
    }
    async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        D1Accounting::events(self).await
    }
    async fn saved_plan(&self, id: &SessionId) -> AppResult<Option<SavedPlan>> {
        let tables = self.tables().await?;
        match tables
            .plans
            .iter()
            .find(|p| p.id == id.as_str() && p.actor == self.actor)
        {
            Some(_) => Ok(Some(tables.plan(id.as_str())?)),
            None => Ok(None),
        }
    }
    async fn put_plan(
        &self,
        id: &SessionId,
        plan: &Plan,
        roster_version: u64,
        expires: Timestamp,
    ) -> AppResult<()> {
        if self.saved_plan(id).await?.is_some() {
            return Ok(());
        }
        let (p, balances, transfers, targets) =
            PlanRow::encode(id, self.actor(), expires, roster_version, plan)?;
        let mut batch=vec![self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (COALESCE((SELECT MAX(roster_version) FROM accounting_member_changes WHERE guild=?1),0)=?2)",&[self.g(),number(roster_version)?])?,
            self.sql("INSERT INTO settlement_plans(guild,id,actor,expires,status,rule_version,through_seq,previous_seq,previous_at,latest_expense_at,roster_version) VALUES(?1,?2,?3,?4,'pending',?5,?6,?7,?8,?9,?10)",&[self.g(),id.as_str().into(),self.a(),number(p.expires)?,number(u64::from(p.rule_version))?,number(p.through_seq)?,optional(p.previous_seq)?,optional(p.previous_at)?,optional(p.latest_expense_at)?,number(p.roster_version)?])?];
        for b in balances {
            batch.push(self.sql("INSERT INTO plan_balances(guild,plan,member,position,name,discord_user_id,active,before_position,before_n,before_d,carry_position,carry_n,carry_d) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",&[self.g(),id.as_str().into(),number(b.member)?,number(b.position)?,b.name.into(),b.discord_user_id.map(Into::into).unwrap_or(JsValue::NULL),number(u64::from(b.active))?,optional(b.before_position)?,b.before_n.map(Into::into).unwrap_or(JsValue::NULL),b.before_d.map(Into::into).unwrap_or(JsValue::NULL),optional(b.carry_position)?,b.carry_n.map(Into::into).unwrap_or(JsValue::NULL),b.carry_d.map(Into::into).unwrap_or(JsValue::NULL)])?);
        }
        for t in transfers {
            batch.push(self.sql("INSERT INTO plan_transfers(guild,plan,position,sender,receiver,amount) VALUES(?1,?2,?3,?4,?5,?6)",&[self.g(),id.as_str().into(),number(t.position)?,number(t.sender)?,number(t.receiver)?,t.amount.into()])?);
        }
        for t in targets {
            batch.push(self.sql(
                "INSERT INTO plan_targets(guild,plan,seq,position) VALUES(?1,?2,?3,?4)",
                &[
                    self.g(),
                    id.as_str().into(),
                    number(t.seq)?,
                    number(t.position)?,
                ],
            )?);
        }
        match self.db.batch(batch).await {
            Ok(_) => Ok(()),
            Err(e)
                if e.to_string()
                    .contains("NOT NULL constraint failed: write_guards.ok") =>
            {
                Err(AppError::Settlement(SettlementError::Stale))
            }
            Err(_) => {
                if self.saved_plan(id).await?.is_some() {
                    Ok(())
                } else {
                    Err(AppError::Storage(StorageError::WriteUnknown))
                }
            }
        }
    }
    async fn settlement(&self, id: &SessionId) -> AppResult<Option<Settlement>> {
        D1Accounting::settlement(self, id.as_str()).await
    }
    async fn discard(&self, id: &SessionId) -> AppResult<()> {
        self.sql("UPDATE settlement_plans SET status='discarded' WHERE guild=?1 AND id=?2 AND actor=?3 AND status='pending'",&[self.g(),id.as_str().into(),self.a()])?.run().await.map_err(|_|AppError::Storage(StorageError::WriteUnknown))?;
        Ok(())
    }
    async fn commit(&self, id: &SessionId, at: Timestamp) -> AppResult<bool> {
        for _ in 0..8 {
            let tables = self.tables().await?;
            if tables.settlements.iter().any(|s| s.plan == id.as_str()) {
                return Ok(true);
            }
            let p = read(
                tables
                    .plans
                    .iter()
                    .find(|p| p.id == id.as_str() && p.actor == self.actor),
            )?;
            let events = self.decode(&tables)?;
            let journal = Journal::new(&events);
            let seq = journal.next_seq()?.get();
            let no = journal.next_settlement_no()?;
            let batch=vec![
                self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM settlement_plans WHERE guild=?1 AND id=?2 AND actor=?3 AND status='pending' AND expires>?4) AND COALESCE((SELECT MAX(seq) FROM ledger_events WHERE guild=?1),0)=?5 AND COALESCE((SELECT MAX(roster_version) FROM accounting_member_changes WHERE guild=?1),0)=?6)",&[self.g(),id.as_str().into(),self.a(),number(millis(at)?)?,number(p.through_seq)?,number(p.roster_version)?])?,
                self.sql("INSERT INTO ledger_events(guild,seq,kind,actor,at,confirmation) VALUES(?1,?2,'settlement_confirmed',?3,?4,?5)",&[self.g(),number(seq)?,self.a(),number(millis(at)?)?,id.as_str().into()])?,
                self.sql("INSERT INTO settlements(guild,no,seq,plan) VALUES(?1,?2,?3,?4)",&[self.g(),number(no)?,number(seq)?,id.as_str().into()])?,
                self.sql("INSERT INTO settlement_assignments(guild,seq,settlement) SELECT guild,seq,?1 FROM plan_targets WHERE guild=?2 AND plan=?3",&[number(no)?,self.g(),id.as_str().into()])?,
                self.sql("INSERT INTO ledger_posts(guild,seq,status) VALUES(?1,?2,'pending')",&[self.g(),number(seq)?])?,
                self.sql("UPDATE settlement_plans SET status='committed',committed_at=?1 WHERE guild=?2 AND id=?3 AND actor=?4",&[number(millis(at)?)?,self.g(),id.as_str().into(),self.a()])?];
            match self.db.batch(batch).await {
                Ok(_) => return Ok(true),
                Err(e)
                    if e.to_string()
                        .contains("NOT NULL constraint failed: write_guards.ok") =>
                {
                    return Ok(false)
                }
                Err(e) if crate::d1::retryable(&e.to_string()) => continue,
                Err(_) => return Ok(false),
            }
        }
        Ok(false)
    }
    async fn post_status(&self, id: &SessionId) -> AppResult<PostStatus> {
        let status=self.sql("SELECT p.status FROM ledger_posts p JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE e.guild=?1 AND e.confirmation=?2 AND e.kind='settlement_confirmed'",&[self.g(),id.as_str().into()])?.first::<String>(Some("status")).await.map_err(|_|AppError::Storage(StorageError::ReadFailed))?.ok_or_else(invalid)?;
        match status.as_str() {
            "pending" => Ok(PostStatus::Pending),
            "sending" => Ok(PostStatus::Sending),
            "sent" => Ok(PostStatus::Sent),
            "failed" => Ok(PostStatus::Failed),
            _ => Err(invalid()),
        }
    }
    async fn claim_post(&self, id: &SessionId) -> AppResult<bool> {
        Ok(self.sql("UPDATE ledger_posts SET status='sending' WHERE guild=?1 AND seq=(SELECT seq FROM ledger_events WHERE guild=?1 AND confirmation=?2 AND kind='settlement_confirmed') AND status='pending' RETURNING seq",&[self.g(),id.as_str().into()])?.first::<u64>(Some("seq")).await.map_err(|_|AppError::Storage(StorageError::WriteUnknown))?.is_some())
    }
    async fn posted(&self, id: &SessionId, message: Option<&str>) -> AppResult<()> {
        let outcome = if message.is_some() {
            PostOutcome::Sent
        } else {
            PostOutcome::Failed
        };
        self.persist_event_delivery(id.as_str(), outcome, message)
            .await
    }
}
