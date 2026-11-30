//! 版と台帳の通し番号。
//!
//! 版 [`Revision`] は、同時に二人が同じものを書き換えたことを見つけるために使う。
//! 読んだときの版を覚えておき、書くときに今の版と同じかを確かめる（楽観的な排他）。

use std::num::NonZeroU64;

/// 下書き・タスクなど、書き換えられるものの版。作ったときが 1 で、書き換えるたびに 1 増える。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(NonZeroU64);

/// 読んだ版と今の版が違う。読んだ後に、誰かが先に書き換えた。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RevisionConflict {
    pub expected: Revision,
    pub actual: Revision,
}

impl Revision {
    pub const FIRST: Self = Self(NonZeroU64::MIN);

    /// 保存された版の数から作る。0 は版として使わないので `None`。
    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }

    /// 書き換えた後の版。`u64` を使い切ったら `None`。
    pub fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }

    /// 読んだ版（`self`）が、保存されている今の版 `current` のままか。
    /// 違えば、読んだ後に誰かが書き換えている。
    pub fn ensure_current(self, current: Self) -> Result<(), RevisionConflict> {
        if self == current {
            Ok(())
        } else {
            Err(RevisionConflict {
                expected: self,
                actual: current,
            })
        }
    }
}

/// 台帳イベントの通し番号。サーバーごとに 1 から順に振り、飛ばさない。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventSeq(NonZeroU64);

impl EventSeq {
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

    /// 最後の番号が `head` の台帳で、次に振る番号。空の台帳（`None`）なら 1。
    pub fn after(head: Option<Self>) -> Option<Self> {
        match head {
            None => Some(Self::FIRST),
            Some(head) => head.next(),
        }
    }
}

#[cfg(test)]
mod tests;
