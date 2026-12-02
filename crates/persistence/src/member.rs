//! 会計メンバーの行（`accounting_members`）と、業務層の型（[`roomshare_domain::member`]）との変換。
//! 行 ⇔ 型の変換は、この中だけで行う。

use roomshare_application::record::Member as AccountMember;
use roomshare_domain::member::{
    DiscordUserId, DisplayName, Member, MemberNo, Participation, Roster,
};
use serde::Deserialize;

#[cfg(target_arch = "wasm32")]
pub mod d1;

/// D1 の数値（倍精度）を、小数を切り捨てて整数にする（負の数は 0）。
#[expect(
    clippy::as_conversions,
    reason = "D1 の f64 を小数切り捨て・負数 0 クランプで u64 に変換する"
)]
pub(crate) fn truncated(value: f64) -> u64 {
    value as u64
}

#[derive(Deserialize)]
pub struct MemberRow {
    pub member_no: f64,
    pub name: String,
    pub discord_user_id: String,
    pub active: f64,
}

impl MemberRow {
    /// 行を読む。形が合わなければ `None`。
    pub fn into_member(self) -> Option<Member> {
        if self.member_no.fract() != 0.0 || self.member_no < 1.0 {
            return None;
        }
        let participation = match truncated(self.active) {
            1 => Participation::Active,
            0 => Participation::Inactive,
            _ => return None,
        };
        Some(Member {
            no: MemberNo::new(truncated(self.member_no))?,
            // 保存された名前は書かれたときに検証済み。読み出しで別の値に直すことはしない。
            name: DisplayName::parse(&self.name)
                .ok()
                .filter(|n| n.as_str() == self.name)?,
            account: DiscordUserId::parse(&self.discord_user_id)?,
            participation,
        })
    }
}

/// 立替・残高調整・精算へ渡す名簿（参加中と停止中の全員、番号順）。
pub fn accounting(roster: &Roster) -> Vec<AccountMember> {
    roster
        .all()
        .map(|m| {
            AccountMember::new(
                m.no.member_id(),
                m.name.clone(),
                Some(m.account),
                m.participation,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
