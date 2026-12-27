use crate::discord::route::{RouteInput, RouteParseError, RouteResult};
use roomshare_application::ids::SessionId;
use roomshare_application::settlement::flow::PlanView;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettlementViewAction {
    Known(PlanView),
    /// 知らない操作の名前。
    Unsupported(String),
}

/// 精算のボタンが求める操作（`v1:s:` の後ろ）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettlementRoute {
    New,
    Result(RouteInput<SessionId>, usize),
    Confirm(RouteInput<SessionId>),
    Discard(SessionId),
    Recalculate(SessionId),
    View(SessionId, SettlementViewAction, usize),
}

impl SettlementRoute {
    pub fn result(id: &SessionId, page: usize) -> Self {
        Self::Result(RouteInput::Valid(id.clone()), page)
    }

    pub fn confirm(id: &SessionId) -> Self {
        Self::Confirm(RouteInput::Valid(id.clone()))
    }

    pub fn parse(route: &str) -> RouteResult<Self> {
        if route == "new" {
            return Ok(Self::New);
        }
        let mut parts = route.split(':');
        let action = parts.next().unwrap_or("");
        let id = parts.next();
        let page = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let plan = || {
            id.and_then(SessionId::parse)
                .ok_or(RouteParseError::MalformedArguments)
        };
        // 読めない案の番号でも、公開の可否と再確認のボタンは操作に従う。
        let input = || {
            id.map(|id| RouteInput::parse(id, SessionId::parse))
                .ok_or(RouteParseError::MalformedArguments)
        };
        Ok(match action {
            "result" => Self::Result(input()?, page),
            "confirm" => Self::Confirm(input()?),
            "discard" => Self::Discard(plan()?),
            "recalculate" => Self::Recalculate(plan()?),
            "preview" => Self::View(
                plan()?,
                SettlementViewAction::Known(PlanView::Preview),
                page,
            ),
            "targets" => Self::View(
                plan()?,
                SettlementViewAction::Known(PlanView::Targets),
                page,
            ),
            // 案を特定できる未知の操作だけを、案の照合を先にするため閲覧として渡す。
            action => Self::View(
                plan().map_err(|_| RouteParseError::Unsupported)?,
                SettlementViewAction::Unsupported(action.into()),
                page,
            ),
        })
    }

    pub fn custom_id(&self) -> String {
        let raw = |id: &RouteInput<SessionId>| match id {
            RouteInput::Valid(id) => id.to_string(),
            RouteInput::Malformed { raw } => raw.clone(),
        };
        match self {
            Self::New => "v1:s:new".into(),
            Self::Result(id, page) => format!("v1:s:result:{}:{page}", raw(id)),
            Self::Confirm(id) => format!("v1:s:confirm:{}", raw(id)),
            Self::Discard(id) => format!("v1:s:discard:{id}"),
            Self::Recalculate(id) => format!("v1:s:recalculate:{id}"),
            Self::View(id, view, page) => {
                let action = match view {
                    SettlementViewAction::Known(PlanView::Preview) => "preview",
                    SettlementViewAction::Known(PlanView::Targets) => "targets",
                    SettlementViewAction::Unsupported(action) => action,
                };
                format!("v1:s:{action}:{id}:{page}")
            }
        }
    }

    /// 精算の結果は公開の投稿から開くので、操作の画面の持ち主でなくても見られる。
    pub fn is_public(&self) -> bool {
        match self {
            Self::Result(..) => true,
            Self::New
            | Self::Confirm(_)
            | Self::Discard(_)
            | Self::Recalculate(_)
            | Self::View(..) => false,
        }
    }
}
