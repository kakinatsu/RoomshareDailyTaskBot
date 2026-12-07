use crate::discord::route::{RouteParseError, RouteResult};
use roomshare_application::ids::SessionId;
use roomshare_application::settlement::flow::PlanView;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettlementViewAction {
    Known(PlanView),
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettlementRoute {
    New,
    Result(SessionId, usize),
    Confirm(SessionId),
    Discard(SessionId),
    Recalculate(SessionId),
    View(SessionId, SettlementViewAction, usize),
}

impl SettlementRoute {
    pub fn parse(route: &str) -> RouteResult<Self> {
        if route == "new" {
            return Ok(Self::New);
        }
        let mut parts = route.split(':');
        let action = parts.next().unwrap_or("");
        let id = parts.next().unwrap_or("");
        let page = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let plan = |id| SessionId::parse(id).ok_or(RouteParseError::MalformedArguments);
        Ok(match action {
            "result" => Self::Result(plan(id)?, page),
            "confirm" => Self::Confirm(plan(id)?),
            "discard" => Self::Discard(plan(id)?),
            "recalculate" => Self::Recalculate(plan(id)?),
            "preview" => Self::View(
                plan(id)?,
                SettlementViewAction::Known(PlanView::Preview),
                page,
            ),
            "targets" => Self::View(
                plan(id)?,
                SettlementViewAction::Known(PlanView::Targets),
                page,
            ),
            // 案を特定できる未知の操作だけを、案の照合を先にするため閲覧として渡す。
            _action => Self::View(
                SessionId::parse(id).ok_or(RouteParseError::Unsupported)?,
                SettlementViewAction::Unsupported,
                page,
            ),
        })
    }
}

pub fn is_public(route: &str) -> bool {
    route.starts_with("result:")
}
