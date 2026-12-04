use roomshare_application::billing::VariableTerms;
use roomshare_domain::{billing::BillingSchedule, expense::ShareSplit};

fn 検証を通さず変動型設定を組み立てる(schedule: BillingSchedule) -> VariableTerms {
    VariableTerms {
        schedule,
        title: String::new(),
        description: String::new(),
        payer: String::new(),
        participants: vec![],
        split: ShareSplit::Equal,
        ratios: Default::default(),
        people: vec![],
    }
}

fn main() {}
