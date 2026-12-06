use crate::discord::route::{RouteInput, RouteInteractionKind, RouteParseError, RouteResult};
use roomshare_application::billing::flow::{DraftEditTarget, SkipSource};
use roomshare_application::billing::BillingKind;
use roomshare_application::ids::SessionId;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};

fn rule_no(text: &str) -> RouteResult<BillingRuleNo> {
    text.parse()
        .ok()
        .and_then(BillingRuleNo::new)
        .ok_or(RouteParseError::MalformedArguments)
}
fn session_id(text: &str) -> RouteResult<SessionId> {
    SessionId::parse(text).ok_or(RouteParseError::MalformedArguments)
}
fn rule_month(text: &str) -> RouteResult<(BillingRuleNo, BillingMonth)> {
    let (no, month) = text
        .split_once(':')
        .ok_or(RouteParseError::MalformedArguments)?;
    Ok((
        rule_no(no)?,
        BillingMonth::parse(month).map_err(|_| RouteParseError::MalformedArguments)?,
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BillingRoute {
    Quit,
    List(usize),
    New,
    Kind(BillingKind),
    Occurrences(BillingRuleNo, usize),
    Occurrence(BillingRuleNo, BillingMonth, usize),
    AmountOpen(RouteInput<SessionId>),
    Open(RouteInput<SessionId>),
    AmountSubmit(SessionId),
    Register(BillingRuleNo, BillingMonth),
    Skip(BillingRuleNo, BillingMonth, SkipSource),
    SkipConfirm(SessionId),
    Detail(BillingRuleNo, usize),
    End(BillingRuleNo),
    Create(SessionId),
    EndConfirm(SessionId),
    Discard(SessionId),
    EndPage(SessionId, usize),
    PreviewPage(SessionId, usize),
    Resume(SessionId, DraftEditTarget),
    Submit(SessionId),
}

impl BillingRoute {
    pub fn parse(id: &str, kind: RouteInteractionKind) -> RouteResult<Self> {
        let route = id.strip_prefix("v1:b:").unwrap_or("");
        if let Some(sid) = route
            .strip_prefix("amountopen:")
            .filter(|_| kind == RouteInteractionKind::MessageComponent)
        {
            return Ok(Self::AmountOpen(RouteInput::parse(sid, SessionId::parse)));
        }
        if let Some(sid) = route
            .strip_prefix("o:")
            .filter(|_| kind == RouteInteractionKind::MessageComponent)
        {
            return Ok(Self::Open(RouteInput::parse(sid, SessionId::parse)));
        }
        match route {
            "quit" => return Ok(Self::Quit),
            "new" => return Ok(Self::New),
            "fixed" => return Ok(Self::Kind(BillingKind::Fixed)),
            "variable" => return Ok(Self::Kind(BillingKind::Variable)),
            _route => {}
        }
        if let Some(page) = route.strip_prefix("list:") {
            return Ok(Self::List(
                page.parse()
                    .map_err(|_| RouteParseError::MalformedArguments)?,
            ));
        }
        if let Some(code) = route.strip_prefix("occurrences:") {
            let (no, page) = code
                .split_once(':')
                .ok_or(RouteParseError::MalformedArguments)?;
            return Ok(Self::Occurrences(
                rule_no(no)?,
                page.parse()
                    .map_err(|_| RouteParseError::MalformedArguments)?,
            ));
        }
        if let Some(code) = route
            .strip_prefix("occurrence:")
            .or_else(|| route.strip_prefix("occurrencetext:"))
        {
            let (code, page) = if route.starts_with("occurrencetext:") {
                let (code, page) = code
                    .rsplit_once(':')
                    .ok_or(RouteParseError::MalformedArguments)?;
                (
                    code,
                    page.parse()
                        .map_err(|_| RouteParseError::MalformedArguments)?,
                )
            } else {
                (code, 0)
            };
            let (no, month) = rule_month(code)?;
            return Ok(Self::Occurrence(no, month, page));
        }
        if let Some(sid) = route
            .strip_prefix("amountsubmit:")
            .filter(|_| kind == RouteInteractionKind::ModalSubmit)
        {
            return Ok(Self::AmountSubmit(session_id(sid)?));
        }
        if let Some(code) = route.strip_prefix("register:") {
            let (no, month) = rule_month(code)?;
            return Ok(Self::Register(no, month));
        }
        if let Some(code) = route
            .strip_prefix("skip:")
            .or_else(|| route.strip_prefix("skipdetail:"))
        {
            let (no, month) = rule_month(code)?;
            let source = if route.starts_with("skipdetail:") {
                SkipSource::Detail
            } else {
                SkipSource::Request
            };
            return Ok(Self::Skip(no, month, source));
        }
        if let Some(sid) = route.strip_prefix("skipconfirm:") {
            return Ok(Self::SkipConfirm(session_id(sid)?));
        }
        if let Some(no) = route.strip_prefix("detail:") {
            return Ok(Self::Detail(rule_no(no)?, 0));
        }
        if let Some(code) = route.strip_prefix("detailtext:") {
            let (no, page) = code
                .split_once(':')
                .ok_or(RouteParseError::MalformedArguments)?;
            return Ok(Self::Detail(
                rule_no(no)?,
                page.parse()
                    .map_err(|_| RouteParseError::MalformedArguments)?,
            ));
        }
        if let Some(no) = route.strip_prefix("end:") {
            return Ok(Self::End(rule_no(no)?));
        }
        let (action, code) = route.split_once(':').ok_or(RouteParseError::Unsupported)?;
        Ok(match action {
            "create" => Self::Create(session_id(code)?),
            "end_confirm" => Self::EndConfirm(session_id(code)?),
            "discard" => Self::Discard(session_id(code)?),
            "endtext" | "previewtext" => {
                let (sid, page) = code
                    .split_once(':')
                    .ok_or(RouteParseError::MalformedArguments)?;
                let sid = session_id(sid)?;
                let page = page
                    .parse()
                    .map_err(|_| RouteParseError::MalformedArguments)?;
                if action == "endtext" {
                    Self::EndPage(sid, page)
                } else {
                    Self::PreviewPage(sid, page)
                }
            }
            "schedule" => Self::Resume(session_id(code)?, DraftEditTarget::Schedule),
            "resume" | "people" => Self::Resume(session_id(code)?, DraftEditTarget::People),
            "m" if kind == RouteInteractionKind::ModalSubmit => Self::Submit(session_id(code)?),
            _action => return Err(RouteParseError::Unsupported),
        })
    }
}

pub fn requires_owned(id: &str, kind: RouteInteractionKind) -> bool {
    kind == RouteInteractionKind::MessageComponent
        && [
            "v1:b:create:",
            "v1:b:end_confirm:",
            "v1:b:discard:",
            "v1:b:skipconfirm:",
        ]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}
