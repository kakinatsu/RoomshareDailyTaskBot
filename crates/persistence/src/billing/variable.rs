use super::*;
use roomshare_application::billing::delivery::{
    BillingRequestClaim, BillingRequestOutcome, BillingRequestStore, BillingResultDelivery,
    BillingResultView,
};
use roomshare_application::billing::entry::{SeenOccurrence, SkipStore, Skipping};
use roomshare_application::billing::{occurrence_now, BillingRequest, BillingSkip};
use roomshare_application::ids::ChannelId;
use roomshare_application::record::Member;
use roomshare_dialogue::billing::flow::{
    ConfirmSkipOutcome, ConfirmSkipRequest, SkipConfirmation, SkipSource,
};
use roomshare_domain::billing::OccurrenceState;
use roomshare_domain::revision::EventSeq;

#[derive(Deserialize)]
struct RequestRow {
    rule: u64,
    month: String,
    status: String,
    message_id: Option<String>,
    first_tried: Option<u64>,
    tried: Option<u64>,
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
            post: crate::billing::billing_request_post(
                post_state(&self.status, self.first_tried, self.tried)?,
                self.message_id.as_deref(),
            )?,
        })
    }
}

#[derive(Deserialize)]
struct SkipConfirmationRow {
    id: String,
    channel: String,
    rule: u64,
    month: String,
    expires: u64,
    source: String,
}
impl SkipConfirmationRow {
    fn decode(self) -> AppResult<SkipConfirmation> {
        let source = match self.source.as_str() {
            "request" => SkipSource::Request,
            "detail" => SkipSource::Detail,
            _ => return Err(invalid()),
        };
        Ok(SkipConfirmation {
            id: read(SessionId::parse(&self.id))?,
            channel: read(ChannelId::parse(&self.channel))?,
            rule: read(BillingRuleNo::new(self.rule))?,
            month: BillingMonth::parse(&self.month).map_err(|_| invalid())?,
            expires: crate::record::time(self.expires)?,
            source,
        })
    }
}

const INSERT_SKIP: &str = "INSERT INTO billing_skips(guild,rule,month,actor,at,title,confirmation,through_seq) VALUES(?1,?2,?3,?4,?5,?6,?7,(SELECT COALESCE(MAX(seq),0) FROM ledger_events WHERE guild=?1))";

/// 回（?1 サーバー、?2 設定、?3 月）の、いちばん新しい立替のイベント。なければ 0。
const NEWEST_EVENT: &str = "(SELECT COALESCE(MAX(e.seq),0) FROM billing_occurrence_records r JOIN ledger_events e ON e.guild=r.guild AND e.record=r.record WHERE r.guild=?1 AND r.rule=?2 AND r.month=?3)";

/// 同じ回が、今も請求なしのままか。請求なしの後に登録し直していれば、そうではない。
fn skipped_now() -> String {
    format!("EXISTS(SELECT 1 FROM billing_skips WHERE guild=?1 AND rule=?2 AND month=?3 AND through_seq>={NEWEST_EVENT})")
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
    ) -> AppResult<OccurrenceState> {
        Ok(occurrence_now(
            &self.events().await?,
            &self.billing_skips().await?,
            no,
            month,
        )
        .state)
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
        let batch = vec![
            self.sql("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (NOT EXISTS(SELECT 1 FROM billing_occurrences WHERE guild=?1 AND rule=?2 AND month=?3) AND NOT EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2 AND last_month<?3))", &[self.g(), number(rule.no.get())?, month.to_string().into()])?,
            self.sql("INSERT INTO billing_occurrences(guild,rule,month,created_at) VALUES(?1,?2,?3,?4)", &[self.g(), number(rule.no.get())?, month.to_string().into(), number(millis(now)?)?])?,
            self.sql("INSERT INTO billing_requests(guild,rule,month,status) VALUES(?1,?2,?3,'pending')", &[self.g(), number(rule.no.get())?, month.to_string().into()])?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            // 同じ回の先行処理・終了・成功後の応答消失は保存済みの事実から判定する。
            if self.billing_months(rule.no).await?.contains(&month) {
                return Ok(());
            }
            let latest = read(
                BillingStore::rules(self)
                    .await?
                    .into_iter()
                    .find(|r| r.no == rule.no),
            )?;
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
        self.billing_rows::<Row>("SELECT s.rule,s.month,s.title,s.actor,s.at,s.through_seq,s.ordinal,r.interval_months FROM billing_skips s JOIN billing_rules r ON r.guild=s.guild AND r.no=s.rule WHERE s.guild=?1 ORDER BY s.at,s.rule,s.month").await?.into_iter().map(|r| Ok(BillingSkip {
                    after: match r.through_seq { 0 => None, n => Some(read(roomshare_domain::revision::EventSeq::new(n))?) },
                    order: r.ordinal,
                    occurrence: BillingOccurrence {
                        rule: read(BillingRuleNo::new(r.rule))?,
                        month: BillingMonth::parse(&r.month).map_err(|_| invalid())?,
                        interval: IntervalMonths::new(r.interval_months).map_err(|_| invalid())?,
                    },
                    title: r.title,
                    actor: read(DiscordUserId::parse(&r.actor))?,
                    at: crate::record::time(r.at)?,
                })).collect()
    }
    pub(super) async fn read_skip_confirmation(
        &self,
        id: &SessionId,
        channel: ChannelId,
    ) -> AppResult<Option<SkipConfirmation>> {
        self.sql(
            "SELECT id,channel,rule,month,expires,source FROM billing_skip_confirmations WHERE guild=?1 AND id=?2 AND actor=?3 AND channel=?4",
            &[
                self.g(),
                id.as_str().into(),
                self.a(),
                channel.to_string().into(),
            ],
        )?
        .first::<SkipConfirmationRow>(None)
        .await
        .map_err(|_| unknown())?
        .map(SkipConfirmationRow::decode)
        .transpose()
    }
    pub(super) async fn read_skip_confirmation_for(
        &self,
        o: BillingOccurrence,
    ) -> AppResult<Option<SessionId>> {
        self.sql(
            "SELECT confirmation FROM billing_skips WHERE guild=?1 AND rule=?2 AND month=?3 AND actor=?4 ORDER BY ordinal DESC LIMIT 1",
            &[
                self.g(),
                number(o.rule.get())?,
                o.month.to_string().into(),
                self.a(),
            ],
        )?
        .first::<String>(Some("confirmation"))
        .await
        .map_err(|_| unknown())?
        .map(|s| read(SessionId::parse(&s)))
        .transpose()
    }
    pub(super) async fn commit_skip(
        &self,
        request: &ConfirmSkipRequest,
    ) -> AppResult<ConfirmSkipOutcome> {
        let o = request.occurrence();
        let batch = vec![
            self.pending_occurrence_guard(o, false)?,
            self.sql(
                "INSERT INTO write_guards(ok) SELECT NULL WHERE NOT EXISTS(SELECT 1 FROM billing_skip_confirmations WHERE guild=?1 AND id=?2 AND actor=?3 AND channel=?4 AND expires>?5)",
                &[
                    self.g(),
                    request.confirmation().as_str().into(),
                    self.a(),
                    request.channel().to_string().into(),
                    number(millis(request.now())?)?,
                ],
            )?,
            self.sql(
                INSERT_SKIP,
                &[
                    self.g(),
                    number(o.rule.get())?,
                    o.month.to_string().into(),
                    self.a(),
                    number(millis(request.now())?)?,
                    request.title().into(),
                    request.confirmation().as_str().into(),
                ],
            )?,
            self.sql(
                "UPDATE billing_requests SET result_status='pending' WHERE guild=?1 AND rule=?2 AND month=?3",
                &[self.g(), number(o.rule.get())?, o.month.to_string().into()],
            )?,
        ];
        if let Err(e) = self.db.batch(batch).await {
            return if crate::d1::retryable(&e.to_string()) {
                Ok(ConfirmSkipOutcome::Conflict)
            } else {
                Err(unknown())
            };
        }
        Ok(ConfirmSkipOutcome::Skipped)
    }
    /// 回が `seen` のままで、操作できることを確かめ、回がまだなければ作る。出してある登録依頼は、結果を反映し直す。
    pub(crate) fn occurrence_statements(
        &self,
        seen: &SeenOccurrence,
        now: Timestamp,
        skipping: bool,
    ) -> AppResult<Vec<D1PreparedStatement>> {
        let of = |rest: Vec<JsValue>| -> AppResult<Vec<JsValue>> {
            let mut values = vec![
                self.g(),
                number(seen.rule.get())?,
                seen.month.to_string().into(),
            ];
            values.extend(rest);
            Ok(values)
        };
        // 終了した後の月では、既にある回を請求なしにすることだけができる。
        let open = if skipping {
            "EXISTS(SELECT 1 FROM billing_occurrences WHERE guild=?1 AND rule=?2 AND month=?3)"
        } else {
            "0"
        };
        Ok(vec![
            self.sql(
                &format!("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT ({NEWEST_EVENT}=?4 AND (SELECT COALESCE(MAX(ordinal),0) FROM billing_skips WHERE guild=?1 AND rule=?2 AND month=?3)=?5 AND (NOT EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2 AND last_month<?3) OR {open}))"),
                &of(vec![
                    number(seen.event.map_or(0, EventSeq::get))?,
                    number(seen.skip.unwrap_or(0))?,
                ])?,
            )?,
            self.sql(
                "INSERT OR IGNORE INTO billing_occurrences(guild,rule,month,created_at) VALUES(?1,?2,?3,?4)",
                &of(vec![number(millis(now)?)?])?,
            )?,
            self.sql(
                "UPDATE billing_requests SET result_status='pending' WHERE guild=?1 AND rule=?2 AND month=?3",
                &of(vec![])?,
            )?,
        ])
    }
    pub(crate) fn pending_occurrence_guard(
        &self,
        o: BillingOccurrence,
        registration: bool,
    ) -> AppResult<D1PreparedStatement> {
        // Discord では登録し直せない。立替も請求なしもない回だけを登録する。
        let open = if registration {
            "NOT EXISTS(SELECT 1 FROM billing_occurrence_records WHERE guild=?1 AND rule=?2 AND month=?3) AND NOT EXISTS(SELECT 1 FROM billing_rule_endings WHERE guild=?1 AND rule=?2 AND last_month<?3)".to_owned()
        } else {
            format!("({NEWEST_EVENT}=0 OR EXISTS(SELECT 1 FROM ledger_events e JOIN record_changes c ON c.guild=e.guild AND c.confirmation=e.confirmation WHERE e.guild=?1 AND e.seq={NEWEST_EVENT} AND e.kind='expense_cancelled' AND c.reason_preset IS NOT 'no_charge'))")
        };
        self.sql(&format!("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM billing_occurrences o JOIN billing_rules r ON r.guild=o.guild AND r.no=o.rule WHERE o.guild=?1 AND o.rule=?2 AND o.month=?3 AND r.kind='variable') AND NOT {} AND {open})", skipped_now()), &[self.g(), number(o.rule.get())?, o.month.to_string().into()])
    }
}

impl SkipStore for D1Accounting {
    async fn skipped(&self, id: &SessionId) -> AppResult<Option<(BillingRuleNo, BillingMonth)>> {
        #[derive(Deserialize)]
        struct Row {
            rule: u64,
            month: String,
        }
        self.sql(
            "SELECT rule,month FROM billing_skips WHERE guild=?1 AND confirmation=?2 AND actor=?3",
            &[self.g(), id.as_str().into(), self.a()],
        )?
        .first::<Row>(None)
        .await
        .map_err(|_| AppError::Storage(StorageError::ReadFailed))?
        .map(|row| {
            Ok((
                read(BillingRuleNo::new(row.rule))?,
                BillingMonth::parse(&row.month).map_err(|_| invalid())?,
            ))
        })
        .transpose()
    }
    async fn skip(&self, skipping: &Skipping, title: &str, now: Timestamp) -> AppResult<bool> {
        let SeenOccurrence { rule, month, .. } = skipping.seen;
        let mut batch = self.occurrence_statements(&skipping.seen, now, true)?;
        batch.push(self.sql(
            INSERT_SKIP,
            &[
                self.g(),
                number(rule.get())?,
                month.to_string().into(),
                self.a(),
                number(millis(now)?)?,
                title.into(),
                skipping.operation.as_str().into(),
            ],
        )?);
        match self.db.batch(batch).await {
            Ok(_) => Ok(true),
            Err(error)
                if crate::d1::retryable(&error.to_string())
                    || error
                        .to_string()
                        .contains("UNIQUE constraint failed: billing_skips.") =>
            {
                Ok(false)
            }
            Err(_) => Err(unknown()),
        }
    }
}

impl BillingRequestStore for D1Accounting {
    async fn request_members(&self) -> AppResult<Vec<Member>> {
        Ok(self.members_version().await?.members)
    }
    async fn billing_requests(&self) -> AppResult<Vec<BillingRequest>> {
        self.billing_rows::<RequestRow>("SELECT billing_requests.rule,billing_requests.month,billing_requests.status,billing_requests.message_id,billing_requests.first_tried,billing_requests.tried,r.interval_months FROM billing_requests JOIN billing_rules r ON r.guild=billing_requests.guild AND r.no=billing_requests.rule WHERE billing_requests.guild=?1 AND (status!='sent' OR (status='sent' AND result_status!='sent' AND (EXISTS(SELECT 1 FROM billing_skips s WHERE s.guild=billing_requests.guild AND s.rule=billing_requests.rule AND s.month=billing_requests.month) OR EXISTS(SELECT 1 FROM billing_occurrence_records r WHERE r.guild=billing_requests.guild AND r.rule=billing_requests.rule AND r.month=billing_requests.month)))) ORDER BY rule,month").await?.into_iter().map(RequestRow::decode).collect()
    }
    async fn claim_billing_request(
        &self,
        o: BillingOccurrence,
        claim: &BillingRequestClaim,
    ) -> AppResult<bool> {
        let mut values = vec![self.g(), number(o.rule.get())?, o.month.to_string().into()];
        let query = match claim {
            BillingRequestClaim::UpdateResult => "UPDATE billing_requests SET result_status='sending' WHERE guild=?1 AND rule=?2 AND month=?3 AND status='sent' AND result_status IN ('pending','sending','failed') RETURNING rule",
            BillingRequestClaim::Publish(claim) => {
                values.push(number(millis(claim.at())?)?);
                values.push(seen(claim)?);
                "UPDATE billing_requests SET status='sending',first_tried=COALESCE(first_tried,?4),tried=?4 WHERE guild=?1 AND rule=?2 AND month=?3 AND status!='sent' AND tried IS ?5 RETURNING rule"
            }
        };
        Ok(self
            .sql(query, &values)?
            .first::<u64>(Some("rule"))
            .await
            .map_err(|_| unknown())?
            .is_some())
    }
    async fn billing_request_sent(
        &self,
        o: BillingOccurrence,
        outcome: BillingRequestOutcome,
    ) -> AppResult<()> {
        let (query, status, value) = match outcome {
            BillingRequestOutcome::UpdateResult { delivery, view } => {
                let status = match delivery {
                    BillingResultDelivery::Updated => "sent",
                    BillingResultDelivery::Failed => "failed",
                };
                (
                    // 登録のPATCH中に取消と請求なしが確定したら、古い配送結果で完了にせず再整理する。
                    format!("UPDATE billing_requests SET result_status=CASE WHEN {}=?5 THEN ?4 ELSE 'pending' END WHERE guild=?1 AND rule=?2 AND month=?3", skipped_now()),
                    status,
                    number(u64::from(view == BillingResultView::NoCharge))?,
                )
            }
            BillingRequestOutcome::Publish(outcome) => {
                let (status, message) = crate::billing::billing_post_outcome_fields(outcome);
                (
                    "UPDATE billing_requests SET status=?4,message_id=?5 WHERE guild=?1 AND rule=?2 AND month=?3 AND status='sending'".to_owned(),
                    status,
                    null(message),
                )
            }
        };
        let args = [
            self.g(),
            number(o.rule.get())?,
            o.month.to_string().into(),
            status.into(),
            value,
        ];
        self.sql(&query, &args)?
            .run()
            .await
            .map_err(|_| unknown())?;
        Ok(())
    }
}
