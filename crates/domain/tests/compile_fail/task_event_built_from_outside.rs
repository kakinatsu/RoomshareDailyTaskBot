// 操作の記録は外から組み立てられない。読み戻すときは TaskEvent::restore を通り、
// 別のタスクの版を「前の版」にした記録などが拒まれる。
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::task::{Task, TaskEvent, TaskEventKind};
use roomshare_domain::time::Timestamp;

fn forge(actor: DiscordUserId, other: Task, task: Task) -> TaskEvent {
    TaskEvent {
        actor,
        kind: TaskEventKind::Edit,
        at: Timestamp::from_signed_unix_millis(0),
        before: Some(other),
        after: task,
    }
}

fn main() {}
