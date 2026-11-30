// 名簿の中身は外から書き換えられない。変えるには Roster::new か Roster::apply を通り、番号とアカウントの重複が拒まれる。
use roomshare_domain::member::Roster;

fn main() {
    let roster = Roster::default();
    let _ = roster.members;
}
