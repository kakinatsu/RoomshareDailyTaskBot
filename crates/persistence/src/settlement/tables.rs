use crate::record::tables::{member, member_no, ordered};
use crate::record::{exact, exact_parts, invalid, millis, read, time};
use roomshare_application::ids::SessionId;
use roomshare_application::record::{AppResult, Member};
use roomshare_application::settlement::flow::SavedPlan;
use roomshare_application::settlement::Plan;
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::settlement::{SettlementConfirmation, SettlementStatus};
use roomshare_domain::{ExactAmount, MemberId, SettlementId, SettlementTransfer};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanRow {
    pub id: String,
    pub actor: String,
    pub expires: u64,
    pub status: String,
    pub rule_version: u32,
    pub through_seq: u64,
    pub previous_seq: Option<u64>,
    pub previous_at: Option<u64>,
    pub latest_expense_at: Option<u64>,
    pub roster_version: u64,
    pub committed_at: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BalanceRow {
    pub plan: String,
    pub member: u64,
    pub position: u64,
    pub name: String,
    pub discord_user_id: Option<String>,
    #[serde(deserialize_with = "crate::record::tables::flag")]
    pub active: bool,
    pub before_position: Option<u64>,
    pub before_n: Option<String>,
    pub before_d: Option<String>,
    pub carry_position: Option<u64>,
    pub carry_n: Option<String>,
    pub carry_d: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TransferRow {
    pub plan: String,
    pub position: u64,
    pub sender: u64,
    pub receiver: u64,
    pub amount: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TargetRow {
    pub plan: String,
    pub seq: u64,
    pub position: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SettlementRow {
    pub no: u64,
    pub seq: u64,
    pub plan: String,
}

fn position<T>(rows: &[(MemberId, T)], id: &MemberId) -> AppResult<Option<u64>> {
    rows.iter()
        .position(|(m, _)| m == id)
        .map(|i| u64::try_from(i).map_err(|_| invalid()))
        .transpose()
}
pub type PlanRows = (PlanRow, Vec<BalanceRow>, Vec<TransferRow>, Vec<TargetRow>);
impl PlanRow {
    pub fn encode(
        id: &SessionId,
        actor: DiscordUserId,
        expires: roomshare_domain::time::Timestamp,
        version: u64,
        p: &Plan,
    ) -> AppResult<PlanRows> {
        let plan = id.as_str();
        let balances = p
            .members
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let before = p
                    .before
                    .iter()
                    .find(|(id, _)| id == m.id())
                    .map(|(_, a)| exact_parts(a));
                let carry = p
                    .carry
                    .iter()
                    .find(|(id, _)| id == m.id())
                    .map(|(_, a)| exact_parts(a));
                Ok(BalanceRow {
                    plan: plan.into(),
                    member: member_no(m.id())?,
                    position: u64::try_from(i).map_err(|_| invalid())?,
                    name: m.name().as_str().to_owned(),
                    discord_user_id: m.discord().map(|d| d.to_string()),
                    active: m.is_active(),
                    before_position: position(&p.before, m.id())?,
                    before_n: before.as_ref().map(|(n, _)| n.clone()),
                    before_d: before.map(|(_, d)| d),
                    carry_position: position(&p.carry, m.id())?,
                    carry_n: carry.as_ref().map(|(n, _)| n.clone()),
                    carry_d: carry.map(|(_, d)| d),
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        if balances
            .iter()
            .filter(|b| b.before_position.is_some())
            .count()
            != p.before.len()
            || balances
                .iter()
                .filter(|b| b.carry_position.is_some())
                .count()
                != p.carry.len()
        {
            return Err(invalid());
        }
        let transfers = p
            .transfers
            .iter()
            .enumerate()
            .map(|(i, t)| {
                Ok(TransferRow {
                    plan: plan.into(),
                    position: u64::try_from(i).map_err(|_| invalid())?,
                    sender: member_no(t.sender())?,
                    receiver: member_no(t.receiver())?,
                    amount: t.amount().as_integer().to_string(),
                })
            })
            .collect::<AppResult<_>>()?;
        let targets = p
            .targets
            .iter()
            .enumerate()
            .map(|(i, s)| {
                Ok(TargetRow {
                    plan: plan.into(),
                    seq: s.get(),
                    position: u64::try_from(i).map_err(|_| invalid())?,
                })
            })
            .collect::<AppResult<_>>()?;
        Ok((
            Self {
                id: plan.into(),
                actor: actor.to_string(),
                expires: millis(expires)?,
                status: crate::stored::settlement(SettlementStatus::Pending).into(),
                rule_version: p.rule_version.get(),
                through_seq: p.through.map_or(0, EventSeq::get),
                previous_seq: p.previous.as_ref().map(|(_, s)| s.get()),
                previous_at: p.previous_at.map(millis).transpose()?,
                latest_expense_at: p.latest_expense_at.map(millis).transpose()?,
                roster_version: version,
                committed_at: None,
            },
            balances,
            transfers,
            targets,
        ))
    }
    pub fn decode(
        &self,
        balances: &[BalanceRow],
        transfers: &[TransferRow],
        targets: &[TargetRow],
        settlements: &[SettlementRow],
    ) -> AppResult<SavedPlan> {
        let balances = ordered(
            balances
                .iter()
                .filter(|b| b.plan == self.id)
                .map(|b| (b.position, b))
                .collect(),
        )?;
        let mut before = vec![];
        let mut carry = vec![];
        let members = balances
            .iter()
            .map(|b| {
                let id = member(b.member)?;
                fn amount(
                    pos: Option<u64>,
                    n: Option<&str>,
                    d: Option<&str>,
                ) -> AppResult<Option<(u64, ExactAmount)>> {
                    match (pos, n, d) {
                        (None, None, None) => Ok(None),
                        (Some(p), Some(n), Some(d)) => Ok(Some((p, exact(n, d)?))),
                        (None, Some(_), Some(_))
                        | (None, None, Some(_))
                        | (None, Some(_), None)
                        | (Some(_), None, None)
                        | (Some(_), Some(_), None)
                        | (Some(_), None, Some(_)) => Err(invalid()),
                    }
                }
                if let Some((p, a)) = amount(
                    b.before_position,
                    b.before_n.as_deref(),
                    b.before_d.as_deref(),
                )? {
                    before.push((p, (id.clone(), a)));
                }
                if let Some((p, a)) =
                    amount(b.carry_position, b.carry_n.as_deref(), b.carry_d.as_deref())?
                {
                    carry.push((p, (id.clone(), a)));
                }
                Ok(Member::new(
                    id,
                    crate::record::display_name(&b.name)?,
                    b.discord_user_id
                        .as_deref()
                        .map(|d| read(DiscordUserId::parse(d)))
                        .transpose()?,
                    if b.active {
                        roomshare_domain::member::Participation::Active
                    } else {
                        roomshare_domain::member::Participation::Inactive
                    },
                ))
            })
            .collect::<AppResult<_>>()?;
        let transfers = ordered(
            transfers
                .iter()
                .filter(|t| t.plan == self.id)
                .map(|t| {
                    Ok((
                        t.position,
                        SettlementTransfer::new(
                            member(t.sender)?,
                            member(t.receiver)?,
                            crate::stored::yen(&t.amount).map_err(|_| invalid())?,
                        )
                        .map_err(|_| invalid())?,
                    ))
                })
                .collect::<AppResult<_>>()?,
        )?;
        let targets = ordered(
            targets
                .iter()
                .filter(|t| t.plan == self.id)
                .map(|t| Ok((t.position, read(EventSeq::new(t.seq))?)))
                .collect::<AppResult<_>>()?,
        )?;
        let previous = self
            .previous_seq
            .map(|s| -> AppResult<_> {
                let row = read(settlements.iter().find(|r| r.seq == s))?;
                Ok((
                    SettlementId::parse(&format!("S-{}", row.no)).map_err(|_| invalid())?,
                    read(EventSeq::new(s))?,
                ))
            })
            .transpose()?;
        Ok(SavedPlan {
            id: read(SessionId::parse(&self.id))?,
            rules: SettlementConfirmation::restore(
                read(DiscordUserId::parse(&self.actor))?,
                read(crate::stored::parse_settlement(&self.status))?,
                time(self.expires)?,
            ),
            plan: Plan {
                rule_version: read(NonZeroU32::new(self.rule_version))?,
                through: EventSeq::new(self.through_seq),
                previous,
                targets,
                before: ordered(before)?,
                carry: ordered(carry)?,
                transfers,
                members,
                previous_at: self.previous_at.map(time).transpose()?,
                latest_expense_at: self.latest_expense_at.map(time).transpose()?,
            },
        })
    }
}
