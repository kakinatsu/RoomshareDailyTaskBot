use crate::record::{invalid, read, ExpenseInputBody};
use roomshare_application::billing::{
    BillingInput, BillingKind, BillingRule, BillingTerms, FixedTerms, VariableTerms,
};
use roomshare_application::ids::{ChannelId, GuildId, SessionId};
use roomshare_application::record::{AppResult, RecordForm};
use roomshare_dialogue::billing::{BillingSession, BillingStage};
use roomshare_domain::billing::*;
use roomshare_domain::member::DiscordUserId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OccurrenceBody {
    pub rule: u64,
    pub month: String,
    pub interval: u32,
}
impl From<BillingOccurrence> for OccurrenceBody {
    fn from(v: BillingOccurrence) -> Self {
        Self {
            rule: v.rule.get(),
            month: v.month.to_string(),
            interval: v.interval.get(),
        }
    }
}
impl OccurrenceBody {
    pub fn decode(&self) -> AppResult<BillingOccurrence> {
        Ok(BillingOccurrence {
            rule: read(BillingRuleNo::new(self.rule))?,
            month: BillingMonth::parse(&self.month).map_err(|_| invalid())?,
            interval: IntervalMonths::new(self.interval).map_err(|_| invalid())?,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputBody {
    #[serde(default = "fixed")]
    pub kind: String,
    pub expense: ExpenseInputBody,
    pub interval: String,
    pub first_month: String,
    pub first_run: String,
}
impl From<&BillingInput> for InputBody {
    fn from(input: &BillingInput) -> Self {
        Self {
            kind: kind(input.kind).into(),
            expense: ExpenseInputBody::from(&RecordForm::Expense(input.expense.clone())),
            interval: input.interval.clone(),
            first_month: input.first_month.clone(),
            first_run: input.first_run.clone(),
        }
    }
}
impl InputBody {
    pub fn decode(&self) -> AppResult<BillingInput> {
        let RecordForm::Expense(expense) = self.expense.decode()? else {
            return Err(invalid());
        };
        Ok(BillingInput {
            kind: parse_kind(&self.kind)?,
            expense,
            interval: self.interval.clone(),
            first_month: self.first_month.clone(),
            first_run: self.first_run.clone(),
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct SessionBody {
    pub id: String,
    pub guild: String,
    pub actor: String,
    pub channel: String,
    pub expires: u64,
    pub guard: Option<crate::record::DraftGuardBody>,
    pub input: InputBody,
    pub members: Vec<crate::record::MemberBody>,
    pub stage: String,
    pub rule: Option<u64>,
    pub last_month: Option<String>,
    pub roster_version: u64,
}
impl SessionBody {
    pub fn encode(s: &BillingSession) -> AppResult<Self> {
        let (stage, rule, month) = match s.stage {
            BillingStage::Schedule => ("schedule", None, None),
            BillingStage::People => ("people", None, None),
            BillingStage::Ratio => ("ratio", None, None),
            BillingStage::Amounts => ("amounts", None, None),
            BillingStage::Confirm => ("confirm", None, None),
            BillingStage::End(rule) => ("end", Some(rule.get()), None),
            BillingStage::EndConfirm(rule, last) => {
                ("end_confirm", Some(rule.get()), Some(last.to_string()))
            }
        };
        Ok(Self {
            id: s.id.to_string(),
            guild: s.guild.to_string(),
            actor: s.actor.to_string(),
            channel: s.channel.to_string(),
            expires: crate::record::millis(s.expires)?,
            guard: s.guard.as_ref().map(Into::into),
            input: (&s.input).into(),
            members: s.members.iter().map(Into::into).collect(),
            stage: stage.into(),
            rule,
            last_month: month,
            roster_version: s.roster_version,
        })
    }
    pub fn decode(&self) -> AppResult<BillingSession> {
        let stage = match self.stage.as_str() {
            "schedule" => BillingStage::Schedule,
            "people" => BillingStage::People,
            "ratio" => BillingStage::Ratio,
            "amounts" => BillingStage::Amounts,
            "confirm" => BillingStage::Confirm,
            "end" => BillingStage::End(read(self.rule.and_then(BillingRuleNo::new))?),
            "end_confirm" => BillingStage::EndConfirm(
                read(self.rule.and_then(BillingRuleNo::new))?,
                BillingMonth::parse(read(self.last_month.as_deref())?).map_err(|_| invalid())?,
            ),
            _ => return Err(invalid()),
        };
        Ok(BillingSession {
            id: read(SessionId::parse(&self.id))?,
            guild: read(GuildId::parse(&self.guild))?,
            actor: read(DiscordUserId::parse(&self.actor))?,
            channel: read(ChannelId::parse(&self.channel))?,
            expires: crate::record::time(self.expires)?,
            guard: self.guard.as_ref().map(|g| g.decode()).transpose()?,
            input: self.input.decode()?,
            members: self
                .members
                .iter()
                .map(|m| m.decode())
                .collect::<AppResult<_>>()?,
            stage,
            roster_version: self.roster_version,
        })
    }
}

#[derive(Deserialize)]
pub struct RuleRow {
    pub kind: String,
    pub no: u64,
    pub interval_months: u32,
    pub first_month: String,
    pub first_run_date: String,
    pub from_month: String,
    pub title: String,
    pub amount: Option<String>,
    pub payer: u64,
    pub payer_name: String,
    pub split: String,
    pub last_month: Option<String>,
}
#[derive(Deserialize)]
pub struct RuleShare {
    pub rule: u64,
    pub from_month: String,
    pub member: u64,
    pub position: u64,
    pub name: String,
    pub weight_n: Option<String>,
    pub weight_d: Option<String>,
    pub amount: Option<String>,
}
impl RuleRow {
    pub fn decode(&self, shares: &[RuleShare]) -> AppResult<BillingRule> {
        use crate::record::tables::{member, ordered};
        use roomshare_application::record::{self, Member};
        use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
        let schedule = BillingSchedule {
            interval: IntervalMonths::new(self.interval_months).map_err(|_| invalid())?,
            first_month: BillingMonth::parse(&self.first_month).map_err(|_| invalid())?,
            first_run: FirstRunDate::parse(&self.first_run_date).map_err(|_| invalid())?,
        };
        if self.from_month != schedule.first_month.to_string() {
            return Err(invalid());
        }
        let mut form = ExpenseForm {
            title: self.title.clone(),
            amount: self.amount.clone().unwrap_or_default(),
            payer: member(self.payer)?.as_str().into(),
            split: Some(read(crate::stored::parse_split(&self.split))?),
            ..ExpenseForm::default()
        };
        let mut members = vec![Member::new(
            member(self.payer)?,
            crate::record::display_name(&self.payer_name)?,
            None,
            roomshare_domain::member::Participation::Active,
        )];
        for s in ordered(
            shares
                .iter()
                .filter(|s| s.rule == self.no && s.from_month == self.from_month)
                .map(|s| (s.position, s))
                .collect(),
        )? {
            let id = member(s.member)?;
            form.participants.push(id.as_str().into());
            if !members.iter().any(|m| m.id() == &id) {
                members.push(Member::new(
                    id.clone(),
                    crate::record::display_name(&s.name)?,
                    None,
                    roomshare_domain::member::Participation::Active,
                ));
            }
            match form.split {
                Some(SplitMethod::Share(ShareSplit::Ratio)) => {
                    form.ratios.insert(
                        id.as_str().into(),
                        crate::record::exact(
                            read(s.weight_n.as_deref())?,
                            read(s.weight_d.as_deref())?,
                        )?
                        .decimal_or_fraction(),
                    );
                }
                Some(SplitMethod::Amounts) => {
                    form.amounts
                        .insert(id.as_str().into(), read(s.amount.as_ref())?.clone());
                }
                Some(SplitMethod::Share(ShareSplit::Equal)) | None => {}
            }
        }
        Ok(BillingRule {
            no: read(BillingRuleNo::new(self.no))?,
            terms: match parse_kind(&self.kind)? {
                BillingKind::Fixed => BillingTerms::Fixed(FixedTerms::new(
                    schedule,
                    record::calculate(&RecordForm::Expense(form), &members)?,
                )?),
                BillingKind::Variable => {
                    if self.amount.is_some() {
                        return Err(invalid());
                    }
                    BillingTerms::Variable(VariableTerms::new(schedule, form, &members)?)
                }
            },
            ending: self
                .last_month
                .as_deref()
                .map(|m| BillingMonth::parse(m).map_err(|_| invalid()))
                .transpose()?,
        })
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn billing_post_outcome_fields(
    outcome: roomshare_application::billing::delivery::BillingPostOutcome,
) -> (&'static str, Option<String>) {
    use roomshare_application::billing::delivery::BillingPostOutcome;
    match outcome {
        BillingPostOutcome::Sent { message_id } => ("sent", message_id.map(|id| id.to_string())),
        BillingPostOutcome::Failed { response_id } => {
            ("failed", response_id.map(|id| id.to_string()))
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn billing_request_post(
    state: roomshare_application::post::PostState,
    id: Option<&str>,
) -> AppResult<roomshare_application::billing::BillingRequestPost> {
    use roomshare_application::billing::BillingRequestPost;
    use roomshare_application::ids::{FailureResponseId, MessageId};
    use roomshare_application::record::Delivery;
    match state.delivery {
        Delivery::Sent => Ok(BillingRequestPost::Published {
            message_id: id.map(|id| read(MessageId::parse(id))).transpose()?,
        }),
        Delivery::Pending | Delivery::Sending | Delivery::Failed => {
            if let Some(id) = id {
                read(FailureResponseId::parse(id))?;
            }
            Ok(BillingRequestPost::Unpublished(state))
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub mod d1;

fn fixed() -> String {
    "fixed".into()
}
pub fn kind(kind: BillingKind) -> &'static str {
    match kind {
        BillingKind::Fixed => "fixed",
        BillingKind::Variable => "variable",
    }
}
fn parse_kind(text: &str) -> AppResult<BillingKind> {
    match text {
        "fixed" => Ok(BillingKind::Fixed),
        "variable" => Ok(BillingKind::Variable),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::{billing_post_outcome_fields, billing_request_post, invalid};
    use roomshare_application::billing::{delivery::BillingPostOutcome, BillingRequestPost};
    use roomshare_application::ids::{FailureResponseId, MessageId};
    use roomshare_application::post::PostState;
    use roomshare_application::record::Delivery;

    fn state(delivery: Delivery) -> PostState {
        PostState {
            delivery,
            attempts: None,
        }
    }

    #[test]
    fn 登録依頼の拒否応答の識別子を公開済みの投稿として読み戻さない() {
        for (delivery, id, expected) in [
            (
                Delivery::Failed,
                Some("123"),
                Ok(BillingRequestPost::Unpublished(state(Delivery::Failed))),
            ),
            (Delivery::Failed, Some("invalid"), Err(invalid())),
            (
                Delivery::Sent,
                Some("123"),
                Ok(BillingRequestPost::Published {
                    message_id: MessageId::parse("123"),
                }),
            ),
            (
                Delivery::Sent,
                None,
                Ok(BillingRequestPost::Published { message_id: None }),
            ),
        ] {
            assert_eq!(billing_request_post(state(delivery), id), expected);
        }
    }

    #[test]
    fn 定期支払いの登録通知と登録依頼は拒否応答の識別子を失敗として保存する() {
        for (outcome, status, id) in [
            (
                BillingPostOutcome::Sent {
                    message_id: MessageId::parse("123"),
                },
                "sent",
                Some("123"),
            ),
            (BillingPostOutcome::Sent { message_id: None }, "sent", None),
            (
                BillingPostOutcome::Failed {
                    response_id: FailureResponseId::parse("456"),
                },
                "failed",
                Some("456"),
            ),
            (
                BillingPostOutcome::Failed { response_id: None },
                "failed",
                None,
            ),
        ] {
            let (stored_status, stored_id) = billing_post_outcome_fields(outcome);
            assert_eq!((stored_status, stored_id.as_deref()), (status, id));
        }
    }
}
