use crate::discord::route::{RouteInput, RouteInteractionKind, RouteParseError, RouteResult};
use roomshare_application::billing::flow::{DraftEditTarget, SkipSource};
use roomshare_application::billing::BillingKind;
use roomshare_application::ids::SessionId;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};

pub const LIST_PICK: &str = "v1:b:list:pick";
pub const DETAIL_PICK: &str = "v1:b:detail:pick";
pub const OCCURRENCES_PICK: &str = "v1:b:occurrences:pick";

/// 会計履歴の「請求なし」の行の選択肢。同じ回の行が並んでも値が重ならないように、行の番号を付ける。
pub fn history_row_value(no: BillingRuleNo, month: BillingMonth, row: usize) -> String {
    format!("v1:b:occurrence:{}:{month}:{row}", no.get())
}

fn rule_no(text: &str) -> RouteResult<BillingRuleNo> {
    text.parse()
        .ok()
        .and_then(BillingRuleNo::new)
        .ok_or(RouteParseError::MalformedArguments)
}
fn session_id(text: &str) -> RouteResult<SessionId> {
    SessionId::parse(text).ok_or(RouteParseError::MalformedArguments)
}
fn session_input(text: &str) -> RouteInput<SessionId> {
    RouteInput::parse(text, SessionId::parse)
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
    /// ページは、長い本文を分けた画面から開くときだけ持つ。
    Occurrence(BillingRuleNo, BillingMonth, Option<usize>),
    AmountOpen(RouteInput<SessionId>),
    Open(RouteInput<SessionId>),
    AmountSubmit(RouteInput<SessionId>),
    Register(BillingRuleNo, BillingMonth),
    Skip(BillingRuleNo, BillingMonth, SkipSource),
    SkipConfirm(RouteInput<SessionId>),
    /// ページは、長い本文を分けた画面から開くときだけ持つ。
    Detail(BillingRuleNo, Option<usize>),
    End(BillingRuleNo),
    Create(RouteInput<SessionId>),
    EndConfirm(RouteInput<SessionId>),
    Discard(RouteInput<SessionId>),
    EndPage(SessionId, usize),
    PreviewPage(SessionId, usize),
    Resume(SessionId),
    Edit(SessionId, DraftEditTarget),
    Submit(RouteInput<SessionId>),
}

impl BillingRoute {
    pub fn parse(id: &str, kind: RouteInteractionKind) -> RouteResult<Self> {
        let route = id.strip_prefix("v1:b:").unwrap_or("");
        if let Some(sid) = route
            .strip_prefix("amountopen:")
            .filter(|_| kind == RouteInteractionKind::MessageComponent)
        {
            return Ok(Self::AmountOpen(session_input(sid)));
        }
        if let Some(sid) = route
            .strip_prefix("o:")
            .filter(|_| kind == RouteInteractionKind::MessageComponent)
        {
            return Ok(Self::Open(session_input(sid)));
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
                    Some(
                        page.parse()
                            .map_err(|_| RouteParseError::MalformedArguments)?,
                    ),
                )
            } else {
                (code, None)
            };
            let (no, month) = rule_month(code)?;
            return Ok(Self::Occurrence(no, month, page));
        }
        if let Some(sid) = route
            .strip_prefix("amountsubmit:")
            .filter(|_| kind == RouteInteractionKind::ModalSubmit)
        {
            return Ok(Self::AmountSubmit(session_input(sid)));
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
            return Ok(Self::SkipConfirm(session_input(sid)));
        }
        if let Some(no) = route.strip_prefix("detail:") {
            return Ok(Self::Detail(rule_no(no)?, None));
        }
        if let Some(code) = route.strip_prefix("detailtext:") {
            let (no, page) = code
                .split_once(':')
                .ok_or(RouteParseError::MalformedArguments)?;
            return Ok(Self::Detail(
                rule_no(no)?,
                Some(
                    page.parse()
                        .map_err(|_| RouteParseError::MalformedArguments)?,
                ),
            ));
        }
        if let Some(no) = route.strip_prefix("end:") {
            return Ok(Self::End(rule_no(no)?));
        }
        let (action, code) = route.split_once(':').ok_or(RouteParseError::Unsupported)?;
        Ok(match action {
            "create" => Self::Create(session_input(code)),
            "end_confirm" => Self::EndConfirm(session_input(code)),
            "discard" => Self::Discard(session_input(code)),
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
            "schedule" => Self::Edit(session_id(code)?, DraftEditTarget::Schedule),
            "people" => Self::Edit(session_id(code)?, DraftEditTarget::People),
            "resume" => Self::Resume(session_id(code)?),
            "m" if kind == RouteInteractionKind::ModalSubmit => Self::Submit(session_input(code)),
            _action => return Err(RouteParseError::Unsupported),
        })
    }

    pub fn custom_id(&self) -> String {
        match self {
            Self::Quit => "v1:b:quit".into(),
            Self::List(page) => format!("v1:b:list:{page}"),
            Self::New => "v1:b:new".into(),
            Self::Kind(BillingKind::Fixed) => "v1:b:fixed".into(),
            Self::Kind(BillingKind::Variable) => "v1:b:variable".into(),
            Self::Occurrences(no, page) => format!("v1:b:occurrences:{}:{page}", no.get()),
            Self::Occurrence(no, month, None) => format!("v1:b:occurrence:{}:{month}", no.get()),
            Self::Occurrence(no, month, Some(page)) => {
                format!("v1:b:occurrencetext:{}:{month}:{page}", no.get())
            }
            Self::AmountOpen(form) => format!("v1:b:amountopen:{}", form.raw(SessionId::as_str)),
            Self::Open(form) => format!("v1:b:o:{}", form.raw(SessionId::as_str)),
            Self::AmountSubmit(form) => {
                format!("v1:b:amountsubmit:{}", form.raw(SessionId::as_str))
            }
            Self::Register(no, month) => format!("v1:b:register:{}:{month}", no.get()),
            Self::Skip(no, month, SkipSource::Request) => {
                format!("v1:b:skip:{}:{month}", no.get())
            }
            Self::Skip(no, month, SkipSource::Detail) => {
                format!("v1:b:skipdetail:{}:{month}", no.get())
            }
            Self::SkipConfirm(id) => format!("v1:b:skipconfirm:{}", id.raw(SessionId::as_str)),
            Self::Detail(no, None) => format!("v1:b:detail:{}", no.get()),
            Self::Detail(no, Some(page)) => format!("v1:b:detailtext:{}:{page}", no.get()),
            Self::End(no) => format!("v1:b:end:{}", no.get()),
            Self::Create(draft) => format!("v1:b:create:{}", draft.raw(SessionId::as_str)),
            Self::EndConfirm(draft) => {
                format!("v1:b:end_confirm:{}", draft.raw(SessionId::as_str))
            }
            Self::Discard(draft) => format!("v1:b:discard:{}", draft.raw(SessionId::as_str)),
            Self::EndPage(draft, page) => format!("v1:b:endtext:{draft}:{page}"),
            Self::PreviewPage(draft, page) => format!("v1:b:previewtext:{draft}:{page}"),
            Self::Resume(draft) => format!("v1:b:resume:{draft}"),
            Self::Edit(draft, DraftEditTarget::Schedule) => format!("v1:b:schedule:{draft}"),
            Self::Edit(draft, DraftEditTarget::People) => format!("v1:b:people:{draft}"),
            Self::Submit(form) => format!("v1:b:m:{}", form.raw(SessionId::as_str)),
        }
    }

    /// 保存を書き換える確定と破棄は、本人向けの画面からだけ受ける。
    fn is_owner_only(&self) -> bool {
        match self {
            Self::SkipConfirm(_) | Self::Create(_) | Self::EndConfirm(_) | Self::Discard(_) => true,
            Self::Quit
            | Self::List(_)
            | Self::New
            | Self::Kind(_)
            | Self::Occurrences(..)
            | Self::Occurrence(..)
            | Self::AmountOpen(_)
            | Self::Open(_)
            | Self::AmountSubmit(_)
            | Self::Register(..)
            | Self::Skip(..)
            | Self::Detail(..)
            | Self::End(_)
            | Self::EndPage(..)
            | Self::PreviewPage(..)
            | Self::Resume(_)
            | Self::Edit(..)
            | Self::Submit(_) => false,
        }
    }
}

pub fn requires_owned(id: &str, kind: RouteInteractionKind) -> bool {
    kind == RouteInteractionKind::MessageComponent
        && BillingRoute::parse(id, kind).is_ok_and(|route| route.is_owner_only())
}
