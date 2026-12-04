use crate::error::{Problem, UiResult};
use roomshare_application::ids::SessionId;
use roomshare_application::settlement::flow::PlanView;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettlementRoute {
    New,
    Result(SessionId, usize),
    Confirm(SessionId),
    Discard(SessionId),
    Recalculate(SessionId),
    /// 未知操作は `None`。案の状態を照合してから未対応として拒否する。
    View(SessionId, Option<PlanView>, usize),
}

impl SettlementRoute {
    pub fn parse(route: &str) -> UiResult<Self> {
        if route == "new" {
            return Ok(Self::New);
        }
        let mut parts = route.split(':');
        let action = parts.next().unwrap_or("");
        let id = SessionId::parse(parts.next().unwrap_or(""))
            .ok_or(Problem::Ui(ja!("interaction.unsupported")))?;
        let page = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Ok(match action {
            "result" => Self::Result(id, page),
            "confirm" => Self::Confirm(id),
            "discard" => Self::Discard(id),
            "recalculate" => Self::Recalculate(id),
            _ => Self::View(
                id,
                match action {
                    "preview" => Some(PlanView::Preview),
                    "targets" => Some(PlanView::Targets),
                    _ => None,
                },
                page,
            ),
        })
    }
}

pub fn is_public(route: &str) -> bool {
    route.starts_with("result:")
}
