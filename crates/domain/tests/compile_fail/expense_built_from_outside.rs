// 検証済みの立替は外から組み立てられない。作るときは ExpenseForm::validate を通り、
// 件名・説明・立替日・人・金額・分け方が確かめられる。
use roomshare_domain::ExpenseTerms;
use roomshare_domain::expense::Expense;

fn forge(terms: ExpenseTerms) -> Expense {
    Expense {
        title: String::new(),
        description: String::new(),
        expense_date: None,
        people: Vec::new(),
        participants: Vec::new(),
        terms,
    }
}

fn main() {}
