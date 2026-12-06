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
        let id = SessionId::parse(parts.next().unwrap_or(""))
            .ok_or(RouteParseError::MalformedArguments)?;
        let page = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Ok(match action {
            "result" => Self::Result(id, page),
            "confirm" => Self::Confirm(id),
            "discard" => Self::Discard(id),
            "recalculate" => Self::Recalculate(id),
            _action => Self::View(
                id,
                match action {
                    "preview" => SettlementViewAction::Known(PlanView::Preview),
                    "targets" => SettlementViewAction::Known(PlanView::Targets),
                    _action => SettlementViewAction::Unsupported,
                },
                page,
            ),
        })
    }
}

pub fn is_public(route: &str) -> bool {
    route.starts_with("result:")
}
