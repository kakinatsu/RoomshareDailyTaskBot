use super::{
    form_from_json, form_json, kind_code, settlement_codes, AssigneeRow, CommandRow, EventRow,
    KeyRow, OperationRow, PostRow, Stored, TaskRow,
};
use roomshare_application::ids::{ChannelId, GuildId, MessageId, SessionId};
use roomshare_application::task::board::{Extent, Finished, TaskReadStore};
use roomshare_application::task::delivery::{PostState, TaskPostStore};
use roomshare_application::task::{
    Operation, OperationKey, Page, RecordSeq, Settlement, StoreError, TaskForm, TaskRecord,
    TaskRequest, TaskStore, PAGE_SIZE,
};
use roomshare_domain::member::DiscordUserId;
use roomshare_domain::revision::Revision;
use roomshare_domain::task::{Task, TaskEventKind, TaskId};
use roomshare_domain::time::Timestamp;
use serde::Deserialize;
use worker::wasm_bindgen::JsValue;
use worker::{D1Database, D1PreparedStatement};

#[derive(Deserialize)]
struct SnapshotBody {
    body: String,
}

#[derive(Deserialize)]
struct FinishedRow {
    body: String,
    actor: String,
    at: u64,
}

#[derive(Deserialize)]
struct TaskSnapshotRow {
    #[serde(flatten)]
    task: TaskRow,
    assignees: Vec<AssigneeRow>,
}

impl TaskSnapshotRow {
    fn decode(body: &str) -> Stored<Task> {
        let row: Self = super::json(body)?;
        row.task.decode(&row.assignees)
    }
}

#[derive(Deserialize)]
struct EventSnapshotRow {
    #[serde(flatten)]
    event: EventRow,
    before_body: Option<String>,
    after_body: Option<String>,
}

impl EventSnapshotRow {
    fn decode(self) -> Stored<TaskRecord> {
        let previous = self
            .event
            .revision
            .checked_sub(1)
            .ok_or(StoreError::Invalid)?;
        let before = if previous == 0 {
            None
        } else {
            Some(TaskSnapshotRow::decode(
                self.before_body.as_deref().ok_or(StoreError::Invalid)?,
            )?)
        };
        let after =
            TaskSnapshotRow::decode(self.after_body.as_deref().ok_or(StoreError::Invalid)?)?;
        self.event.decode(before, after)
    }
}

fn snapshot_sql(version: &str) -> String {
    format!(
        "CASE WHEN {version}.revision IS NULL THEN NULL ELSE json_object(
            'id',t.id,'creator',t.creator,'created_at',t.created_at,
            'revision',{version}.revision,'title',{version}.title,
            'description',{version}.description,'due',{version}.due,
            'state',{version}.state,'updated_at',{version}.updated_at,
            'assignees',(SELECT json_group_array(json_object('position',position,'user',user))
                FROM (SELECT position,user FROM task_assignees
                    WHERE guild={version}.guild AND task={version}.task
                        AND revision={version}.revision ORDER BY position))) END"
    )
}

fn number(value: impl Into<i128>) -> Stored<JsValue> {
    crate::d1::number(value).map_err(|_| StoreError::WriteFailed)
}

fn millis(at: Timestamp) -> Stored<JsValue> {
    number(at.as_unix_millis().ok_or(StoreError::Invalid)?)
}

fn offset(page: Page) -> Stored<JsValue> {
    let size = u64::try_from(PAGE_SIZE).unwrap_or(10);
    number(page.get().saturating_mul(size))
}

/// サーバーと、操作した人で絞った保存先。
pub struct D1TaskStore {
    db: D1Database,
    guild: String,
    actor: String,
}

/// 公開投稿の鍵（同時に整理するのは 1 本だけ）が切れるまでの長さ。
const LOCK_MS: u64 = 30_000;

impl D1TaskStore {
    pub fn new(db: D1Database, guild: GuildId, actor: DiscordUserId) -> Self {
        Self {
            db,
            guild: guild.to_string(),
            actor: actor.to_string(),
        }
    }

    fn sql(&self, sql: &str, values: &[JsValue]) -> Stored<D1PreparedStatement> {
        self.db
            .prepare(sql)
            .bind(values)
            .map_err(|_| StoreError::Unreadable)
    }

    fn write(&self, sql: &str, values: &[JsValue]) -> Stored<D1PreparedStatement> {
        self.sql(sql, values).map_err(|_| StoreError::WriteFailed)
    }

    fn guild(&self) -> JsValue {
        self.guild.as_str().into()
    }

    async fn run(&self, statement: D1PreparedStatement, failure: StoreError) -> Stored<()> {
        statement.run().await.map(|_| ()).map_err(|_| failure)
    }

    async fn list<T: serde::de::DeserializeOwned>(
        &self,
        sql: &str,
        values: &[JsValue],
    ) -> Stored<Vec<T>> {
        self.sql(sql, values)?
            .all()
            .await
            .and_then(|found| found.results())
            .map_err(|_| StoreError::Unreadable)
    }

    async fn open_list(&self, window: &str, values: &[JsValue]) -> Stored<Vec<Task>> {
        let query = format!("SELECT {} AS body FROM tasks t JOIN task_versions v ON v.guild=t.guild AND v.task=t.id AND v.revision=t.revision WHERE t.guild=?1 AND t.state='open' ORDER BY t.due IS NULL,t.due,t.created_seq {window}", snapshot_sql("v"));
        self.list::<SnapshotBody>(&query, values)
            .await?
            .into_iter()
            .map(|row| TaskSnapshotRow::decode(&row.body))
            .collect()
    }

    /// `rest` は、WHERE に続く条件・並び順・件数。
    async fn event_list(&self, rest: &str, values: &[JsValue]) -> Stored<Vec<TaskRecord>> {
        let query = format!("SELECT e.*,{} AS before_body,{} AS after_body FROM task_events e LEFT JOIN tasks t ON t.guild=e.guild AND t.id=e.task LEFT JOIN task_versions a ON a.guild=e.guild AND a.task=e.task AND a.revision=e.revision LEFT JOIN task_versions b ON b.guild=e.guild AND b.task=e.task AND b.revision=e.revision-1 WHERE {rest}", snapshot_sql("b"), snapshot_sql("a"));
        self.list::<EventSnapshotRow>(&query, values)
            .await?
            .into_iter()
            .map(EventSnapshotRow::decode)
            .collect()
    }

    async fn assignees(&self, task: &str, revision: u64) -> Stored<Vec<AssigneeRow>> {
        self.sql("SELECT position,user FROM task_assignees WHERE guild=?1 AND task=?2 AND revision=?3 ORDER BY position", &[self.guild(), task.into(), number(revision)?])?
            .all().await.map_err(|_| StoreError::Unreadable)?
            .results().map_err(|_| StoreError::Unreadable)
    }

    async fn decode_task(&self, row: TaskRow) -> Stored<Task> {
        row.decode(&self.assignees(&row.id, row.revision).await?)
    }

    async fn version(&self, task: &str, revision: u64) -> Stored<Task> {
        let row = self.sql("SELECT t.id,t.creator,t.created_at,v.* FROM tasks t JOIN task_versions v ON v.guild=t.guild AND v.task=t.id WHERE t.guild=?1 AND t.id=?2 AND v.revision=?3", &[self.guild(), task.into(), number(revision)?])?
            .first::<TaskRow>(None).await.map_err(|_| StoreError::Unreadable)?.ok_or(StoreError::Invalid)?;
        self.decode_task(row).await
    }

    async fn decode_event(&self, row: EventRow) -> Stored<TaskRecord> {
        let previous = row.revision.checked_sub(1).ok_or(StoreError::Invalid)?;
        let before = if previous == 0 {
            None
        } else {
            Some(self.version(&row.task, previous).await?)
        };
        let after = self.version(&row.task, row.revision).await?;
        row.decode(before, after)
    }

    fn guard(
        &self,
        key: &KeyRow,
        task: &TaskId,
        read: Option<Revision>,
    ) -> Stored<D1PreparedStatement> {
        self.write("INSERT INTO write_guards(ok) SELECT NULL WHERE NOT (EXISTS(SELECT 1 FROM task_operations WHERE guild=?1 AND source=?2 AND source_id=?3 AND undo=?4 AND status='pending') AND ((?6 IS NULL AND NOT EXISTS(SELECT 1 FROM tasks WHERE guild=?1 AND id=?5)) OR EXISTS(SELECT 1 FROM tasks WHERE guild=?1 AND id=?5 AND revision=?6)))",
            &[self.guild(), key.source.as_str().into(), key.source_id.as_str().into(), number(u64::from(key.undo))?, task.as_str().into(), read.map(|r| number(r.get())).transpose()?.unwrap_or(JsValue::NULL)])
    }

    async fn batch(&self, statements: Vec<D1PreparedStatement>) -> Stored<()> {
        match self.db.batch(statements).await {
            Ok(_) => Ok(()),
            // 照合違反の batch は全体が取り消される。呼び出し側が最新版で判定し直す。
            Err(error)
                if error
                    .to_string()
                    .contains("NOT NULL constraint failed: write_guards.ok") =>
            {
                Ok(())
            }
            Err(_) => Err(StoreError::WriteUnknown),
        }
    }

    fn insert_operation(
        &self,
        request: &TaskRequest,
        now: Timestamp,
        confirmation: Option<&SessionId>,
    ) -> Stored<D1PreparedStatement> {
        let c = CommandRow::encode(request)?;
        self.write("INSERT OR IGNORE INTO task_operations(guild,source,source_id,undo,actor,task,action,expected_revision,input,reason,created_at,status,confirmation) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            &[self.guild(), c.key.source.into(), c.key.source_id.into(), number(u64::from(c.key.undo))?, c.actor.into(), c.task.into(), c.action.into(), c.expected_revision.map(number).transpose()?.unwrap_or(JsValue::NULL), c.input.map(Into::into).unwrap_or(JsValue::NULL), c.reason.map(Into::into).unwrap_or(JsValue::NULL), millis(now)?, if confirmation.is_some() { "awaiting" } else { "pending" }.into(), confirmation.map(|id| id.as_str().into()).unwrap_or(JsValue::NULL)])
    }
}

impl TaskReadStore for D1TaskStore {
    async fn open_count(&self) -> Stored<u64> {
        self.open_task_count().await
    }

    async fn all_open(&self) -> Stored<Vec<Task>> {
        self.open_list("", &[self.guild()]).await
    }

    async fn finished(&self, extent: Extent) -> Stored<Vec<Finished>> {
        // SQLite は、負の上限を「すべて」と読む。
        let limit = match extent {
            Extent::Latest(count) => i64::from(count),
            Extent::All => -1,
        };
        let query = format!("SELECT {} AS body,e.actor,e.at FROM tasks t JOIN task_versions v ON v.guild=t.guild AND v.task=t.id AND v.revision=t.revision JOIN task_events e ON e.guild=t.guild AND e.task=t.id AND e.revision=(SELECT MAX(revision) FROM task_events WHERE guild=t.guild AND task=t.id AND action IN ('complete','cancel','undo_create')) WHERE t.guild=?1 AND t.state IN ('done','cancelled') ORDER BY e.at DESC,e.seq DESC LIMIT ?2", snapshot_sql("v"));
        self.list::<FinishedRow>(&query, &[self.guild(), number(limit)?])
            .await?
            .into_iter()
            .map(|row| {
                Ok(Finished {
                    task: TaskSnapshotRow::decode(&row.body)?,
                    actor: super::invalid(DiscordUserId::parse(&row.actor))?,
                    at: super::invalid(Timestamp::from_unix_millis(row.at))?,
                })
            })
            .collect()
    }

    async fn whole_history(&self, task: &TaskId) -> Stored<Vec<TaskRecord>> {
        self.event_list(
            "e.guild=?1 AND e.task=?2 ORDER BY e.revision",
            &[self.guild(), task.as_str().into()],
        )
        .await
    }
}

impl TaskPostStore for D1TaskStore {
    async fn post(&self, task: &TaskId) -> Stored<Option<PostState>> {
        self.sql(
            "SELECT * FROM task_posts WHERE guild=?1 AND task=?2",
            &[self.guild(), task.as_str().into()],
        )?
        .first::<PostRow>(None)
        .await
        .map_err(|_| StoreError::Unreadable)?
        .map(|row| row.decode())
        .transpose()
    }

    async fn claim(&self, task: &TaskId, token: &SessionId, now: Timestamp) -> Stored<bool> {
        let until = number(
            now.as_unix_millis()
                .ok_or(StoreError::Invalid)?
                .saturating_add(LOCK_MS),
        )?;
        Ok(self
            .sql(
                "UPDATE task_posts SET lock_token=?1,lock_until=?2 WHERE guild=?3 AND task=?4 AND (lock_until IS NULL OR lock_until<=?5) RETURNING task",
                &[token.as_str().into(), until, self.guild(), task.as_str().into(), millis(now)?],
            )?
            .first::<String>(Some("task"))
            .await
            .map_err(|_| StoreError::Unreadable)?
            .is_some())
    }

    async fn renew(&self, task: &TaskId, token: &SessionId, now: Timestamp) -> Stored<bool> {
        let until = number(
            now.as_unix_millis()
                .ok_or(StoreError::Invalid)?
                .saturating_add(LOCK_MS),
        )?;
        Ok(self
            .sql(
                "UPDATE task_posts SET lock_until=?1 WHERE guild=?2 AND task=?3 AND lock_token=?4 AND lock_until>?5 RETURNING task",
                &[until, self.guild(), task.as_str().into(), token.as_str().into(), millis(now)?],
            )?
            .first::<String>(Some("task"))
            .await
            .map_err(|_| StoreError::Unreadable)?
            .is_some())
    }

    async fn release(&self, task: &TaskId, token: &SessionId) -> Stored<()> {
        let statement = self.write(
            "UPDATE task_posts SET lock_token=NULL,lock_until=NULL WHERE guild=?1 AND task=?2 AND lock_token=?3",
            &[self.guild(), task.as_str().into(), token.as_str().into()],
        )?;
        self.run(statement, StoreError::WriteFailed).await
    }

    async fn record_message(
        &self,
        task: &TaskId,
        token: &SessionId,
        message: MessageId,
    ) -> Stored<()> {
        let statement = self.write(
            "UPDATE task_posts SET message=?1,uncertain=0 WHERE guild=?2 AND task=?3 AND lock_token=?4",
            &[message.to_string().into(), self.guild(), task.as_str().into(), token.as_str().into()],
        )?;
        self.run(statement, StoreError::WriteFailed).await
    }

    async fn forget_deleted(&self, task: &TaskId, token: &SessionId) -> Stored<()> {
        let statement = self.write(
            "UPDATE task_posts SET message=NULL,published_revision=NULL,attempt=NULL WHERE guild=?1 AND task=?2 AND lock_token=?3",
            &[self.guild(), task.as_str().into(), token.as_str().into()],
        )?;
        self.run(statement, StoreError::WriteFailed).await
    }

    async fn forget_missing(&self, task: &TaskId, token: &SessionId) -> Stored<()> {
        let statement = self.write(
            "UPDATE task_posts SET message=NULL,attempt=NULL WHERE guild=?1 AND task=?2 AND lock_token=?3",
            &[self.guild(), task.as_str().into(), token.as_str().into()],
        )?;
        self.run(statement, StoreError::WriteFailed).await
    }

    async fn begin_post(
        &self,
        task: &TaskId,
        token: &SessionId,
        attempt: &SessionId,
        channel: ChannelId,
        now: Timestamp,
    ) -> Stored<()> {
        let statement = self.write(
            "UPDATE task_posts SET attempt=?1,attempted_at=?2,channel=?3,uncertain=1 WHERE guild=?4 AND task=?5 AND lock_token=?6",
            &[attempt.as_str().into(), millis(now)?, channel.to_string().into(), self.guild(), task.as_str().into(), token.as_str().into()],
        )?;
        self.run(statement, StoreError::WriteFailed).await
    }

    async fn post_refused(&self, task: &TaskId, token: &SessionId) -> Stored<()> {
        let statement = self.write(
            "UPDATE task_posts SET uncertain=0 WHERE guild=?1 AND task=?2 AND lock_token=?3",
            &[self.guild(), task.as_str().into(), token.as_str().into()],
        )?;
        self.run(statement, StoreError::WriteFailed).await
    }

    async fn published(&self, task: &TaskId, token: &SessionId, revision: Revision) -> Stored<()> {
        let statement = self.write(
            "UPDATE task_posts SET published_revision=?1,dirty=CASE WHEN (SELECT revision FROM tasks WHERE guild=?2 AND id=?3)=?1 THEN 0 ELSE 1 END WHERE guild=?2 AND task=?3 AND lock_token=?4",
            &[number(revision.get())?, self.guild(), task.as_str().into(), token.as_str().into()],
        )?;
        self.run(statement, StoreError::WriteFailed).await
    }
}

impl TaskStore for D1TaskStore {
    async fn open_task_count(&self) -> Stored<u64> {
        self.sql(
            "SELECT COUNT(*) AS count FROM tasks WHERE guild=?1 AND state='open'",
            &[self.guild()],
        )?
        .first::<u64>(Some("count"))
        .await
        .map_err(|_| StoreError::Unreadable)?
        .ok_or(StoreError::Invalid)
    }

    async fn record_count(&self, task: Option<&TaskId>) -> Stored<u64> {
        let (query, values) = match task {
            Some(id) => (
                "SELECT COUNT(*) AS count FROM task_events WHERE guild=?1 AND task=?2",
                vec![self.guild(), id.as_str().into()],
            ),
            None => (
                "SELECT COUNT(*) AS count FROM task_events WHERE guild=?1",
                vec![self.guild()],
            ),
        };
        self.sql(query, &values)?
            .first::<u64>(Some("count"))
            .await
            .map_err(|_| StoreError::Unreadable)?
            .ok_or(StoreError::Invalid)
    }

    async fn task(&self, id: &TaskId) -> Stored<Option<Task>> {
        let row = self.sql("SELECT t.id,t.creator,t.created_at,v.* FROM tasks t JOIN task_versions v ON v.guild=t.guild AND v.task=t.id AND v.revision=t.revision WHERE t.guild=?1 AND t.id=?2", &[self.guild(), id.as_str().into()])?
            .first::<TaskRow>(None).await.map_err(|_| StoreError::Unreadable)?;
        match row {
            Some(row) => self.decode_task(row).await.map(Some),
            None => Ok(None),
        }
    }

    async fn open_tasks(&self, page: Page) -> Stored<Vec<Task>> {
        self.open_list("LIMIT 11 OFFSET ?2", &[self.guild(), offset(page)?])
            .await
    }

    async fn records(&self, task: Option<&TaskId>, page: Page) -> Stored<Vec<TaskRecord>> {
        let (filter, values) = if let Some(id) = task {
            (
                "e.task=?3 AND",
                vec![self.guild(), offset(page)?, id.as_str().into()],
            )
        } else {
            ("", vec![self.guild(), offset(page)?])
        };
        self.event_list(
            &format!("{filter} e.guild=?1 ORDER BY e.at DESC,e.seq DESC LIMIT 11 OFFSET ?2"),
            &values,
        )
        .await
    }

    async fn record(&self, key: &OperationKey) -> Stored<Option<TaskRecord>> {
        let key = KeyRow::encode(key);
        let row = self.sql("SELECT * FROM task_events WHERE guild=?1 AND source=?2 AND source_id=?3 AND undo=?4", &[self.guild(), key.source.into(), key.source_id.into(), number(u64::from(key.undo))?])?
            .first::<EventRow>(None).await.map_err(|_| StoreError::Unreadable)?;
        match row {
            Some(row) => self.decode_event(row).await.map(Some),
            None => Ok(None),
        }
    }

    async fn record_key(&self, seq: RecordSeq) -> Stored<Option<OperationKey>> {
        self.sql(
            "SELECT source,source_id,undo FROM task_events WHERE guild=?1 AND seq=?2",
            &[self.guild(), number(seq.get())?],
        )?
        .first::<KeyRow>(None)
        .await
        .map_err(|_| StoreError::Unreadable)?
        .map(|row| row.decode())
        .transpose()
    }

    async fn record_task(&self, seq: RecordSeq) -> Stored<Option<TaskId>> {
        self.sql(
            "SELECT task FROM task_events WHERE guild=?1 AND seq=?2",
            &[self.guild(), number(seq.get())?],
        )?
        .first::<String>(Some("task"))
        .await
        .map_err(|_| StoreError::Unreadable)?
        .map(|task| TaskId::parse(&task).ok_or(StoreError::Invalid))
        .transpose()
    }

    async fn operation(&self, key: &OperationKey) -> Stored<Option<Operation>> {
        let key = KeyRow::encode(key);
        self.sql("SELECT * FROM task_operations WHERE guild=?1 AND source=?2 AND source_id=?3 AND undo=?4 AND actor=?5", &[self.guild(), key.source.into(), key.source_id.into(), number(u64::from(key.undo))?, self.actor.as_str().into()])?
            .first::<OperationRow>(None).await.map_err(|_| StoreError::Unreadable)?.map(|row| row.decode()).transpose()
    }

    async fn submit(&self, request: &TaskRequest, now: Timestamp) -> Stored<()> {
        self.run(
            self.insert_operation(request, now, None)?,
            StoreError::WriteUnknown,
        )
        .await?;
        let key = KeyRow::encode(&request.key());
        let pending = self.write("UPDATE task_operations SET status='pending',confirmation=NULL WHERE guild=?1 AND source=?2 AND source_id=?3 AND undo=?4 AND actor=?5 AND status='awaiting'", &[self.guild(), key.source.into(), key.source_id.into(), number(u64::from(key.undo))?, self.actor.as_str().into()])?;
        self.run(pending, StoreError::WriteUnknown).await
    }

    async fn hold(
        &self,
        request: &TaskRequest,
        confirmation: &SessionId,
        now: Timestamp,
    ) -> Stored<()> {
        self.run(
            self.insert_operation(request, now, Some(confirmation))?,
            StoreError::WriteUnknown,
        )
        .await
    }

    async fn apply(
        &self,
        request: &TaskRequest,
        kind: TaskEventKind,
        at: Timestamp,
        before: Option<&Task>,
        after: &Task,
    ) -> Stored<()> {
        let key = KeyRow::encode(&request.key());
        let v = TaskRow::encode(after)?;
        let mut statements = vec![self.guard(&key, &request.task, before.map(Task::revision))?];
        statements.push(self.write("INSERT INTO task_versions(guild,task,revision,title,description,due,state,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            &[self.guild(), v.id.as_str().into(), number(v.revision)?, v.title.into(), v.description.into(), v.due.map(number).transpose()?.unwrap_or(JsValue::NULL), v.state.as_str().into(), number(v.updated_at)?])?);
        for row in AssigneeRow::encode(after)? {
            statements.push(self.write("INSERT INTO task_assignees(guild,task,revision,position,user) VALUES(?1,?2,?3,?4,?5)", &[self.guild(), v.id.as_str().into(), number(v.revision)?, number(row.position)?, row.user.into()])?);
        }
        let reason = match &request.kind {
            roomshare_application::task::RequestKind::Cancel { reason, .. } => {
                JsValue::from_str(reason)
            }
            roomshare_application::task::RequestKind::Create { .. }
            | roomshare_application::task::RequestKind::Edit { .. }
            | roomshare_application::task::RequestKind::Toggle { .. }
            | roomshare_application::task::RequestKind::Undo { .. } => JsValue::NULL,
        };
        statements.push(self.write("INSERT INTO task_events(guild,source,source_id,undo,task,revision,actor,action,reason,at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            &[self.guild(), key.source.as_str().into(), key.source_id.as_str().into(), number(u64::from(key.undo))?, v.id.as_str().into(), number(v.revision)?, request.actor.to_string().into(), kind_code(kind).into(), reason, millis(at)?])?);
        if before.is_none() {
            statements.push(self.write("INSERT INTO tasks(guild,id,creator,created_at,created_seq,revision,state,due) SELECT ?1,?2,?3,?4,seq,?5,?9,?10 FROM task_events WHERE guild=?1 AND source=?6 AND source_id=?7 AND undo=?8",
                &[self.guild(), v.id.as_str().into(), v.creator.into(), number(v.created_at)?, number(v.revision)?, key.source.as_str().into(), key.source_id.as_str().into(), number(u64::from(key.undo))?, v.state.as_str().into(), v.due.map(number).transpose()?.unwrap_or(JsValue::NULL)])?);
        } else {
            statements.push(self.write(
                "UPDATE tasks SET revision=?1,state=?4,due=?5 WHERE guild=?2 AND id=?3",
                &[
                    number(v.revision)?,
                    self.guild(),
                    v.id.as_str().into(),
                    v.state.into(),
                    v.due.map(number).transpose()?.unwrap_or(JsValue::NULL),
                ],
            )?);
        }
        statements.push(self.write("INSERT INTO task_posts(guild,task) VALUES(?1,?2) ON CONFLICT(guild,task) DO UPDATE SET dirty=1", &[self.guild(), v.id.into()])?);
        statements.push(self.write("UPDATE task_operations SET status='applied' WHERE guild=?1 AND source=?2 AND source_id=?3 AND undo=?4", &[self.guild(), key.source.into(), key.source_id.into(), number(u64::from(key.undo))?])?);
        self.batch(statements).await
    }

    async fn settle(
        &self,
        key: &OperationKey,
        task: &TaskId,
        read: Option<Revision>,
        settlement: Settlement,
    ) -> Stored<()> {
        let key = KeyRow::encode(key);
        let (status, rejection) = settlement_codes(settlement);
        let guard = self.guard(&key, task, read)?;
        let update = self.write("UPDATE task_operations SET status=?1,rejection=?2 WHERE guild=?3 AND source=?4 AND source_id=?5 AND undo=?6", &[status.into(), rejection.map(Into::into).unwrap_or(JsValue::NULL), self.guild(), key.source.into(), key.source_id.into(), number(u64::from(key.undo))?])?;
        self.batch(vec![guard, update]).await
    }

    async fn put_form(&self, form: &TaskForm) -> Stored<()> {
        let insert = self.write(
            "INSERT INTO task_form_sessions(id,body) VALUES(?1,?2)",
            &[form.id.as_str().into(), form_json(form)?.into()],
        )?;
        self.run(insert, StoreError::WriteFailed).await
    }

    // フォームを開くときは、これを 1 回だけ読む。使える人と場所かは、アプリ層が確かめる。
    async fn form(&self, id: &SessionId) -> Stored<Option<TaskForm>> {
        self.sql(
            "SELECT body FROM task_form_sessions WHERE id=?1",
            &[id.as_str().into()],
        )?
        .first::<String>(Some("body"))
        .await
        .map_err(|_| StoreError::Unreadable)?
        .map(|body| form_from_json(&body))
        .transpose()
    }

    // 整理待ちかだけを読む。メッセージやチャンネルの列が読めなくても、画面は出す（整理は reconcile が行う）。
    async fn post_pending(&self, task: &TaskId) -> Stored<Option<bool>> {
        Ok(self
            .sql(
                "SELECT dirty FROM task_posts WHERE guild=?1 AND task=?2",
                &[self.guild(), task.as_str().into()],
            )?
            .first::<u8>(Some("dirty"))
            .await
            .map_err(|_| StoreError::Unreadable)?
            .map(|dirty| dirty != 0))
    }

    async fn mark_post_stale(&self, task: &TaskId) -> Stored<()> {
        let update = self.write(
            "UPDATE task_posts SET dirty=1,published_revision=NULL WHERE guild=?1 AND task=?2",
            &[self.guild(), task.as_str().into()],
        )?;
        self.run(update, StoreError::WriteFailed).await
    }
}
