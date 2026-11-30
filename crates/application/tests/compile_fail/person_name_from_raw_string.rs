use roomshare_application::record::Person;
use roomshare_domain::MemberId;

fn main() {
    let id = MemberId::parse("M-1").unwrap();
    Person::new(id, String::from("利用者"));
}
