use crate::d1::{clock, number};
use crate::ledger::{
    kind_name,
    tables::{EventRow, PostRow, RecordRow, Tables},
};
use crate::record::tables::*;
use crate::record::{self as stored, invalid, json, millis, parse, read};
use roomshare_application::billing::entry::Target;
use roomshare_application::billing::{BillingRule, BillingSkip, BillingStore};
use roomshare_application::error::{
    AppError, ChangeError, FormError, MembersError, SettlementError, StorageError,
};
use roomshare_application::ids::{ConfirmationId, GuildId, RequestKey, SessionId};
use roomshare_application::ledger::{self, Journal, LedgerEvent};
use roomshare_application::post::{Claim, UnsentPost};
use roomshare_application::record::delivery::{PostOutcome, PublicPost, RecordPostStore};
use roomshare_application::record::entry::{EntryStore, MembersVersion, Premise};
use roomshare_application::record::query::AccountingReadStore;
use roomshare_application::record::{
    AppResult, Change, Member, Preview, ReasonInput, Receipt, Reference, ReferenceTarget,
};
use roomshare_dialogue::draft::{ConfirmationStatus, DraftGuard};
use roomshare_dialogue::record::flow::{History, Lookup, Operation, RecordStore};
use roomshare_dialogue::record::{Confirmation, Draft, Drafts, FormSession, Workspace};
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::{Actor, BookId};
use serde::{de::DeserializeOwned, Deserialize};
use worker::wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement};

// 後ろに AND で条件を足せるように、WHERE の条件で終える。
const CONFIRMATIONS: &str = "SELECT c.id,c.actor,c.kind,c.family,c.draft_id,c.revision,c.record_key,c.expires,c.status,b.rule AS billing_rule,b.month AS billing_month,r.interval_months AS billing_interval FROM accounting_confirmations c LEFT JOIN billing_record_confirmations b ON b.guild=c.guild AND b.confirmation=c.id LEFT JOIN billing_rules r ON r.guild=b.guild AND r.no=b.rule WHERE c.guild=?1";
const EXPENSES: &str = "SELECT e.confirmation,e.title,e.description,e.expense_date,e.amount,e.payer,COALESCE(n.name,e.payer_name) AS payer_name,e.split FROM expense_versions e LEFT JOIN billing_record_names n ON n.guild=e.guild AND n.confirmation=e.confirmation AND n.member=e.payer WHERE e.guild=?1";
const PEOPLE: &str = "SELECT p.confirmation,p.member,p.position,COALESCE(n.name,p.name) AS name FROM expense_people p LEFT JOIN billing_record_names n ON n.guild=p.guild AND n.confirmation=p.confirmation AND n.member=p.member WHERE p.guild=?1";
const SHARES: &str = "SELECT p.confirmation,p.member,p.position,COALESCE(n.name,p.name) AS name,p.weight_n,p.weight_d,p.amount,p.share_n,p.share_d FROM expense_shares p LEFT JOIN billing_record_names n ON n.guild=p.guild AND n.confirmation=p.confirmation AND n.member=p.member WHERE p.guild=?1";
const ADJUSTMENTS: &str = "SELECT confirmation,increase,increase_name,decrease,decrease_name,amount,reason,reference_seq FROM adjustment_versions WHERE guild=?1";
const CHANGES: &str = "SELECT confirmation,record,previous_seq,reason_preset,reason_text,settled FROM record_changes WHERE guild=?1";

pub struct D1Accounting {
    pub(crate) db: D1Database,
    pub(crate) guild: String,
    pub(crate) actor: String,
    guild_id: GuildId,
    actor_id: DiscordUserId,
}
#[derive(Deserialize)]
struct RequestRow {
    replaced_draft_id: Option<String>,
    replaced_revision: Option<u64>,
    draft: Option<String>,
}
impl RequestRow {
    fn guard(&self) -> AppResult<DraftGuard> {
        stored::DraftGuardBody {
            draft_id: read(self.replaced_draft_id.clone())?,
            revision: read(self.replaced_revision)?,
        }
        .decode()
    }
    fn draft(&self, events: &[LedgerEvent]) -> AppResult<Option<Draft>> {
        let row: DraftRow = parse(read(self.draft.as_deref())?)?;
        row.draft(events)
    }
    fn requires_history(&self) -> AppResult<bool> {
        match self.draft.as_deref() {
            Some(d) => parse::<DraftRow>(d)?.requires_history(),
            None => Ok(false),
        }
    }
}
fn take<T: DeserializeOwned>(
    rows: &mut impl Iterator<Item = worker::D1Result>,
) -> AppResult<Vec<T>> {
    read(rows.next())?.results().map_err(|_| invalid())
}
fn null<T: Into<JsValue>>(v: Option<T>) -> JsValue {
    v.map(Into::into).unwrap_or(JsValue::NULL)
}
impl D1Accounting {
    pub fn new(db: D1Database, guild: GuildId, actor: DiscordUserId) -> Self {
        Self {
            db,
            guild: guild.to_string(),
            actor: actor.to_string(),
            guild_id: guild,
            actor_id: actor,
        }
    }
    pub fn actor(&self) -> DiscordUserId {
        self.actor_id
    }
    pub fn guild(&self) -> GuildId {
        self.guild_id
    }
    pub(crate) fn g(&self) -> JsValue {
        self.guild.as_str().into()
    }
    pub(crate) fn a(&self) -> JsValue {
        self.actor.as_str().into()
    }
    pub(crate) fn sql(&self, sql: &str, values: &[JsValue]) -> AppResult<D1PreparedStatement> {
        self.db
            .prepare(sql)
            .bind(values)
            .map_err(|_| AppError::Storage(StorageError::WriteStartFailed))
    }
    pub fn book(&self) -> AppResult<BookId> {
        BookId::parse(&self.guild).map_err(|_| invalid())
    }
    pub(crate) async fn tables(&self) -> AppResult<Tables> {
        // batch の読み取りは同じスナップショットを使う。人や版の件数で問い合わせ回数を増やさない。
        let queries=["SELECT seq,kind,actor,at,confirmation,record FROM ledger_events WHERE guild=?1 ORDER BY seq",
            "SELECT r.record,r.family,r.no,b.rule AS billing_rule,b.month AS billing_month,v.interval_months AS billing_interval FROM ledger_records r LEFT JOIN billing_occurrence_records b ON b.guild=r.guild AND b.record=r.record LEFT JOIN billing_rules v ON v.guild=b.guild AND v.no=b.rule WHERE r.guild=?1",
            CONFIRMATIONS,
            EXPENSES,
            PEOPLE,
            SHARES,
            ADJUSTMENTS,
            CHANGES,
            "SELECT id,actor,expires,status,rule_version,through_seq,previous_seq,previous_at,latest_expense_at,roster_version,committed_at FROM settlement_plans WHERE guild=?1",
            "SELECT plan,member,position,name,discord_user_id,active,before_position,before_n,before_d,carry_position,carry_n,carry_d FROM plan_balances WHERE guild=?1",
            "SELECT plan,position,sender,receiver,amount FROM plan_transfers WHERE guild=?1",
            "SELECT plan,seq,position FROM plan_targets WHERE guild=?1",
            "SELECT no,seq,plan FROM settlements WHERE guild=?1",
            "SELECT seq,status,message_id FROM ledger_posts WHERE guild=?1"];
        let statements = queries
            .into_iter()
            .map(|q| self.sql(q, &[self.g()]))
            .collect::<AppResult<_>>()?;
        let rows = self
            .db
            .batch(statements)
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?;
        let mut rows = rows.into_iter();
        Ok(Tables {
            events: take::<EventRow>(&mut rows)?,
            records: take::<RecordRow>(&mut rows)?,
            confirmations: take(&mut rows)?,
            expenses: take(&mut rows)?,
            people: take(&mut rows)?,
            shares: take(&mut rows)?,
            adjustments: take(&mut rows)?,
            changes: take(&mut rows)?,
            plans: take(&mut rows)?,
            balances: take(&mut rows)?,
            transfers: take(&mut rows)?,
            targets: take(&mut rows)?,
            settlements: take(&mut rows)?,
            posts: take::<PostRow>(&mut rows)?,
        })
    }
    /// 履歴の要らない下書きの保存に使う行。操作した人の確認の一覧と、`active` の確認の内容だけを読む。
    async fn draft_tables(&self, active: &DraftRow) -> AppResult<Tables> {
        let mut statements = vec![self.sql(
            &format!("{CONFIRMATIONS} AND c.actor=?2"),
            &[self.g(), self.a()],
        )?];
        if let Some(id) = &active.confirmation {
            for query in [
                format!("{EXPENSES} AND e.confirmation=?2"),
                format!("{PEOPLE} AND p.confirmation=?2"),
                format!("{SHARES} AND p.confirmation=?2"),
                format!("{ADJUSTMENTS} AND confirmation=?2"),
                format!("{CHANGES} AND confirmation=?2"),
            ] {
                statements.push(self.sql(&query, &[self.g(), id.as_str().into()])?);
            }
        }
        let mut rows = self
            .db
            .batch(statements)
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
            .into_iter();
        let mut tables = Tables {
            confirmations: take(&mut rows)?,
            ..Tables::default()
        };
        if active.confirmation.is_some() {
            tables.expenses = take(&mut rows)?;
            tables.people = take(&mut rows)?;
            tables.shares = take(&mut rows)?;
            tables.adjustments = take(&mut rows)?;
            tables.changes = take(&mut rows)?;
        }
        Ok(tables)
    }
    pub(crate) fn decode(&self, tables: &Tables) -> AppResult<Vec<LedgerEvent>> {
        let events = tables.decode()?;
        ledger::replay(&self.book()?, &ledger::recorded_members(&events), &events)?;
        Ok(events)
    }
    pub async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        self.decode(&self.tables().await?)
    }
    pub(crate) async fn persist_event_delivery(
        &self,
        id: &str,
        outcome: PostOutcome,
    ) -> AppResult<()> {
        let (status, message) = super::post_outcome_fields(outcome);
        self.sql("UPDATE ledger_posts SET status=?1,message_id=?2 WHERE guild=?3 AND seq=(SELECT seq FROM ledger_events WHERE guild=?3 AND confirmation=?4) AND status='sending'",&[status.into(),null(message.as_deref()),self.g(),id.into()])?.run().await.map_err(|_|AppError::Storage(StorageError::WriteUnknown))?;
        Ok(())
    }
    async fn read_receipt(&self, id: &str) -> AppResult<Option<Receipt>> {
        Ok(self
            .events()
            .await?
            .into_iter()
            .find(|e| e.actor() == Actor::Member(self.actor_id) && e.confirmation() == id)
            .and_then(|e| e.receipt().cloned()))
    }
    /// 操作した人が確認 `id` で記録した受領。ほかの人の確認なら誤り。
    fn own_receipt(
        &self,
        events: &[LedgerEvent],
        id: &ConfirmationId,
    ) -> AppResult<Option<Receipt>> {
        let Some(event) = events.iter().find(|e| e.confirmation() == id.as_str()) else {
            return Ok(None);
        };
        if event.actor() != Actor::Member(self.actor_id) {
            return Err(AppError::Form(FormError::AlreadySubmitted));
        }
        event
            .receipt()
            .cloned()
            .map(Some)
            .ok_or(AppError::Form(FormError::AlreadySubmitted))
    }
    async fn active_row(&self) -> AppResult<DraftRow> {
        let row = self.sql("SELECT version,draft_id,revision,edited_at,form,change_record,change_previous_seq,change_intent,change_settled,confirmation FROM accounting_drafts WHERE guild=?1 AND actor=?2",&[self.g(),self.a()])?.first::<DraftRow>(None).await.map_err(|_|AppError::Storage(StorageError::ReadFailed))?.unwrap_or(DraftRow::encode(0,None,None)?);
        Ok(row)
    }
    async fn active(&self) -> AppResult<DraftRow> {
        let row = self.active_row().await?;
        if row
            .form
            .as_deref()
            .map(parse::<serde_json::Value>)
            .transpose()?
            .is_some_and(|f| f.get("billing").is_some())
        {
            if row
                .edited_at
                .and_then(roomshare_domain::time::Timestamp::from_unix_millis)
                .and_then(|t| t.checked_add(roomshare_dialogue::draft::DRAFT_LIFETIME))
                .is_some_and(|until| clock().is_ok_and(|now| now < until))
            {
                return Err(AppError::Draft(
                    roomshare_application::error::DraftError::AlreadyExists,
                ));
            }
            return DraftRow::encode(row.version, None, None);
        }
        Ok(row)
    }
    async fn operation_row(&self, id: &str) -> AppResult<Option<ConfirmationRow>> {
        self.sql("SELECT id,actor,kind,family,draft_id,revision,record_key,expires,status FROM accounting_confirmations WHERE guild=?1 AND actor=?2 AND id=?3",&[self.g(),self.a(),id.into()])?.first::<ConfirmationRow>(None).await.map_err(|_|AppError::Storage(StorageError::ReadFailed))
    }
    async fn request(&self, kind: &str, id: &RequestKey) -> AppResult<Option<RequestRow>> {
        self.sql("SELECT replaced_draft_id,replaced_revision,draft FROM draft_requests WHERE guild=?1 AND actor=?2 AND kind=?3 AND request=?4",&[self.g(),self.a(),kind.into(),id.as_str().into()])?.first::<RequestRow>(None).await.map_err(|_|AppError::Storage(StorageError::ReadFailed))
    }
    async fn lookup_requires_history(&self, lookup: Lookup<'_>) -> AppResult<bool> {
        let request = match lookup {
            Lookup::Confirm(_) => return Ok(true),
            Lookup::None | Lookup::Discard(_) => return Ok(false),
            Lookup::Adopt(id) => self.request("adopt", id).await?,
            Lookup::Replace(id) => self.request("replace", id).await?,
        };
        request.map_or(Ok(false), |r| r.requires_history())
    }
    async fn hydrate(
        &self,
        active: &DraftRow,
        lookup: Lookup<'_>,
        tables: &Tables,
        events: &[LedgerEvent],
    ) -> AppResult<Workspace> {
        let mut w = Workspace::restore(active.draft(events)?);
        if let Some(id) = &active.confirmation {
            let c = read(
                tables
                    .confirmations
                    .iter()
                    .find(|c| &c.id == id && c.actor == self.actor),
            )?;
            if c.status == "pending" {
                w.restore_confirmation(tables.confirmation(id, events)?);
            }
        }
        match lookup {
            Lookup::None => {}
            Lookup::Adopt(id) => {
                if let Some(r) = self.request("adopt", id).await? {
                    w.restore_adopted(id.clone(), read(r.draft(events)?)?);
                }
            }
            Lookup::Discard(id) => {
                if let Some(r) = self.request("discard", id).await? {
                    w.restore_discarded(id.clone(), r.guard()?);
                }
            }
            Lookup::Replace(id) => {
                if let Some(r) = self.request("replace", id).await? {
                    w.restore_replacement(id.clone(), r.guard()?, read(r.draft(events)?)?);
                }
            }
            Lookup::Confirm(id) => {
                if let Some(r) = events
                    .iter()
                    .find(|e| e.actor() == Actor::Member(self.actor_id) && e.confirmation() == id)
                    .and_then(LedgerEvent::receipt)
                {
                    w.restore_receipt(
                        read(ConfirmationId::restore(id))?,
                        read(tables.confirmations.iter().find(|c| c.id == id))?.guard()?,
                        r.clone(),
                    );
                }
                if tables
                    .confirmations
                    .iter()
                    .any(|c| c.id == id && c.actor == self.actor && c.status == "pending")
                {
                    w.restore_confirmation(tables.confirmation(id, events)?);
                }
            }
        }
        Ok(w)
    }
    fn confirmation_statements(&self, c: &Confirmation) -> AppResult<Vec<D1PreparedStatement>> {
        let id = c.id().as_str();
        let kind = c.target().map_or("register", |t| intent_code(t.intent));
        let status = match c.status() {
            ConfirmationStatus::Pending => "pending",
            ConfirmationStatus::Failed => "failed",
        };
        let mut batch=vec![self.sql("INSERT INTO accounting_confirmations(guild,id,actor,kind,family,draft_id,revision,record_key,expires,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",&[self.g(),id.into(),self.a(),kind.into(),family_code(c.preview().family()).into(),c.guard().draft().as_str().into(),number(c.guard().revision().get())?,null(c.record_key().map(|k|k.as_str())),number(millis(c.expires())?)?,status.into()])?];
        if let Some(o) = c.recurring().filter(|_| c.target().is_none()) {
            batch.push(self.sql("INSERT INTO billing_record_confirmations(guild,confirmation,rule,month) VALUES(?1,?2,?3,?4)", &[self.g(),id.into(),number(o.rule.get())?,o.month.to_string().into()])?);
        }
        batch.extend(self.content_statements(id, c.preview(), c.target())?);
        Ok(batch)
    }
    /// 確認 `id` の内容。訂正・取消なら、その対象と理由も書く。
    fn content_statements(
        &self,
        id: &str,
        preview: &Preview,
        change: Option<&Change>,
    ) -> AppResult<Vec<D1PreparedStatement>> {
        let mut batch = match preview {
            Preview::Expense { .. } => self.expense_statements(id, preview)?,
            Preview::Adjustment { .. } => {
                let a = AdjustmentRow::encode(id, preview)?;
                vec![self.sql("INSERT INTO adjustment_versions(guild,confirmation,increase,increase_name,decrease,decrease_name,amount,reason,reference_seq) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",&[self.g(),id.into(),number(a.increase)?,a.increase_name.into(),number(a.decrease)?,a.decrease_name.into(),a.amount.into(),a.reason.into(),a.reference_seq.map(number).transpose()?.unwrap_or(JsValue::NULL)])?]
            }
        };
        if let Some(change) = change {
            let ch = ChangeRow::encode(id, change);
            batch.push(self.sql("INSERT INTO record_changes(guild,confirmation,record,previous_seq,reason_preset,reason_text,settled) VALUES(?1,?2,?3,?4,?5,?6,?7)",&[self.g(),id.into(),ch.record.into(),number(ch.previous_seq)?,null(ch.reason_preset),ch.reason_text.into(),number(u64::from(ch.settled))?])?);
        }
        Ok(batch)
    }
    /// 台帳の末尾に1件を書き、その公開投稿を予約する。訂正・取消では、対象の版と精算の状態が
    /// 読んだときのままであることも条件にする。
    pub(crate) fn event_statements(
        &self,
        event: &LedgerEvent,
    ) -> AppResult<Vec<D1PreparedStatement>> {
        let receipt = read(event.receipt())?;
        let record = receipt.record().as_str();
        let seq = number(event.seq().get())?;
        let mut batch = vec![match receipt.change() {
            Some(change) => self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT ((SELECT MAX(seq) FROM ledger_events WHERE guild=?1 AND record=?2)=?3 AND EXISTS(SELECT 1 FROM settlement_assignments WHERE guild=?1 AND seq=?4)=?5)",&[self.g(),record.into(),number(change.previous.get())?,number(change.original.get())?,number(u64::from(change.settled))?])?,
            None => self.sql(
                "INSERT INTO ledger_records(guild,record,family,no) VALUES(?1,?2,?3,?4)",
                &[
                    self.g(),
                    record.into(),
                    family_code(receipt.family()).into(),
                    number(read(receipt.no())?.get())?,
                ],
            )?,
        }];
        let actor = match event.actor() {
            Actor::Member(id) => id.to_string(),
            Actor::Recurring => "recurring".into(),
        };
        batch.push(self.sql("INSERT INTO ledger_events(guild,seq,kind,actor,at,confirmation,record) VALUES(?1,?2,?3,?4,?5,?6,?7)",&[self.g(),seq.clone(),kind_name(event.kind()).into(),actor.into(),number(millis(receipt.at)?)?,event.confirmation().into(),record.into()])?);
        batch.push(self.sql(
            "INSERT INTO ledger_posts(guild,seq,status) VALUES(?1,?2,'pending')",
            &[self.g(), seq],
        )?);
        Ok(batch)
    }
    fn request_statement(
        &self,
        kind: &str,
        id: &RequestKey,
        replaced: Option<&DraftGuard>,
        draft: Option<&Draft>,
    ) -> AppResult<D1PreparedStatement> {
        let body = draft
            .map(|d| json(&DraftRow::encode(0, Some(d), None)?))
            .transpose()?;
        self.sql("INSERT OR IGNORE INTO draft_requests(guild,actor,kind,request,replaced_draft_id,replaced_revision,draft) VALUES(?1,?2,?3,?4,?5,?6,?7)",&[self.g(),self.a(),kind.into(),id.as_str().into(),null(replaced.map(|g|g.draft().as_str())),replaced.map(|g|number(g.revision().get())).transpose()?.unwrap_or(JsValue::NULL),null(body)])
    }
    async fn write_drafts<T>(
        &self,
        lookup: Lookup<'_>,
        mut f: impl FnMut(&mut Drafts) -> AppResult<T>,
    ) -> AppResult<T> {
        self.sql(
            "INSERT OR IGNORE INTO accounting_drafts(guild,actor,version) VALUES(?1,?2,0)",
            &[self.g(), self.a()],
        )?
        .run()
        .await
        .map_err(|_| AppError::Storage(StorageError::WriteUnknown))?;
        for _ in 0..8 {
            let mut preserved = self.active_row().await?;
            let is_billing = preserved
                .form
                .as_deref()
                .map(parse::<serde_json::Value>)
                .transpose()?
                .is_some_and(|f| f.get("billing").is_some());
            let cancellation = match lookup {
                Lookup::Confirm(id) => self
                    .operation_row(id)
                    .await?
                    .is_some_and(|c| c.kind == "cancel"),
                Lookup::None | Lookup::Adopt(_) | Lookup::Discard(_) | Lookup::Replace(_) => false,
            };
            let preserve = is_billing && cancellation;
            let active = if preserve {
                DraftRow::encode(preserved.version, None, None)?
            } else {
                self.active().await?
            };
            let requires_history =
                active.requires_history()? || self.lookup_requires_history(lookup).await?;
            let (tables, events) = if requires_history {
                let tables = self.tables().await?;
                let events = self.decode(&tables)?;
                (tables, events)
            } else {
                (self.draft_tables(&active).await?, vec![])
            };
            let old = self.hydrate(&active, lookup, &tables, &events).await?;
            let mut state = Drafts::from(old.clone());
            let result = f(&mut state);
            let w = state.workspace();
            if *w == old {
                return result;
            }
            // 記帳は全履歴に続けて書く。読んでいなければ進めない。
            if !requires_history && w.receipts().next().is_some() {
                return Err(invalid());
            }
            let next = if preserve {
                preserved.version = active.version.checked_add(1).ok_or_else(invalid)?;
                preserved
            } else {
                DraftRow::encode(
                    active.version.checked_add(1).ok_or_else(invalid)?,
                    w.draft(),
                    state.active_confirmation(clock()?),
                )?
            };
            let mut batch=vec![self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM accounting_drafts WHERE guild=?1 AND actor=?2 AND version=?3))",&[self.g(),self.a(),number(active.version)?])?];
            for c in w.confirmations() {
                if !tables.confirmations.iter().any(|r| r.id == c.id().as_str()) {
                    batch.extend(self.confirmation_statements(c)?);
                } else if c.status() == ConfirmationStatus::Failed {
                    batch.push(self.sql("UPDATE accounting_confirmations SET status='failed' WHERE guild=?1 AND id=?2 AND actor=?3 AND status='pending'",&[self.g(),c.id().as_str().into(),self.a()])?);
                }
            }
            let mut current = events.clone();
            for (id, _, r) in w.receipts() {
                if tables.events.iter().any(|e| e.confirmation == id.as_str()) {
                    continue;
                }
                if let Some(o) = r.recurring.filter(|_| r.change().is_none()) {
                    let rule = read(
                        roomshare_application::billing::BillingStore::rules(self)
                            .await?
                            .into_iter()
                            .find(|rule| rule.no == o.rule),
                    )?;
                    let state = self.billing_state(o.rule, o.month).await?;
                    rule.registration(o.month, state).map_err(|_| {
                        AppError::Draft(roomshare_application::error::DraftError::Unavailable)
                    })?;
                    batch.push(self.pending_occurrence_guard(o, true)?);
                    // 確認の値は不変のまま残し、登録時の名前の写しを別表に固定する。
                    batch.push(self.sql("INSERT INTO billing_record_names(guild,confirmation,member,name) SELECT guild,?2,member_no,name FROM accounting_members WHERE guild=?1", &[self.g(),id.as_str().into()])?);
                }
                let event = Journal::new(&current).record(self.actor_id, r.clone())?;
                batch.push(self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM accounting_confirmations WHERE guild=?1 AND id=?2 AND actor=?3 AND status='pending' AND expires>?4))",&[self.g(),id.as_str().into(),self.a(),number(millis(r.at)?)?])?);
                batch.extend(self.event_statements(&event)?);
                if let Some(o) = r.recurring.filter(|_| r.change().is_none()) {
                    batch.push(self.sql("INSERT INTO billing_occurrence_records(guild,rule,month,record) VALUES(?1,?2,?3,?4)", &[self.g(),number(o.rule.get())?,o.month.to_string().into(),r.record().as_str().into()])?);
                }
                batch.push(self.sql("UPDATE accounting_confirmations SET status='committed' WHERE guild=?1 AND id=?2 AND actor=?3",&[self.g(),id.as_str().into(),self.a()])?);
                current.push(event);
            }
            for (id, d) in w.adopted() {
                batch.push(self.request_statement("adopt", id, None, Some(d))?);
            }
            for (id, g) in w.discarded() {
                batch.push(self.request_statement("discard", id, Some(g), None)?);
            }
            for (id, g, d) in w.replacements() {
                batch.push(self.request_statement("replace", id, Some(g), Some(d))?);
            }
            batch.push(self.sql("UPDATE accounting_confirmations SET status='invalid' WHERE guild=?1 AND actor=?2 AND kind!='cancel' AND status='pending' AND id IS NOT ?3",&[self.g(),self.a(),null(next.confirmation.clone())])?);
            batch.push(self.sql("UPDATE accounting_drafts SET version=?1,draft_id=?2,revision=?3,edited_at=?4,form=?5,change_record=?6,change_previous_seq=?7,change_intent=?8,change_settled=?9,confirmation=?10 WHERE guild=?11 AND actor=?12",&[number(next.version)?,null(next.draft_id),next.revision.map(number).transpose()?.unwrap_or(JsValue::NULL),next.edited_at.map(number).transpose()?.unwrap_or(JsValue::NULL),null(next.form),null(next.change_record),next.change_previous_seq.map(number).transpose()?.unwrap_or(JsValue::NULL),null(next.change_intent),next.change_settled.map(|v|number(u64::from(v))).transpose()?.unwrap_or(JsValue::NULL),null(next.confirmation),self.g(),self.a()])?);
            match self.db.batch(batch).await {
                Ok(_) => return result,
                Err(error) if crate::d1::retryable(&error.to_string()) => {
                    for (id, _, receipt) in w.receipts() {
                        if let Some(change) = receipt.change() {
                            if self.read_receipt(id.as_str()).await?.is_some() {
                                continue;
                            }
                            if self.settled(change.original.get()).await? != change.settled {
                                return Err(AppError::Settlement(SettlementError::ClosedChanged));
                            }
                        }
                    }
                    continue;
                }
                Err(_) => return Err(AppError::Storage(StorageError::WriteUnknown)),
            }
        }
        Err(AppError::Storage(StorageError::Conflict))
    }
}
pub struct Ledger {
    book: BookId,
    actor: DiscordUserId,
    events: Vec<LedgerEvent>,
}
impl History for Ledger {
    fn check_append(&self, r: &Receipt) -> AppResult<()> {
        ledger::check_adjustment_append(&self.book, self.actor, &self.events, r)
    }
    fn head(&self, r: &RecordKey) -> Option<EventSeq> {
        ledger::head_of(&self.events, r)
    }
}

/// 送る役を取る前に読んだ、最後に送ろうとした時刻。
pub(crate) fn seen(claim: &Claim) -> AppResult<JsValue> {
    Ok(match claim.seen() {
        Some(at) => number(millis(at)?)?,
        None => JsValue::NULL,
    })
}

impl RecordPostStore for D1Accounting {
    async fn deliveries(&self, record: &RecordKey) -> AppResult<Vec<PublicPost>> {
        self.sql("SELECT e.confirmation,p.seq,p.status,p.message_id,p.first_tried,p.tried FROM ledger_posts p JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE e.guild=?1 AND e.record=?2 ORDER BY p.seq",&[self.g(),record.as_str().into()])?.all().await.map_err(|_|AppError::Storage(StorageError::ReadFailed))?.results::<PublicPostRow>().map_err(|_|invalid())?.into_iter().map(PublicPostRow::decode).collect()
    }
    async fn unsent_posts(&self, since: Timestamp) -> AppResult<Vec<UnsentPost>> {
        self.sql("SELECT e.record,e.confirmation,p.status,p.first_tried,p.tried FROM ledger_posts p JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE p.guild=?1 AND p.status!='sent' AND e.at>=?2 ORDER BY p.seq",&[self.g(),number(millis(since)?)?])?.all().await.map_err(|_|AppError::Storage(StorageError::ReadFailed))?.results::<UnsentPostRow>().map_err(|_|invalid())?.into_iter().map(UnsentPostRow::decode).collect()
    }
    async fn claim_event(
        &self,
        id: &ConfirmationId,
        record: &RecordKey,
        claim: &Claim,
    ) -> AppResult<bool> {
        Ok(self.sql("UPDATE ledger_posts SET status='sending',first_tried=COALESCE(first_tried,?4),tried=?4 WHERE guild=?1 AND seq=(SELECT seq FROM ledger_events WHERE guild=?1 AND confirmation=?2 AND record=?3) AND status!='sent' AND tried IS ?5 AND NOT EXISTS(SELECT 1 FROM ledger_posts p JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE p.guild=?1 AND e.record=?3 AND p.seq<ledger_posts.seq AND p.status!='sent') RETURNING seq",&[self.g(),id.as_str().into(),record.as_str().into(),number(millis(claim.at())?)?,seen(claim)?])?.first::<u64>(Some("seq")).await.map_err(|_|AppError::Storage(StorageError::WriteUnknown))?.is_some())
    }
    async fn event_delivered(&self, id: &ConfirmationId, outcome: PostOutcome) -> AppResult<()> {
        self.persist_event_delivery(id.as_str(), outcome).await
    }
}

impl AccountingReadStore for D1Accounting {
    fn book(&self) -> AppResult<BookId> {
        D1Accounting::book(self)
    }

    async fn members(&self) -> AppResult<Vec<Member>> {
        RecordStore::members(self).await
    }

    async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        D1Accounting::events(self).await
    }

    async fn billing_skips(&self) -> AppResult<Vec<BillingSkip>> {
        D1Accounting::billing_skips(self).await
    }

    async fn billing_rules(&self) -> AppResult<Vec<BillingRule>> {
        BillingStore::rules(self).await
    }

    async fn billing_months(&self, rule: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        D1Accounting::billing_months(self, rule).await
    }
}

impl EntryStore for D1Accounting {
    async fn members_version(&self) -> AppResult<MembersVersion> {
        let current = crate::member::d1::roster(&self.db, &self.guild).await?;
        Ok(MembersVersion {
            version: current.version,
            members: crate::member::accounting(&current.roster),
        })
    }
    async fn recorded(&self, id: &ConfirmationId) -> AppResult<Option<Receipt>> {
        self.own_receipt(&self.events().await?, id)
    }
    async fn change_target(&self, record: &RecordKey, intent: ChangeIntent) -> AppResult<Change> {
        RecordStore::change_target(self, record, intent).await
    }
    async fn billing_target(
        &self,
        rule: BillingRuleNo,
        month: BillingMonth,
        now: Timestamp,
    ) -> AppResult<Option<Target>> {
        Target::read(self, rule, month, now).await
    }
    async fn record(&self, receipt: &Receipt, premise: &Premise) -> AppResult<Receipt> {
        let id = receipt.confirmation.as_str();
        for _ in 0..8 {
            let events = self.events().await?;
            if let Some(recorded) = self.own_receipt(&events, &receipt.confirmation)? {
                return Ok(recorded);
            }
            let event = Journal::new(&events).record(self.actor_id, receipt.clone())?;
            let mut batch = vec![
                self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT ((SELECT COALESCE(MAX(roster_version),0) FROM accounting_member_changes WHERE guild=?1)=?2)", &[self.g(),number(premise.members_version)?])?,
                self.sql("INSERT INTO accounting_confirmations(guild,id,actor,kind,family,draft_id,revision,record_key,expires,status) VALUES(?1,?2,?3,?4,?5,?2,1,?6,?7,'committed')",&[self.g(),id.into(),self.a(),receipt.change().map_or("register", |c| intent_code(c.intent)).into(),family_code(receipt.family()).into(),receipt.record().as_str().into(),number(millis(receipt.at)?)?])?,
            ];
            if let Some(seen) = &premise.occurrence {
                batch.extend(self.occurrence_statements(seen, receipt.at, false)?);
            }
            batch.extend(self.content_statements(id, &receipt.preview, receipt.change())?);
            batch.extend(self.event_statements(&event)?);
            if let Some(seen) = &premise.occurrence {
                batch.push(self.sql("INSERT INTO billing_occurrence_records(guild,rule,month,record) VALUES(?1,?2,?3,?4)", &[self.g(),number(seen.rule.get())?,seen.month.to_string().into(),receipt.record().as_str().into()])?);
            }
            match self.db.batch(batch).await {
                Ok(_) => return Ok(read(event.receipt())?.clone()),
                // 先に書いた記録と重なった。同じ操作なら、読み直すとその受領が見つかる。
                Err(error)
                    if crate::d1::retryable(&error.to_string())
                        || error
                            .to_string()
                            .contains("UNIQUE constraint failed: accounting_confirmations.") =>
                {
                    if self.members_version().await?.version != premise.members_version {
                        return Err(AppError::Form(FormError::CandidatesChanged));
                    }
                    if let Some(change) = receipt.change() {
                        if self.settled(change.original.get()).await? != change.settled {
                            return Err(AppError::Settlement(SettlementError::ClosedChanged));
                        }
                    }
                    if let Some(seen) = premise.occurrence {
                        let now = Target::read(self, seen.rule, seen.month, receipt.at).await?;
                        if !now.is_some_and(|now| now.can_register && now.seen == seen) {
                            // 先に書いたのが同じ操作なら、その受領を返す。
                            let recorded = self.recorded(&receipt.confirmation).await?;
                            return recorded.ok_or(AppError::Change(ChangeError::Stale));
                        }
                    }
                }
                Err(_) => return Err(AppError::Storage(StorageError::WriteUnknown)),
            }
        }
        Err(AppError::Storage(StorageError::Conflict))
    }
}

impl RecordStore for D1Accounting {
    type History = Ledger;

    async fn members(&self) -> AppResult<Vec<Member>> {
        // 参加中と停止中の全員。残高・精算は全員を、入力の初期値は参加中だけを使う。
        let current = crate::member::d1::roster(&self.db, &self.guild).await?;
        if current.roster.is_empty() {
            return Err(AppError::Members(MembersError::None));
        }
        Ok(crate::member::accounting(&current.roster))
    }
    async fn stored_draft(&self) -> AppResult<Option<Draft>> {
        let row = self.active().await?;
        let events = if row.requires_history()? {
            self.events().await?
        } else {
            vec![]
        };
        row.draft(&events)
    }
    async fn adopted(&self, session: &RequestKey) -> AppResult<Option<Draft>> {
        match self.request("adopt", session).await? {
            Some(r) => {
                let events = if r.requires_history()? {
                    self.events().await?
                } else {
                    vec![]
                };
                r.draft(&events)
            }
            None => Ok(None),
        }
    }
    async fn receipt(&self, id: &str) -> AppResult<Option<Receipt>> {
        self.read_receipt(id).await
    }
    async fn receipt_for(&self, guard: &DraftGuard) -> AppResult<Option<Receipt>> {
        let id=self.sql("SELECT id FROM accounting_confirmations WHERE guild=?1 AND actor=?2 AND draft_id=?3 AND revision=?4 AND status='committed'",&[self.g(),self.a(),guard.draft().as_str().into(),number(guard.revision().get())?])?.first::<String>(Some("id")).await.map_err(|_|AppError::Storage(StorageError::ReadFailed))?;
        match id {
            Some(id) => self.read_receipt(&id).await,
            None => Ok(None),
        }
    }
    async fn operation_guard(&self, id: &str) -> AppResult<Option<DraftGuard>> {
        self.operation_row(id).await?.map(|c| c.guard()).transpose()
    }
    async fn operation(&self, id: &str) -> AppResult<Option<Operation>> {
        let tables = self.tables().await?;
        match tables
            .confirmations
            .iter()
            .find(|c| c.id == id && c.actor == self.actor)
        {
            Some(c) if c.status == "pending" => Ok(Some(Operation::Pending(
                tables.confirmation(id, &self.decode(&tables)?)?,
            ))),
            Some(_) => Ok(Some(Operation::Closed)),
            None => Ok(None),
        }
    }
    async fn put_cancellation(&self, c: &Confirmation) -> AppResult<()> {
        let tables = self.tables().await?;
        if tables.confirmations.iter().any(|r| r.id == c.id().as_str()) {
            return Ok(());
        }
        let mut batch=vec![self.sql("UPDATE accounting_confirmations SET status='invalid' WHERE guild=?1 AND actor=?2 AND kind='cancel' AND status='pending'",&[self.g(),self.a()])?];
        batch.extend(self.confirmation_statements(c)?);
        match self.db.batch(batch).await {
            Ok(_) => Ok(()),
            Err(error)
                if error.to_string().contains(
                    "UNIQUE constraint failed: accounting_confirmations.guild, accounting_confirmations.id",
                ) && self.operation_row(c.id().as_str()).await?.is_some() =>
            {
                Ok(())
            }
            Err(_) => Err(AppError::Storage(StorageError::WriteUnknown)),
        }
    }
    async fn update<T>(
        &self,
        lookup: Lookup<'_>,
        f: impl FnMut(&mut Drafts) -> AppResult<T>,
    ) -> AppResult<T> {
        self.write_drafts(lookup, f).await
    }
    async fn put_session(&self, s: &FormSession) -> AppResult<()> {
        let body =
            stored::session_json(s).map_err(|_| AppError::Form(FormError::SessionSaveFailed))?;
        self.db
            .prepare("INSERT INTO accounting_form_sessions(id,body) VALUES(?1,?2)")
            .bind(&[s.id.as_str().into(), body.into()])
            .map_err(|_| AppError::Form(FormError::SessionSaveFailed))?
            .run()
            .await
            .map_err(|_| AppError::Form(FormError::SessionSaveUnknown))?;
        Ok(())
    }
    // フォームを開くときは、この1回だけ読む。JOIN・今の下書き・候補・外部 API は読まない。
    async fn session(&self, id: &SessionId) -> AppResult<FormSession> {
        let body = self
            .db
            .prepare("SELECT body FROM accounting_form_sessions WHERE id=?1")
            .bind(&[id.as_str().into()])
            .map_err(|_| AppError::Form(FormError::SessionReadFailed))?
            .first::<String>(Some("body"))
            .await
            .map_err(|_| AppError::Form(FormError::SessionReadFailed))?
            .ok_or(AppError::Form(FormError::SessionUnavailable))?;
        stored::session_from_json(&body, self.guild_id, self.actor_id)
    }
    async fn history(&self) -> AppResult<Ledger> {
        Ok(Ledger {
            book: self.book()?,
            actor: self.actor_id,
            events: self.events().await?,
        })
    }
    async fn is_settled(&self, original: EventSeq) -> AppResult<bool> {
        self.settled(original.get()).await
    }
    async fn adjustment_reference(&self, id: &RecordKey) -> AppResult<Reference> {
        if let Some(r) = self.settlement(id.as_str()).await? {
            return Ok(Reference {
                target: ReferenceTarget::Settlement(r.id),
                original: r.seq,
            });
        }
        let original = self
            .events()
            .await?
            .into_iter()
            .find(|e| e.receipt().is_some_and(|r| r.record() == id))
            .ok_or(AppError::Storage(StorageError::ReceiptReadFailed))?;
        let r = original.receipt().ok_or_else(invalid)?;
        Ok(Reference {
            target: ReferenceTarget::Record(r.family(), r.no().ok_or_else(invalid)?),
            original: original.seq(),
        })
    }
    async fn change_target(&self, key: &RecordKey, intent: ChangeIntent) -> AppResult<Change> {
        use roomshare_domain::ledger::ChangeError as Target;
        let events = self.events().await?;
        let target = ledger::ledger(&events)?
            .change_target(key)
            .map_err(|e| match e {
                Target::Unknown => AppError::Storage(StorageError::ReceiptReadFailed),
                Target::Cancelled => AppError::Change(ChangeError::Cancelled),
            })?;
        let head = events
            .iter()
            .find(|e| e.seq() == target.previous)
            .ok_or(AppError::Storage(StorageError::ReceiptReadFailed))?;
        let r = head.receipt().ok_or_else(invalid)?.clone();
        Ok(Change {
            recurring: r.recurring,
            record: key.clone(),
            no: r.no().ok_or_else(invalid)?,
            original: target.original,
            previous: target.previous,
            before: r.preview,
            settled: self.settled(target.original.get()).await?,
            intent,
            reason: ReasonInput::default(),
        })
    }
}
