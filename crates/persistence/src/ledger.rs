use roomshare_domain::ledger::{EntryKind, RecordFamily, RecordStep};
/// 保存されている種類の名前（`accounting_events.kind` 列）。
pub fn kind_name(kind: EntryKind) -> &'static str {
    use RecordFamily::{Adjustment, Expense};
    use RecordStep::{Cancelled, Corrected, Registered};
    match kind {
        EntryKind::Record(Expense, Registered) => "expense_registered",
        EntryKind::Record(Expense, Corrected) => "expense_corrected",
        EntryKind::Record(Expense, Cancelled) => "expense_cancelled",
        EntryKind::Record(Adjustment, Registered) => "adjustment_registered",
        EntryKind::Record(Adjustment, Corrected) => "adjustment_corrected",
        EntryKind::Record(Adjustment, Cancelled) => "adjustment_cancelled",
        EntryKind::SettlementConfirmed => "settlement_confirmed",
    }
}

/// 知らない名前なら `None`。
pub fn entry_kind(name: &str) -> Option<EntryKind> {
    use RecordFamily::{Adjustment, Expense};
    use RecordStep::{Cancelled, Corrected, Registered};
    Some(match name {
        "expense_registered" => EntryKind::Record(Expense, Registered),
        "expense_corrected" => EntryKind::Record(Expense, Corrected),
        "expense_cancelled" => EntryKind::Record(Expense, Cancelled),
        "adjustment_registered" => EntryKind::Record(Adjustment, Registered),
        "adjustment_corrected" => EntryKind::Record(Adjustment, Corrected),
        "adjustment_cancelled" => EntryKind::Record(Adjustment, Cancelled),
        "settlement_confirmed" => EntryKind::SettlementConfirmed,
        _ => return None,
    })
}

#[cfg(feature = "test-support")]
pub mod fixtures;
pub mod tables;
#[cfg(test)]
mod tests;
