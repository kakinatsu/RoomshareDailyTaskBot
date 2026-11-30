// 時刻に足せるのは Duration だけ。「600000」のような生のミリ秒は足せない。
use roomshare_domain::time::Timestamp;

fn main() {
    let now = Timestamp::from_signed_unix_millis(0);
    let _ = now.checked_add(600_000);
}
