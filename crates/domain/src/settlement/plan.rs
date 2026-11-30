//! 精算の計算。だれがだれにいくら払うか（円単位）と、1円に満たない端数の繰越を求める。

use crate::revision::EventSeq;
use crate::value::Amounts;
use crate::{
    AccountingError, BalancedDelta, BookId, EventMeta, ExactAmount, MemberId, PositiveYen,
    RecordId, SettlementId,
};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

pub(crate) const CURRENT_RULES: NonZeroU32 = NonZeroU32::MIN;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettlementTransfer {
    sender: MemberId,
    receiver: MemberId,
    amount: PositiveYen,
}

impl SettlementTransfer {
    pub fn new(
        sender: MemberId,
        receiver: MemberId,
        amount: PositiveYen,
    ) -> Result<Self, AccountingError> {
        if sender == receiver {
            return Err(AccountingError::InvalidSettlementTransfer);
        }
        Ok(Self {
            sender,
            receiver,
            amount,
        })
    }

    pub fn sender(&self) -> &MemberId {
        &self.sender
    }

    pub fn receiver(&self) -> &MemberId {
        &self.receiver
    }

    pub fn amount(&self) -> &PositiveYen {
        &self.amount
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SettlementTarget {
    pub book_id: BookId,
    pub record_id: RecordId,
}

/// The values shown in a plan or supplied with a recorded confirmation.
/// A storage adapter decodes its own format version before passing these values in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettlementDetails {
    pub book_id: BookId,
    pub previous: Option<(SettlementId, EventSeq)>,
    pub through: EventSeq,
    pub target_count: usize,
    pub targets: Vec<SettlementTarget>,
    pub before: Vec<(MemberId, ExactAmount)>,
    pub transfers: Vec<SettlementTransfer>,
    pub carry: Vec<(MemberId, ExactAmount)>,
    pub calculation_rule_version: NonZeroU32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettlementPlan {
    CarryOnly(BTreeMap<MemberId, ExactAmount>),
    Ready(SettlementDetails),
}

#[derive(Debug, PartialEq, Eq)]
pub struct SettlementReceipt<'a> {
    pub id: &'a SettlementId,
    pub meta: &'a EventMeta,
    pub details: &'a SettlementDetails,
    pub delta: &'a BalancedDelta,
}

/// A projection of a confirmed settlement. The sequence includes its closing delta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettlementCheckpoint {
    pub book_id: BookId,
    pub settlement_id: SettlementId,
    pub through: EventSeq,
    pub balances: Vec<(MemberId, ExactAmount)>,
}

pub(crate) fn calculate(
    balances: &Amounts,
) -> Result<(Vec<SettlementTransfer>, Amounts), AccountingError> {
    if !balances
        .values()
        .map(ExactAmount::as_rational)
        .sum::<BigRational>()
        .is_zero()
    {
        return Err(AccountingError::InvalidSettlementBalances);
    }

    let mut targets = BTreeMap::new();
    let mut fractions = Vec::new();
    for (member, balance) in balances {
        let balance = balance.as_rational();
        let floor = balance.floor().to_integer();
        let fraction = balance - BigRational::from_integer(floor.clone());
        if !fraction.is_zero() {
            fractions.push((member, fraction, balance.is_negative()));
        }
        targets.insert(member.clone(), floor);
    }
    let count = (-targets.values().sum::<BigInt>())
        .to_usize()
        .filter(|&count| count <= fractions.len())
        .ok_or(AccountingError::InvalidSettlementBalances)?;
    fractions.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(b.0)));
    for (member, _, _) in fractions.into_iter().take(count) {
        // 端数のある人は、上で必ず targets に入れてある。
        let target = targets
            .get_mut(member)
            .ok_or(AccountingError::InvalidSettlementBalances)?;
        *target += 1;
    }

    let mut carry = Amounts::new();
    for (member, amount) in balances {
        let target = targets
            .get(member)
            .ok_or(AccountingError::InvalidSettlementBalances)?;
        let amount = ExactAmount(amount.as_rational() - target);
        if !amount.as_rational().is_zero() {
            carry.insert(member.clone(), amount);
        }
    }
    check_carry(&carry)?;
    Ok((match_transfers(targets)?, carry))
}

fn match_transfers(
    targets: BTreeMap<MemberId, BigInt>,
) -> Result<Vec<SettlementTransfer>, AccountingError> {
    let mut debt = Vec::new();
    let mut credit = Vec::new();
    for (member, target) in targets {
        if target.is_negative() {
            debt.push((member, -target));
        } else if target.is_positive() {
            credit.push((member, target));
        }
    }
    let mut transfers = Vec::new();
    loop {
        debt.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        credit.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let (Some((sender, owed)), Some((receiver, due))) = (debt.first_mut(), credit.first_mut())
        else {
            break;
        };
        let amount = std::cmp::min(&*owed, &*due).clone();
        *owed -= &amount;
        *due -= &amount;
        transfers.push(SettlementTransfer::new(
            sender.clone(),
            receiver.clone(),
            PositiveYen::new(amount)?,
        )?);
        if owed.is_zero() {
            debt.swap_remove(0);
        }
        if due.is_zero() {
            credit.swap_remove(0);
        }
    }
    if !debt.is_empty() || !credit.is_empty() {
        return Err(AccountingError::InvalidSettlementBalances);
    }
    Ok(transfers)
}

pub(crate) fn check_carry(carry: &Amounts) -> Result<(), AccountingError> {
    if carry
        .values()
        .any(|amount| amount.as_rational().abs() >= BigRational::one())
        || !carry
            .values()
            .map(ExactAmount::as_rational)
            .sum::<BigRational>()
            .is_zero()
    {
        return Err(AccountingError::InvalidSettlementBalances);
    }
    Ok(())
}

pub(crate) fn transfer_delta(
    transfers: &[SettlementTransfer],
) -> Result<BalancedDelta, AccountingError> {
    let mut senders = BTreeSet::new();
    let mut receivers = BTreeSet::new();
    let mut delta = BTreeMap::<MemberId, BigInt>::new();
    for transfer in transfers {
        senders.insert(transfer.sender());
        receivers.insert(transfer.receiver());
        *delta.entry(transfer.sender().clone()).or_default() += transfer.amount().as_integer();
        *delta.entry(transfer.receiver().clone()).or_default() -= transfer.amount().as_integer();
    }
    if !senders.is_disjoint(&receivers) {
        return Err(AccountingError::InvalidSettlementTransfer);
    }
    BalancedDelta::new(
        delta
            .into_iter()
            .map(|(member, amount)| (member, ExactAmount::from_integer(amount)))
            .collect(),
    )
}
