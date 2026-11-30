// タスクの件名は検証（Title::parse）を通さないと作れない。空の件名や長すぎる件名を直接作れない。
use roomshare_domain::task::Title;

fn main() {
    let _ = Title(String::new());
}
