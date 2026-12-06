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
fn parse_entry(code: &str) -> Option<Entry> {
    match code {
        "new" => Some(Entry::New),
        "adjust" => Some(Entry::Adjustment(None)),
        _ if code.starts_with("adjust:") => {
            let id = code.strip_prefix("adjust:")?;
            record_key(id).map(|id| Entry::Adjustment(Some(id)))
        }
        "resume" => Some(Entry::Resume),
        _ if code.starts_with("change:") => {
            let (id, mode) = code.strip_prefix("change:")?.split_once(':')?;
            let intent = match mode {
                "correct" => ChangeIntent::Correct,
                "cancel" => ChangeIntent::Cancel,
                _ => return None,
            };
            Some(Entry::Change(record_key(id)?, intent))
        }
        _ => {
            let (g, stage) = code.strip_prefix("d:")?.rsplit_once(':')?;
            let stage = match stage {
                "basic" => Stage::Basic,
                "ratio" => Stage::Ratio,
                "amounts" => Stage::Amounts,
                "details" => Stage::Details,
                "reason" => Stage::Reason,
                _ => return None,
            };
            Some(Entry::Known(parse_guard(g)?, stage))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftMutation {
    Replace,
    Discard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordRoute {
    Browse(BrowseRoute),
    Prepare(Entry),
    Open(SessionId),
    Submit(SessionId),
    Mutate {
        action: DraftMutation,
        guard: DraftGuard,
        request: Option<InteractionId>,
    },
    Confirm(String),
    InvalidMutation,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseRoute {
    Balances,
    History(usize),
    Event(Option<ConfirmationId>, usize),
    Preview(String, usize),
    CancelPick(SessionId),
    Replace(SessionId),
    Detail(Option<RecordKey>, usize),
    Unsupported,
}

impl BrowseRoute {
    fn parse(route: &str) -> Self {
        if route == "balances" {
            return Self::Balances;
        }
        if let Some(page) = route.strip_prefix("history:").and_then(|p| p.parse().ok()) {
            return Self::History(page);
        }
        if let Some((cid, page)) = route
            .strip_prefix("event:")
            .and_then(|s| s.rsplit_once(':'))
            .and_then(|(c, p)| p.parse().ok().map(|p| (c, p)))
        {
            return Self::Event(ConfirmationId::restore(cid), page);
        }
        if let Some((cid, page)) = route
            .strip_prefix("preview:")
            .and_then(|s| s.split_once(':'))
            .and_then(|(c, p)| p.parse().ok().map(|p| (c, p)))
        {
            return Self::Preview(cid.into(), page);
        }
        if let Some(sid) = route
            .strip_prefix("cancel_pick:")
            .and_then(SessionId::parse)
        {
            return Self::CancelPick(sid);
        }
        if let Some(sid) = route.strip_prefix("replace:").and_then(SessionId::parse) {
            return Self::Replace(sid);
        }
        if let Some(record) = route
            .strip_prefix("detail:")
            .and_then(|s| s.split(':').next())
            .filter(|s| segment(s))
        {
            let page = route
                .split(":text:")
                .nth(1)
                .and_then(|p| p.parse().ok())
                .unwrap_or(0);
            return Self::Detail(RecordKey::parse(record), page);
        }
        Self::Unsupported
    }
}

impl RecordRoute {
    pub fn parse(id: &str, kind: u64) -> Self {
        if kind == 3 {
            if let Some(route) = id.strip_prefix("v1:e:") {
                return Self::Browse(BrowseRoute::parse(route));
            }
            if let Some(entry) = id.strip_prefix("v1:r:").and_then(parse_entry) {
                return Self::Prepare(entry);
            }
            if let Some(sid) = id.strip_prefix("v1:o:").and_then(SessionId::parse) {
                return Self::Open(sid);
            }
            if let Some((action, rest)) = id
                .strip_prefix("v1:u:replace:")
                .map(|s| (DraftMutation::Replace, s))
                .or_else(|| {
                    id.strip_prefix("v1:u:discard:")
                        .map(|s| (DraftMutation::Discard, s))
                })
            {
                let parts: Vec<_> = rest.split(':').collect();
                let parsed = match parts.as_slice() {
                    [id, rev] => parse_guard(&format!("{id}:{rev}")).map(|g| (g, None)),
                    [id, rev, request] => parse_guard(&format!("{id}:{rev}"))
                        .zip(InteractionId::parse(request))
                        .map(|(g, r)| (g, Some(r))),
                    _ => None,
                };
                if let Some((guard, request)) = parsed {
                    return Self::Mutate {
                        action,
                        guard,
                        request,
                    };
                }
                return Self::InvalidMutation;
            }
            if let Some(cid) = id.strip_prefix("v1:u:confirm:").filter(|_| id.len() < 100) {
                return Self::Confirm(cid.into());
            }
        }
        if kind == 5 {
            if let Some(sid) = id.strip_prefix("v1:m:").and_then(SessionId::parse) {
                return Self::Submit(sid);
            }
        }
        Self::Unsupported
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
