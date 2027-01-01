//! 立替の支払と配分の条件（均等・割合・金額）と、一人ずつの負担額の正確な計算。

use crate::expense::ShareSplit;
use crate::value::{member_rows, parse_yen_input};
use crate::{AccountingError, ExactAmount, MemberId, PositiveYen};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, Zero};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllocationSpec(Allocation);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Allocation {
    Equal(Vec<MemberId>),
    Ratio(BTreeMap<MemberId, ExactAmount>),
    Amounts(BTreeMap<MemberId, BigInt>),
}

impl AllocationSpec {
    pub fn method(&self) -> super::SplitMethod {
        match &self.0 {
            Allocation::Equal(_) => super::SplitMethod::Share(ShareSplit::Equal),
            Allocation::Ratio(_) => super::SplitMethod::Share(ShareSplit::Ratio),
            Allocation::Amounts(_) => super::SplitMethod::Amounts,
        }
    }

    pub fn equal(members: Vec<MemberId>) -> Result<Self, AccountingError> {
        let members = member_rows(members.into_iter().map(|member| (member, ())))?;
        if members.is_empty() {
            return Err(AccountingError::EmptyAllocation);
        }
        Ok(Self(Allocation::Equal(members.into_keys().collect())))
    }

    pub fn ratio(rows: Vec<(MemberId, ExactAmount)>) -> Result<Self, AccountingError> {
        let weights = member_rows(rows)?;
        if weights.is_empty() {
            return Err(AccountingError::EmptyAllocation);
        }
        if !weights
            .values()
            .all(ExactAmount::is_positive_finite_decimal)
        {
            return Err(AccountingError::InvalidShare);
        }
        Ok(Self(Allocation::Ratio(weights)))
    }

    pub fn amounts(rows: Vec<(MemberId, BigInt)>) -> Result<Self, AccountingError> {
        let amounts = member_rows(rows)?;
        if amounts.is_empty() {
            return Err(AccountingError::EmptyAllocation);
        }
        if amounts.values().any(BigInt::is_negative) {
            return Err(AccountingError::InvalidShare);
        }
        Ok(Self(Allocation::Amounts(amounts)))
    }

    pub fn parse_amount_input(value: &str) -> Result<BigInt, AccountingError> {
        parse_yen_input(value)
    }

    pub fn ratio_weights(&self) -> Option<&BTreeMap<MemberId, ExactAmount>> {
        match &self.0 {
            Allocation::Ratio(weights) => Some(weights),
            Allocation::Equal(_) | Allocation::Amounts(_) => None,
        }
    }

    pub fn individual_amounts(&self) -> Option<&BTreeMap<MemberId, BigInt>> {
        match &self.0 {
            Allocation::Amounts(amounts) => Some(amounts),
            Allocation::Equal(_) | Allocation::Ratio(_) => None,
        }
    }

    fn shares(
        &self,
        amount: &PositiveYen,
    ) -> Result<BTreeMap<MemberId, ExactAmount>, AccountingError> {
        let total = BigRational::from_integer(amount.as_integer().clone());
        match &self.0 {
            Allocation::Equal(members) => {
                let share = ExactAmount(total / BigInt::from(members.len()));
                Ok(members
                    .iter()
                    .map(|member| (member.clone(), share.clone()))
                    .collect())
            }
            Allocation::Ratio(weights) => {
                let weight_sum: BigRational = weights.values().map(ExactAmount::as_rational).sum();
                let unit = total / weight_sum;
                Ok(weights
                    .iter()
                    .map(|(member, weight)| (member.clone(), ExactAmount(&unit * &weight.0)))
                    .collect())
            }
            Allocation::Amounts(amounts) => {
                if amounts.values().sum::<BigInt>() != *amount.as_integer() {
                    return Err(AccountingError::AllocationTotalMismatch);
                }
                Ok(amounts
                    .iter()
                    .map(|(member, value)| {
                        (member.clone(), ExactAmount::from_integer(value.clone()))
                    })
                    .collect())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpenseTerms {
    amount: PositiveYen,
    payer: MemberId,
    allocation: AllocationSpec,
    shares: BTreeMap<MemberId, ExactAmount>,
}

impl ExpenseTerms {
    pub fn new(
        amount: PositiveYen,
        payer: MemberId,
        allocation: AllocationSpec,
    ) -> Result<Self, AccountingError> {
        let shares = allocation.shares(&amount)?;
        debug_assert!((shares
            .values()
            .map(ExactAmount::as_rational)
            .sum::<BigRational>()
            - amount.as_integer())
        .is_zero());
        Ok(Self {
            amount,
            payer,
            allocation,
            shares,
        })
    }

    pub fn restore(
        amount: PositiveYen,
        payer: MemberId,
        allocation: AllocationSpec,
        saved_shares: Vec<(MemberId, ExactAmount)>,
    ) -> Result<Self, AccountingError> {
        let saved_shares = member_rows(saved_shares)?;
        let mut terms = Self::new(amount, payer, allocation)?;
        if terms.shares != saved_shares {
            return Err(AccountingError::SavedSharesMismatch);
        }
        terms.shares = saved_shares;
        Ok(terms)
    }

    pub fn amount(&self) -> &PositiveYen {
        &self.amount
    }

    pub fn payer(&self) -> &MemberId {
        &self.payer
    }

    pub fn allocation(&self) -> &AllocationSpec {
        &self.allocation
    }

    pub fn shares(&self) -> &BTreeMap<MemberId, ExactAmount> {
        &self.shares
    }

    /// `member` が負担する額。負担しない人は 0。
    pub fn share_of(&self, member: &MemberId) -> ExactAmount {
        self.shares
            .get(member)
            .cloned()
            .unwrap_or_else(ExactAmount::zero)
    }

    /// `member` の残高の増減（支払った額 − 負担する額）。
    pub fn delta_of(&self, member: &MemberId) -> ExactAmount {
        let paid = if *member == self.payer {
            ExactAmount::from_yen(&self.amount)
        } else {
            ExactAmount::zero()
        };
        paid.minus(&self.share_of(member))
    }
}
