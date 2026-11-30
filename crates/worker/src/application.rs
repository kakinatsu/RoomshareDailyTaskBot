//! Worker の各所が使う、立替・残高調整の業務層の名前と、Worker の時計。
pub use crate::error::*;
pub use roomshare_application::draft::{ConfirmationId, DraftGuard, RequestKey};
pub use roomshare_application::record::flow::{
    DraftScreen, Entry, Opening, RecordScreen, Records, Scope, Submission,
};
pub use roomshare_application::record::*;
#[cfg(target_arch = "wasm32")]
use roomshare_domain::time::Timestamp;
pub use roomshare_presentation::amount::mixed;

/// 今の時刻（Worker の `Date.now()` のミリ秒）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn now() -> u64 {
    worker::Date::now().as_millis()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn instant(now: u64) -> AppResult<Timestamp> {
    Timestamp::from_unix_millis(now).ok_or_else(invalid_data)
}
