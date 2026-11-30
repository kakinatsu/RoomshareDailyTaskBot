use super::*;
use RecordFamily::{Adjustment, Expense};
use RecordStep::{Cancelled, Corrected, Registered};

fn seq(n: u64) -> EventSeq {
    EventSeq::new(n).unwrap()
}

fn record(key: &str, no: u64) -> Option<RecordRef> {
    Some(RecordRef {
        key: RecordKey::parse(key).unwrap(),
        no: RecordNo::new(no).unwrap(),
    })
}

fn change(original: u64, previous: u64) -> Link {
    Link::Change {
        original: seq(original),
        previous: seq(previous),
    }
}

fn entry(n: u64, kind: EntryKind, rec: Option<RecordRef>, link: Link) -> LedgerEntry {
    LedgerEntry::new(seq(n), kind, rec, link).unwrap()
}

fn registered(n: u64, family: RecordFamily, key: &str, no: u64) -> LedgerEntry {
    entry(
        n,
        EntryKind::Record(family, Registered),
        record(key, no),
        Link::None,
    )
}

fn settlement(n: u64) -> LedgerEntry {
    entry(n, EntryKind::SettlementConfirmed, None, Link::None)
}

fn key(k: &str) -> RecordKey {
    RecordKey::parse(k).unwrap()
}

#[test]
fn 精算は記録を持たずつながりもない() {
    assert!(LedgerEntry::new(seq(1), EntryKind::SettlementConfirmed, None, Link::None).is_ok());
    assert_eq!(
        LedgerEntry::new(
            seq(1),
            EntryKind::SettlementConfirmed,
            record("x", 1),
            Link::None
        ),
        Err(LedgerError::Shape)
    );
}

#[test]
fn 立替と調整のイベントは記録を持つ() {
    for family in [Expense, Adjustment] {
        assert_eq!(
            LedgerEntry::new(
                seq(1),
                EntryKind::Record(family, Registered),
                None,
                Link::None
            ),
            Err(LedgerError::Shape)
        );
    }
}

#[test]
fn 訂正と取消には元と直前の版が要り_登録には要らない() {
    for family in [Expense, Adjustment] {
        for step in [Corrected, Cancelled] {
            let kind = EntryKind::Record(family, step);
            assert_eq!(
                LedgerEntry::new(seq(3), kind, record("x", 1), Link::None),
                Err(LedgerError::Shape)
            );
            assert!(LedgerEntry::new(seq(3), kind, record("x", 1), change(1, 2)).is_ok());
        }
        let kind = EntryKind::Record(family, Registered);
        assert_eq!(
            LedgerEntry::new(seq(3), kind, record("x", 1), change(1, 2)),
            Err(LedgerError::Shape)
        );
    }
}

#[test]
fn 参照を持てるのは調整の登録だけ() {
    let to_settlement = Link::Settlement { target: seq(1) };
    assert!(LedgerEntry::new(
        seq(2),
        EntryKind::Record(Adjustment, Registered),
        record("a", 1),
        to_settlement
    )
    .is_ok());
    assert_eq!(
        LedgerEntry::new(
            seq(2),
            EntryKind::Record(Expense, Registered),
            record("e", 1),
            to_settlement
        ),
        Err(LedgerError::Shape)
    );
}

#[test]
fn つながりの先は自分より前() {
    let kind = EntryKind::Record(Expense, Corrected);
    // 元が直前の版より後。
    assert_eq!(
        LedgerEntry::new(seq(5), kind, record("x", 1), change(3, 2)),
        Err(LedgerError::LinkOrder)
    );
    // 直前の版が自分。
    assert_eq!(
        LedgerEntry::new(seq(5), kind, record("x", 1), change(1, 5)),
        Err(LedgerError::LinkOrder)
    );
    let adjustment = EntryKind::Record(Adjustment, Registered);
    assert_eq!(
        LedgerEntry::new(
            seq(5),
            adjustment,
            record("a", 1),
            Link::Settlement { target: seq(5) }
        ),
        Err(LedgerError::LinkOrder)
    );
}

#[test]
fn 訂正は同じ記録の登録を元にする() {
    let ok = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
        entry(
            3,
            EntryKind::Record(Expense, Cancelled),
            record("x", 1),
            change(1, 2),
        ),
    ]);
    assert!(ok.is_ok());

    // 元が別の記録。
    let other = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Expense, "y", 2),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("y", 2),
            change(1, 2),
        ),
    ]);
    assert_eq!(other, Err(LedgerError::WrongTarget));
}

#[test]
fn 取り消された版を直前の版にできない() {
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Cancelled),
            record("x", 1),
            change(1, 1),
        ),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 2),
        ),
    ]);
    assert_eq!(ledger, Err(LedgerError::Cancelled));
}

#[test]
fn つながりの先がなければ拒む() {
    let ledger = Ledger::new(vec![
        registered(2, Expense, "x", 1),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 2),
        ),
    ]);
    assert_eq!(ledger, Err(LedgerError::UnknownTarget));
}

#[test]
fn 内部idは系統をまたいで使えない() {
    // 系統の違う記録に同じ内部IDを使うことはできない。
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Adjustment, Corrected),
            record("x", 1),
            change(1, 1),
        ),
    ]);
    assert_eq!(ledger, Err(LedgerError::RecordIdentity));
}

#[test]
fn 記録は登録から始まり登録は1回だけ() {
    let first_is_change = Ledger::new(vec![
        registered(1, Expense, "y", 1),
        entry(
            2,
            EntryKind::Record(Expense, Corrected),
            record("x", 2),
            change(1, 1),
        ),
    ]);
    assert_eq!(first_is_change, Err(LedgerError::Registration));
    let twice = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Expense, "x", 1),
    ]);
    assert_eq!(twice, Err(LedgerError::Registration));
}

#[test]
fn 番号は記録ごとに一つで別の記録と重ならない() {
    let renumbered = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Corrected),
            record("x", 2),
            change(1, 1),
        ),
    ]);
    assert_eq!(renumbered, Err(LedgerError::RecordIdentity));
    let shared = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Expense, "y", 1),
    ]);
    assert_eq!(shared, Err(LedgerError::RecordIdentity));
    // 系統が違えば、同じ番号でよい（E-1 と A-1）。
    assert!(Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Adjustment, "a", 1)
    ])
    .is_ok());
}

#[test]
fn 通し番号は増えていく() {
    let ledger = Ledger::new(vec![
        registered(2, Expense, "x", 1),
        registered(2, Expense, "y", 2),
    ]);
    assert_eq!(ledger, Err(LedgerError::Sequence));
}

#[test]
fn 調整の参照先は番号の合う登録() {
    let base = || vec![registered(1, Expense, "x", 1)];
    let reference = |family, no| Link::Record {
        target: seq(1),
        family,
        no: RecordNo::new(no).unwrap(),
    };
    let adjust = |link| {
        entry(
            2,
            EntryKind::Record(Adjustment, Registered),
            record("a", 1),
            link,
        )
    };
    let mut ok = base();
    ok.push(adjust(reference(Expense, 1)));
    assert!(Ledger::new(ok).is_ok());
    let mut wrong_no = base();
    wrong_no.push(adjust(reference(Expense, 2)));
    assert_eq!(Ledger::new(wrong_no), Err(LedgerError::WrongTarget));
    let mut wrong_family = base();
    wrong_family.push(adjust(reference(Adjustment, 1)));
    assert_eq!(Ledger::new(wrong_family), Err(LedgerError::WrongTarget));
}

#[test]
fn 訂正を参照先にはできない() {
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
        entry(
            3,
            EntryKind::Record(Adjustment, Registered),
            record("a", 1),
            Link::Record {
                target: seq(2),
                family: Expense,
                no: RecordNo::FIRST,
            },
        ),
    ]);
    assert_eq!(ledger, Err(LedgerError::WrongTarget));
}

#[test]
fn 精算の参照先は精算の確定() {
    let to = |target| {
        entry(
            3,
            EntryKind::Record(Adjustment, Registered),
            record("a", 1),
            Link::Settlement {
                target: seq(target),
            },
        )
    };
    assert!(Ledger::new(vec![registered(1, Expense, "x", 1), settlement(2), to(2)]).is_ok());
    assert_eq!(
        Ledger::new(vec![registered(1, Expense, "x", 1), settlement(2), to(1)]),
        Err(LedgerError::WrongTarget)
    );
}

#[test]
fn 訂正の対象は登録と今の版() {
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Expense, "y", 2),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
    ])
    .unwrap();
    assert_eq!(
        ledger.change_target(&key("x")),
        Ok(ChangeTarget {
            original: seq(1),
            previous: seq(3)
        })
    );
    assert_eq!(
        ledger.change_target(&key("y")),
        Ok(ChangeTarget {
            original: seq(2),
            previous: seq(2)
        })
    );
    assert_eq!(ledger.change_target(&key("z")), Err(ChangeError::Unknown));
    assert_eq!(ledger.latest(&key("x")).map(LedgerEntry::seq), Some(seq(3)));
    assert_eq!(ledger.history(&key("x")).count(), 2);
}

#[test]
fn 取り消した記録は訂正の対象にできない() {
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Cancelled),
            record("x", 1),
            change(1, 1),
        ),
    ])
    .unwrap();
    assert_eq!(ledger.change_target(&key("x")), Err(ChangeError::Cancelled));
}

#[test]
fn 次の番号は系統ごとに最大の次() {
    let empty = Ledger::default();
    assert_eq!(empty.next_no(Adjustment), Some(RecordNo::FIRST));
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Expense, "y", 2),
        registered(3, Adjustment, "a", 1),
    ])
    .unwrap();
    assert_eq!(ledger.next_no(Expense), RecordNo::new(3));
    assert_eq!(ledger.next_no(Adjustment), RecordNo::new(2));
}

#[test]
fn 精算を確定したかが分かる() {
    let before = Ledger::new(vec![registered(1, Expense, "x", 1)]).unwrap();
    assert!(!before.has_settlement());
    let after = Ledger::new(vec![registered(1, Expense, "x", 1), settlement(2)]).unwrap();
    assert!(after.has_settlement());
    assert_eq!(after.head(), Some(seq(2)));
}

#[test]
fn 直前の版は記録の今の版() {
    // 版1から二つに分かれた訂正。
    let forked = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
    ]);
    assert_eq!(forked, Err(LedgerError::Stale));
    // 取り消したあとに、取消より前の版を直前の版にした訂正。
    let after_cancel = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Cancelled),
            record("x", 1),
            change(1, 1),
        ),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
    ]);
    assert_eq!(after_cancel, Err(LedgerError::Stale));
}

#[test]
fn 直前の版だけが別の記録でも拒む() {
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Expense, "y", 2),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 2),
        ),
    ]);
    assert_eq!(ledger, Err(LedgerError::WrongTarget));
}

#[test]
fn 元は訂正でなく登録() {
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(2, 2),
        ),
    ]);
    assert_eq!(ledger, Err(LedgerError::WrongTarget));
}

#[test]
fn 参照先がなければ拒み_調整の登録や取り消された記録は参照できる() {
    let adjust = |n, link| {
        entry(
            n,
            EntryKind::Record(Adjustment, Registered),
            record(&format!("a{n}"), n),
            link,
        )
    };
    let to_record = |target, family, no| Link::Record {
        target: seq(target),
        family,
        no: RecordNo::new(no).unwrap(),
    };
    assert_eq!(
        Ledger::new(vec![adjust(2, to_record(1, Expense, 1))]),
        Err(LedgerError::UnknownTarget)
    );
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        entry(
            2,
            EntryKind::Record(Expense, Cancelled),
            record("x", 1),
            change(1, 1),
        ),
        adjust(3, to_record(1, Expense, 1)),
        adjust(4, to_record(3, Adjustment, 3)),
    ]);
    assert!(ledger.is_ok());
    assert_eq!(
        LedgerEntry::new(
            seq(3),
            EntryKind::Record(Adjustment, Registered),
            record("a", 1),
            to_record(3, Expense, 1)
        ),
        Err(LedgerError::LinkOrder)
    );
}

#[test]
fn 内部idと番号の境界() {
    assert!(RecordKey::parse("").is_none());
    assert!(RecordKey::parse(&"a".repeat(64)).is_some());
    assert!(RecordKey::parse(&"a".repeat(65)).is_none());
    assert!(RecordKey::parse("a b").is_none());
    assert!(RecordKey::parse("あ").is_none());
    assert!(RecordNo::new(0).is_none());
    let full = Ledger::new(vec![registered(1, Expense, "x", u64::MAX)]).unwrap();
    assert_eq!(full.next_no(Expense), None);
}

#[test]
fn 履歴は古い順でほかの記録を含まない() {
    let ledger = Ledger::new(vec![
        registered(1, Expense, "x", 1),
        registered(2, Expense, "y", 2),
        entry(
            3,
            EntryKind::Record(Expense, Corrected),
            record("x", 1),
            change(1, 1),
        ),
    ])
    .unwrap();
    let seqs: Vec<_> = ledger.history(&key("x")).map(LedgerEntry::seq).collect();
    assert_eq!(seqs, vec![seq(1), seq(3)]);
    let empty = Ledger::default();
    assert_eq!(empty.head(), None);
    assert!(empty.entry(seq(1)).is_none());
}
