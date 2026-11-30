//! Native Worker 試験の入力。D1 には保存しない。
use crate::record::{
    exact, exact_parts, invalid, json, member_id, millis, parse, read, time, MemberBody,
};
use roomshare_application::ids::SessionId;
use roomshare_application::record::AppResult;
use roomshare_application::settlement::{Plan, Settlement};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::EventSeq;
use roomshare_domain::{ExactAmount, MemberId, PositiveYen, SettlementId, SettlementTransfer};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

/// 人ごとの正確な額（分子と分母）。
#[derive(Serialize, Deserialize)]
struct AmountBody {
    id: String,
    n: String,
    d: String,
}

/// 支払い（円単位の整数）。
#[derive(Serialize, Deserialize)]
struct TransferBody {
    sender: String,
    receiver: String,
    amount: String,
}

/// 試験で部分的に壊すための案。
#[derive(Serialize, Deserialize)]
struct PlanBody {
    rule_version: u32,
    previous: Option<(String, u64)>,
    through: u64,
    targets: Vec<u64>,
    before: Vec<AmountBody>,
    transfers: Vec<TransferBody>,
    carry: Vec<AmountBody>,
    members: Vec<MemberBody>,
    previous_at: Option<u64>,
    latest_expense_at: Option<u64>,
}

/// 試験で部分的に壊すための精算。
#[derive(Serialize, Deserialize)]
struct SettlementBody {
    id: String,
    confirmation: String,
    actor: String,
    at: u64,
    seq: u64,
    plan: PlanBody,
}

fn amounts(rows: &[(MemberId, ExactAmount)]) -> Vec<AmountBody> {
    rows.iter()
        .map(|(id, a)| {
            let (n, d) = exact_parts(a);
            AmountBody {
                id: id.as_str().into(),
                n,
                d,
            }
        })
        .collect()
}

fn read_amounts(rows: &[AmountBody]) -> AppResult<Vec<(MemberId, ExactAmount)>> {
    rows.iter()
        .map(|a| Ok((member_id(&a.id)?, exact(&a.n, &a.d)?)))
        .collect()
}

/// 円単位の正の額。書き方は1通りだけ受ける（先頭の 0 などを受けると、案どうしの比べ方が変わるため）。
fn yen(value: &str) -> AppResult<PositiveYen> {
    let amount = crate::stored::yen(value).map_err(|_| invalid())?;
    if amount.as_integer().to_string() != value {
        return Err(invalid());
    }
    Ok(amount)
}

fn seq(value: u64) -> AppResult<EventSeq> {
    read(EventSeq::new(value))
}

impl PlanBody {
    fn encode(p: &Plan) -> AppResult<Self> {
        Ok(Self {
            rule_version: p.rule_version.get(),
            previous: p
                .previous
                .as_ref()
                .map(|(id, seq)| (id.as_str().into(), seq.get())),
            through: p.through.map_or(0, EventSeq::get),
            targets: p.targets.iter().map(|s| s.get()).collect(),
            before: amounts(&p.before),
            transfers: p
                .transfers
                .iter()
                .map(|t| TransferBody {
                    sender: t.sender().as_str().into(),
                    receiver: t.receiver().as_str().into(),
                    amount: t.amount().as_integer().to_string(),
                })
                .collect(),
            carry: amounts(&p.carry),
            members: p.members.iter().map(MemberBody::from).collect(),
            previous_at: p.previous_at.map(millis).transpose()?,
            latest_expense_at: p.latest_expense_at.map(millis).transpose()?,
        })
    }

    fn decode(&self) -> AppResult<Plan> {
        Ok(Plan {
            rule_version: read(NonZeroU32::new(self.rule_version))?,
            previous: self
                .previous
                .as_ref()
                .map(|(id, s)| -> AppResult<_> {
                    Ok((SettlementId::parse(id).map_err(|_| invalid())?, seq(*s)?))
                })
                .transpose()?,
            through: EventSeq::new(self.through),
            targets: self
                .targets
                .iter()
                .map(|s| seq(*s))
                .collect::<AppResult<_>>()?,
            before: read_amounts(&self.before)?,
            transfers: self
                .transfers
                .iter()
                .map(|t| {
                    SettlementTransfer::new(
                        member_id(&t.sender)?,
                        member_id(&t.receiver)?,
                        yen(&t.amount)?,
                    )
                    .map_err(|_| invalid())
                })
                .collect::<AppResult<_>>()?,
            carry: read_amounts(&self.carry)?,
            members: self
                .members
                .iter()
                .map(MemberBody::decode)
                .collect::<AppResult<_>>()?,
            previous_at: self.previous_at.map(time).transpose()?,
            latest_expense_at: self.latest_expense_at.map(time).transpose()?,
        })
    }
}

/// 試験の精算を読む。
pub fn settlement_from_json(body: &str) -> AppResult<Settlement> {
    let b: SettlementBody = parse(body)?;
    Ok(Settlement {
        id: SettlementId::parse(&b.id).map_err(|_| invalid())?,
        confirmation: read(SessionId::parse(&b.confirmation))?,
        actor: read(DiscordUserId::parse(&b.actor))?,
        at: time(b.at)?,
        seq: seq(b.seq)?,
        plan: b.plan.decode()?,
    })
}

/// 試験の精算を JSON にする。
pub fn settlement_json(s: &Settlement) -> AppResult<String> {
    json(&SettlementBody {
        id: s.id.as_str().into(),
        confirmation: s.confirmation.as_str().into(),
        actor: s.actor.to_string(),
        at: millis(s.at)?,
        seq: s.seq.get(),
        plan: PlanBody::encode(&s.plan)?,
    })
}
