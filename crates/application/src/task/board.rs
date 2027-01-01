//! ブラウザーの画面で見るタスク。

use super::{StoreError, TaskRecord};
use crate::error::{AppError, StorageError};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::task::{Due, Task, TaskId};
use roomshare_domain::time::{Duration, Timestamp};

/// 終わった（完了か取消の）タスク。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub task: Task,
    /// 終わらせた人と時刻。再開を元に戻したときは、再開の前に終わらせたときのもの。
    pub actor: DiscordUserId,
    pub at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    Latest(u32),
    All,
}

/// タスクの読み出し専用の口。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait TaskReadStore {
    async fn open_count(&self) -> Result<u64, StoreError>;
    /// 未完了のタスクすべて。期限の近い順、期限のないものは後ろ、同じなら作った順。
    async fn all_open(&self) -> Result<Vec<Task>, StoreError>;
    /// 終わったのが新しい順。
    async fn finished(&self, extent: Extent) -> Result<Vec<Finished>, StoreError>;
    /// 1件の記録すべて。古い順。タスクがなければ空。
    async fn whole_history(&self, task: &TaskId) -> Result<Vec<TaskRecord>, StoreError>;
}

/// 未完了のタスクの、期限までの近さ。日付は JST で数える。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nearness {
    Overdue,
    Today,
    Tomorrow,
    Later,
}

impl Nearness {
    pub fn of(due: Due, now: Timestamp) -> Option<Self> {
        if due.at() < now {
            return Some(Self::Overdue);
        }
        let date = |at: Timestamp| at.jst_datetime().map(|at| at.date);
        let tomorrow = now.checked_add(Duration::from_millis(86_400_000))?;
        let day = date(due.at())?;
        Some(if day == date(now)? {
            Self::Today
        } else if day == date(tomorrow)? {
            Self::Tomorrow
        } else {
            Self::Later
        })
    }
}

impl From<StoreError> for AppError {
    fn from(e: StoreError) -> Self {
        Self::Storage(match e {
            StoreError::Unreadable => StorageError::ReadFailed,
            StoreError::Invalid => StorageError::InvalidData,
            StoreError::WriteFailed => StorageError::WriteStartFailed,
            StoreError::WriteUnknown => StorageError::WriteUnknown,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 期限の近さは日本時間の日付で決め_時刻を過ぎたら期限切れになる() {
        let at = |text: &str| {
            let base = Timestamp::from_unix_millis(1_796_083_200_000).unwrap();
            Due::parse(text, base).unwrap().unwrap()
        };
        let now = at("2026/12/31 18:00").at();
        for (due, expected) in [
            ("2026/12/30", Nearness::Overdue),
            ("2026/12/31 17:59", Nearness::Overdue),
            ("2026/12/31 18:00", Nearness::Today),
            ("2026/12/31 23:59", Nearness::Today),
            ("2027/1/1 0:00", Nearness::Tomorrow),
            ("2027/1/1 23:59", Nearness::Tomorrow),
            ("2027/1/2 0:00", Nearness::Later),
        ] {
            assert_eq!(Nearness::of(at(due), now), Some(expected), "{due}");
        }
    }
}
