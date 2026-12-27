//! 会計の公開投稿の状態の文言。
use roomshare_application::record::Delivery;

pub fn delivery_text(delivery: Delivery) -> &'static str {
    match delivery {
        Delivery::Sent => ja!("delivery.sent"),
        Delivery::Pending => ja!("delivery.pending"),
        Delivery::Failed => ja!("delivery.failed"),
        Delivery::Sending => ja!("delivery.unknown"),
    }
}
