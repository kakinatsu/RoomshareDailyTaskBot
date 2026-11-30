use super::*;
use roomshare_application::billing::{occurrence_state, BillingRequest, BillingSkip};
use roomshare_application::ids::ChannelId;
use roomshare_domain::billing::OccurrenceState;

#[derive(Deserialize)]
struct RequestRow {
    rule: u64,
    month: String,
    status: String,
    message_id: Option<String>,
    interval_months: u32,
}
impl RequestRow {
    fn decode(self) -> AppResult<BillingRequest> {
        Ok(BillingRequest {
            occurrence: BillingOccurrence {
                rule: read(BillingRuleNo::new(self.rule))?,
                month: BillingMonth::parse(&self.month).map_err(|_| invalid())?,
                interval: IntervalMonths::new(self.interval_months).map_err(|_| invalid())?,
            },
            delivery: crate::record::delivery(&self.status)?,
            message_id: self
                .message_id
                .map(|id| read(roomshare_application::ids::MessageId::parse(&id)))
                .transpose()?,
        })
    }
}
#[derive(Deserialize)]
pub struct SkipConfirmation {
    pub id: String,
    pub channel: String,
    pub rule: u64,
    pub month: String,
    pub expires: u64,
    pub source: String,
}
impl D1Accounting {
    pub async fn billing_months(&self, no: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        #[derive(Deserialize)]
        struct Row {
            month: String,
        }
        self.sql(
            "SELECT month FROM billing_occurrences WHERE guild=?1 AND rule=?2 ORDER BY month",
            &[self.g(), number(no.get())?],
        )?
        .all()
        .await
        .map_err(|_| unknown())?
        .results::<Row>()
        .map_err(|_| invalid())?
        .into_iter()
        .map(|r| BillingMonth::parse(&r.month).map_err(|_| invalid()))
        .collect()
    }
    pub async fn billing_state(
        &self,
        no: BillingRuleNo,
        month: BillingMonth,
    ) -> AppResult<(OccurrenceState, Option<RecordKey>)> {
        let key = self
            .occurrences(no)
            .await?
            .into_iter()
            .find(|(m, _)| *m == month)
            .map(|(_, k)| k);
        let skipped = self
            .sql(
                "SELECT actor FROM billing_skips WHERE guild=?1 AND rule=?2 AND month=?3",
                &[self.g(), number(no.get())?, month.to_string().into()],
            )?
            .first::<String>(Some("actor"))
            .await
            .map_err(|_| unknown())?
            .is_some();
        let state = match &key {
            Some(key) => read(occurrence_state(&self.events().await?, key, skipped))?,
            None => OccurrenceState::from_records(false, skipped, None),
        };
        Ok((state, key))
    }
    pub(super) async fn request_due(
        &self,
        rule: &BillingRule,
        month: BillingMonth,
        now: Timestamp,
    ) -> AppResult<()> {
        let occurrence = rule
            .terms
            .schedule()
            .occurrence(month)
            .map_err(|_| invalid())?;
        if occurrence.at > now {
            return Err(invalid());
        }
        let batch=vec![
            self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (NOT EXISTS(SELECT 1 FROM billing_occurrences WHERE guild=?1 AND rule=?2 AND month=?3) AND NOT EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2 AND last_month<?3))", &[self.g(),number(rule.no.get())?,month.to_string().into()])?,
            self.sql("INSERT INTO billing_occurrences(guild,rule,month,created_at) VALUES(?1,?2,?3,?4)", &[self.g(),number(rule.no.get())?,month.to_string().into(),number(millis(now)?)?])?,
            self.sql("INSERT INTO billing_requests(guild,rule,month,status) VALUES(?1,?2,?3,'pending')", &[self.g(),number(rule.no.get())?,month.to_string().into()])?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            // 同じ回の先行処理・終了・成功後の応答消失は保存済みの事実から判定する。
            if self.billing_months(rule.no).await?.contains(&month) {
                return Ok(());
            }
            let latest = read(self.rules().await?.into_iter().find(|r| r.no == rule.no))?;
            if latest.ending.is_some_and(|last| month > last) {
                return Ok(());
            }
            return Err(if crate::d1::retryable(&e.to_string()) {
                stale()
            } else {
                unknown()
            });
        }
        Ok(())
    }
    pub async fn billing_requests(&self) -> AppResult<Vec<BillingRequest>> {
        self.billing_rows::<RequestRow>("SELECT billing_requests.rule,billing_requests.month,billing_requests.status,billing_requests.message_id,r.interval_months FROM billing_requests JOIN billing_rules r ON r.guild=billing_requests.guild AND r.no=billing_requests.rule WHERE billing_requests.guild=?1 AND (status IN ('pending','failed') OR (status='sent' AND result_status!='sent' AND (EXISTS(SELECT 1 FROM billing_skips s WHERE s.guild=billing_requests.guild AND s.rule=billing_requests.rule AND s.month=billing_requests.month) OR EXISTS(SELECT 1 FROM billing_occurrence_records r WHERE r.guild=billing_requests.guild AND r.rule=billing_requests.rule AND r.month=billing_requests.month)))) ORDER BY rule,month").await?.into_iter().map(RequestRow::decode).collect()
    }
    pub async fn claim_billing_request(
        &self,
        o: BillingOccurrence,
        result: bool,
    ) -> AppResult<bool> {
        let query = if result {
            "UPDATE billing_requests SET result_status='sending' WHERE guild=?1 AND rule=?2 AND month=?3 AND status='sent' AND result_status IN ('pending','sending','failed') RETURNING rule"
        } else {
            "UPDATE billing_requests SET status='sending' WHERE guild=?1 AND rule=?2 AND month=?3 AND status IN ('pending','failed') RETURNING rule"
        };
        Ok(self
            .sql(
                query,
                &[self.g(), number(o.rule.get())?, o.month.to_string().into()],
            )?
            .first::<u64>(Some("rule"))
            .await
            .map_err(|_| unknown())?
            .is_some())
    }
    pub async fn billing_request_sent(
        &self,
        o: BillingOccurrence,
        result: bool,
        sent: bool,
        message: Option<&str>,
        skipped: bool,
    ) -> AppResult<()> {
        let query = if result {
            // 登録のPATCH中に取消と請求なしが確定したら、古い配送結果で完了にせず再整理する。
            "UPDATE billing_requests SET result_status=CASE WHEN EXISTS(SELECT 1 FROM billing_skips WHERE guild=?1 AND rule=?2 AND month=?3)=?5 THEN ?4 ELSE 'pending' END WHERE guild=?1 AND rule=?2 AND month=?3"
        } else {
            "UPDATE billing_requests SET status=?4,message_id=?5 WHERE guild=?1 AND rule=?2 AND month=?3 AND status='sending'"
        };
        let mut args = vec![
            self.g(),
            number(o.rule.get())?,
            o.month.to_string().into(),
            (if sent { "sent" } else { "failed" }).into(),
        ];
        if result {
            args.push(number(u64::from(skipped))?);
        } else {
            args.push(message.map(Into::into).unwrap_or(JsValue::NULL));
        }
        self.sql(query, &args)?.run().await.map_err(|_| unknown())?;
        Ok(())
    }
    pub async fn billing_skips(&self) -> AppResult<Vec<BillingSkip>> {
        #[derive(Deserialize)]
        struct Row {
            rule: u64,
            month: String,
            title: String,
            actor: String,
            at: u64,
            interval_months: u32,
            through_seq: u64,
            ordinal: u64,
        }
        self.billing_rows::<Row>("SELECT s.rule,s.month,s.title,s.actor,s.at,s.through_seq,s.rowid AS ordinal,r.interval_months FROM billing_skips s JOIN billing_rules r ON r.guild=s.guild AND r.no=s.rule WHERE s.guild=?1 ORDER BY s.at,s.rule,s.month").await?.into_iter().map(|r| Ok(BillingSkip {
                    after: match r.through_seq { 0=>None, n=>Some(read(roomshare_domain::revision::EventSeq::new(n))?) },
                    order:r.ordinal, occurrence: BillingOccurrence { rule:read(BillingRuleNo::new(r.rule))?, month:BillingMonth::parse(&r.month).map_err(|_|invalid())?, interval:IntervalMonths::new(r.interval_months).map_err(|_|invalid())? }, title:r.title, actor:read(DiscordUserId::parse(&r.actor))?, at:crate::record::time(r.at)? })).collect()
    }
    pub async fn prepare_billing_skip(
        &self,
        id: &SessionId,
        channel: ChannelId,
        o: BillingOccurrence,
        detail: bool,
        now: Timestamp,
    ) -> AppResult<()> {
        let rule = read(self.rules().await?.into_iter().find(|r| r.no == o.rule))?;
        rule.occurrence(o.month).map_err(|_| invalid())?;
        if rule.terms.kind() != BillingKind::Variable
            || !self.billing_months(o.rule).await?.contains(&o.month)
            || !self.billing_state(o.rule, o.month).await?.0.allows_skip()
        {
            return Err(stale());
        }
        let expires = now
            .checked_add(roomshare_application::draft::CONFIRMATION_LIFETIME)
            .ok_or_else(invalid)?;
        self.sql("INSERT INTO billing_skip_confirmations(guild,id,actor,channel,rule,month,expires,source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)", &[self.g(),id.as_str().into(),self.a(),channel.to_string().into(),number(o.rule.get())?,o.month.to_string().into(),number(millis(expires)?)?,(if detail {"detail"}else{"request"}).into()])?.run().await.map_err(|_|unknown())?;
        Ok(())
    }
    pub async fn billing_skip_confirmation(
        &self,
        id: &SessionId,
        channel: ChannelId,
    ) -> AppResult<SkipConfirmation> {
        self.sql("SELECT id,channel,rule,month,expires,source FROM billing_skip_confirmations WHERE guild=?1 AND id=?2 AND actor=?3 AND channel=?4", &[self.g(),id.as_str().into(),self.a(),channel.to_string().into()])?.first::<SkipConfirmation>(None).await.map_err(|_|unknown())?.ok_or_else(stale)
    }
    pub async fn confirm_billing_skip(
        &self,
        id: &SessionId,
        channel: ChannelId,
        now: Timestamp,
    ) -> AppResult<BillingOccurrence> {
        let c = self.billing_skip_confirmation(id, channel).await?;
        let rule = read(
            self.rules()
                .await?
                .into_iter()
                .find(|r| r.no.get() == c.rule),
        )?;
        let o = rule
            .occurrence(BillingMonth::parse(&c.month).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        let already = || {
            self.sql("SELECT confirmation FROM billing_skips WHERE guild=?1 AND rule=?2 AND month=?3 AND actor=?4", &[self.g(),number(o.rule.get())?,o.month.to_string().into(),self.a()])
        };
        if already()?
            .first::<String>(Some("confirmation"))
            .await
            .map_err(|_| unknown())?
            .as_deref()
            == Some(id.as_str())
        {
            return Ok(o);
        }
        if millis(now)? >= c.expires || !self.billing_state(o.rule, o.month).await?.0.allows_skip()
        {
            return Err(stale());
        }
        let batch=vec![
            self.pending_occurrence_guard(o, false)?,
            self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT EXISTS(SELECT 1 FROM billing_skip_confirmations WHERE guild=?1 AND id=?2 AND actor=?3 AND channel=?4 AND expires>?5)", &[self.g(),id.as_str().into(),self.a(),channel.to_string().into(),number(millis(now)?)?])?,
            self.sql("INSERT INTO billing_skips(guild,rule,month,actor,at,title,confirmation,through_seq) VALUES(?1,?2,?3,?4,?5,?6,?7,(SELECT COALESCE(MAX(seq),0) FROM ledger_events WHERE guild=?1))", &[self.g(),number(o.rule.get())?,o.month.to_string().into(),self.a(),number(millis(now)?)?,rule.terms.form().title.into(),id.as_str().into()])?,
            self.sql("UPDATE billing_requests SET result_status='pending' WHERE guild=?1 AND rule=?2 AND month=?3", &[self.g(),number(o.rule.get())?,o.month.to_string().into()])?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            if already()?
                .first::<String>(Some("confirmation"))
                .await
                .map_err(|_| unknown())?
                .as_deref()
                == Some(id.as_str())
            {
                return Ok(o);
            }
            return Err(if crate::d1::retryable(&e.to_string()) {
                stale()
            } else {
                unknown()
            });
        }
        Ok(o)
    }
    pub(crate) fn pending_occurrence_guard(
        &self,
        o: BillingOccurrence,
        registration: bool,
    ) -> AppResult<D1PreparedStatement> {
        // 第一段では再登録を提供しない。関連記録・請求なしが一つでもあれば新規登録しない。
        self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM billing_occurrences o JOIN billing_rules r ON r.guild=o.guild AND r.no=o.rule WHERE o.guild=?1 AND o.rule=?2 AND o.month=?3 AND r.kind='variable') AND (NOT EXISTS(SELECT 1 FROM billing_occurrence_records WHERE guild=?1 AND rule=?2 AND month=?3) OR (?4=0 AND EXISTS(SELECT 1 FROM billing_occurrence_records r JOIN ledger_events e ON e.guild=r.guild AND e.record=r.record JOIN record_changes c ON c.guild=e.guild AND c.confirmation=e.confirmation WHERE r.guild=?1 AND r.rule=?2 AND r.month=?3 AND e.seq=(SELECT MAX(seq) FROM ledger_events WHERE guild=r.guild AND record=r.record) AND e.kind='expense_cancelled' AND c.reason_preset IS NOT 'no_charge'))) AND NOT EXISTS(SELECT 1 FROM billing_skips WHERE guild=?1 AND rule=?2 AND month=?3) AND (?4=0 OR NOT EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2 AND last_month<?3)))", &[self.g(),number(o.rule.get())?,o.month.to_string().into(),number(u64::from(registration))?])
    }
}
