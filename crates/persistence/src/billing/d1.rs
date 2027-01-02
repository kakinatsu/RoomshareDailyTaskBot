#[path = "variable.rs"]
mod variable;
use super::*;
use crate::d1::number;
use crate::record::d1::{seen, D1Accounting};
use crate::record::tables::{DraftRow, ExpenseRow};
use crate::record::{json, millis, parse, post_state};
use roomshare_application::billing::delivery::{BillingPostOutcome, BillingPostStore};
use roomshare_application::billing::setup::{Ending, NewRule, SetupStore};
use roomshare_application::billing::{BillingEndingPost, BillingKind, BillingSkip, BillingStore};
use roomshare_application::error::{AppError, DraftError, StorageError};
use roomshare_application::ids::{ChannelId, MessageId, RequestKey};
use roomshare_application::ledger::LedgerEvent;
use roomshare_application::post::{Claim, PostState};
use roomshare_application::record::delivery::PostOutcome;
use roomshare_application::record::entry::{EntryStore, MembersVersion};
use roomshare_application::record::Delivery;
use roomshare_dialogue::billing::flow::{
    BillingFlowStore, ConfirmSkipOutcome, ConfirmSkipRequest, CreateBillingRequest,
    CreateRuleOutcome, DiscardBillingRequest, DiscardOutcome, DraftSlot, EndBillingRequest,
    EndRuleOutcome, PrepareSkipRequest, SaveBillingDraftRequest, SaveDraftOutcome,
    SkipConfirmation, SkipSource,
};
use roomshare_dialogue::billing::BillingDraft;
use roomshare_dialogue::draft::DraftGuard;
use roomshare_dialogue::record::flow::RecordStore;
use roomshare_dialogue::record::FormSession;
use roomshare_domain::expense::ShareSplit;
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
    async fn billing_post_status(&self, no: BillingRuleNo) -> AppResult<Delivery> {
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
    async fn billing_rows<T: DeserializeOwned>(&self, query: &str) -> AppResult<Vec<T>> {
        self.sql(query, &[self.g()])?
            .all()
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
            .results()
            .map_err(|_| invalid())
    }
    async fn billing_slot(&self) -> AppResult<Option<DraftRow>> {
        self.sql("SELECT version,draft_id,revision,edited_at,form,change_record,change_previous_seq,change_intent,change_settled,confirmation FROM accounting_drafts WHERE guild=?1 AND actor=?2", &[self.g(), self.a()])?.first(None).await.map_err(|_| AppError::Storage(StorageError::ReadFailed))
    }
    fn billing_guard(&self, guard: &DraftGuard, now: Timestamp) -> AppResult<D1PreparedStatement> {
        self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM accounting_drafts WHERE guild=?1 AND actor=?2 AND draft_id=?3 AND revision=?4 AND edited_at>?5-86400000))", &[self.g(),self.a(),guard.draft().as_str().into(),number(guard.revision().get())?,number(millis(now)?)?])
    }
    fn clear_billing(&self) -> AppResult<D1PreparedStatement> {
        self.sql("UPDATE accounting_drafts SET version=version+1,draft_id=NULL,revision=NULL,edited_at=NULL,form=NULL,change_record=NULL,change_previous_seq=NULL,change_intent=NULL,change_settled=NULL,confirmation=NULL WHERE guild=?1 AND actor=?2", &[self.g(),self.a()])
    }
    pub(crate) fn expense_statements(
        &self,
        id: &str,
        preview: &roomshare_application::record::Preview,
    ) -> AppResult<Vec<D1PreparedStatement>> {
        let (e, people, shares) = ExpenseRow::encode(id, preview)?;
        let mut batch = vec![self.sql("INSERT INTO expense_versions(guild,confirmation,title,description,amount,payer,payer_name,split,expense_date) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",&[self.g(),id.into(),e.title.into(),e.description.into(),e.amount.into(),number(e.payer)?,e.payer_name.into(),e.split.into(),e.expense_date.map_or(JsValue::NULL, Into::into)])?];
        for p in people {
            batch.push(self.sql("INSERT INTO expense_people(guild,confirmation,member,position,name) VALUES(?1,?2,?3,?4,?5)",&[self.g(),id.into(),number(p.member)?,number(p.position)?,p.name.into()])?);
        }
        for s in shares {
            batch.push(self.sql("INSERT INTO expense_shares(guild,confirmation,member,position,name,weight_n,weight_d,amount,share_n,share_d) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",&[self.g(),id.into(),number(s.member)?,number(s.position)?,s.name.into(),null(s.weight_n),null(s.weight_d),null(s.amount),s.share_n.into(),s.share_d.into()])?);
        }
        Ok(batch)
    }
    /// 新しい設定を保存する文と、その番号。会計メンバーが変わっていれば、どれも書かれない。
    async fn rule_statements(
        &self,
        new: NewRule<'_>,
    ) -> AppResult<(BillingRuleNo, Vec<D1PreparedStatement>)> {
        let NewRule {
            operation,
            terms,
            members,
            now,
        } = new;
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
        let payer_name = read(members.members.iter().find(|m| m.id() == &payer))?
            .name()
            .as_str()
            .to_owned();
        let amount = match terms.kind() {
            BillingKind::Fixed => Some(form.amount.clone()),
            BillingKind::Variable => None,
        };
        let mut batch = vec![
            self.sql(
                "INSERT INTO write_guards(ok) SELECT NULL WHERE NOT ((SELECT COALESCE(MAX(roster_version),0) FROM accounting_member_changes WHERE guild=?1)=?2)",
                &[self.g(), number(members.version)?],
            )?,
            self.sql(
                "INSERT INTO billing_rules(guild,no,kind,interval_months,first_month,first_run_date,created_by,created_at,request) VALUES(?1,?2,?9,?3,?4,?5,?6,?7,?8)",
                &[
                    self.g(),
                    number(no.get())?,
                    number(u64::from(schedule.interval.get()))?,
                    month.as_str().into(),
                    schedule.first_run.to_string().into(),
                    self.a(),
                    number(millis(now)?)?,
                    operation.as_str().into(),
                    kind(terms.kind()).into(),
                ],
            )?,
            self.sql(
                "INSERT INTO billing_rule_versions(guild,rule,from_month,title,amount,payer,payer_name,split) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                &[
                    self.g(),
                    number(no.get())?,
                    month.as_str().into(),
                    form.title.clone().into(),
                    null(amount),
                    number(payer_no)?,
                    payer_name.into(),
                    crate::stored::split(read(form.split)?).into(),
                ],
            )?,
        ];
        for (position, id) in form.participants.iter().enumerate() {
            let id = crate::record::member_id(id)?;
            let name = read(members.members.iter().find(|m| m.id() == &id))?
                .name()
                .as_str()
                .to_owned();
            let weight = match form.split {
                Some(roomshare_domain::expense::SplitMethod::Share(ShareSplit::Ratio)) => Some(
                    roomshare_domain::ExactAmount::parse_ratio_input(read(
                        form.ratios.get(id.as_str()),
                    )?)
                    .map_err(|_| invalid())?,
                ),
                Some(
                    roomshare_domain::expense::SplitMethod::Share(ShareSplit::Equal)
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
                    roomshare_domain::expense::SplitMethod::Share(ShareSplit::Equal)
                    | roomshare_domain::expense::SplitMethod::Share(ShareSplit::Ratio),
                )
                | None => None,
            };
            batch.push(self.sql(
                "INSERT INTO billing_rule_shares(guild,rule,from_month,member,position,name,weight_n,weight_d,amount) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                &[
                    self.g(),
                    number(no.get())?,
                    month.as_str().into(),
                    number(crate::record::tables::member_no(&id)?)?,
                    number(u64::try_from(position).map_err(|_| invalid())?)?,
                    name.into(),
                    null(n),
                    null(d),
                    null(amount),
                ],
            )?);
        }
        batch.push(self.sql(
            "INSERT INTO billing_rule_posts(guild,rule,status) VALUES(?1,?2,'pending')",
            &[self.g(), number(no.get())?],
        )?);
        Ok((no, batch))
    }
    /// 番号がほかの設定と重なったか、前提が変わっていれば `false`。
    async fn write_rule(&self, batch: Vec<D1PreparedStatement>) -> AppResult<bool> {
        match self.db.batch(batch).await {
            Ok(_) => Ok(true),
            Err(e)
                if crate::d1::retryable(&e.to_string())
                    || e.to_string()
                        .contains("UNIQUE constraint failed: billing_rules.") =>
            {
                Ok(false)
            }
            Err(_) => Err(unknown()),
        }
    }
    /// 設定を終了する。もう終了していれば `false`。
    async fn write_ending(
        &self,
        operation: &SessionId,
        rule: BillingRuleNo,
        last: BillingMonth,
        now: Timestamp,
    ) -> AppResult<bool> {
        let batch = vec![
            self.sql(
                "INSERT INTO write_guards(ok) SELECT NULL WHERE EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2)",
                &[self.g(), number(rule.get())?],
            )?,
            self.sql(
                "INSERT INTO billing_rule_endings(guild,rule,last_month,actor,at,request) VALUES(?1,?2,?3,?4,?5,?6)",
                &[
                    self.g(),
                    number(rule.get())?,
                    last.to_string().into(),
                    self.a(),
                    number(millis(now)?)?,
                    operation.as_str().into(),
                ],
            )?,
            self.sql(
                "INSERT INTO billing_rule_ending_posts(guild,rule,status) VALUES(?1,?2,'pending')",
                &[self.g(), number(rule.get())?],
            )?,
        ];
        match self.db.batch(batch).await {
            Ok(_) => Ok(true),
            Err(e) if crate::d1::retryable(&e.to_string()) => Ok(false),
            Err(_) => Err(unknown()),
        }
    }
}

impl BillingPostStore for D1Accounting {
    async fn unsent_billing_posts(&self) -> AppResult<Vec<(BillingRuleNo, PostState)>> {
        #[derive(Deserialize)]
        struct Row {
            rule: u64,
            status: String,
            first_tried: Option<u64>,
            tried: Option<u64>,
        }
        self.billing_rows::<Row>(
            "SELECT rule,status,first_tried,tried FROM billing_rule_posts WHERE guild=?1 AND status!='sent' ORDER BY rule",
        )
        .await?
        .into_iter()
        .map(|r| {
            Ok((
                read(BillingRuleNo::new(r.rule))?,
                post_state(&r.status, r.first_tried, r.tried)?,
            ))
        })
        .collect()
    }
    async fn claim_billing_post(&self, no: BillingRuleNo, claim: &Claim) -> AppResult<bool> {
        Ok(self.sql("UPDATE billing_rule_posts SET status='sending',first_tried=COALESCE(first_tried,?3),tried=?3 WHERE guild=?1 AND rule=?2 AND status!='sent' AND tried IS ?4 RETURNING rule",&[self.g(),number(no.get())?,number(millis(claim.at())?)?,seen(claim)?])?.first::<u64>(Some("rule")).await.map_err(|_|unknown())?.is_some())
    }
    async fn billing_post_delivered(
        &self,
        no: BillingRuleNo,
        outcome: BillingPostOutcome,
    ) -> AppResult<()> {
        let (status, message) = super::billing_post_outcome_fields(outcome);
        self.sql("UPDATE billing_rule_posts SET status=?3,message_id=?4 WHERE guild=?1 AND rule=?2 AND status='sending'",&[self.g(),number(no.get())?,status.into(),null(message)])?.run().await.map_err(|_|unknown())?;
        Ok(())
    }
    async fn unsent_billing_ending_posts(&self) -> AppResult<Vec<(BillingEndingPost, PostState)>> {
        #[derive(Deserialize)]
        struct Row {
            rule: u64,
            last_month: String,
            actor: String,
            at: u64,
            parent_message_id: Option<String>,
            status: String,
            first_tried: Option<u64>,
            tried: Option<u64>,
        }
        self.billing_rows::<Row>(
            "SELECT p.rule,e.last_month,e.actor,e.at,rp.message_id AS parent_message_id,p.status,p.first_tried,p.tried FROM billing_rule_ending_posts p JOIN billing_rule_endings e ON e.guild=p.guild AND e.rule=p.rule LEFT JOIN billing_rule_posts rp ON rp.guild=p.guild AND rp.rule=p.rule AND rp.status='sent' WHERE p.guild=?1 AND p.status!='sent' ORDER BY p.rule",
        )
        .await?
        .into_iter()
        .map(|r| {
            let state = post_state(&r.status, r.first_tried, r.tried)?;
            let post = BillingEndingPost {
                rule: read(BillingRuleNo::new(r.rule))?,
                last_month: BillingMonth::parse(&r.last_month).map_err(|_| invalid())?,
                actor: read(DiscordUserId::parse(&r.actor))?,
                at: crate::record::time(r.at)?,
                parent_message_id: r
                    .parent_message_id
                    .map(|id| read(MessageId::parse(&id)))
                    .transpose()?,
            };
            Ok((post, state))
        })
        .collect()
    }
    async fn claim_billing_ending_post(&self, no: BillingRuleNo, claim: &Claim) -> AppResult<bool> {
        Ok(self
            .sql(
                "UPDATE billing_rule_ending_posts SET status='sending',first_tried=COALESCE(first_tried,?3),tried=?3 WHERE guild=?1 AND rule=?2 AND status!='sent' AND tried IS ?4 RETURNING rule",
                &[self.g(), number(no.get())?, number(millis(claim.at())?)?, seen(claim)?],
            )?
            .first::<u64>(Some("rule"))
            .await
            .map_err(|_| unknown())?
            .is_some())
    }
    async fn billing_ending_post_delivered(
        &self,
        no: BillingRuleNo,
        outcome: PostOutcome,
    ) -> AppResult<()> {
        let (status, message) = crate::record::post_outcome_fields(outcome);
        self.sql(
            "UPDATE billing_rule_ending_posts SET status=?3,message_id=?4 WHERE guild=?1 AND rule=?2 AND status='sending'",
            &[
                self.g(),
                number(no.get())?,
                status.into(),
                null(message),
            ],
        )?
        .run()
        .await
        .map_err(|_| unknown())?;
        Ok(())
    }
}

impl SetupStore for D1Accounting {
    async fn rule_made_by(&self, id: &SessionId) -> AppResult<Option<BillingRuleNo>> {
        self.created_rule(id).await
    }
    async fn add_rule(&self, new: NewRule<'_>) -> AppResult<Option<BillingRuleNo>> {
        let (no, batch) = self.rule_statements(new).await?;
        Ok(self.write_rule(batch).await?.then_some(no))
    }
    async fn rule_ended_by(
        &self,
        id: &SessionId,
    ) -> AppResult<Option<(BillingRuleNo, BillingMonth)>> {
        let Some(no) = self.ended_rule(id).await? else {
            return Ok(None);
        };
        let rules = BillingStore::rules(self).await?;
        let ended = rules.into_iter().find(|rule| rule.no == no);
        Ok(Some((no, read(ended.and_then(|rule| rule.ending))?)))
    }
    async fn close_rule(&self, ending: &Ending, now: Timestamp) -> AppResult<bool> {
        let Ending {
            operation,
            rule,
            last,
        } = ending;
        self.write_ending(operation, *rule, *last, now).await
    }
}

impl BillingFlowStore for D1Accounting {
    async fn roster(&self) -> AppResult<MembersVersion> {
        self.members_version().await
    }
    async fn rules(&self) -> AppResult<Vec<BillingRule>> {
        <Self as BillingStore>::rules(self).await
    }
    async fn rule_post_status(&self, rule: BillingRuleNo) -> AppResult<Delivery> {
        self.billing_post_status(rule).await
    }
    async fn occurrence_months(&self, rule: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        self.billing_months(rule).await
    }
    async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        D1Accounting::events(self).await
    }
    async fn skips(&self) -> AppResult<Vec<BillingSkip>> {
        self.billing_skips().await
    }
    async fn session(&self, id: &SessionId) -> AppResult<BillingSession> {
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
    async fn put_session(&self, session: &BillingSession) -> AppResult<()> {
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
    async fn record_session(&self, id: &SessionId) -> AppResult<FormSession> {
        <Self as RecordStore>::session(self, id).await
    }
    async fn put_record_session(&self, session: &FormSession) -> AppResult<()> {
        <Self as RecordStore>::put_session(self, session).await
    }
    async fn draft_slot(&self) -> AppResult<DraftSlot> {
        let Some(row) = self.billing_slot().await? else {
            return Ok(DraftSlot {
                version: 0,
                billing: None,
                other_edited_at: None,
            });
        };
        if let Some(form) = row.form {
            #[derive(Deserialize)]
            struct Body {
                billing: Option<InputBody>,
            }
            if let Some(input) = parse::<Body>(&form)?.billing {
                return Ok(DraftSlot {
                    version: row.version,
                    billing: Some(BillingDraft {
                        guard: DraftGuard::new(
                            read(row.draft_id.as_deref().and_then(RequestKey::parse))?,
                            read(row.revision.and_then(Revision::new))?,
                        ),
                        edited_at: crate::record::time(read(row.edited_at)?)?,
                        input: input.decode()?,
                    }),
                    other_edited_at: None,
                });
            }
        }
        let other_edited_at = if row.draft_id.is_some() {
            row.edited_at.map(crate::record::time).transpose()?
        } else {
            None
        };
        Ok(DraftSlot {
            version: row.version,
            billing: None,
            other_edited_at,
        })
    }
    async fn submitted_draft(&self, session: &SessionId) -> AppResult<Option<BillingDraft>> {
        #[derive(Deserialize)]
        struct Row {
            draft_id: String,
            revision: u64,
            edited_at: u64,
            input: String,
        }
        let row = self
            .sql(
                "SELECT draft_id,revision,edited_at,input FROM billing_submissions WHERE guild=?1 AND actor=?2 AND session=?3",
                &[self.g(), self.a(), session.as_str().into()],
            )?
            .first::<Row>(None)
            .await
            .map_err(|_| AppError::Storage(StorageError::ReadFailed))?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(BillingDraft {
            guard: DraftGuard::new(
                read(RequestKey::parse(&row.draft_id))?,
                read(Revision::new(row.revision))?,
            ),
            edited_at: crate::record::time(row.edited_at)?,
            input: parse::<InputBody>(&row.input)?.decode()?,
        }))
    }
    async fn save_draft(&self, request: &SaveBillingDraftRequest) -> AppResult<SaveDraftOutcome> {
        self.sql(
            "INSERT OR IGNORE INTO accounting_drafts(guild,actor,version) VALUES(?1,?2,0)",
            &[self.g(), self.a()],
        )?
        .run()
        .await
        .map_err(|_| unknown())?;
        let body = json(&serde_json::json!({"billing": InputBody::from(request.input())}))?;
        let batch = vec![
            self.sql(
                "INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM accounting_drafts WHERE guild=?1 AND actor=?2 AND version=?3) AND (SELECT COALESCE(MAX(roster_version),0) FROM accounting_member_changes WHERE guild=?1)=?4)",
                &[
                    self.g(),
                    self.a(),
                    number(request.expected_slot_version())?,
                    number(request.expected_roster_version())?,
                ],
            )?,
            self.sql(
                "UPDATE accounting_confirmations SET status='invalid' WHERE guild=?1 AND actor=?2 AND kind!='cancel' AND status='pending'",
                &[self.g(), self.a()],
            )?,
            self.sql(
                "UPDATE accounting_drafts SET version=version+1,draft_id=?3,revision=?4,edited_at=?5,form=?6,change_record=NULL,change_previous_seq=NULL,change_intent=NULL,change_settled=NULL,confirmation=NULL WHERE guild=?1 AND actor=?2",
                &[
                    self.g(),
                    self.a(),
                    request.guard().draft().as_str().into(),
                    number(request.guard().revision().get())?,
                    number(millis(request.edited_at())?)?,
                    body.into(),
                ],
            )?,
            self.sql(
                "INSERT INTO billing_submissions(guild,actor,session,draft_id,revision,edited_at,input) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                &[
                    self.g(),
                    self.a(),
                    request.session().as_str().into(),
                    request.guard().draft().as_str().into(),
                    number(request.guard().revision().get())?,
                    number(millis(request.edited_at())?)?,
                    json(&InputBody::from(request.input()))?.into(),
                ],
            )?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            return if crate::d1::retryable(&e.to_string()) {
                Ok(SaveDraftOutcome::Conflict)
            } else {
                Err(unknown())
            };
        }
        Ok(SaveDraftOutcome::Saved)
    }
    async fn discarded_guard(&self, request: &SessionId) -> AppResult<Option<DraftGuard>> {
        self.sql(
            "SELECT replaced_draft_id AS draft_id,replaced_revision AS revision FROM draft_requests WHERE guild=?1 AND actor=?2 AND kind='discard' AND request=?3",
            &[self.g(), self.a(), request.as_str().into()],
        )?
        .first::<crate::record::DraftGuardBody>(None)
        .await
        .map_err(|_| unknown())?
        .map(|g| g.decode())
        .transpose()
    }
    async fn discard_draft(&self, request: &DiscardBillingRequest) -> AppResult<DiscardOutcome> {
        let batch = vec![
            self.billing_guard(request.guard(), request.now())?,
            self.sql(
                "INSERT INTO draft_requests(guild,actor,kind,request,replaced_draft_id,replaced_revision) VALUES(?1,?2,'discard',?3,?4,?5)",
                &[
                    self.g(),
                    self.a(),
                    request.request().as_str().into(),
                    request.guard().draft().as_str().into(),
                    number(request.guard().revision().get())?,
                ],
            )?,
            self.clear_billing()?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            return if crate::d1::retryable(&e.to_string()) {
                Ok(DiscardOutcome::Conflict)
            } else {
                Err(unknown())
            };
        }
        Ok(DiscardOutcome::Discarded)
    }
    async fn created_rule(&self, request: &SessionId) -> AppResult<Option<BillingRuleNo>> {
        self.sql(
            "SELECT no FROM billing_rules WHERE guild=?1 AND request=?2 AND created_by=?3",
            &[self.g(), request.as_str().into(), self.a()],
        )?
        .first::<u64>(Some("no"))
        .await
        .map_err(|_| unknown())?
        .map(|n| read(BillingRuleNo::new(n)))
        .transpose()
    }
    async fn create_rule(&self, request: &CreateBillingRequest) -> AppResult<CreateRuleOutcome> {
        let members = MembersVersion {
            version: request.expected_roster_version(),
            members: request.members().to_vec(),
        };
        let new = NewRule {
            operation: request.request(),
            terms: request.terms(),
            members: &members,
            now: request.now(),
        };
        let (no, rule) = self.rule_statements(new).await?;
        let mut batch = vec![self.billing_guard(request.guard(), request.now())?];
        batch.extend(rule);
        batch.push(self.clear_billing()?);
        Ok(match self.write_rule(batch).await? {
            true => CreateRuleOutcome::Created(no),
            false => CreateRuleOutcome::Retry,
        })
    }
    async fn ended_rule(&self, request: &SessionId) -> AppResult<Option<BillingRuleNo>> {
        self.sql(
            "SELECT rule FROM billing_rule_endings WHERE guild=?1 AND actor=?2 AND request=?3",
            &[self.g(), self.a(), request.as_str().into()],
        )?
        .first::<u64>(Some("rule"))
        .await
        .map_err(|_| unknown())?
        .map(|n| read(BillingRuleNo::new(n)))
        .transpose()
    }
    async fn end_rule(&self, request: &EndBillingRequest) -> AppResult<EndRuleOutcome> {
        let (rule, last) = (request.rule(), request.last_month());
        let ended = self.write_ending(request.request(), rule, last, request.now());
        Ok(match ended.await? {
            true => EndRuleOutcome::Ended,
            false => EndRuleOutcome::Conflict,
        })
    }
    async fn put_skip_confirmation(&self, request: &PrepareSkipRequest) -> AppResult<()> {
        let source = match request.source() {
            SkipSource::Detail => "detail",
            SkipSource::Request => "request",
        };
        self.sql(
            "INSERT INTO billing_skip_confirmations(guild,id,actor,channel,rule,month,expires,source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            &[
                self.g(),
                request.id().as_str().into(),
                self.a(),
                request.channel().to_string().into(),
                number(request.occurrence().rule.get())?,
                request.occurrence().month.to_string().into(),
                number(millis(request.expires())?)?,
                source.into(),
            ],
        )?
        .run()
        .await
        .map_err(|_| unknown())?;
        Ok(())
    }
    async fn skip_confirmation(
        &self,
        id: &SessionId,
        channel: ChannelId,
    ) -> AppResult<Option<SkipConfirmation>> {
        self.read_skip_confirmation(id, channel).await
    }
    async fn skip_confirmation_for(
        &self,
        occurrence: BillingOccurrence,
    ) -> AppResult<Option<SessionId>> {
        self.read_skip_confirmation_for(occurrence).await
    }
    async fn confirm_skip(&self, request: &ConfirmSkipRequest) -> AppResult<ConfirmSkipOutcome> {
        self.commit_skip(request).await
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
    async fn record_due(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
        now: Timestamp,
    ) -> AppResult<()> {
        for _ in 0..8 {
            let rule = read(
                BillingStore::rules(self)
                    .await?
                    .into_iter()
                    .find(|r| r.no == no),
            )?;
            if self.billing_months(no).await?.contains(&month)
                || rule.ending.is_some_and(|last| month > last)
            {
                return Ok(());
            }
            if rule.terms.kind() == BillingKind::Variable {
                return self.request_due(&rule, month, now).await;
            }
            let events = self.events().await?;
            let MembersVersion { version, members } = self.members_version().await?;
            let event = rule.automatic_event(month, now, &events, &members)?;
            let receipt = read(event.receipt())?;
            let id = event.confirmation();
            let mut batch = vec![self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (NOT EXISTS(SELECT 1 FROM billing_occurrences WHERE guild=?1 AND rule=?2 AND month=?3) AND NOT EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2 AND last_month<?3))", &[self.g(),number(no.get())?,month.to_string().into()])?,
                self.sql("INSERT INTO billing_occurrences(guild,rule,month,created_at) VALUES(?1,?2,?3,?4)", &[self.g(),number(no.get())?,month.to_string().into(),number(millis(now)?)?])?,
            ];
            batch.push(self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT ((SELECT COALESCE(MAX(roster_version),0) FROM accounting_member_changes WHERE guild=?1)=?2)", &[self.g(),number(version)?])?);
            batch.extend(self.expense_statements(id, &receipt.preview)?);
            batch.extend(self.event_statements(&event)?);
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
