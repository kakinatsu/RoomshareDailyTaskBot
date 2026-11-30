use roomshare_application::record::Member;
use roomshare_domain::member::Participation;
use roomshare_domain::MemberId;

fn main() {
    let id = MemberId::parse("M-1").unwrap();
    Member::new(id, String::from("利用者"), None, Participation::Active);
}
