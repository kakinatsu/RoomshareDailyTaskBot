//! 固定ID（M-n）は番号 [`MemberNo`] で持ち、表示名・Discord アカウント・参加状態と分ける。
//! 参加・脱退・改名の判定は、名簿 [`Roster`] だけを見て決める純粋な関数にする。
//! Discord から今の表示名を読むことと、D1 に書くことは、呼び出し側が行う。

use crate::MemberId;
use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU64;

/// 表示名の上限（Discord のニックネームと同じ 32 文字）。
pub const DISPLAY_NAME_MAX_CHARS: usize = 32;
/// 脱退理由の上限（文字数）。
pub const LEAVE_REASON_MAX_CHARS: usize = 100;

/// 固定ID `M-n` の番号 n。一度振ったら変えず、詰めたり使い回したりしない。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MemberNo(NonZeroU64);

impl MemberNo {
    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }

    /// `M-6` の形の文字列を読む。先頭の 0（`M-06`）は別の書き方なので受け付けない。
    pub fn parse(value: &str) -> Option<Self> {
        let digits = value.strip_prefix("M-")?;
        if digits.is_empty()
            || digits.len() > 19
            || digits.starts_with('0')
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        digits.parse().ok().and_then(Self::new)
    }

    pub fn member_id(self) -> MemberId {
        MemberId::from_number(self.0)
    }

    pub fn from_member_id(id: &MemberId) -> Option<Self> {
        Self::parse(id.as_str())
    }

    fn next(self) -> Option<Self> {
        self.get().checked_add(1).and_then(Self::new)
    }
}

impl fmt::Display for MemberNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "M-{}", self.get())
    }
}

/// 会計の表示名。前後の空白を除いて 1〜32 文字で、改行などの制御文字を含まない。同名は許す。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DisplayName(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    ControlCharacter,
}

impl DisplayName {
    pub fn parse(value: &str) -> Result<Self, NameError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(NameError::Empty);
        }
        if trimmed.chars().any(char::is_control) {
            return Err(NameError::ControlCharacter);
        }
        if trimmed.chars().count() > DISPLAY_NAME_MAX_CHARS {
            return Err(NameError::TooLong);
        }
        Ok(Self(trimmed.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Discord のユーザーID（snowflake）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiscordUserId(u64);

impl DiscordUserId {
    pub fn parse(value: &str) -> Option<Self> {
        if value.is_empty()
            || value.len() > 20
            || value.starts_with('0')
            || !value.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        value.parse().ok().map(Self)
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for DiscordUserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// サーバーにいる人について、Discord が返す名前。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscordProfile {
    /// サーバーのニックネーム。
    pub nick: Option<String>,
    /// Discord の表示名（global name）。
    pub global_name: Option<String>,
    /// ユーザー名。
    pub username: String,
    pub bot: bool,
}

impl DiscordProfile {
    /// ニックネーム → Discord の表示名 → ユーザー名の順に、最初にあるもの。
    /// 空白だけの名前は「ない」とみなして次へ進む。
    pub fn display_name(&self) -> Result<DisplayName, NameError> {
        [self.nick.as_deref(), self.global_name.as_deref()]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty())
            .map_or_else(|| DisplayName::parse(&self.username), DisplayName::parse)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Participation {
    Active,
    Inactive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub no: MemberNo,
    pub name: DisplayName,
    pub account: DiscordUserId,
    pub participation: Participation,
}

impl Member {
    pub fn is_active(&self) -> bool {
        self.participation == Participation::Active
    }
}

/// 1つのサーバーの会計メンバー全員（参加中と停止中）。番号と Discord アカウントは重複しない。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Roster {
    members: BTreeMap<MemberNo, Member>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RosterError {
    DuplicateNo(MemberNo),
    DuplicateAccount(DiscordUserId),
    /// 変更の対象の番号が、名簿にいない。
    UnknownNo(MemberNo),
}

impl Roster {
    pub fn new(members: impl IntoIterator<Item = Member>) -> Result<Self, RosterError> {
        let mut map = BTreeMap::new();
        for member in members {
            if map.values().any(|m: &Member| m.account == member.account) {
                return Err(RosterError::DuplicateAccount(member.account));
            }
            let no = member.no;
            if map.insert(no, member).is_some() {
                return Err(RosterError::DuplicateNo(no));
            }
        }
        Ok(Self { members: map })
    }

    /// 番号順の全員。残高・精算はこちらを使う（停止中の人も対象）。
    pub fn all(&self) -> impl Iterator<Item = &Member> {
        self.members.values()
    }

    /// 番号順の参加中の人。入力の初期の候補・「参加者全員」はこちらを使う。
    pub fn active(&self) -> impl Iterator<Item = &Member> {
        self.all().filter(|m| m.is_active())
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    pub fn get(&self, no: MemberNo) -> Option<&Member> {
        self.members.get(&no)
    }

    pub fn by_account(&self, account: DiscordUserId) -> Option<&Member> {
        self.all().find(|m| m.account == account)
    }

    /// 新規登録で振る番号。最大の番号の次。飛んだ番号は詰めない。
    pub fn next_no(&self) -> Option<MemberNo> {
        match self.members.keys().next_back() {
            None => MemberNo::new(1),
            Some(last) => last.next(),
        }
    }

    /// コマンドの対象の人。`/member-rename` で名前を Discord から取るときは、この人のアカウントを読む。
    pub fn find(&self, target: Target) -> Result<&Member, MemberError> {
        match target {
            Target::Member(no) => self.get(no).ok_or(MemberError::UnknownMember(no)),
            Target::User(account) => self
                .by_account(account)
                .ok_or(MemberError::NotRegistered(account)),
        }
    }
}

/// コマンドの `user` または `member`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    User(DiscordUserId),
    Member(MemberNo),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberError {
    /// その固定IDの会計メンバーはいない。
    UnknownMember(MemberNo),
    /// その Discord アカウントは会計メンバーではない。
    NotRegistered(DiscordUserId),
    /// Bot は会計メンバーにできない。
    BotAccount,
    InvalidName(NameError),
    /// 今の Discord の表示名を取り込もうとしたが、その人はサーバーにいない。
    NotInServer(MemberNo),
    /// 新規登録しようとした Discord アカウントが、サーバーにいない。
    AccountNotInServer(DiscordUserId),
    /// 番号を振り切った（実際には起きない）。
    NoMoreNumbers,
}

/// 脱退の理由（任意）。前後の空白を除いて 1〜100 文字。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaveReason(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasonError {
    TooLong,
    ControlCharacter,
}

impl LeaveReason {
    /// 空白だけなら理由なし（`None`）。
    pub fn parse(value: &str) -> Result<Option<Self>, ReasonError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        if trimmed.chars().any(char::is_control) {
            return Err(ReasonError::ControlCharacter);
        }
        if trimmed.chars().count() > LEAVE_REASON_MAX_CHARS {
            return Err(ReasonError::TooLong);
        }
        Ok(Some(Self(trimmed.into())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 名簿に書く変更。`None` の結果（変更なし）は書かない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberChange {
    Register(Member),
    Rejoin(MemberNo),
    Leave {
        no: MemberNo,
        reason: Option<LeaveReason>,
    },
    Rename {
        no: MemberNo,
        from: DisplayName,
        to: DisplayName,
    },
}

impl MemberChange {
    pub fn no(&self) -> MemberNo {
        match self {
            Self::Register(m) => m.no,
            Self::Rejoin(no) | Self::Leave { no, .. } | Self::Rename { no, .. } => *no,
        }
    }
}

/// 判定の結果。変更がないときも、利用者に知らせるための理由を持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberOutcome {
    Changed(MemberChange),
    AlreadyActive(MemberNo),
    AlreadyInactive(MemberNo),
    SameName(MemberNo),
}

/// `/member-join` の第1段階。新規登録なら、名前を取り込むために Discord を読む必要がある。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinPlan {
    /// 未登録の人。[`Roster::register`] に今の Discord の名前を渡す。
    NeedsProfile(DiscordUserId),
    Decided(MemberOutcome),
}

/// `/member-rename` の新しい名前の出どころ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewName<'a> {
    /// `name` に書かれた名前。検証は呼び出し側が [`DisplayName::parse`] で済ませる。
    Given(DisplayName),
    /// `name` を省いた。今の Discord の名前。`None` ならサーバーにいない。
    FromDiscord(Option<&'a DiscordProfile>),
}

impl Member {
    /// 登録済みの人が `/member-join` したときの結果。停止中なら再参加、参加中なら変更なし。
    fn join_outcome(&self) -> MemberOutcome {
        match self.participation {
            Participation::Active => MemberOutcome::AlreadyActive(self.no),
            Participation::Inactive => MemberOutcome::Changed(MemberChange::Rejoin(self.no)),
        }
    }
}

/// 名簿に対する操作の判定。名簿は変えず、書くべき変更（[`MemberChange`]）を返す。
impl Roster {
    /// `/member-join` の第1段階。
    pub fn plan_join(&self, target: Target) -> Result<JoinPlan, MemberError> {
        match self.find(target) {
            Ok(member) => Ok(JoinPlan::Decided(member.join_outcome())),
            Err(MemberError::NotRegistered(account)) => Ok(JoinPlan::NeedsProfile(account)),
            Err(other) => Err(other),
        }
    }

    /// `/member-join` の第2段階。初期残高は 0 円なので、名簿に足すだけで台帳には何も書かない。
    /// `profile` が `None` なら、その人はサーバーにいない。
    pub fn register(
        &self,
        account: DiscordUserId,
        profile: Option<&DiscordProfile>,
    ) -> Result<MemberOutcome, MemberError> {
        if let Some(member) = self.by_account(account) {
            // 第1段階の後に、同じ人が別の操作で登録された。
            return Ok(member.join_outcome());
        }
        let profile = profile.ok_or(MemberError::AccountNotInServer(account))?;
        if profile.bot {
            return Err(MemberError::BotAccount);
        }
        let name = profile.display_name().map_err(MemberError::InvalidName)?;
        let no = self.next_no().ok_or(MemberError::NoMoreNumbers)?;
        Ok(MemberOutcome::Changed(MemberChange::Register(Member {
            no,
            name,
            account,
            participation: Participation::Active,
        })))
    }

    /// `/member-leave`。残高があっても脱退でき、精算したことにはしない。
    pub fn leave(
        &self,
        target: Target,
        reason: Option<LeaveReason>,
    ) -> Result<MemberOutcome, MemberError> {
        let member = self.find(target)?;
        Ok(match member.participation {
            Participation::Active => MemberOutcome::Changed(MemberChange::Leave {
                no: member.no,
                reason,
            }),
            Participation::Inactive => MemberOutcome::AlreadyInactive(member.no),
        })
    }

    /// 変更を当てた後の名簿。保存の後の名簿を、読み直さずに確かめるときに使う。
    /// 番号とアカウントの重複は、[`Roster::new`] と同じく拒む。
    pub fn apply(&self, change: &MemberChange) -> Result<Roster, RosterError> {
        let mut members = self.members.clone();
        let mut edit = |no: MemberNo, f: &dyn Fn(&mut Member)| {
            members
                .get_mut(&no)
                .map(f)
                .ok_or(RosterError::UnknownNo(no))
        };
        match change {
            MemberChange::Register(member) => {
                if members.contains_key(&member.no) {
                    return Err(RosterError::DuplicateNo(member.no));
                }
                members.insert(member.no, member.clone());
            }
            MemberChange::Rejoin(no) => edit(*no, &|m| m.participation = Participation::Active)?,
            MemberChange::Leave { no, .. } => {
                edit(*no, &|m| m.participation = Participation::Inactive)?
            }
            MemberChange::Rename { no, to, .. } => edit(*no, &|m| m.name = to.clone())?,
        }
        Roster::new(members.into_values())
    }

    /// `/member-rename`。停止中の人も変えられる。固定IDと過去の記録は変えない。
    pub fn rename(
        &self,
        target: Target,
        new_name: NewName<'_>,
    ) -> Result<MemberOutcome, MemberError> {
        let member = self.find(target)?;
        let to = match new_name {
            NewName::Given(name) => Ok(name),
            NewName::FromDiscord(Some(profile)) => profile.display_name(),
            NewName::FromDiscord(None) => return Err(MemberError::NotInServer(member.no)),
        }
        .map_err(MemberError::InvalidName)?;
        Ok(if to == member.name {
            MemberOutcome::SameName(member.no)
        } else {
            MemberOutcome::Changed(MemberChange::Rename {
                no: member.no,
                from: member.name.clone(),
                to,
            })
        })
    }
}

#[cfg(test)]
mod tests;
