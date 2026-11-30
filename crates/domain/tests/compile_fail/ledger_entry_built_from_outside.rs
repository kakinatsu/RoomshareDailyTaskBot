// 台帳の見出しは外から組み立てられない。作るときは LedgerEntry::new を通り、
// 種類とつながりの形が合わない見出し（元のない訂正など）が拒まれる。
use roomshare_domain::ledger::{EntryKind, LedgerEntry, Link};
use roomshare_domain::revision::EventSeq;

fn forge(seq: EventSeq) -> LedgerEntry {
    LedgerEntry {
        seq,
        kind: EntryKind::SettlementConfirmed,
        record: None,
        link: Link::None,
    }
}

fn main() {}
