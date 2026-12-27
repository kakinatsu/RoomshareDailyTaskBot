use crate::discord::route::{RouteInput, RouteInteractionKind, RouteParseError, RouteResult};
use roomshare_application::draft::{ConfirmationId, DraftGuard, RequestKey};
use roomshare_application::ids::{InteractionId, SessionId};
use roomshare_application::record::flow::Entry;
use roomshare_application::record::Stage;
use roomshare_domain::change::ChangeIntent;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::revision::Revision;

pub const HISTORY_PICK: &str = "v1:e:history:pick";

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
    Detail(RouteInput<RecordKey>, RecordDetailView),
}

/// 記録の詳細を、どこから開くか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordDetailView {
    Top,
    /// 履歴の行から開く。同じ記録の行が並んでも選択肢の値が重ならないように、イベントの番号を付ける。
    HistoryRow(u64),
    /// 長い本文のページ。
    Text(usize),
}

impl RecordDetailView {
    pub fn page(self) -> usize {
        match self {
            Self::Top | Self::HistoryRow(_) => 0,
            Self::Text(page) => page,
        }
    }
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
            let view = route
                .split(":text:")
                .nth(1)
                .and_then(|page| page.parse().ok())
                .map(RecordDetailView::Text)
                .or_else(|| {
                    let (_, seq) = code.split_once(':')?;
                    seq.parse().ok().map(RecordDetailView::HistoryRow)
                })
                .unwrap_or(RecordDetailView::Top);
            return Ok(Self::Detail(
                RouteInput::parse(record, RecordKey::parse),
                view,
            ));
        }
        Err(RouteParseError::Unsupported)
    }

    pub fn event(id: &ConfirmationId, page: usize) -> Self {
        Self::Event(RouteInput::Valid(id.clone()), page)
    }

    pub fn preview(id: &ConfirmationId, page: usize) -> Self {
        Self::Preview(RouteInput::Valid(id.clone()), page)
    }

    pub fn detail(record: &RecordKey, view: RecordDetailView) -> Self {
        Self::Detail(RouteInput::Valid(record.clone()), view)
    }

    pub fn custom_id(&self) -> String {
        match self {
            Self::Balances => "v1:e:balances".into(),
            Self::History(page) => format!("v1:e:history:{page}"),
            Self::Event(id, page) => {
                format!("v1:e:event:{}:{page}", raw(id, ConfirmationId::as_str))
            }
            Self::Preview(id, page) => {
                format!("v1:e:preview:{}:{page}", raw(id, ConfirmationId::as_str))
            }
            Self::CancelPick(form) => format!("v1:e:cancel_pick:{form}"),
            Self::Replace(form) => format!("v1:e:replace:{form}"),
            Self::Detail(record, view) => {
                let record = raw(record, RecordKey::as_str);
                match view {
                    RecordDetailView::Top => format!("v1:e:detail:{record}"),
                    RecordDetailView::HistoryRow(seq) => format!("v1:e:detail:{record}:{seq}"),
                    RecordDetailView::Text(page) => format!("v1:e:detail:{record}:text:{page}"),
                }
            }
        }
    }
}

fn raw<T>(input: &RouteInput<T>, text: impl Fn(&T) -> &str) -> &str {
    match input {
        RouteInput::Valid(value) => text(value),
        RouteInput::Malformed { raw } => raw,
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

fn guard_code(guard: &DraftGuard) -> String {
    format!("{}:{}", guard.draft().as_str(), guard.revision().get())
}

fn stage_code(stage: Stage) -> &'static str {
    match stage {
        Stage::Basic => "basic",
        Stage::Ratio => "ratio",
        Stage::Amounts => "amounts",
        Stage::Details => "details",
        Stage::Reason => "reason",
        Stage::CancelOther => "cancel_other",
        Stage::Replace => "replace",
    }
}

/// 入力の準備を始めるボタン。
pub fn prepare_id(entry: &Entry) -> String {
    match entry {
        Entry::New => "v1:r:new".into(),
        Entry::Adjustment(None) => "v1:r:adjust".into(),
        Entry::Adjustment(Some(record)) => format!("v1:r:adjust:{}", record.as_str()),
        Entry::Change(record, intent) => {
            let intent = match intent {
                ChangeIntent::Cancel => "cancel",
                ChangeIntent::Correct => "correct",
            };
            format!("v1:r:change:{}:{intent}", record.as_str())
        }
        Entry::Resume => "v1:r:resume".into(),
        Entry::Known(guard, stage) => {
            format!("v1:r:d:{}:{}", guard_code(guard), stage_code(*stage))
        }
    }
}

/// 準備できた入力フォームを開くボタン。
pub fn open_id(form: &SessionId) -> String {
    format!("v1:o:{form}")
}

/// 入力フォーム自身の識別子。
pub fn submit_id(form: &SessionId) -> String {
    format!("v1:m:{form}")
}

/// 下書きの更新のボタン。再確認では、最初の要求の ID を付けて同じ操作を照会する。
pub fn mutation_id(action: DraftMutation, input: &MutationInput) -> String {
    let action = match action {
        DraftMutation::Replace => "replace",
        DraftMutation::Discard => "discard",
    };
    let guard = guard_code(&input.guard);
    match &input.request {
        Some(request) => format!("v1:u:{action}:{guard}:{request}"),
        None => format!("v1:u:{action}:{guard}"),
    }
}

/// 確認の内容で確定するボタン。
pub fn confirm_id(id: &RouteInput<ConfirmationId>) -> String {
    format!("v1:u:confirm:{}", raw(id, ConfirmationId::as_str))
}
