use roomshare_application::error::StorageError;
use worker::wasm_bindgen::JsValue;

pub(crate) fn number(value: impl Into<i128>) -> Result<JsValue, StorageError> {
    crate::d1_number::safe_integer(value).map(JsValue::from_f64)
}

pub(crate) fn retryable(message: &str) -> bool {
    message.contains("NOT NULL constraint failed: write_guards.ok")
        || message.contains("UNIQUE constraint failed: ledger_events.guild, ledger_events.seq")
        || message.contains("UNIQUE constraint failed: ledger_records.guild, ledger_records.family, ledger_records.no")
        || message.contains("UNIQUE constraint failed: settlements.guild, settlements.no")
}

/// 今の時刻（Worker の `Date.now()`）。
pub(crate) fn clock() -> roomshare_application::record::AppResult<roomshare_domain::time::Timestamp>
{
    crate::record::time(worker::Date::now().as_millis())
}
