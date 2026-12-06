use crate::discord::route::{RouteInput, RouteInteractionKind, RouteParseError, RouteResult};
use roomshare_application::draft::{ConfirmationId, DraftGuard, RequestKey};
use roomshare_application::ids::{InteractionId, SessionId};
use roomshare_application::record::flow::Entry;
use roomshare_application::record::Stage;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::revision::Revision;

/// 1〜256 バイトの ASCII 英数字・`_`・`-` だけでできているか。満たす値は URL やルートの区切りにそのまま置ける。
pub fn segment(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 256
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn parse_guard(code: &str) -> Option<DraftGuard> {
    let (id, rev) = code.split_once(':')?;
    if SessionId::parse(id).is_none()
        || rev.starts_with('0')
        || rev.is_empty()
        || !rev.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(DraftGuard::new(
        RequestKey::parse(id)?,
        Revision::new(rev.parse().ok()?)?,
    ))
}
fn record_key(id: &str) -> Option<RecordKey> {
    let recurring = id
        .strip_prefix("billing_")
        .and_then(|s| s.split_once('_'))
        .is_some_and(|(no, month)| {
            no.parse::<u64>()
                .ok()
                .and_then(roomshare_domain::billing::BillingRuleNo::new)
                .is_some_and(|n| n.get().to_string() == no)
                && roomshare_domain::billing::BillingMonth::parse(month)
                    .is_ok_and(|m| m.to_string() == month)
        });
    (SessionId::parse(id).is_some() || recurring)
        .then(|| RecordKey::parse(id))
        .flatten()
}
fn parse_entry(code: &str) -> RouteResult<Entry> {
    match code {
        "new" => return Ok(Entry::New),
        "adjust" => return Ok(Entry::Adjustment(None)),
        "resume" => return Ok(Entry::Resume),
        _code => {}
    }
    if let Some(id) = code.strip_prefix("adjust:") {
        return record_key(id)
            .map(|id| Entry::Adjustment(Some(id)))
            .ok_or(RouteParseError::MalformedArguments);
    }
    if let Some(code) = code.strip_prefix("change:") {
        let (id, mode) = code
            .split_once(':')
            .ok_or(RouteParseError::MalformedArguments)?;
        let intent = match mode {
            "correct" => ChangeIntent::Correct,
            "cancel" => ChangeIntent::Cancel,
            _mode => return Err(RouteParseError::MalformedArguments),
        };
        return Ok(Entry::Change(
            record_key(id).ok_or(RouteParseError::MalformedArguments)?,
            intent,
        ));
    }
    if let Some(code) = code.strip_prefix("d:") {
        let (guard, stage) = code
            .rsplit_once(':')
            .ok_or(RouteParseError::MalformedArguments)?;
        let stage = match stage {
            "basic" => Stage::Basic,
            "ratio" => Stage::Ratio,
            "amounts" => Stage::Amounts,
            "details" => Stage::Details,
            "reason" => Stage::Reason,
            _stage => return Err(RouteParseError::MalformedArguments),
        };
        return Ok(Entry::Known(
            parse_guard(guard).ok_or(RouteParseError::MalformedArguments)?,
            stage,
        ));
    }
    Err(RouteParseError::Unsupported)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftMutation {
    Replace,
    Discard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MutationInput {
    pub guard: DraftGuard,
    pub request: Option<InteractionId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordRoute {
    Browse(RouteResult<BrowseRoute>),
    Prepare(Entry),
    Open(SessionId),
    Submit(SessionId),
    Mutate {
        action: DraftMutation,
        input: RouteInput<MutationInput>,
    },
    Confirm(RouteInput<ConfirmationId>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseRoute {
    Balances,
    History(usize),
    Event(RouteInput<ConfirmationId>, usize),
    Preview(RouteInput<ConfirmationId>, usize),
    CancelPick(SessionId),
    Replace(SessionId),
    Detail(RouteInput<RecordKey>, usize),
}

impl BrowseRoute {
    fn parse(route: &str) -> RouteResult<Self> {
        if route == "balances" {
            return Ok(Self::Balances);
        }
        if let Some(page) = route.strip_prefix("history:") {
            return page
                .parse()
                .map(Self::History)
                .map_err(|_| RouteParseError::MalformedArguments);
        }
        if let Some(code) = route.strip_prefix("event:") {
            let (cid, page) = code
                .rsplit_once(':')
                .ok_or(RouteParseError::MalformedArguments)?;
            let page = page
                .parse()
                .map_err(|_| RouteParseError::MalformedArguments)?;
            return Ok(Self::Event(
                RouteInput::parse(cid, ConfirmationId::restore),
                page,
            ));
        }
        if let Some(code) = route.strip_prefix("preview:") {
            let (cid, page) = code
                .split_once(':')
                .ok_or(RouteParseError::MalformedArguments)?;
            let page = page
                .parse()
                .map_err(|_| RouteParseError::MalformedArguments)?;
            return Ok(Self::Preview(
                RouteInput::parse(cid, ConfirmationId::restore),
                page,
            ));
        }
        if let Some(sid) = route.strip_prefix("cancel_pick:") {
            return SessionId::parse(sid)
                .map(Self::CancelPick)
                .ok_or(RouteParseError::MalformedArguments);
        }
        if let Some(sid) = route.strip_prefix("replace:") {
            return SessionId::parse(sid)
                .map(Self::Replace)
                .ok_or(RouteParseError::MalformedArguments);
        }
        if let Some(code) = route.strip_prefix("detail:") {
            let record = code
                .split(':')
                .next()
                .filter(|s| segment(s))
                .ok_or(RouteParseError::MalformedArguments)?;
            let page = route
                .split(":text:")
                .nth(1)
                .and_then(|p| p.parse().ok())
                .unwrap_or(0);
            return Ok(Self::Detail(
                RouteInput::parse(record, RecordKey::parse),
                page,
            ));
        }
        Err(RouteParseError::Unsupported)
    }
}

impl RecordRoute {
    pub fn parse(id: &str, kind: RouteInteractionKind) -> RouteResult<Self> {
        if kind == RouteInteractionKind::MessageComponent {
            if let Some(route) = id.strip_prefix("v1:e:") {
                return Ok(Self::Browse(BrowseRoute::parse(route)));
            }
            if let Some(code) = id.strip_prefix("v1:r:") {
                return parse_entry(code).map(Self::Prepare);
            }
            if let Some(sid) = id.strip_prefix("v1:o:") {
                return SessionId::parse(sid)
                    .map(Self::Open)
                    .ok_or(RouteParseError::MalformedArguments);
            }
            if let Some((action, rest)) = id
                .strip_prefix("v1:u:replace:")
                .map(|s| (DraftMutation::Replace, s))
                .or_else(|| {
                    id.strip_prefix("v1:u:discard:")
                        .map(|s| (DraftMutation::Discard, s))
                })
            {
                let input = RouteInput::parse(rest, |rest| {
                    let parts: Vec<_> = rest.split(':').collect();
                    match parts.as_slice() {
                        [id, rev] => {
                            parse_guard(&format!("{id}:{rev}")).map(|guard| MutationInput {
                                guard,
                                request: None,
                            })
                        }
                        [id, rev, request] => parse_guard(&format!("{id}:{rev}"))
                            .zip(InteractionId::parse(request))
                            .map(|(guard, request)| MutationInput {
                                guard,
                                request: Some(request),
                            }),
                        _parts => None,
                    }
                });
                return Ok(Self::Mutate { action, input });
            }
            if let Some(cid) = id.strip_prefix("v1:u:confirm:") {
                if id.len() >= 100 {
                    return Err(RouteParseError::MalformedArguments);
                }
                return Ok(Self::Confirm(RouteInput::parse(
                    cid,
                    ConfirmationId::restore,
                )));
            }
        }
        if kind == RouteInteractionKind::ModalSubmit {
            if let Some(sid) = id.strip_prefix("v1:m:") {
                return SessionId::parse(sid)
                    .map(Self::Submit)
                    .ok_or(RouteParseError::MalformedArguments);
            }
        }
        Err(RouteParseError::Unsupported)
    }
}

pub fn intercept_billing_draft(id: &str) -> bool {
    id.starts_with("v1:r:") && !id.ends_with(":cancel")
}

pub fn mutation_retry_id(action: DraftMutation, guard: &DraftGuard, request: &str) -> String {
    let operation = match action {
        DraftMutation::Replace => "replace",
        DraftMutation::Discard => "discard",
    };
    format!("v1:u:{operation}:{}:{request}", super::guard_code(guard))
}
