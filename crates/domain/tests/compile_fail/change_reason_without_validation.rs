// 訂正・取消の理由は外から組み立てられない。作るときは ChangeReason::parse を通り、
// 取消に選択肢と本文があるか、200文字に収まるかなどが確かめられる。
use roomshare_domain::change::ChangeReason;

fn forge() -> ChangeReason {
    ChangeReason {
        preset: None,
        text: "x".repeat(1000),
    }
}

fn main() {}
