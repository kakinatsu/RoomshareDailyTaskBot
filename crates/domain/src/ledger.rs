//! 台帳（会計イベントの並び）の見出しと、イベントどうしのつながりの規則。
//!
//! 台帳の1行（[`LedgerEntry`]）は、通し番号・種類・どの記録のイベントか・ほかのイベントへの
//! つながり（訂正の元、調整の参照先）を持つ。
//!
//! [`Ledger::new`] は、つながりが台帳の中で閉じていることを確かめる。
//! 例えば、訂正は同じ記録の登録を元にし、取り消された版を直前の版にできない。

mod book;

pub use book::{
    AdjustmentReference, BalancedDelta, BookState, EventKind, EventMeta, ExpenseStatus,
    LedgerEvent, ManualBalanceAdjustment, Reason, RecordedEvent,
};

use crate::revision::EventSeq;
use std::collections::BTreeMap;
use std::num::NonZeroU64;

/// 記録の系統。立替と残高調整は、別々に番号を振る（E-n と A-n）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RecordFamily {
    Expense,
    Adjustment,
}

/// 記録に起きたこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecordStep {
    Registered,
    Corrected,
    Cancelled,
}

/// 台帳のイベントの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    /// 立替か残高調整の、登録・訂正・取消。
    Record(RecordFamily, RecordStep),
    /// 精算の確定。どの記録にも属さない。
    SettlementConfirmed,
}

impl EntryKind {
    pub fn family(self) -> Option<RecordFamily> {
        match self {
            Self::Record(
                family,
                RecordStep::Registered | RecordStep::Corrected | RecordStep::Cancelled,
            ) => Some(family),
            Self::SettlementConfirmed => None,
        }
    }

    pub fn step(self) -> Option<RecordStep> {
        match self {
            Self::Record(RecordFamily::Expense | RecordFamily::Adjustment, step) => Some(step),
            Self::SettlementConfirmed => None,
        }
    }

    pub fn is_cancelled(self) -> bool {
        self.step() == Some(RecordStep::Cancelled)
    }

    pub fn is_registration(self) -> bool {
        self.step() == Some(RecordStep::Registered)
    }
}

/// 記録の内部ID。利用者に見せる番号（[`RecordNo`]）とは別のもので、訂正しても変わらない。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordKey(String);

impl RecordKey {
    /// 1〜64 文字の、空白を含まない ASCII。
    pub fn parse(value: &str) -> Option<Self> {
        (!value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_graphic()))
            .then(|| Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 利用者に見せる記録の番号（E-n・A-n の n）。系統ごとに 1 から振る。接頭辞は表示層が付ける。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordNo(NonZeroU64);

impl RecordNo {
    pub const FIRST: Self = Self(NonZeroU64::MIN);

    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }

    fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

/// イベントが属する記録。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordRef {
    pub key: RecordKey,
    pub no: RecordNo,
}

/// ほかのイベントへのつながり。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    None,
    /// 訂正・取消。`original` は記録の登録、`previous` は直前の版。
    Change {
        original: EventSeq,
        previous: EventSeq,
    },
    /// 残高調整の登録が参照する、立替か調整の登録。
    Record {
        target: EventSeq,
        family: RecordFamily,
        no: RecordNo,
    },
    /// 残高調整の登録が参照する、精算の確定。
    Settlement {
        target: EventSeq,
    },
}

/// 台帳の1行の見出し。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerEntry {
    seq: EventSeq,
    kind: EntryKind,
    record: Option<RecordRef>,
    link: Link,
}

/// 台帳の規則に合わない。どれも、保存されていたデータが壊れていることを意味する。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgerError {
    /// 種類と、記録の有無やつながりの形が合わない（例：訂正なのに元がない）。
    Shape,
    /// つながりの先が、自分より後か、自分自身。
    LinkOrder,
    /// 通し番号が増えていない。
    Sequence,
    /// つながりの先のイベントがない。
    UnknownTarget,
    /// つながりの先が、求める種類や記録でない。
    WrongTarget,
    /// 同じ記録の中で、系統や番号が食い違う。または、同じ番号を別の記録が使っている。
    RecordIdentity,
    /// 記録の最初のイベントが登録でない。または、登録が2回ある。
    Registration,
    /// 訂正・取消の直前の版が、その記録の今の版でない（同じ版から二つに分かれている）。
    Stale,
    /// 取り消された記録を、さらに訂正・取消している。
    Cancelled,
}

impl LedgerEntry {
    /// 見出しを作る。種類とつながりの形が合わなければ拒む。
    pub fn new(
        seq: EventSeq,
        kind: EntryKind,
        record: Option<RecordRef>,
        link: Link,
    ) -> Result<Self, LedgerError> {
        let shape = match kind {
            EntryKind::SettlementConfirmed => record.is_none() && link == Link::None,
            EntryKind::Record(family, step) => {
                record.is_some() && Self::link_fits(family, step, link)
            }
        };
        if !shape {
            return Err(LedgerError::Shape);
        }
        let ordered = match link {
            Link::None => true,
            Link::Change { original, previous } => original <= previous && previous < seq,
            Link::Record { target, .. } | Link::Settlement { target } => target < seq,
        };
        if !ordered {
            return Err(LedgerError::LinkOrder);
        }
        Ok(Self {
            seq,
            kind,
            record,
            link,
        })
    }

    /// 記録の系統と段階に、つながりの形が合うか。
    fn link_fits(family: RecordFamily, step: RecordStep, link: Link) -> bool {
        use RecordFamily::{Adjustment, Expense};
        use RecordStep::{Cancelled, Corrected, Registered};
        match (family, step, link) {
            (Expense, Registered, Link::None) => true,
            (
                Expense,
                Registered,
                Link::Change { .. } | Link::Record { .. } | Link::Settlement { .. },
            ) => false,
            // 残高調整は、どの記録や精算を受けての調整かを示せる。
            (
                Adjustment,
                Registered,
                Link::None | Link::Record { .. } | Link::Settlement { .. },
            ) => true,
            (Adjustment, Registered, Link::Change { .. }) => false,
            (Expense | Adjustment, Corrected | Cancelled, Link::Change { .. }) => true,
            (
                Expense | Adjustment,
                Corrected | Cancelled,
                Link::None | Link::Record { .. } | Link::Settlement { .. },
            ) => false,
        }
    }

    pub fn seq(&self) -> EventSeq {
        self.seq
    }
    pub fn kind(&self) -> EntryKind {
        self.kind
    }
    pub fn record(&self) -> Option<&RecordRef> {
        self.record.as_ref()
    }
    pub fn link(&self) -> Link {
        self.link
    }

    fn key(&self) -> Option<&RecordKey> {
        self.record.as_ref().map(|r| &r.key)
    }
}

/// 訂正・取消の対象（今の版）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeTarget {
    /// 記録の登録。
    pub original: EventSeq,
    /// 今の版（訂正するときの直前の版）。
    pub previous: EventSeq,
}

/// 訂正・取消を始められない理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeError {
    Unknown,
    Cancelled,
}

/// 台帳。つながりが中で閉じていることを確かめた、見出しの並び。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Ledger {
    entries: Vec<LedgerEntry>,
}

impl Ledger {
    /// 見出しの並びを台帳にする。通し番号の順に並んでいること、つながりの先が台帳の中にあり
    /// 求める種類であること、記録ごとの系統と番号が揃っていることを確かめる。
    pub fn new(entries: Vec<LedgerEntry>) -> Result<Self, LedgerError> {
        let mut by_seq: BTreeMap<EventSeq, &LedgerEntry> = BTreeMap::new();
        let mut latest: BTreeMap<&RecordKey, &LedgerEntry> = BTreeMap::new();
        let mut records: BTreeMap<&RecordKey, (RecordFamily, RecordNo)> = BTreeMap::new();
        let mut numbers: BTreeMap<(RecordFamily, RecordNo), &RecordKey> = BTreeMap::new();
        let mut last: Option<EventSeq> = None;
        for entry in &entries {
            if last.is_some_and(|last| last >= entry.seq) {
                return Err(LedgerError::Sequence);
            }
            last = Some(entry.seq);
            if let (Some(record), Some(family)) = (&entry.record, entry.kind.family()) {
                match records.get(&record.key) {
                    None => {
                        if !entry.kind.is_registration() {
                            return Err(LedgerError::Registration);
                        }
                        if numbers.insert((family, record.no), &record.key).is_some() {
                            return Err(LedgerError::RecordIdentity);
                        }
                        records.insert(&record.key, (family, record.no));
                    }
                    Some(&known) => {
                        if entry.kind.is_registration() {
                            return Err(LedgerError::Registration);
                        }
                        if known != (family, record.no) {
                            return Err(LedgerError::RecordIdentity);
                        }
                    }
                }
            }
            Self::check_link(entry, &by_seq, &latest)?;
            by_seq.insert(entry.seq, entry);
            if let Some(key) = entry.key() {
                latest.insert(key, entry);
            }
        }
        Ok(Self { entries })
    }

    /// つながりの先を確かめる。先は自分より前にあるので、`earlier` だけを見ればよい。
    /// `latest` は、記録ごとの今の版。
    fn check_link(
        entry: &LedgerEntry,
        earlier: &BTreeMap<EventSeq, &LedgerEntry>,
        latest: &BTreeMap<&RecordKey, &LedgerEntry>,
    ) -> Result<(), LedgerError> {
        let find = |seq: EventSeq| earlier.get(&seq).copied().ok_or(LedgerError::UnknownTarget);
        let same_record = |other: &LedgerEntry| other.key().is_some() && other.key() == entry.key();
        match entry.link {
            Link::None => Ok(()),
            Link::Change { original, previous } => {
                let original = find(original)?;
                let previous = find(previous)?;
                // 同じ記録の中では系統も揃う（Ledger::new が先に確かめる）ので、登録かどうかだけを見る。
                if !same_record(original)
                    || !same_record(previous)
                    || !original.kind.is_registration()
                {
                    return Err(LedgerError::WrongTarget);
                }
                let head = entry
                    .key()
                    .and_then(|key| latest.get(key))
                    .ok_or(LedgerError::UnknownTarget)?;
                if head.seq != previous.seq {
                    return Err(LedgerError::Stale);
                }
                if head.kind.is_cancelled() {
                    return Err(LedgerError::Cancelled);
                }
                Ok(())
            }
            Link::Record { target, family, no } => {
                let target = find(target)?;
                let matches = target.kind == EntryKind::Record(family, RecordStep::Registered)
                    && target.record.as_ref().is_some_and(|r| r.no == no);
                if !matches {
                    return Err(LedgerError::WrongTarget);
                }
                Ok(())
            }
            Link::Settlement { target } => {
                if find(target)?.kind != EntryKind::SettlementConfirmed {
                    return Err(LedgerError::WrongTarget);
                }
                Ok(())
            }
        }
    }

    pub fn entries(&self) -> &[LedgerEntry] {
        &self.entries
    }

    pub fn entry(&self, seq: EventSeq) -> Option<&LedgerEntry> {
        self.entries.iter().find(|e| e.seq == seq)
    }

    /// 最後のイベントの通し番号。
    pub fn head(&self) -> Option<EventSeq> {
        self.entries.last().map(|e| e.seq)
    }

    /// ある記録のイベント（古い順）。
    pub fn history<'a, 'k>(
        &'a self,
        key: &'k RecordKey,
    ) -> impl Iterator<Item = &'a LedgerEntry> + 'k
    where
        'a: 'k,
    {
        self.entries.iter().filter(move |e| e.key() == Some(key))
    }

    /// 記録の今の版（最後のイベント）。
    pub fn latest(&self, key: &RecordKey) -> Option<&LedgerEntry> {
        self.history(key).last()
    }

    /// 記録を訂正・取消するときの対象。取り消された記録は対象にできない。
    pub fn change_target(&self, key: &RecordKey) -> Result<ChangeTarget, ChangeError> {
        let mut history = self.history(key);
        let original = history.next().ok_or(ChangeError::Unknown)?;
        let latest = history.last().unwrap_or(original);
        if latest.kind.is_cancelled() {
            return Err(ChangeError::Cancelled);
        }
        Ok(ChangeTarget {
            original: original.seq,
            previous: latest.seq,
        })
    }

    /// 次に登録する記録の番号（系統ごと）。番号を使い切っていれば `None`。
    pub fn next_no(&self, family: RecordFamily) -> Option<RecordNo> {
        let last = self
            .entries
            .iter()
            .filter(|e| e.kind.family() == Some(family))
            .filter_map(|e| e.record.as_ref().map(|r| r.no))
            .max();
        match last {
            None => Some(RecordNo::FIRST),
            Some(no) => no.next(),
        }
    }

    /// 精算を1回でも確定したか。
    pub fn has_settlement(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.kind == EntryKind::SettlementConfirmed)
    }
}

#[cfg(test)]
mod tests;
