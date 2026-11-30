// 検証済みの残高調整は外から組み立てられない。作るときは AdjustmentForm::validate を通り、
// 理由・人・金額と、二人が別の人かが確かめられる。
use roomshare_domain::ManualBalanceAdjustment;
use roomshare_domain::adjustment::Adjustment;

fn forge(terms: ManualBalanceAdjustment) -> Adjustment {
    Adjustment {
        terms,
        reason: String::new(),
    }
}

fn main() {}
