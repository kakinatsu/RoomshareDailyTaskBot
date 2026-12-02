//! 会計メンバーの手順（`/member`・`/member-join`・`/member-leave`・`/member-rename`）。
//!
//! 判定は名簿の規則（[`roomshare_domain::member`]）にあり、ここは読む・判定する・書くの順と、
//! 同時の変更で書けなかったときの読み直しを持つ。

use crate::error::AppError;
use crate::ids::InteractionId;
use crate::record::AppResult;
use roomshare_domain::member::{
    DiscordProfile, DiscordUserId, DisplayName, JoinPlan, LeaveReason, Member, MemberChange,
    MemberError, MemberNo, MemberOutcome, NewName, Roster, Target,
};
use roomshare_domain::time::Timestamp;

/// 同時の変更で書けなかったときに、読み直して判定し直す回数の上限。
const ATTEMPTS: usize = 3;

/// 名簿と、その版（これまでの変更の件数）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedRoster {
    pub roster: Roster,
    pub version: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    Done,
    /// 別の変更が先に入った（同じ指示の再送も含む）。読み直して判定し直す。
    Conflict,
}

/// すべて、この要求のサーバーのもの。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait MemberStore {
    /// 名簿と版。版は名簿より先に読む（名簿を読むまでに入った変更は、書くときの版の食い違いで分かる）。
    async fn roster(&self) -> AppResult<VersionedRoster>;
    /// 同じ指示で前に変えた会計メンバー。
    async fn recorded(&self, request: InteractionId) -> AppResult<Option<MemberNo>>;
    /// 版 `version` の名簿に、変更を書く。
    async fn write(
        &self,
        request: InteractionId,
        actor: DiscordUserId,
        version: u64,
        change: &MemberChange,
        at: Timestamp,
    ) -> AppResult<Write>;
}

/// 今の Discord の名前を読めなかった。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileUnavailable;

/// サーバーの人の、今の Discord の名前。
#[expect(
    async_fn_in_trait,
    reason = "Workers は単一スレッドで実行され Send を要求しない"
)]
pub trait MemberDirectory {
    /// `Ok(None)` はサーバーにいない。
    async fn profile(
        &self,
        account: DiscordUserId,
    ) -> Result<Option<DiscordProfile>, ProfileUnavailable>;
}

pub trait MemberRuntime {
    fn now(&self) -> AppResult<Timestamp>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListState {
    Active,
    Inactive,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeCommand {
    Join(Target),
    Leave(Target, Option<LeaveReason>),
    /// 名前を指定しなければ、今の Discord の名前を取り込む。
    /// 指定した名前は、対象がいることを確かめてから検証する（どちらの誤りを先に見せるかの順）。
    Rename(Target, Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberCommand {
    List(ListState),
    Change(ChangeCommand),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberScreen {
    List {
        roster: Roster,
        state: ListState,
    },
    /// 同じ指示の再送。変えた人の今の状態（名簿から消えていれば `None`）。
    Replayed(Option<Member>),
    /// 判定の結果（変えたか、変える必要がなかったか）。`before` は変える前の名簿。
    Decided {
        before: Roster,
        outcome: MemberOutcome,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberFailure {
    App(AppError),
    /// 名簿の規則で断った。文言に名簿の名前を使う。
    Rejected {
        roster: Roster,
        error: MemberError,
    },
    Profile(ProfileUnavailable),
    /// 読み直しても、ほかの変更と重なり続けた。
    Busy,
}

impl From<AppError> for MemberFailure {
    fn from(e: AppError) -> Self {
        Self::App(e)
    }
}

/// `request` と `actor` はこの指示とその人。
pub struct Members<'a, S, D, R> {
    pub store: &'a S,
    pub directory: &'a D,
    pub runtime: &'a R,
    pub request: InteractionId,
    pub actor: DiscordUserId,
}

impl<S: MemberStore, D: MemberDirectory, R: MemberRuntime> Members<'_, S, D, R> {
    pub async fn run(&self, command: &MemberCommand) -> Result<MemberScreen, MemberFailure> {
        for _ in 0..ATTEMPTS {
            let current = self.store.roster().await?;
            let change = match command {
                MemberCommand::List(state) => {
                    return Ok(MemberScreen::List {
                        roster: current.roster,
                        state: *state,
                    })
                }
                MemberCommand::Change(change) => change,
            };
            if let Some(no) = self.store.recorded(self.request).await? {
                return Ok(MemberScreen::Replayed(current.roster.get(no).cloned()));
            }
            let outcome = self.decide(change, &current.roster).await?;
            let MemberOutcome::Changed(written) = &outcome else {
                return Ok(MemberScreen::Decided {
                    before: current.roster,
                    outcome,
                });
            };
            let at = self.runtime.now()?;
            match self
                .store
                .write(self.request, self.actor, current.version, written, at)
                .await?
            {
                Write::Done => {
                    return Ok(MemberScreen::Decided {
                        before: current.roster,
                        outcome,
                    })
                }
                Write::Conflict => continue,
            }
        }
        Err(MemberFailure::Busy)
    }

    /// 1回分の判定。名前を Discord から取る必要があれば、ここで読む。
    async fn decide(
        &self,
        command: &ChangeCommand,
        roster: &Roster,
    ) -> Result<MemberOutcome, MemberFailure> {
        let rejected = |error| MemberFailure::Rejected {
            roster: roster.clone(),
            error,
        };
        match command {
            ChangeCommand::Join(target) => match roster.plan_join(*target).map_err(rejected)? {
                JoinPlan::Decided(outcome) => Ok(outcome),
                JoinPlan::NeedsProfile(account) => {
                    let p = self
                        .directory
                        .profile(account)
                        .await
                        .map_err(MemberFailure::Profile)?;
                    roster.register(account, p.as_ref()).map_err(rejected)
                }
            },
            ChangeCommand::Leave(target, reason) => {
                roster.leave(*target, reason.clone()).map_err(rejected)
            }
            ChangeCommand::Rename(target, Some(given)) => roster
                .find(*target)
                .and_then(|_| DisplayName::parse(given).map_err(MemberError::InvalidName))
                .and_then(|name| roster.rename(*target, NewName::Given(name)))
                .map_err(rejected),
            ChangeCommand::Rename(target, None) => {
                let account = roster.find(*target).map_err(rejected)?.account;
                let p = self
                    .directory
                    .profile(account)
                    .await
                    .map_err(MemberFailure::Profile)?;
                roster
                    .rename(*target, NewName::FromDiscord(p.as_ref()))
                    .map_err(rejected)
            }
        }
    }
}

#[cfg(test)]
mod tests;
