//! 会計メンバーのコマンドの値の読み取りと、結果の文言。

use crate::error::Text;
use roomshare_application::member::{
    ChangeCommand, ListState, MemberCommand, MemberFailure, MemberScreen,
};
use roomshare_domain::member::{
    DiscordUserId, LeaveReason, Member, MemberChange, MemberError, MemberNo, MemberOutcome,
    NameError, ReasonError, Roster, Target,
};
use serde_json::Value;

pub const COMMANDS: [&str; 4] = ["member", "member-join", "member-leave", "member-rename"];

fn who(m: &Member) -> String {
    format!("{}{}", m.name.as_str(), ja!("member.id_suffix", id = m.no))
}

fn option<'a>(data: &'a Value, name: &str) -> Option<&'a Value> {
    data["options"]
        .as_array()?
        .iter()
        .find(|o| o["name"] == name)
        .map(|o| &o["value"])
}

fn text_option(data: &Value, name: &str) -> Option<String> {
    option(data, name).and_then(Value::as_str).map(Into::into)
}

fn target(data: &Value) -> Result<Target, String> {
    match (text_option(data, "user"), text_option(data, "member")) {
        (Some(user), None) => DiscordUserId::parse(&user)
            .map(Target::User)
            .ok_or_else(|| ja!("member.error.target").into()),
        (None, Some(member)) => MemberNo::parse(member.trim())
            .map(Target::Member)
            .ok_or_else(|| ja!("member.error.member_format").into()),
        _ => Err(ja!("member.error.target").into()),
    }
}

/// スラッシュコマンドの `data` を読む。読めなければ、利用者に返す文言。
pub fn parse(data: &Value) -> Result<MemberCommand, String> {
    let change = match data["name"].as_str().unwrap_or("") {
        "member" => {
            return Ok(MemberCommand::List(
                match text_option(data, "state").as_deref() {
                    Some("inactive") => ListState::Inactive,
                    Some("all") => ListState::All,
                    _ => ListState::Active,
                },
            ))
        }
        "member-join" => ChangeCommand::Join(target(data)?),
        "member-leave" => {
            let target = target(data)?;
            let reason = LeaveReason::parse(&text_option(data, "reason").unwrap_or_default())
                .map_err(|e| {
                    String::from(match e {
                        ReasonError::TooLong => ja!("member.error.reason_long"),
                        ReasonError::ControlCharacter => ja!("member.error.reason_control"),
                    })
                })?;
            ChangeCommand::Leave(target, reason)
        }
        _ => ChangeCommand::Rename(target(data)?, text_option(data, "name")),
    };
    Ok(MemberCommand::Change(change))
}

fn name_error(e: NameError) -> String {
    match e {
        NameError::Empty => ja!("member.error.name_empty"),
        NameError::TooLong => ja!("member.error.name_long"),
        NameError::ControlCharacter => ja!("member.error.name_control"),
    }
    .into()
}

fn error(roster: &Roster, e: MemberError) -> String {
    match e {
        MemberError::UnknownMember(no) => ja!("member.error.unknown", id = no),
        MemberError::NotRegistered(_) => ja!("member.error.not_registered").into(),
        MemberError::BotAccount => ja!("member.error.bot").into(),
        MemberError::AccountNotInServer(_) => ja!("member.error.account_not_in_server").into(),
        MemberError::InvalidName(e) => name_error(e),
        MemberError::NotInServer(no) => match roster.get(no) {
            Some(m) => ja!("member.error.not_in_server", member = who(m)),
            None => ja!("member.error.unknown", id = no),
        },
        MemberError::NoMoreNumbers => ja!("member.error.busy").into(),
    }
}

/// 変更の後の名簿で、結果を文にする。
fn outcome_text(before: &Roster, outcome: &MemberOutcome) -> String {
    let after = match outcome {
        MemberOutcome::Changed(change) => before.apply(change).unwrap_or_else(|_| before.clone()),
        MemberOutcome::AlreadyActive(_)
        | MemberOutcome::AlreadyInactive(_)
        | MemberOutcome::SameName(_) => before.clone(),
    };
    let person = |no: MemberNo| after.get(no).map(who).unwrap_or_else(|| no.to_string());
    match outcome {
        MemberOutcome::Changed(MemberChange::Register(m)) => {
            ja!("member.join.registered", member = person(m.no))
        }
        MemberOutcome::Changed(MemberChange::Rejoin(no)) => {
            ja!("member.join.rejoined", member = person(*no))
        }
        MemberOutcome::Changed(MemberChange::Leave { no, .. }) => {
            ja!("member.leave.left", member = person(*no))
        }
        MemberOutcome::Changed(MemberChange::Rename { no, from, to }) => ja!(
            "member.rename.renamed",
            from = from.as_str(),
            id = no,
            to = to.as_str()
        ),
        MemberOutcome::AlreadyActive(no) => ja!("member.join.already", member = person(*no)),
        MemberOutcome::AlreadyInactive(no) => ja!("member.leave.already", member = person(*no)),
        MemberOutcome::SameName(no) => ja!("member.rename.same", member = person(*no)),
    }
}

fn list(roster: &Roster, state: ListState) -> String {
    if roster.is_empty() {
        return ja!("member.none").into();
    }
    let section = |title: String, members: Vec<&Member>| {
        let mut lines = vec![title];
        lines.extend(members.into_iter().map(|m| format!("・{}", who(m))));
        lines.join("\n")
    };
    let active: Vec<_> = roster.active().collect();
    let inactive: Vec<_> = roster.all().filter(|m| !m.is_active()).collect();
    let parts = match state {
        ListState::Inactive => vec![(
            ja!("member.list.inactive", count = inactive.len()),
            inactive,
        )],
        ListState::All => vec![
            (ja!("member.list.active", count = active.len()), active),
            (
                ja!("member.list.inactive", count = inactive.len()),
                inactive,
            ),
        ],
        ListState::Active => vec![(ja!("member.list.active", count = active.len()), active)],
    };
    parts
        .into_iter()
        .map(|(title, members)| section(title, members))
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn text(result: Result<MemberScreen, MemberFailure>) -> String {
    match result {
        Ok(MemberScreen::List { roster, state }) => list(&roster, state),
        Ok(MemberScreen::Replayed(Some(m))) => ja!("member.done", member = who(&m)),
        Ok(MemberScreen::Replayed(None)) => ja!("member.read_failed").into(),
        Ok(MemberScreen::Decided { before, outcome }) => outcome_text(&before, &outcome),
        Err(MemberFailure::App(e)) => e.text().into(),
        Err(MemberFailure::Rejected { roster, error: e }) => error(&roster, e),
        Err(MemberFailure::Profile(_)) => ja!("member.error.profile_failed").into(),
        Err(MemberFailure::Busy) => ja!("member.error.busy").into(),
    }
}

#[cfg(test)]
mod tests;
