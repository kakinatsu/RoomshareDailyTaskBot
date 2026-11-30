// Worker の u64 のミリ秒は、i64 に収まらないことがある。収まらない場合を扱わずに時刻にはできない。
use roomshare_domain::time::Timestamp;

fn main() {
    let _: Timestamp = Timestamp::from_unix_millis(1_764_000_000_000);
}
