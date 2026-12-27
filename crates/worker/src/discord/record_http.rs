//! 立替・残高調整と、残高・会計履歴の閲覧の入口。
use crate::{
    clock::now,
    configuration::var,
    discord::interaction::{callback, patch, Reply},
    discord::record_delivery,
    wiring::AccountingStore,
};
use futures_util::{
    future::{select, Either},
    pin_mut,
};
use roomshare_application::billing::{delivery::BillingRequestStore, BillingStore};
use roomshare_application::draft::{ConfirmationId, DraftGuard, RequestKey};
use roomshare_application::ids::{IdUnavailable, InteractionId, SessionId};
use roomshare_application::record::delivery::RecordPostStore;
use roomshare_application::record::flow::{
    Entry, Frontend, Opening, RecordStore, Records, Runtime, Scope, Submission,
};
use roomshare_application::record::query::{AccountingQueries, AccountingReadStore};
use roomshare_application::record::*;
use roomshare_domain::change::ReasonPreset;
use roomshare_domain::ledger::RecordKey;
use roomshare_domain::time::{Duration as Length, Timestamp};
use roomshare_presentation::discord::route::{RouteInput, RouteInteractionKind, RouteResult};
use roomshare_presentation::discord::validation;
use roomshare_presentation::error::{Problem, UiResult};
use roomshare_presentation::record::route::{
    BrowseRoute, DraftMutation, MutationInput, RecordRoute,
};
use roomshare_presentation::{history, record as ui};
use serde_json::{json, Value};
use std::time::Duration;
use worker::*;

enum OpenPayload {
    Modal(Value),
    Expired(Entry),
}

pub(crate) struct RecordRequest<S> {
    context: RecordContext<S>,
    reply: Reply,
}

impl<S: AccountingStore + 'static> RecordRequest<S> {
    pub(crate) fn new(store: S, env: &Env, scope: Scope, reply: Reply) -> Self {
        Self {
            context: RecordContext::new(store, env, scope),
            reply,
        }
    }

    pub(crate) async fn respond(
        self,
        v: &Value,
        kind: RouteInteractionKind,
        ctx: &Context,
    ) -> Result<Response> {
        let data = &v["data"];
        match RecordRoute::parse(data["custom_id"].as_str().unwrap_or(""), kind) {
            Ok(RecordRoute::Browse(route)) => self.browse(route, ctx),
            Ok(RecordRoute::Prepare(entry)) => self.prepare(entry, ctx),
            Ok(RecordRoute::Open(sid)) => self.open(sid, ctx).await,
            Ok(RecordRoute::Submit(sid)) => self.submit(sid, data, ctx),
            Ok(RecordRoute::Mutate { action, input }) => {
                self.mutate(action, input, v["id"].as_str().unwrap_or_default(), ctx)
            }
            Ok(RecordRoute::Confirm(cid)) => self.confirm(cid, ctx),
            Err(_) => refuse(ja!("interaction.unsupported")),
        }
    }

    fn update_kind(&self) -> u8 {
        if self.reply.owned {
            7
        } else {
            4
        }
    }

    fn deferred(&self) -> Value {
        callback(if self.reply.owned { 6 } else { 5 }, json!({}))
    }

    fn browse(self, route: RouteResult<BrowseRoute>, ctx: &Context) -> Result<Response> {
        let initial = self.deferred();
        ctx.wait_until(async move {
            let Self { context, reply } = self;
            let delivery = context.delivery();
            let records = context.records(&delivery);
            let queries = AccountingQueries::new(&context.store);
            let work = async {
                match route.map_err(|_| Problem::Ui(ja!("interaction.unsupported")))? {
                    BrowseRoute::Balances => Ok(ui::balances(&queries.balances().await?)),
                    BrowseRoute::History(page) => {
                        history::accounting_history(&queries.history(page).await?)
                    }
                    BrowseRoute::Event(cid, page) => ui::change_event_detail(
                        &queries.change_detail(cid.as_option()).await?,
                        page,
                    ),
                    BrowseRoute::Preview(cid, page) => {
                        let cid = match &cid {
                            RouteInput::Valid(cid) => cid.as_str(),
                            RouteInput::Malformed { raw } => raw.as_str(),
                        };
                        ui::screen(records.preview(cid, page).await?)
                    }
                    BrowseRoute::CancelPick(sid) => ui::screen(records.pick_cancel(&sid).await?),
                    BrowseRoute::Replace(sid) => ui::screen(records.replace(&sid).await?),
                    BrowseRoute::Detail(record, view) => history::expense_detail(
                        &queries.record_detail(record.as_option()).await?,
                        view.page(),
                    ),
                }
            };
            let screen = work.await.unwrap_or_else(|e| ui::problem(e.text()));
            patch(
                &reply.app,
                &reply.token,
                &screen,
                now().saturating_add(10000),
            )
            .await;
        });
        Response::from_json(&initial)
    }

    fn prepare(self, entry: Entry, ctx: &Context) -> Result<Response> {
        if !self.reply.owned && !matches!(&entry, Entry::Resume) {
            return refuse(ja!("interaction.open_menu"));
        }
        let initial = callback(
            if matches!(&entry, Entry::Known(..)) {
                self.update_kind()
            } else {
                4
            },
            ui::progress(&entry, ""),
        );
        self.schedule_prepare(entry, ctx);
        Response::from_json(&initial)
    }

    fn schedule_prepare(self, entry: Entry, ctx: &Context) {
        ctx.wait_until(async move {
            let Self { context, reply } = self;
            let delivery = context.delivery();
            let records = context.records(&delivery);
            let work = async { ui::screen(records.prepare(&entry).await?) };
            let timer = until(reply.started.saturating_add(8500));
            pin_mut!(work, timer);
            let screen = match select(timer, work).await {
                Either::Right((Ok(s), _)) => s,
                Either::Right((Err(e), _)) => ui::progress(&entry, e.text()),
                Either::Left(_) => ui::progress(&entry, ja!("preparation.timeout")),
            };
            patch(
                &reply.app,
                &reply.token,
                &screen,
                reply.started.saturating_add(10000),
            )
            .await;
        });
    }

    async fn open(self, session_id: SessionId, ctx: &Context) -> Result<Response> {
        let started = self.reply.started;
        let opened = {
            let delivery = self.context.delivery();
            let records = self.context.records(&delivery);
            let read = async {
                match records.open(&session_id).await? {
                    Opening::Form(s) => Ok::<_, Problem>(OpenPayload::Modal(ui::modal(&s)?)),
                    Opening::Expired(entry) => Ok(OpenPayload::Expired(entry)),
                }
            };
            let timer = until(started.saturating_add(2000));
            pin_mut!(read, timer);
            match select(timer, read).await {
                Either::Right((result, _)) if now() < started.saturating_add(2000) => Some(result),
                Either::Left(_) | Either::Right(_) => None,
            }
        };
        let response = match opened {
            Some(Ok(OpenPayload::Modal(modal))) => callback(9, modal),
            Some(Ok(OpenPayload::Expired(entry))) => {
                let initial = callback(
                    self.update_kind(),
                    ui::progress(&entry, ja!("preparation.resume_expired")),
                );
                self.schedule_prepare(entry, ctx);
                initial
            }
            Some(Err(e)) => callback(4, ui::problem(e.text())),
            None => callback(4, ui::open_retry(&session_id)),
        };
        console_log!(
            "stage=open elapsed_ms={} session_reads=1 callback={}",
            now().saturating_sub(started),
            response["type"]
        );
        Response::from_json(&response)
    }

    fn submit(self, sid: SessionId, data: &Value, ctx: &Context) -> Result<Response> {
        if !validation::wire_fields_valid(data) {
            return Response::error("Invalid modal structure", 400);
        }
        // A deferred submit can never later send a Modal callback.
        let initial = self.deferred();
        let submitted = data.clone();
        ctx.wait_until(async move {
            let Self { context, reply } = self;
            let delivery = context.delivery();
            let screen = match submit(&context.records(&delivery), &sid, &submitted).await {
                Ok(s) => s,
                Err(e) => ui::problem(e.text()),
            };
            patch(
                &reply.app,
                &reply.token,
                &screen,
                now().saturating_add(10000),
            )
            .await;
        });
        Response::from_json(&initial)
    }

    fn mutate(
        self,
        action: DraftMutation,
        input: RouteInput<MutationInput>,
        interaction_id: &str,
        ctx: &Context,
    ) -> Result<Response> {
        if !self.reply.owned {
            return refuse(ja!("interaction.open_menu"));
        }
        let RouteInput::Valid(MutationInput { guard, request }) = input else {
            return refuse(ja!("interaction.unsupported"));
        };
        let Some(request) = request.or_else(|| InteractionId::parse(interaction_id)) else {
            return Response::error("Invalid request key", 400);
        };
        let request_text = request.to_string();
        let (Ok(request_number), Some(request_key)) = (
            request_text.parse::<u64>(),
            RequestKey::parse(&request_text),
        ) else {
            return Response::error("Invalid request key", 400);
        };
        let retry_id = ui::route::mutation_id(
            action,
            &MutationInput {
                guard: guard.clone(),
                request: Some(request),
            },
        );
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&request_number.to_be_bytes());
        bytes[8..].copy_from_slice(b"replace1");
        let new_id = RequestKey::from(&SessionId::from_bytes(bytes));
        let initial = match action {
            DraftMutation::Replace => {
                let entry = Entry::Known(DraftGuard::first(new_id.clone()), Stage::Basic);
                callback(self.update_kind(), ui::progress(&entry, ""))
            }
            DraftMutation::Discard => callback(6, json!({})),
        };
        ctx.wait_until(async move {
            let Self { context, reply } = self;
            let delivery = context.delivery();
            let records = context.records(&delivery);
            let work = async {
                ui::screen(match action {
                    DraftMutation::Replace => {
                        records
                            .replace_with_new(&guard, &request_key, &new_id)
                            .await?
                    }
                    DraftMutation::Discard => records.discard(&guard, &request_key).await?,
                })
            };
            let timer = until(reply.started.saturating_add(8500));
            pin_mut!(work, timer);
            let screen = match select(timer, work).await {
                Either::Right((Ok(s), _)) => s,
                Either::Right((Err(e), _)) => ui::recheck(e.text(), &retry_id),
                Either::Left(_) => ui::recheck_timeout(&retry_id),
            };
            patch(
                &reply.app,
                &reply.token,
                &screen,
                reply.started.saturating_add(10000),
            )
            .await;
        });
        Response::from_json(&initial)
    }

    fn confirm(self, cid: RouteInput<ConfirmationId>, ctx: &Context) -> Result<Response> {
        if !self.reply.owned {
            return refuse(ja!("interaction.open_menu"));
        }
        ctx.wait_until(async move {
            let Self { context, reply } = self;
            let delivery = context.delivery();
            let name = match &cid {
                RouteInput::Valid(cid) => cid.as_str(),
                RouteInput::Malformed { raw } => raw.as_str(),
            };
            let screen = match context
                .records(&delivery)
                .confirm(name)
                .await
                .map(ui::screen)
            {
                Ok(Ok(s)) => s,
                Ok(Err(e)) | Err(e) => ui::confirm_recheck(e.text(), &cid),
            };
            patch(
                &reply.app,
                &reply.token,
                &screen,
                now().saturating_add(10000),
            )
            .await;
        });
        Response::from_json(&callback(6, json!({})))
    }
}

fn refuse(reason: &str) -> Result<Response> {
    Response::from_json(&callback(4, ui::problem(reason)))
}

fn until(deadline: u64) -> Delay {
    Delay::from(Duration::from_millis(deadline.saturating_sub(now())))
}

struct RecordRuntime {
    env: Env,
}

impl Runtime for RecordRuntime {
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(now()).unwrap_or(Timestamp::from_signed_unix_millis(i64::MAX))
    }
    fn fresh_session(&self) -> std::result::Result<SessionId, IdUnavailable> {
        crate::random::session("record_session")
    }
    fn fresh_record(&self) -> std::result::Result<RecordKey, IdUnavailable> {
        let id = crate::random::session("record_key")?;
        RecordKey::parse(id.as_str()).ok_or(IdUnavailable)
    }
    fn form_lifetime(&self) -> Length {
        Length::from_millis(
            var(&self.env, "FORM_SESSION_TTL_MS")
                .parse()
                .unwrap_or(600000)
                .clamp(1, 600000),
        )
    }
}

struct RecordFrontend;

impl Frontend for RecordFrontend {
    type Error = Problem;

    fn check_form(&self, s: &FormSession) -> UiResult<()> {
        ui::modal(s).map(|_| ())
    }
    fn preset_reason(&self, preset: ReasonPreset) -> String {
        ui::preset_reason(preset)
    }
}

type RecordFlow<'a, S> =
    Records<'a, S, RecordRuntime, RecordFrontend, record_delivery::Delivery<'a, S>>;

/// 1 回の依頼で使う、立替・残高調整の手順の部品。
struct RecordContext<S> {
    store: S,
    runtime: RecordRuntime,
    scope: Scope,
}

impl<S: AccountingStore> RecordContext<S> {
    fn new(store: S, env: &Env, scope: Scope) -> Self {
        Self {
            store,
            runtime: RecordRuntime { env: env.clone() },
            scope,
        }
    }

    fn delivery(&self) -> record_delivery::Delivery<'_, S> {
        record_delivery::Delivery {
            store: &self.store,
            guild: self.scope.guild,
            env: &self.runtime.env,
        }
    }

    fn records<'a>(&'a self, delivery: &'a record_delivery::Delivery<'a, S>) -> RecordFlow<'a, S> {
        Records::new(
            &self.store,
            &self.runtime,
            &RecordFrontend,
            delivery,
            self.scope,
        )
    }
}

/// フォームの送信。準備を確かめてから値を読み、手順に渡す。
async fn submit<
    S: RecordStore + RecordPostStore + AccountingReadStore + BillingStore + BillingRequestStore,
>(
    records: &RecordFlow<'_, S>,
    sid: &SessionId,
    data: &Value,
) -> UiResult<Value> {
    let s = records.submitted_form(sid).await?;
    let input = ui::parse(&s, data)?;
    let reason = match s.stage {
        Stage::Reason | Stage::CancelOther => ui::reason_text(data),
        Stage::Basic | Stage::Ratio | Stage::Amounts | Stage::Details | Stage::Replace => None,
    };
    ui::screen(records.submit(s, Submission { input, reason }).await?)
}

pub(crate) async fn submit_billing(
    store: &(impl RecordStore
          + RecordPostStore
          + AccountingReadStore
          + BillingStore
          + BillingRequestStore),
    env: &Env,
    scope: Scope,
    sid: &SessionId,
    input: RecordForm,
) -> UiResult<Value> {
    let runtime = RecordRuntime { env: env.clone() };
    let delivery = record_delivery::Delivery {
        store,
        env,
        guild: scope.guild,
    };
    let records = Records::new(store, &runtime, &RecordFrontend, &delivery, scope);
    let session = records.submitted_form(sid).await?;
    ui::screen(
        records
            .submit(
                session,
                Submission {
                    input,
                    reason: None,
                },
            )
            .await?,
    )
}
