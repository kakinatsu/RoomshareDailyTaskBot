use roomshare_application::billing::delivery::{
    BillingRequestOutcome, BillingResultDelivery, BillingResultView,
};
use roomshare_application::ids::MessageId;

fn main() {
    let _ = BillingRequestOutcome::UpdateResult {
        delivery: BillingResultDelivery::Failed,
        view: BillingResultView::NoCharge,
        message_id: MessageId::parse("123"),
    };
}
