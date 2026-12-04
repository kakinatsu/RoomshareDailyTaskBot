use roomshare_domain::change::ReasonPreset;
use roomshare_domain::expense::{ShareSplit, SplitMethod};
use roomshare_domain::settlement::SettlementStatus;
use roomshare_domain::{AccountingError, ExactAmount, PositiveYen};

pub(crate) fn split(value: SplitMethod) -> &'static str {
    match value {
        SplitMethod::Share(ShareSplit::Equal) => "equal",
        SplitMethod::Share(ShareSplit::Ratio) => "ratio",
        SplitMethod::Amounts => "amounts",
    }
}

pub(crate) fn parse_split(value: &str) -> Option<SplitMethod> {
    match value {
        "equal" => Some(SplitMethod::Share(ShareSplit::Equal)),
        "ratio" => Some(SplitMethod::Share(ShareSplit::Ratio)),
        "amounts" => Some(SplitMethod::Amounts),
        _ => None,
    }
}

pub(crate) fn reason(value: ReasonPreset) -> &'static str {
    match value {
        ReasonPreset::Mistake => "mistake",
        ReasonPreset::FullRefund => "full_refund",
        ReasonPreset::NoCharge => "no_charge",
        ReasonPreset::Other => "other",
    }
}

pub(crate) fn parse_reason(value: &str) -> Option<ReasonPreset> {
    match value {
        "mistake" => Some(ReasonPreset::Mistake),
        "full_refund" => Some(ReasonPreset::FullRefund),
        "no_charge" => Some(ReasonPreset::NoCharge),
        "other" => Some(ReasonPreset::Other),
        _ => None,
    }
}

pub(crate) fn settlement(value: SettlementStatus) -> &'static str {
    match value {
        SettlementStatus::Pending => "pending",
        SettlementStatus::Discarded => "discarded",
        SettlementStatus::Committed => "committed",
    }
}

pub(crate) fn parse_settlement(value: &str) -> Option<SettlementStatus> {
    match value {
        "pending" => Some(SettlementStatus::Pending),
        "discarded" => Some(SettlementStatus::Discarded),
        "committed" => Some(SettlementStatus::Committed),
        _ => None,
    }
}

fn integer(value: &str, signed: bool) -> Result<num_bigint::BigInt, AccountingError> {
    let magnitude = if signed {
        value.strip_prefix('-').unwrap_or(value)
    } else {
        value
    };
    if magnitude.is_empty() || !magnitude.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AccountingError::InvalidNumber);
    }
    value.parse().map_err(|_| AccountingError::InvalidNumber)
}

pub(crate) fn yen(value: &str) -> Result<PositiveYen, AccountingError> {
    PositiveYen::new(integer(value, false)?)
}

pub(crate) fn exact(n: &str, d: &str) -> Result<ExactAmount, AccountingError> {
    let amount = ExactAmount::new(integer(n, true)?, integer(d, true)?)?;
    let rational = amount.as_rational();
    if rational.numer().to_string() != n || rational.denom().to_string() != d {
        return Err(AccountingError::NonCanonicalAmount);
    }
    Ok(amount)
}

#[cfg(test)]
mod tests;
