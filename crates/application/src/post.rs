//! `#会計` への投稿を、いつ送ってよいか。
//!
//! 送る役 [`Claim`] は [`PostState::claim`] からしか作れない。保存先はこれを照合して、送る処理を1つに絞る。
use crate::ids::SessionId;
use crate::record::Delivery;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::time::{Duration, Timestamp};

const HOUR: i64 = 3_600_000;
/// 1時間ごとの定時処理が少し早く動いても、1回分を飛ばさないための余裕。
const MARGIN: i64 = 600_000;
/// 送っている途中と見なす時間。1回の送信は数秒で終わる。
const IN_FLIGHT: i64 = 60_000;
/// 自動で送り直す期間（3日）。
pub const RETRY_PERIOD: Duration = Duration::from_millis(259_200_000);
/// 1回の定時処理で送り直す記録と精算の数。
const BATCH: usize = 10;

/// 何をきっかけに送るか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occasion {
    /// 利用者がその記録を操作した。
    Asked,
    /// 時間を置いた自動の送り直し。
    Scheduled,
}

/// 送ろうとした時刻。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempts {
    pub first: Timestamp,
    pub last: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostState {
    pub delivery: Delivery,
    /// まだ送ろうとしていないか、時刻を残す前の投稿なら `None`。
    pub attempts: Option<Attempts>,
}

/// 送る役。読んだときから誰も送ろうとしていないことを、保存先で確かめてから送る。
#[derive(Debug, PartialEq, Eq)]
pub struct Claim {
    seen: Option<Timestamp>,
    at: Timestamp,
}

impl Claim {
    pub fn seen(&self) -> Option<Timestamp> {
        self.seen
    }
    pub fn at(&self) -> Timestamp {
        self.at
    }
}

fn elapsed(from: Timestamp, to: Timestamp) -> i64 {
    to.as_signed_unix_millis()
        .saturating_sub(from.as_signed_unix_millis())
}

/// 1時間以上遅れたか。
pub fn is_late(since: Timestamp, now: Timestamp) -> bool {
    elapsed(since, now) >= HOUR
}

impl PostState {
    pub fn claim(&self, now: Timestamp, occasion: Occasion) -> Option<Claim> {
        let allowed = match (self.delivery, occasion, self.attempts) {
            (Delivery::Sent, _, _) => false,
            (Delivery::Pending, _, _) => true,
            (Delivery::Failed, Occasion::Asked, _) => true,
            (Delivery::Sending, Occasion::Asked, Some(a)) => elapsed(a.last, now) >= IN_FLIGHT,
            (Delivery::Sending, Occasion::Asked, None) => true,
            (Delivery::Sending | Delivery::Failed, Occasion::Scheduled, Some(a)) => {
                let wait = elapsed(a.first, a.last).max(HOUR).saturating_sub(MARGIN);
                elapsed(a.last, now) >= wait
                    && a.first
                        .checked_add(RETRY_PERIOD)
                        .is_some_and(|end| now < end)
            }
            (Delivery::Sending | Delivery::Failed, Occasion::Scheduled, None) => false,
        };
        allowed.then_some(Claim {
            seen: self.attempts.map(|a| a.last),
            at: now,
        })
    }

    /// 最初に送ろうとしてから1時間以上たったか。
    pub fn is_late(&self, now: Timestamp) -> bool {
        self.attempts.is_some_and(|a| is_late(a.first, now))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnsentTarget {
    Record(RecordKey),
    Settlement(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsentPost {
    pub target: UnsentTarget,
    pub state: PostState,
}

/// 今送り直す記録と精算。`posts` は台帳の順。同じ記録の投稿は、先頭が送れるまで後ろも待つ。
pub fn due(posts: Vec<UnsentPost>, now: Timestamp) -> Vec<UnsentTarget> {
    let mut seen: Vec<UnsentTarget> = Vec::new();
    let mut due = Vec::new();
    for post in posts {
        if seen.contains(&post.target) {
            continue;
        }
        if due.len() < BATCH && post.state.claim(now, Occasion::Scheduled).is_some() {
            due.push(post.target.clone());
        }
        seen.push(post.target);
    }
    due
}

#[cfg(test)]
mod tests;
