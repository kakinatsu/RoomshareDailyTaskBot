use roomshare_application::record::Member;
use roomshare_domain::member::DisplayName;
use roomshare_domain::MemberId;

fn main() {
    let id = MemberId::parse("M-1").unwrap();
    let name = DisplayName::parse("利用者").unwrap();
    Member::new(id, name, None, true);
}
