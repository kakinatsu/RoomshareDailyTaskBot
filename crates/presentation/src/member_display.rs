use roomshare_application::record::Member;
use roomshare_domain::MemberId;

pub(crate) fn name<'a>(
    id: &MemberId,
    name: &str,
    people: impl IntoIterator<Item = (&'a MemberId, &'a str)>,
) -> String {
    if people
        .into_iter()
        .any(|(other, candidate)| other != id && candidate == name)
    {
        format!("{name}{}", ja!("member.id_suffix", id = id.as_str()))
    } else {
        name.into()
    }
}

pub(crate) fn label(member: &Member, members: &[Member], max: usize) -> String {
    let duplicate = members
        .iter()
        .any(|m| m.id() != member.id() && m.name() == member.name());
    let suffix = match (duplicate, member.is_active()) {
        (false, true) => String::new(),
        (true, true) => ja!("member.id_suffix", id = member.id().as_str()),
        (false, false) => ja!("member.inactive_suffix").into(),
        (true, false) => ja!("member.id_suffix_inactive", id = member.id().as_str()),
    };
    let limit = max.saturating_sub(suffix.encode_utf16().count());
    let name = if member.name().as_str().encode_utf16().count() <= limit {
        member.name().as_str().to_owned()
    } else {
        let mut units = 0;
        let mut shortened = String::new();
        for c in member.name().as_str().chars() {
            if units + c.len_utf16() >= limit {
                break;
            }
            shortened.push(c);
            units += c.len_utf16();
        }
        shortened.push('…');
        shortened
    };
    format!("{name}{suffix}")
}
