use super::*;
use crate::record::{
    calculate, change_delta, Change, Delivery, ReasonInput, ReceiptKind, RecordForm,
};
use roomshare_domain::billing::{BillingMonth, BillingOccurrence, BillingRuleNo, IntervalMonths};
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::expense::{ExpenseForm, ShareSplit, SplitMethod};
use roomshare_domain::ledger::RecordNo;
use roomshare_domain::member::{DiscordUserId, DisplayName, Participation};
use roomshare_domain::revision::EventSeq;
use roomshare_domain::time::Timestamp;
use roomshare_domain::MemberId;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

fn member(id: u64, participation: Participation) -> Member {
    Member::new(
        MemberId::parse(&format!("M-{id}")).unwrap(),
        DisplayName::parse(&format!("会計メンバー{id}")).unwrap(),
        Some(DiscordUserId::parse(&id.to_string()).unwrap()),
        participation,
    )
}

fn event(seq: u64, millis: u64) -> LedgerEvent {
    let members = [
        member(1, Participation::Active),
        member(2, Participation::Active),
    ];
    let form = RecordForm::Expense(ExpenseForm {
        title: "水道代".into(),
        amount: "1201".into(),
        payer: "M-1".into(),
        participants: vec!["M-1".into(), "M-2".into()],
        split: Some(SplitMethod::Share(ShareSplit::Equal)),
        ..ExpenseForm::default()
    });
    let receipt = Receipt {
        recurring: None,
        kind: ReceiptKind::Registered {
            record: RecordKey::parse(&format!("record-{seq}")).unwrap(),
            no: RecordNo::new(seq),
        },
        confirmation: ConfirmationId::restore(&format!("confirmation-{seq}")).unwrap(),
        guard: None,
        preview: calculate(&form, &members).unwrap(),
        at: at(millis),
        delivery: Delivery::Sent,
    };
    LedgerEvent::of_record(EventSeq::new(seq).unwrap(), Actor::Member(user()), receipt).unwrap()
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_unix_millis(millis).unwrap()
}

fn user() -> DiscordUserId {
    DiscordUserId::parse("1").unwrap()
}

fn skip(order: u64, after: Option<u64>, millis: u64) -> BillingSkip {
    BillingSkip {
        after: after.and_then(EventSeq::new),
        order,
        occurrence: BillingOccurrence {
            rule: BillingRuleNo::new(1).unwrap(),
            month: BillingMonth::parse("2026-11").unwrap(),
            interval: IntervalMonths::new(1).unwrap(),
        },
        title: "電気代".into(),
        actor: user(),
        at: at(millis),
    }
}

#[test]
fn 履歴を十件ずつ表示し範囲外は最後のページに収める() {
    for (count, requested, index, total_pages, entries) in [
        (0, 0, 0, 0, vec![]),
        (0, usize::MAX, 0, 0, vec![]),
        (10, 0, 0, 1, (1..=10).rev().collect()),
        (11, 0, 0, 2, (2..=11).rev().collect()),
        (11, 1, 1, 2, vec![1]),
        (11, usize::MAX, 1, 2, vec![1]),
    ] {
        let actual = HistoryPage::new(
            (1..=count).map(|seq| event(seq, 1000)).collect(),
            vec![],
            requested,
        );
        let expected = HistoryPage {
            items: entries
                .into_iter()
                .map(|seq| HistoryItem::Event(event(seq, 1000)))
                .collect(),
            index,
            total_pages,
        };
        assert_eq!(actual, expected, "count={count}, requested={requested}");
    }
}

#[test]
fn 同時刻の請求なしは直前の記録より新しく同じ記録の後では保存順で並べる() {
    let earlier = event(1, 1000);
    let later = event(2, 1000);
    let latest = event(3, 2000);
    let skip_before_records = skip(4, None, 1000);
    let skip_between_records = skip(3, Some(1), 1000);
    let skip_after_later = skip(1, Some(2), 1000);
    let skip_after_later_again = skip(2, Some(2), 1000);
    let skip_at_latest_time = skip(5, None, 2000);
    let expected = HistoryPage {
        items: vec![
            HistoryItem::Event(latest.clone()),
            HistoryItem::Skip(skip_at_latest_time.clone()),
            HistoryItem::Skip(skip_after_later_again.clone()),
            HistoryItem::Skip(skip_after_later.clone()),
            HistoryItem::Event(later.clone()),
            HistoryItem::Skip(skip_between_records.clone()),
            HistoryItem::Event(earlier.clone()),
            HistoryItem::Skip(skip_before_records.clone()),
        ],
        index: 0,
        total_pages: 1,
    };
    let skips = vec![
        skip_before_records,
        skip_after_later,
        skip_at_latest_time,
        skip_between_records,
        skip_after_later_again,
    ];
    assert_eq!(
        HistoryPage::new(vec![earlier, later, latest], skips, 0),
        expected
    );
}

struct Store {
    members: Vec<Member>,
    events: AppResult<Vec<LedgerEvent>>,
}

impl AccountingReadStore for Store {
    fn book(&self) -> AppResult<BookId> {
        Ok(BookId::parse("book").unwrap())
    }

    async fn members(&self) -> AppResult<Vec<Member>> {
        Ok(self.members.clone())
    }

    async fn events(&self) -> AppResult<Vec<LedgerEvent>> {
        self.events.clone()
    }

    async fn billing_skips(&self) -> AppResult<Vec<BillingSkip>> {
        Ok(vec![])
    }

    async fn billing_rules(&self) -> AppResult<Vec<BillingRule>> {
        Ok(vec![])
    }

    async fn billing_months(&self, _: BillingRuleNo) -> AppResult<Vec<BillingMonth>> {
        Ok(vec![])
    }
}

fn ready<F: Future>(operation: F) -> F::Output {
    match pin!(operation).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("試験の保存先は直ちに結果を返す"),
    }
}

#[test]
fn 残高は名簿順で参加停止中の額と未記録の人のゼロを含める() {
    let zero = member(3, Participation::Active);
    let payer = member(1, Participation::Active);
    let stopped = member(2, Participation::Inactive);
    let store = Store {
        members: vec![zero.clone(), stopped.clone(), payer.clone()],
        events: Ok(vec![event(1, 1000)]),
    };
    let rows = vec![
        BalanceRow {
            member: zero,
            amount: ExactAmount::zero(),
        },
        BalanceRow {
            member: stopped,
            amount: ExactAmount::new((-1201).into(), 2.into()).unwrap(),
        },
        BalanceRow {
            member: payer,
            amount: ExactAmount::new(1201.into(), 2.into()).unwrap(),
        },
    ];
    assert_eq!(ready(AccountingQueries::new(&store).balances()), Ok(rows));
}

#[test]
fn 明細の詳細は他の明細を除いて指定の受領と操作者を台帳順で返す() {
    let first = event(1, 1000);
    let other = event(2, 2000);
    let original = first.receipt().unwrap();
    let key = original.record().clone();
    let mut corrected = original.clone();
    corrected.at = at(3000);
    corrected.confirmation = ConfirmationId::restore("confirmation-3").unwrap();
    let change = Change {
        recurring: None,
        settled: false,
        record: key.clone(),
        no: original.no().unwrap(),
        original: first.seq(),
        previous: first.seq(),
        before: original.preview.clone(),
        intent: ChangeIntent::Correct,
        reason: ReasonInput {
            preset: None,
            text: "説明を訂正".into(),
        },
    };
    corrected.kind = ReceiptKind::Changed {
        delta: change_delta(&change.before, &corrected.preview, change.intent),
        target: Box::new(change),
    };
    let corrected_by = Actor::Member(DiscordUserId::parse("2").unwrap());
    let correction =
        LedgerEvent::of_record(EventSeq::new(3).unwrap(), corrected_by, corrected.clone()).unwrap();
    let expected = RecordDetail {
        latest: RecordHistoryEntry {
            actor: corrected_by,
            receipt: corrected,
        },
        earlier: vec![RecordHistoryEntry {
            actor: first.actor(),
            receipt: original.clone(),
        }],
    };
    let store = Store {
        members: vec![],
        events: Ok(vec![first, other, correction]),
    };
    assert_eq!(
        ready(AccountingQueries::new(&store).record_detail(Some(&key))),
        Ok(expected)
    );
}

#[test]
fn 確認の詳細は指定の受領を返し存在しない場合は受領の読取失敗にする() {
    let first = event(1, 1000);
    let second = event(2, 2000);
    let cases = [
        (
            ConfirmationId::restore("confirmation-2"),
            Ok(second.receipt().unwrap().clone()),
        ),
        (
            ConfirmationId::restore("unknown"),
            Err(StorageError::ReceiptReadFailed.into()),
        ),
        (None, Err(StorageError::ReceiptReadFailed.into())),
    ];
    let store = Store {
        members: vec![],
        events: Ok(vec![first, second]),
    };
    let queries = AccountingQueries::new(&store);
    for (id, expected) in cases {
        assert_eq!(
            ready(queries.change_detail(id.as_ref())),
            expected,
            "{id:?}"
        );
    }
}

#[test]
fn 記録詳細では記録キーの形が不正でも台帳の読取失敗を先に返す() {
    let store = Store {
        members: vec![],
        events: Err(StorageError::ReadFailed.into()),
    };
    let queries = AccountingQueries::new(&store);
    assert_eq!(
        ready(queries.record_detail(None)),
        Err(StorageError::ReadFailed.into())
    );
}

#[test]
fn 変更詳細では確認の識別子の形が不正でも台帳の読取失敗を先に返す() {
    let store = Store {
        members: vec![],
        events: Err(StorageError::ReadFailed.into()),
    };
    let queries = AccountingQueries::new(&store);
    assert_eq!(
        ready(queries.change_detail(None)),
        Err(StorageError::ReadFailed.into())
    );
}
