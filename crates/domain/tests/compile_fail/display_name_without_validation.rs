// 表示名は検証（DisplayName::parse）を通さないと作れない。空の名前や改行入りの名前を直接作れない。
use roomshare_domain::member::DisplayName;

fn main() {
    let _ = DisplayName(String::from("\n"));
}
