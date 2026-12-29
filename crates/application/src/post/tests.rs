use super::*;

const MINUTE: u64 = 60_000;

fn at(minutes: u64) -> Timestamp {
    Timestamp::from_unix_millis(minutes * MINUTE).unwrap()
}
fn state(delivery: Delivery, tried: Option<(u64, u64)>) -> PostState {
    PostState {
        delivery,
        attempts: tried.map(|(first, last)| Attempts {
            first: at(first),
            last: at(last),
        }),
    }
}

#[test]
fn 止まった投稿は_18時5分から1時間ごとの定時処理で間隔を延ばして_3日で送り直しをやめる() {
    for delivery in [Delivery::Failed, Delivery::Sending] {
        let first = 18 * 60 + 5;
        let mut last = first;
        let mut sent_at = Vec::new();
        for hour in 19..200 {
            if state(delivery, Some((first, last)))
                .claim(at(hour * 60), Occasion::Scheduled)
                .is_some()
            {
                last = hour * 60;
                sent_at.push(hour);
            }
        }
        // 19時・20時・22時、翌日の2時・10時、2日後の2時、3日後の10時。
        assert_eq!(sent_at, [19, 20, 22, 26, 34, 50, 82]);
    }
}

#[test]
fn 時刻を残す前に止まった投稿は自動で送らず_利用者の操作では送る() {
    for delivery in [Delivery::Failed, Delivery::Sending] {
        let old = state(delivery, None);
        assert_eq!(old.claim(at(100), Occasion::Scheduled), None);
        assert!(old.claim(at(100), Occasion::Asked).is_some());
    }
}

#[test]
fn 利用者の操作では_断られた投稿をすぐ送り直し_送っている途中の投稿は1分待つ() {
    assert!(state(Delivery::Failed, Some((10, 10)))
        .claim(at(10), Occasion::Asked)
        .is_some());
    let sending = state(Delivery::Sending, Some((10, 10)));
    assert_eq!(sending.claim(at(10), Occasion::Asked), None);
    assert!(sending.claim(at(11), Occasion::Asked).is_some());
}

#[test]
fn 送信済みは送らず_まだ送っていない投稿はすぐ送る() {
    for occasion in [Occasion::Asked, Occasion::Scheduled] {
        assert_eq!(
            state(Delivery::Sent, Some((1, 1))).claim(at(9000), occasion),
            None
        );
        assert!(state(Delivery::Pending, None)
            .claim(at(0), occasion)
            .is_some());
    }
}

#[test]
fn 同じ記録は先頭の投稿が送れるときだけ選び_1回に10件まで古い順に選ぶ() {
    let record = |n: usize| {
        UnsentTarget::Record(
            RecordKey::parse(&format!("record_{n}")).unwrap_or_else(|| panic!("record_{n}")),
        )
    };
    let post = |target: &UnsentTarget, state| UnsentPost {
        target: target.clone(),
        state,
    };
    let now = at(100);
    let mut posts = vec![
        post(&record(0), state(Delivery::Failed, Some((90, 90)))),
        post(&record(0), state(Delivery::Pending, None)),
    ];
    posts.extend((1..=12).map(|n| post(&record(n), state(Delivery::Pending, None))));
    assert_eq!(due(posts, now), (1..=10).map(record).collect::<Vec<_>>());
}
