use roomshare_application::record::Member;
use roomshare_domain::member::DisplayName;

fn rename(member: &mut Member, name: DisplayName) {
    member.name = name;
}

fn main() {}
