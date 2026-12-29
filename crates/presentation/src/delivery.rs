//! 会計の公開投稿の状態の文言。
use roomshare_application::record::Delivery;
use serde_json::{json, Value};

pub fn delivery_text(delivery: Delivery) -> &'static str {
    match delivery {
        Delivery::Sent => ja!("delivery.sent"),
        Delivery::Pending => ja!("delivery.pending"),
        Delivery::Failed => ja!("delivery.failed"),
        Delivery::Sending => ja!("delivery.unknown"),
    }
}

/// Discord の投稿の `content` の上限。
const CONTENT_LIMIT: usize = 2000;

/// 遅れて出す投稿に、そのことを添える。文字数の上限を超えるなら添えない。
pub fn posted_late(mut post: Value) -> Value {
    let content = post["content"].as_str().unwrap_or_default();
    let late = format!("{}\n{content}", ja!("delivery.late"));
    let late = late.trim_end();
    if late.encode_utf16().count() <= CONTENT_LIMIT {
        post["content"] = json!(late);
    }
    post
}
