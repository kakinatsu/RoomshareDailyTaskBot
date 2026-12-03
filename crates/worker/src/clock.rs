use roomshare_application::error::invalid_data;
use roomshare_application::record::AppResult;
use roomshare_domain::time::Timestamp;

/// 今の時刻（Worker の `Date.now()` のミリ秒）。
pub(crate) fn now() -> u64 {
    worker::Date::now().as_millis()
}

pub(crate) fn instant(now: u64) -> AppResult<Timestamp> {
    Timestamp::from_unix_millis(now).ok_or_else(invalid_data)
}
