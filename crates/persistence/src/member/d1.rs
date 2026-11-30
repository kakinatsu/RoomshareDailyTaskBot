use super::{truncated, MemberRow};
use crate::d1::number;
use crate::record::millis;
use roomshare_application::error::{AppError, MembersError, StorageError};
use roomshare_application::ids::{GuildId, InteractionId};
use roomshare_application::member::{MemberStore, VersionedRoster, Write};
use roomshare_application::record::AppResult;
use roomshare_domain::member::{DiscordUserId, MemberChange, MemberNo, Roster};
use roomshare_domain::time::Timestamp;
use serde::Deserialize;
use worker::wasm_bindgen::JsValue;
use worker::D1Database;

#[derive(Deserialize)]
struct VersionRow {
    version: f64,
}

/// 同じ指示（Interaction）について、前に記録した変更。
#[derive(Deserialize)]
struct RecordedChange {
    member_no: f64,
}

/// 版を先に読む。名簿を読むまでに別の変更が入っても、書くときに版が合わず読み直しになる。
/// 逆の順だと、古い名簿に新しい版が付き、判定し直しが起きない。
pub(crate) async fn roster(db: &D1Database, guild: &str) -> AppResult<VersionedRoster> {
    let version = db
        .prepare("SELECT COALESCE(MAX(roster_version),0) AS version FROM accounting_member_changes WHERE guild=?1")
        .bind(&[guild.into()])
        .map_err(|_| AppError::Members(MembersError::ReadFailed))?
        .first::<VersionRow>(None)
        .await
        .map_err(|_| AppError::Members(MembersError::ReadFailed))?
        .map_or(0, |r| truncated(r.version));
    let rows = db
        .prepare("SELECT member_no,name,discord_user_id,active FROM accounting_members WHERE guild=?1 ORDER BY member_no")
        .bind(&[guild.into()])
        .map_err(|_| AppError::Members(MembersError::ReadFailed))?
        .all()
        .await
        .map_err(|_| AppError::Members(MembersError::ReadFailed))?
        .results::<MemberRow>()
        .map_err(|_| AppError::Members(MembersError::ReadFailed))?;
    let members = rows
        .into_iter()
        .map(MemberRow::into_member)
        .collect::<Option<Vec<_>>>()
        .ok_or(AppError::Storage(StorageError::InvalidData))?;
    let roster = Roster::new(members).map_err(|_| AppError::Storage(StorageError::InvalidData))?;
    Ok(VersionedRoster { roster, version })
}

async fn recorded(db: &D1Database, guild: &str, request: &str) -> AppResult<Option<MemberNo>> {
    let read_failed = || AppError::Members(MembersError::ReadFailed);
    db.prepare("SELECT member_no FROM accounting_member_changes WHERE guild=?1 AND request=?2")
        .bind(&[guild.into(), request.into()])
        .map_err(|_| read_failed())?
        .first::<RecordedChange>(None)
        .await
        .map_err(|_| read_failed())?
        .map(|r| MemberNo::new(truncated(r.member_no)).ok_or_else(read_failed))
        .transpose()
}

/// 変更の記録と名簿の更新を、1つのバッチ（D1 のトランザクション）で書く。
/// 記録の `roster_version` が UNIQUE なので、同じ版を読んだ2つの変更は片方だけが通る。
async fn write(
    db: &D1Database,
    guild: &str,
    request: &str,
    actor: &str,
    expected_version: u64,
    change: &MemberChange,
    at: Timestamp,
) -> AppResult<Write> {
    let no = number(change.no().get())?;
    let null = JsValue::NULL;
    let (kind, reason, old_name, new_name): (&str, JsValue, JsValue, JsValue) = match change {
        MemberChange::Register(m) => (
            "register",
            null.clone(),
            null.clone(),
            m.name.as_str().into(),
        ),
        MemberChange::Rejoin(_) => ("rejoin", null.clone(), null.clone(), null.clone()),
        MemberChange::Leave { reason, .. } => (
            "leave",
            reason.as_ref().map_or(null.clone(), |r| r.as_str().into()),
            null.clone(),
            null.clone(),
        ),
        MemberChange::Rename { from, to, .. } => (
            "rename",
            null.clone(),
            from.as_str().into(),
            to.as_str().into(),
        ),
    };
    let prepare = |sql: &str, values: &[JsValue]| {
        db.prepare(sql)
            .bind(values)
            .map_err(|_| AppError::Storage(StorageError::WriteStartFailed))
    };
    let record = prepare(
        "INSERT INTO accounting_member_changes(guild,request,roster_version,member_no,kind,actor,reason,old_name,new_name,at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        &[
            guild.into(),
            request.into(),
            number(expected_version.saturating_add(1))?,
            no.clone(),
            kind.into(),
            actor.into(),
            reason,
            old_name,
            new_name,
            number(millis(at)?)?,
        ],
    )?;
    let apply = match change {
        MemberChange::Register(m) => prepare(
            "INSERT INTO accounting_members(guild,member_no,name,discord_user_id,active) VALUES(?1,?2,?3,?4,1)",
            &[guild.into(), no.clone(), m.name.as_str().into(), m.account.to_string().into()],
        )?,
        MemberChange::Rejoin(_) | MemberChange::Leave { .. } => prepare(
            "UPDATE accounting_members SET active=?3 WHERE guild=?1 AND member_no=?2",
            &[
                guild.into(),
                no.clone(),
                number(u64::from(matches!(change, MemberChange::Rejoin(_))))?,
            ],
        )?,
        MemberChange::Rename { to, .. } => prepare(
            "UPDATE accounting_members SET name=?3 WHERE guild=?1 AND member_no=?2",
            &[guild.into(), no.clone(), to.as_str().into()],
        )?,
    };
    match db.batch(vec![record, apply]).await {
        Ok(_) => Ok(Write::Done),
        // 主キー・UNIQUE の違反（先に入った変更、同じ指示の再送、同じ番号の同時登録）。
        // 結果が分からない失敗と区別できないので、呼び出し側が読み直して確かめる。
        Err(_) => Ok(Write::Conflict),
    }
}

pub struct D1Members {
    db: D1Database,
    guild: String,
}

impl D1Members {
    pub fn new(db: D1Database, guild: GuildId) -> Self {
        Self {
            db,
            guild: guild.to_string(),
        }
    }
}

impl MemberStore for D1Members {
    async fn roster(&self) -> AppResult<VersionedRoster> {
        roster(&self.db, &self.guild).await
    }
    async fn recorded(&self, request: InteractionId) -> AppResult<Option<MemberNo>> {
        recorded(&self.db, &self.guild, &request.to_string()).await
    }
    async fn write(
        &self,
        request: InteractionId,
        actor: DiscordUserId,
        version: u64,
        change: &MemberChange,
        at: Timestamp,
    ) -> AppResult<Write> {
        write(
            &self.db,
            &self.guild,
            &request.to_string(),
            &actor.to_string(),
            version,
            change,
            at,
        )
        .await
    }
}
