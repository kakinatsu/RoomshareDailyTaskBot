//! 外から来る識別子。形だけを確かめ、中身の意味は決めない。
//!
//! Discord のサーバー・チャンネル・操作の ID（snowflake）と、Bot が自分で振るフォームの ID。

use roomshare_domain::revision::Revision;
use roomshare_domain::time::Timestamp;
use std::fmt;
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdUnavailable;

/// Discord の snowflake の形。1〜20 桁の数字で、先頭は 0 でない（[`DiscordUserId`] と同じ規則）。
///
/// [`DiscordUserId`]: roomshare_domain::member::DiscordUserId
fn snowflake(value: &str) -> Option<NonZeroU64> {
    if value.is_empty()
        || value.len() > 20
        || value.starts_with('0')
        || !value.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    value.parse().ok()
}

macro_rules! snowflake_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(NonZeroU64);

        impl $name {
            pub fn parse(value: &str) -> Option<Self> {
                snowflake(value).map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

snowflake_id!(
    /// Discord のサーバー。
    GuildId
);
snowflake_id!(ChannelId);
snowflake_id!(
    /// Discord の操作（ボタンの押下やフォームの送信）1回ごとの ID。
    InteractionId
);
snowflake_id!(MessageId);
snowflake_id!(
    /// 公開先が成功以外の応答に含めた ID。公開済みの投稿を指すものとしては扱わない。
    FailureResponseId
);

/// URL で使える Base64（パディングなし）の文字。
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Bot が振るフォームの ID。16 バイトの乱数を、URL で使える Base64（パディングなし、22 文字）で書いたもの。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(String);

impl SessionId {
    /// 16 バイトの乱数から作る。乱数を作るのは呼び出し側（Worker）。
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        let mut text = String::with_capacity(22);
        // 上から 6 ビットずつ取り出す。`bits` は下の位だけを使うので、上にあふれた分は捨ててよい。
        let mut bits: u32 = 0;
        let mut count: u32 = 0;
        for byte in bytes {
            bits = bits.wrapping_shl(8) | u32::from(byte);
            count = count.wrapping_add(8);
            while count >= 6 {
                count = count.wrapping_sub(6);
                text.push(digit(bits.wrapping_shr(count)));
            }
        }
        // 128 ビットは 6 ビットの 21 文字と 2 ビット。残りの 2 ビットを、下を 0 で埋めた 6 ビットにする。
        text.push(digit(bits.wrapping_shl(6u32.wrapping_sub(count))));
        Self(text)
    }

    /// 16 バイトをちょうど表す書き方だけを受ける（同じ値に別の書き方を作らない）。
    pub fn parse(value: &str) -> Option<Self> {
        let bytes = value.as_bytes();
        let last = bytes.last()?;
        let canonical_end = ALPHABET
            .iter()
            .position(|c| c == last)
            .is_some_and(|i| i % 16 == 0);
        (bytes.len() == 22 && bytes.iter().all(|b| ALPHABET.contains(b)) && canonical_end)
            .then(|| Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 6 ビットの値（上の桁は捨てる）を、Base64 の 1 文字にする。
fn digit(value: u32) -> char {
    let index = usize::try_from(value & 0x3f).unwrap_or_default();
    ALPHABET.get(index).copied().map_or('A', char::from)
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 要求の鍵。フォームの送信やボタンの押下を一つずつ見分ける（中身は決めない）。
/// 下書きの名前にも使う（下書きは、それを作った要求の鍵で呼ぶ）。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestKey(String);

impl RequestKey {
    /// 空でなく、表示できる ASCII 文字だけなら鍵にする。
    pub fn parse(value: &str) -> Option<Self> {
        let fits = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic());
        fits.then(|| Self(value.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&SessionId> for RequestKey {
    fn from(id: &SessionId) -> Self {
        Self(id.as_str().into())
    }
}

/// 確認の名前。下書きと版と、出した時刻から作る。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConfirmationId(String);

impl ConfirmationId {
    /// `{下書き}-{版}-{出した時刻のミリ秒}`。同じ版で出し直しても、名前が変わる
    /// （期限切れの古いボタンが、新しい確認を確定しないようにするため）。
    pub fn issue(draft: &RequestKey, revision: Revision, now: Timestamp) -> Self {
        Self(format!(
            "{}-{}-{}",
            draft.as_str(),
            revision.get(),
            now.as_signed_unix_millis()
        ))
    }

    /// 取消の確認の名前。取消のフォームを送った要求の鍵をそのまま使う。
    pub fn for_request(request: &RequestKey) -> Self {
        Self(request.as_str().into())
    }

    /// 保存されていた名前を読み戻す。形は [`RequestKey`] と同じ。
    pub fn restore(value: &str) -> Option<Self> {
        RequestKey::parse(value).map(|key| Self(key.0))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snowflakes_reject_leading_zero_zero_and_non_digits() {
        assert!(GuildId::parse("100000000000000002").is_some());
        assert_eq!(
            InteractionId::parse("18446744073709551615").map(|i| i.to_string()),
            Some("18446744073709551615".into())
        );
        for bad in ["", "0", "0123", "12a", "18446744073709551616", "-1", " 1"] {
            assert_eq!(ChannelId::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn 拒否応答の識別子は投稿識別子と同じ形式だけを保持する() {
        for (value, expected) in [
            ("123", Some("123")),
            ("18446744073709551615", Some("18446744073709551615")),
            ("", None),
            ("0", None),
            ("0123", None),
            ("18446744073709551616", None),
        ] {
            assert_eq!(
                FailureResponseId::parse(value)
                    .map(|id| id.to_string())
                    .as_deref(),
                expected,
                "{value:?}"
            );
        }
    }

    #[test]
    fn session_ids_round_trip_and_reject_non_canonical_forms() {
        for bytes in [[0u8; 16], [255; 16], *b"0123456789abcdef"] {
            let id = SessionId::from_bytes(bytes);
            assert_eq!(id.as_str().len(), 22);
            assert_eq!(SessionId::parse(id.as_str()), Some(id));
        }
        assert_eq!(
            SessionId::from_bytes([0; 16]).as_str(),
            "AAAAAAAAAAAAAAAAAAAAAA"
        );
        assert_eq!(
            SessionId::from_bytes([255; 16]).as_str(),
            "_____________________w"
        );
        for bad in [
            "",
            "AAAAAAAAAAAAAAAAAAAAAB",  // 最後の 4 ビットが 0 でない
            "AAAAAAAAAAAAAAAAAAAAA",   // 21 文字
            "AAAAAAAAAAAAAAAAAAAAAAA", // 23 文字
            "AAAAAAAAAAAAAAAAAAAA+A",  // URL で使えない Base64 の文字
            "AAAAAAAAAAAAAAAAAAAA=A",
        ] {
            assert_eq!(SessionId::parse(bad), None, "{bad:?}");
        }
    }
}
