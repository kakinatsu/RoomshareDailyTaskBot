use crate::error::{Problem, UiResult};
use roomshare_application::billing::flow::{DraftEditTarget, SkipSource};
use roomshare_application::billing::BillingKind;
use roomshare_application::ids::SessionId;
use roomshare_domain::billing::{BillingMonth, BillingRuleNo};

fn unavailable() -> Problem {
    Problem::Ui(ja!("draft.unavailable"))
}
fn rule_no(text: &str) -> UiResult<BillingRuleNo> {
    text.parse()
        .ok()
        .and_then(BillingRuleNo::new)
        .ok_or_else(unavailable)
}
fn session_id(text: &str) -> UiResult<SessionId> {
    SessionId::parse(text).ok_or_else(unavailable)
}
fn rule_month(text: &str) -> UiResult<(BillingRuleNo, BillingMonth)> {
    let (no, month) = text.split_once(':').ok_or_else(unavailable)?;
    Ok((
        rule_no(no)?,
        BillingMonth::parse(month).map_err(|_| unavailable())?,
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
    AmountOpen(UiResult<SessionId>),
    Open(UiResult<SessionId>),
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
    /// 起動はIDが壊れていても種類を返す。内側のエラーを即時応答で示し、遅延処理へ送らない。
    pub fn parse(id: &str, kind: u64) -> UiResult<Self> {
        let route = id.strip_prefix("v1:b:").unwrap_or("");
        if let Some(sid) = route.strip_prefix("amountopen:").filter(|_| kind == 3) {
            return Ok(Self::AmountOpen(session_id(sid)));
        }
        if let Some(sid) = route.strip_prefix("o:").filter(|_| kind == 3) {
            return Ok(Self::Open(session_id(sid)));
        }
        match route {
            "quit" => return Ok(Self::Quit),
            "new" => return Ok(Self::New),
            "fixed" => return Ok(Self::Kind(BillingKind::Fixed)),
            "variable" => return Ok(Self::Kind(BillingKind::Variable)),
            _ => {}
        }
        if let Some(page) = route.strip_prefix("list:") {
            return Ok(Self::List(page.parse().map_err(|_| unavailable())?));
        }
        if let Some(code) = route.strip_prefix("occurrences:") {
            let (no, page) = code.split_once(':').ok_or_else(unavailable)?;
            return Ok(Self::Occurrences(
                rule_no(no)?,
                page.parse().map_err(|_| unavailable())?,
            ));
        }
        if let Some(code) = route
            .strip_prefix("occurrence:")
            .or_else(|| route.strip_prefix("occurrencetext:"))
        {
            let (code, page) = if route.starts_with("occurrencetext:") {
                let (code, page) = code.rsplit_once(':').ok_or_else(unavailable)?;
                (code, page.parse().map_err(|_| unavailable())?)
            } else {
                (code, 0)
            };
            let (no, month) = rule_month(code)?;
            return Ok(Self::Occurrence(no, month, page));
        }
        if let Some(sid) = route.strip_prefix("amountsubmit:").filter(|_| kind == 5) {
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
            let (no, page) = code.split_once(':').ok_or_else(unavailable)?;
            return Ok(Self::Detail(
                rule_no(no)?,
                page.parse().map_err(|_| unavailable())?,
            ));
        }
        if let Some(no) = route.strip_prefix("end:") {
            return Ok(Self::End(rule_no(no)?));
        }
        let (action, code) = route.split_once(':').ok_or_else(unavailable)?;
        let (sid, page) = if action == "endtext" || action == "previewtext" {
            let (sid, page) = code.split_once(':').ok_or_else(unavailable)?;
            (session_id(sid)?, page.parse().map_err(|_| unavailable())?)
        } else {
            (session_id(code)?, 0)
        };
        Ok(match action {
            "create" => Self::Create(sid),
            "end_confirm" => Self::EndConfirm(sid),
            "discard" => Self::Discard(sid),
            "endtext" => Self::EndPage(sid, page),
            "previewtext" => Self::PreviewPage(sid, page),
            "schedule" => Self::Resume(sid, DraftEditTarget::Schedule),
            "resume" | "people" => Self::Resume(sid, DraftEditTarget::People),
            "m" if kind == 5 => Self::Submit(sid),
            _ => return Err(unavailable()),
        })
    }
}

pub fn requires_owned(id: &str, kind: u64) -> bool {
    kind == 3
        && [
            "v1:b:create:",
            "v1:b:end_confirm:",
            "v1:b:discard:",
            "v1:b:skipconfirm:",
        ]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}
