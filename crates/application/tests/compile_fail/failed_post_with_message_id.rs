use roomshare_application::billing::delivery::BillingPostOutcome;
use roomshare_application::ids::MessageId;

fn main() {
    let posted_message = MessageId::parse("123");
    let _ = BillingPostOutcome::Failed {
        response_id: posted_message,
    };
}
