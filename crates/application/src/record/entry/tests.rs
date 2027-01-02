use super::*;
use roomshare_domain::member::{DiscordUserId, DisplayName, Participation};
use roomshare_domain::MemberId;
use std::cell::{Cell, RefCell};
use std::future::Future;

/// `finished` になるまで、書いた記録が見えない保存先。別の要求がまだ処理中のところを表す。
#[derive(Default)]
struct Book {
    written: RefCell<Option<Receipt>>,
    finished: Cell<bool>,
}

fn members() -> Vec<Member> {
    vec![Member::new(
        MemberId::parse("M-1").unwrap(),
        DisplayName::parse("あおい").unwrap(),
        Some(DiscordUserId::parse("1").unwrap()),
        Participation::Active,
    )]
}

impl EntryStore for Book {
    async fn members_version(&self) -> AppResult<MembersVersion> {
        Ok(MembersVersion {
            version: 0,
            members: members(),
        })
    }
    async fn recorded(&self, _: &ConfirmationId) -> AppResult<Option<Receipt>> {
        let receipt = self.written.borrow().clone();
        Ok(receipt.filter(|_| self.finished.get()))
    }
    async fn change_target(&self, _: &RecordKey, _: ChangeIntent) -> AppResult<Change> {
        Err(ChangeError::Cancelled.into())
    }
    async fn billing_target(
        &self,
        _: BillingRuleNo,
        _: BillingMonth,
        _: Timestamp,
    ) -> AppResult<Option<Target>> {
        Ok(None)
    }
    async fn record(&self, receipt: &Receipt, _: &Premise) -> AppResult<Receipt> {
        *self.written.borrow_mut() = Some(receipt.clone());
        Ok(receipt.clone())
    }
}

struct Posts;

impl RecordPublisher for Posts {
    type Error = AppError;
    async fn check_posting(&self) -> AppResult<()> {
        Ok(())
    }
    async fn publish(&self, _: &RecordKey) -> AppResult<()> {
        Ok(())
    }
}

/// 確かめている間に別の要求が記録を終え、その後で投稿できないと分かる公開先。
struct Refusing<'a> {
    book: &'a Book,
    finishes: bool,
}

impl RecordPublisher for Refusing<'_> {
    type Error = AppError;
    async fn check_posting(&self) -> AppResult<()> {
        self.book.finished.set(self.finishes);
        Err(FormError::CandidatesChanged.into())
    }
    async fn publish(&self, _: &RecordKey) -> AppResult<()> {
        Ok(())
    }
}

fn run<P: RecordPublisher<Error = AppError>>(book: &Book, posts: &P) -> AppResult<RecordKey> {
    let now = Timestamp::from_unix_millis(0).unwrap();
    let RecordForm::Expense(form) =
        RecordForm::new_expense(&members(), DiscordUserId::parse("1").unwrap()).dated_today(now)
    else {
        panic!("立替の入力になる")
    };
    let submission = Submission {
        operation: SessionId::parse("AAAAAAAAAAAAAAAAAAAAAA").unwrap(),
        members_version: 0,
        action: Action::Register(ExpenseForm {
            title: "食材".into(),
            amount: "900".into(),
            ..form
        }),
    };
    let mut f = std::pin::pin!(submit(book, posts, &submission, now));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(result) => result,
        std::task::Poll::Pending => panic!("メモリの保存先は待たない"),
    }
}

#[test]
fn 確かめている間に同じ操作が記録を終えていれば_断らずにその結果を返す() {
    let book = Book::default();
    let recorded = run(&book, &Posts).unwrap();
    let refusing = |finishes| Refusing {
        book: &book,
        finishes,
    };
    assert_eq!(
        run(&book, &refusing(false)),
        Err(FormError::CandidatesChanged.into())
    );
    assert_eq!(run(&book, &refusing(true)), Ok(recorded));
}
