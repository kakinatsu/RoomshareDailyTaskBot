#[path = "variable.rs"]
mod variable;
use super::*;
use crate::d1::number;
use crate::record::d1::D1Accounting;
use crate::record::tables::{DraftRow, ExpenseRow};
use crate::record::{json, millis, parse};
use roomshare_application::billing::{BillingDraft, BillingKind, BillingStore};
use roomshare_application::draft::{DraftGuard, RequestKey};
use roomshare_application::error::{AppError, DraftError, FormError, StorageError};
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::revision::Revision;
use roomshare_domain::time::Timestamp;
use serde::de::DeserializeOwned;
use worker::{wasm_bindgen::JsValue, D1PreparedStatement};

fn stale() -> AppError {
    AppError::Draft(DraftError::Unavailable)
}
fn unknown() -> AppError {
    AppError::Storage(StorageError::WriteUnknown)
}
fn null(value: Option<String>) -> JsValue {
    value.map(Into::into).unwrap_or(JsValue::NULL)
}

impl D1Accounting {
    pub async fn pending_billing_posts(&self) -> AppResult<Vec<BillingRuleNo>> {
        #[derive(Deserialize)]
        struct Row {
            rule: u64,
        }
        self.billing_rows::<Row>(
            "SELECT rule FROM billing_rule_posts WHERE guild=?1 AND status='pending' ORDER BY rule",
        )
        .await?
        .into_iter()
        .map(|r| read(BillingRuleNo::new(r.rule)))
        .collect()
    }
    pub async fn pending_recurring_records(&self) -> AppResult<Vec<String>> {
        #[derive(Deserialize)]
        struct Row {
            record: String,
        }
        Ok(self.billing_rows::<Row>("SELECT DISTINCT r.record FROM billing_occurrence_records r JOIN ledger_events e ON e.guild=r.guild AND e.record=r.record JOIN ledger_posts p ON p.guild=e.guild AND p.seq=e.seq WHERE r.guild=?1 AND p.status='pending' ORDER BY r.record")
            .await?.into_iter().map(|r| r.record).collect())
    }
    async fn billing_roster_version(&self) -> AppResult<u64> {
        self.sql("SELECT COALESCE(MAX(roster_version),0) AS version FROM accounting_member_changes WHERE guild=?1", &[self.g()])?
            .first::<u64>(Some("version")).await.map_err(|_| AppError::Storage(StorageError::ReadFailed))?.ok_or_else(invalid)
    }
    pub async fn billing_post_status(
        &self,
        no: BillingRuleNo,
    ) -> AppResult<roomshare_application::record::Delivery> {
        let status = self
            .sql(
                "SELECT status FROM billing_rule_posts WHERE guild=?1 AND rule=?2",
                &[self.g(), number(no.get())?],
            )?
            .first::<String>(Some("status"))
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
            .ok_or_else(invalid)?;
        crate::record::delivery(&status)
    }
    pub async fn created_billing(&self, id: &SessionId) -> AppResult<Option<BillingRuleNo>> {
        self.sql(
            "SELECT no FROM billing_rules WHERE guild=?1 AND request=?2 AND created_by=?3",
            &[self.g(), id.as_str().into(), self.a()],
        )?
        .first::<u64>(Some("no"))
        .await
        .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
        .map(|n| read(BillingRuleNo::new(n)))
        .transpose()
    }
    async fn submitted_billing(
        &self,
        session: &SessionId,
        input: &BillingInput,
    ) -> AppResult<Option<BillingDraft>> {
        #[derive(Deserialize)]
        struct Row {
            draft_id: String,
            revision: u64,
            edited_at: u64,
            input: String,
        }
        let row=self.sql("SELECT draft_id,revision,edited_at,input FROM billing_submissions WHERE guild=?1 AND actor=?2 AND session=?3",&[self.g(),self.a(),session.as_str().into()])?.first::<Row>(None).await.map_err(|_|AppError::Storage(StorageError::ReadFailed))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let original = parse::<InputBody>(&row.input)?.decode()?;
        if original != *input {
            return Err(stale());
        }
        Ok(Some(BillingDraft {
            guard: DraftGuard::new(
                read(RequestKey::parse(&row.draft_id))?,
                read(Revision::new(row.revision))?,
            ),
            edited_at: crate::record::time(row.edited_at)?,
            input: original,
        }))
    }
    pub async fn claim_billing_post(&self, no: BillingRuleNo) -> AppResult<bool> {
        Ok(self.sql("UPDATE billing_rule_posts SET status='sending' WHERE guild=?1 AND rule=?2 AND status='pending' RETURNING rule",&[self.g(),number(no.get())?])?.first::<u64>(Some("rule")).await.map_err(|_|unknown())?.is_some())
    }
    pub async fn billing_post_delivered(
        &self,
        no: BillingRuleNo,
        sent: bool,
        message: Option<&str>,
    ) -> AppResult<()> {
        self.sql("UPDATE billing_rule_posts SET status=?3,message_id=?4 WHERE guild=?1 AND rule=?2 AND status='sending'",&[self.g(),number(no.get())?,(if sent{"sent"}else{"failed"}).into(),message.map(Into::into).unwrap_or(JsValue::NULL)])?.run().await.map_err(|_|unknown())?;
        Ok(())
    }
    async fn billing_rows<T: DeserializeOwned>(&self, query: &str) -> AppResult<Vec<T>> {
        self.sql(query, &[self.g()])?
            .all()
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
            .results()
            .map_err(|_| invalid())
    }
    pub async fn billing_roster(
        &self,
    ) -> AppResult<(u64, Vec<roomshare_application::record::Member>)> {
        let r = crate::member::d1::roster(&self.db, &self.guild).await?;
        Ok((r.version, crate::member::accounting(&r.roster)))
    }
    pub async fn put_billing_session(&self, session: &BillingSession) -> AppResult<()> {
        self.sql(
            "INSERT INTO billing_sessions(id,body) VALUES(?1,?2)",
            &[
                session.id.as_str().into(),
                json(&SessionBody::encode(session)?)?.into(),
            ],
        )?
        .run()
        .await
        .map_err(|_| unknown())?;
        Ok(())
    }
    pub async fn billing_session(&self, id: &SessionId) -> AppResult<BillingSession> {
        let body = self
            .sql(
                "SELECT body FROM billing_sessions WHERE id=?1",
                &[id.as_str().into()],
            )?
            .first::<String>(Some("body"))
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
            .ok_or_else(stale)?;
        let session = parse::<SessionBody>(&body)?.decode()?;
        if session.guild != self.guild() || session.actor != self.actor() {
            return Err(stale());
        }
        Ok(session)
    }
    async fn billing_slot(&self) -> AppResult<Option<DraftRow>> {
        self.sql("SELECT version,draft_id,revision,edited_at,form,change_record,change_previous_seq,change_intent,change_settled,confirmation FROM accounting_drafts WHERE guild=?1 AND actor=?2", &[self.g(), self.a()])?.first(None).await.map_err(|_| AppError::Storage(StorageError::ReadFailed))
    }
    pub async fn billing_draft(&self) -> AppResult<Option<BillingDraft>> {
        let Some(row) = self.billing_slot().await? else {
            return Ok(None);
        };
        let Some(form) = row.form else {
            return Ok(None);
        };
        #[derive(Deserialize)]
        struct Body {
            billing: Option<InputBody>,
        }
        let Some(input) = parse::<Body>(&form)?.billing else {
            return Ok(None);
        };
        Ok(Some(BillingDraft {
            guard: DraftGuard::new(
                read(row.draft_id.as_deref().and_then(RequestKey::parse))?,
                read(row.revision.and_then(Revision::new))?,
            ),
            edited_at: crate::record::time(read(row.edited_at)?)?,
            input: input.decode()?,
        }))
    }
    pub async fn save_billing_draft(
        &self,
        session: &BillingSession,
        input: &BillingInput,
        now: Timestamp,
    ) -> AppResult<BillingDraft> {
        if let Some(draft) = self.submitted_billing(&session.id, input).await? {
            return Ok(draft);
        }
        if session.expires <= now {
            return Err(stale());
        }
        let slot = self.billing_slot().await?;
        let current = self.billing_draft().await?.filter(|d| d.usable(now));
        let guard = match (&session.guard, current) {
            (Some(expected), Some(current)) if expected == &current.guard => {
                DraftGuard::new(expected.draft().clone(), read(expected.revision().next())?)
            }
            (None, None) => {
                if slot.as_ref().is_some_and(|r| {
                    r.draft_id.is_some()
                        && r.edited_at
                            .and_then(Timestamp::from_unix_millis)
                            .and_then(|t| {
                                t.checked_add(roomshare_application::draft::DRAFT_LIFETIME)
                            })
                            .is_some_and(|until| now < until)
                }) {
                    return Err(AppError::Draft(DraftError::AlreadyExists));
                }
                DraftGuard::first(RequestKey::from(&session.id))
            }
            (Some(_), Some(_) | None) | (None, Some(_)) => return Err(stale()),
        };
        self.sql(
            "INSERT OR IGNORE INTO accounting_drafts(guild,actor,version) VALUES(?1,?2,0)",
            &[self.g(), self.a()],
        )?
        .run()
        .await
        .map_err(|_| unknown())?;
        let version = slot.map_or(0, |s| s.version);
        let body = json(&serde_json::json!({"billing": InputBody::from(input)}))?;
        let batch = vec![
            self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM accounting_drafts WHERE guild=?1 AND actor=?2 AND version=?3) AND (SELECT COALESCE(MAX(roster_version),0) FROM accounting_member_changes WHERE guild=?1)=?4)", &[self.g(), self.a(), number(version)?, number(session.roster_version)?])?,
            self.sql("UPDATE accounting_confirmations SET status='invalid' WHERE guild=?1 AND actor=?2 AND kind!='cancel' AND status='pending'", &[self.g(),self.a()])?,
            self.sql("UPDATE accounting_drafts SET version=version+1,draft_id=?3,revision=?4,edited_at=?5,form=?6,change_record=NULL,change_previous_seq=NULL,change_intent=NULL,change_settled=NULL,confirmation=NULL WHERE guild=?1 AND actor=?2", &[self.g(),self.a(),guard.draft().as_str().into(),number(guard.revision().get())?,number(millis(now)?)?,body.into()])?,
            self.sql("INSERT INTO billing_submissions(guild,actor,session,draft_id,revision,edited_at,input) VALUES(?1,?2,?3,?4,?5,?6,?7)",&[self.g(),self.a(),session.id.as_str().into(),guard.draft().as_str().into(),number(guard.revision().get())?,number(millis(now)?)?,json(&InputBody::from(input))?.into()])?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            if let Some(draft) = self.submitted_billing(&session.id, input).await? {
                return Ok(draft);
            }
            return Err(if crate::d1::retryable(&e.to_string()) {
                stale()
            } else {
                unknown()
            });
        }
        Ok(BillingDraft {
            guard,
            edited_at: now,
            input: input.clone(),
        })
    }
    pub async fn discard_billing(
        &self,
        guard: &DraftGuard,
        request: &SessionId,
        now: Timestamp,
    ) -> AppResult<()> {
        if self.discarded_billing(guard, request).await? {
            return Ok(());
        }
        let draft = self
            .billing_draft()
            .await?
            .filter(|d| d.usable(now) && &d.guard == guard);
        let Some(draft) = draft else {
            return if self.discarded_billing(guard, request).await? {
                Ok(())
            } else {
                Err(stale())
            };
        };
        let batch = vec![
            self.billing_guard(&draft.guard, now)?,
            self.sql("INSERT INTO draft_requests(guild,actor,kind,request,replaced_draft_id,replaced_revision) VALUES(?1,?2,'discard',?3,?4,?5)",&[self.g(),self.a(),request.as_str().into(),guard.draft().as_str().into(),number(guard.revision().get())?])?,
            self.clear_billing()?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            if crate::d1::retryable(&e.to_string()) {
                return if self.discarded_billing(guard, request).await? {
                    Ok(())
                } else {
                    Err(stale())
                };
            }
            return Err(unknown());
        }
        Ok(())
    }
    async fn discarded_billing(&self, guard: &DraftGuard, request: &SessionId) -> AppResult<bool> {
        let prior=self.sql("SELECT replaced_draft_id AS draft_id,replaced_revision AS revision FROM draft_requests WHERE guild=?1 AND actor=?2 AND kind='discard' AND request=?3",&[self.g(),self.a(),request.as_str().into()])?.first::<crate::record::DraftGuardBody>(None).await.map_err(|_|unknown())?;
        if let Some(prior) = prior {
            return if prior.decode()? == *guard {
                Ok(true)
            } else {
                Err(stale())
            };
        }
        Ok(false)
    }
    fn billing_guard(&self, guard: &DraftGuard, now: Timestamp) -> AppResult<D1PreparedStatement> {
        self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM accounting_drafts WHERE guild=?1 AND actor=?2 AND draft_id=?3 AND revision=?4 AND edited_at>?5-86400000))", &[self.g(),self.a(),guard.draft().as_str().into(),number(guard.revision().get())?,number(millis(now)?)?])
    }
    fn clear_billing(&self) -> AppResult<D1PreparedStatement> {
        self.sql("UPDATE accounting_drafts SET version=version+1,draft_id=NULL,revision=NULL,edited_at=NULL,form=NULL,change_record=NULL,change_previous_seq=NULL,change_intent=NULL,change_settled=NULL,confirmation=NULL WHERE guild=?1 AND actor=?2", &[self.g(),self.a()])
    }
    pub async fn create_billing(
        &self,
        s: &BillingSession,
        now: Timestamp,
    ) -> AppResult<BillingRuleNo> {
        if s.stage != BillingStage::Confirm {
            return Err(stale());
        }
        for _ in 0..8 {
            if let Some(no) = self
                .sql(
                    "SELECT no FROM billing_rules WHERE guild=?1 AND request=?2 AND created_by=?3",
                    &[self.g(), s.id.as_str().into(), self.a()],
                )?
                .first::<u64>(Some("no"))
                .await
                .map_err(|_| unknown())?
            {
                return read(BillingRuleNo::new(no));
            }
            if s.expires <= now {
                return Err(stale());
            }
            if self.billing_roster_version().await? != s.roster_version {
                return Err(AppError::Form(FormError::CandidatesChanged));
            }
            let draft = self
                .billing_draft()
                .await?
                .filter(|d| {
                    d.usable(now) && s.guard.as_ref() == Some(&d.guard) && d.input == s.input
                })
                .ok_or_else(stale)?;
            let terms = s.input.validate(&s.members)?;
            let max = self
                .sql(
                    "SELECT COALESCE(MAX(no),0) AS no FROM billing_rules WHERE guild=?1",
                    &[self.g()],
                )?
                .first::<u64>(Some("no"))
                .await
                .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
                .ok_or_else(invalid)?;
            let no = read(max.checked_add(1).and_then(BillingRuleNo::new))?;
            let schedule = terms.schedule();
            let month = schedule.first_month.to_string();
            // 設定には入力の配分だけを保存し、計算済み負担額は保存しない。
            let form = terms.form();
            let payer = crate::record::member_id(&form.payer)?;
            let payer_no = crate::record::tables::member_no(&payer)?;
            let payer_name = read(s.members.iter().find(|m| m.id() == &payer))?
                .name()
                .as_str()
                .to_owned();
            let amount = match terms.kind() {
                BillingKind::Fixed => Some(form.amount.clone()),
                BillingKind::Variable => None,
            };
            let mut batch = vec![self.billing_guard(&draft.guard, now)?,
                self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT ((SELECT COALESCE(MAX(roster_version),0) FROM accounting_member_changes WHERE guild=?1)=?2)", &[self.g(),number(s.roster_version)?])?,
                self.sql("INSERT INTO billing_rules(guild,no,kind,interval_months,first_month,first_run_date,created_by,created_at,request) VALUES(?1,?2,?9,?3,?4,?5,?6,?7,?8)", &[self.g(),number(no.get())?,number(u64::from(schedule.interval.get()))?,month.as_str().into(),schedule.first_run.to_string().into(),self.a(),number(millis(now)?)?,s.id.as_str().into(),kind(terms.kind()).into()])?,
                self.sql("INSERT INTO billing_rule_versions(guild,rule,from_month,title,amount,payer,payer_name,split) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)", &[self.g(),number(no.get())?,month.as_str().into(),form.title.clone().into(),null(amount),number(payer_no)?,payer_name.into(),crate::stored::split(read(form.split)?).into()])?,
            ];
            for (position, id) in form.participants.iter().enumerate() {
                let id = crate::record::member_id(id)?;
                let name = read(s.members.iter().find(|m| m.id() == &id))?
                    .name()
                    .as_str()
                    .to_owned();
                let weight = match form.split {
                    Some(roomshare_domain::expense::SplitMethod::Ratio) => Some(
                        roomshare_domain::ExactAmount::parse_ratio_input(read(
                            form.ratios.get(id.as_str()),
                        )?)
                        .map_err(|_| invalid())?,
                    ),
                    Some(
                        roomshare_domain::expense::SplitMethod::Equal
                        | roomshare_domain::expense::SplitMethod::Amounts,
                    )
                    | None => None,
                };
                let (n, d) = match weight {
                    Some(w) => {
                        let (n, d) = crate::record::exact_parts(&w);
                        (Some(n), Some(d))
                    }
                    None => (None, None),
                };
                let amount = match form.split {
                    Some(roomshare_domain::expense::SplitMethod::Amounts) => Some(
                        roomshare_domain::expense::AllocationSpec::parse_amount_input(read(
                            form.amounts.get(id.as_str()),
                        )?)
                        .map_err(|_| invalid())?
                        .to_string(),
                    ),
                    Some(
                        roomshare_domain::expense::SplitMethod::Equal
                        | roomshare_domain::expense::SplitMethod::Ratio,
                    )
                    | None => None,
                };
                batch.push(self.sql("INSERT INTO billing_rule_shares(guild,rule,from_month,member,position,name,weight_n,weight_d,amount) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)", &[self.g(),number(no.get())?,month.as_str().into(),number(crate::record::tables::member_no(&id)?)?,number(u64::try_from(position).map_err(|_| invalid())?)?,name.into(),null(n),null(d),null(amount)])?);
            }
            batch.push(self.sql(
                "INSERT INTO billing_rule_posts(guild,rule,status) VALUES(?1,?2,'pending')",
                &[self.g(), number(no.get())?],
            )?);
            batch.push(self.clear_billing()?);
            match self.db.batch(batch).await {
                Ok(_) => return Ok(no),
                Err(e)
                    if crate::d1::retryable(&e.to_string())
                        || e.to_string()
                            .contains("UNIQUE constraint failed: billing_rules.") =>
                {
                    continue
                }
                Err(_) => return Err(unknown()),
            }
        }
        Err(AppError::Storage(StorageError::Conflict))
    }
    pub async fn end_billing(
        &self,
        s: &BillingSession,
        now: Timestamp,
    ) -> AppResult<BillingRuleNo> {
        let BillingStage::EndConfirm(no, month) = s.stage else {
            return Err(stale());
        };
        if self.ended_billing(&s.id, no).await? {
            return Ok(no);
        }
        if s.expires <= now {
            return Err(stale());
        }
        let rule = read(self.rules().await?.into_iter().find(|r| r.no == no))?;
        if rule.end(month).is_err() {
            return if self.ended_billing(&s.id, no).await? {
                Ok(no)
            } else {
                Err(stale())
            };
        }
        let batch = vec![self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2)", &[self.g(),number(no.get())?])?,self.sql("INSERT INTO billing_rule_endings(guild,rule,last_month,actor,at,request) VALUES(?1,?2,?3,?4,?5,?6)", &[self.g(),number(no.get())?,month.to_string().into(),self.a(),number(millis(now)?)?,s.id.as_str().into()])?];
        if let Err(e) = self.db.batch(batch).await {
            if crate::d1::retryable(&e.to_string()) {
                return if self.ended_billing(&s.id, no).await? {
                    Ok(no)
                } else {
                    Err(stale())
                };
            }
            return Err(unknown());
        }
        Ok(no)
    }
    async fn ended_billing(&self, request: &SessionId, no: BillingRuleNo) -> AppResult<bool> {
        Ok(self
            .sql(
                "SELECT rule FROM billing_rule_endings WHERE guild=?1 AND actor=?2 AND request=?3",
                &[self.g(), self.a(), request.as_str().into()],
            )?
            .first::<u64>(Some("rule"))
            .await
            .map_err(|_| unknown())?
            == Some(no.get()))
    }
    pub(crate) fn expense_statements(
        &self,
        id: &str,
        preview: &roomshare_application::record::Preview,
    ) -> AppResult<Vec<D1PreparedStatement>> {
        let (e, people, shares) = ExpenseRow::encode(id, preview)?;
        let mut batch = vec![self.sql("INSERT INTO expense_versions(guild,confirmation,title,description,amount,payer,payer_name,split) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",&[self.g(),id.into(),e.title.into(),e.description.into(),e.amount.into(),number(e.payer)?,e.payer_name.into(),e.split.into()])?];
        for p in people {
            batch.push(self.sql("INSERT INTO expense_people(guild,confirmation,member,position,name) VALUES(?1,?2,?3,?4,?5)",&[self.g(),id.into(),number(p.member)?,number(p.position)?,p.name.into()])?);
        }
        for s in shares {
            batch.push(self.sql("INSERT INTO expense_shares(guild,confirmation,member,position,name,weight_n,weight_d,amount,share_n,share_d) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",&[self.g(),id.into(),number(s.member)?,number(s.position)?,s.name.into(),null(s.weight_n),null(s.weight_d),null(s.amount),s.share_n.into(),s.share_d.into()])?);
        }
        Ok(batch)
    }
}

impl BillingStore for D1Accounting {
    async fn occurrence_months(&self, no: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        self.billing_months(no).await
    }
    async fn rules(&self) -> AppResult<Vec<BillingRule>> {
        let headers = self.billing_rows::<RuleRow>("SELECT r.kind,r.no,r.interval_months,r.first_month,r.first_run_date,v.from_month,v.title,v.amount,v.payer,v.payer_name,v.split,e.last_month FROM billing_rules r JOIN billing_rule_versions v ON v.guild=r.guild AND v.rule=r.no LEFT JOIN billing_rule_endings e ON e.guild=r.guild AND e.rule=r.no WHERE r.guild=?1 ORDER BY r.no").await?;
        let shares = self.billing_rows::<RuleShare>("SELECT rule,from_month,member,position,name,weight_n,weight_d,amount FROM billing_rule_shares WHERE guild=?1 ORDER BY rule,position").await?;
        headers.iter().map(|r| r.decode(&shares)).collect()
    }
    async fn occurrences(&self, no: BillingRuleNo) -> AppResult<Vec<(BillingMonth, RecordKey)>> {
        #[derive(Deserialize)]
        struct Row {
            month: String,
            record: String,
        }
        self.sql("SELECT month,record FROM billing_occurrence_records WHERE guild=?1 AND rule=?2 ORDER BY month", &[self.g(),number(no.get())?])?.all().await.map_err(|_| AppError::Storage(StorageError::ReadFailed))?.results::<Row>().map_err(|_| invalid())?.into_iter().map(|r| Ok((BillingMonth::parse(&r.month).map_err(|_| invalid())?,read(RecordKey::parse(&r.record))?))).collect()
    }
    async fn record_due(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
        now: Timestamp,
    ) -> AppResult<()> {
        for _ in 0..8 {
            let rule = read(self.rules().await?.into_iter().find(|r| r.no == no))?;
            if self.occurrences(no).await?.iter().any(|(m, _)| *m == month)
                || rule.ending.is_some_and(|last| month > last)
            {
                return Ok(());
            }
            if rule.terms.kind() == BillingKind::Variable {
                return self.request_due(&rule, month, now).await;
            }
            let events = self.events().await?;
            let (version, members) = self.billing_roster().await?;
            let event = rule.automatic_event(month, now, &events, &members)?;
            let receipt = read(event.receipt())?;
            let id = event.confirmation();
            let mut batch = vec![self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (NOT EXISTS(SELECT 1 FROM billing_occurrences WHERE guild=?1 AND rule=?2 AND month=?3) AND NOT EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2 AND last_month<?3))", &[self.g(),number(no.get())?,month.to_string().into()])?,
                self.sql("INSERT INTO billing_occurrences(guild,rule,month,created_at) VALUES(?1,?2,?3,?4)", &[self.g(),number(no.get())?,month.to_string().into(),number(millis(now)?)?])?,
                self.sql("INSERT INTO ledger_records(guild,record,family,no) VALUES(?1,?2,'expense',?3)", &[self.g(),receipt.record().as_str().into(),number(read(receipt.no())?.get())?])?,
            ];
            batch.push(self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT ((SELECT COALESCE(MAX(roster_version),0) FROM accounting_member_changes WHERE guild=?1)=?2)", &[self.g(),number(version)?])?);
            batch.extend(self.expense_statements(id, &receipt.preview)?);
            batch.push(self.sql("INSERT INTO ledger_events(guild,seq,kind,actor,at,confirmation,record) VALUES(?1,?2,'expense_registered','recurring',?3,?4,?5)", &[self.g(),number(event.seq().get())?,number(millis(now)?)?,id.into(),receipt.record().as_str().into()])?);
            batch.push(self.sql(
                "INSERT INTO ledger_posts(guild,seq,status) VALUES(?1,?2,'pending')",
                &[self.g(), number(event.seq().get())?],
            )?);
            batch.push(self.sql("INSERT INTO billing_occurrence_records(guild,rule,month,record) VALUES(?1,?2,?3,?4)", &[self.g(),number(no.get())?,month.to_string().into(),receipt.record().as_str().into()])?);
            match self.db.batch(batch).await {
                Ok(_) => return Ok(()),
                Err(e)
                    if crate::d1::retryable(&e.to_string())
                        || e.to_string()
                            .contains("UNIQUE constraint failed: billing_occurrences.") =>
                {
                    continue
                }
                Err(_) => return Err(unknown()),
            }
        }
        Err(AppError::Storage(StorageError::Conflict))
    }
}
