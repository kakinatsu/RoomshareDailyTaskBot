#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "試験では前提の作成と期待する成功の取り出しに使う"
)]
use serde_json::json;

#[test]
fn bot_permission_overwrites_follow_everyone_roles_then_member_and_admin_bypass() {
    use roomshare_worker::discord::permissions::can_post;
    let member = json!({"user":{"id":"bot"},"roles":["r"]});
    let mut channel = json!({"type":0,"guild_id":"guild","permission_overwrites":[]});
    let roles = json!([{"id":"guild","permissions":"68608"},{"id":"r","permissions":"0"}]);
    assert!(can_post("guild", "bot", &member, &roles, &channel));
    channel["permission_overwrites"] = json!([{"id":"guild","type":0,"deny":"2048","allow":"0"}]);
    assert!(!can_post("guild", "bot", &member, &roles, &channel));
    channel["permission_overwrites"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"r","type":0,"deny":"0","allow":"2048"}));
    assert!(can_post("guild", "bot", &member, &roles, &channel));
    channel["permission_overwrites"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"bot","type":1,"deny":"2048","allow":"0"}));
    assert!(!can_post("guild", "bot", &member, &roles, &channel));
    let admin = json!([{"id":"guild","permissions":"8"}]);
    assert!(can_post("guild", "bot", &member, &admin, &channel));
    channel["type"] = json!(11);
    assert!(!can_post("guild", "bot", &member, &admin, &channel));
}

#[test]
fn 履歴参照は送信権限を求めず_ロールと個人の上書きと管理者権限を反映する() {
    use roomshare_worker::discord::permissions::can_read_history;
    let member = json!({"user":{"id":"bot"},"roles":["r"]});
    for (permissions, overwrites, expected) in [
        ("66560", json!([]), true),
        ("3072", json!([]), false),
        (
            "66560",
            json!([{"id":"guild","type":0,"deny":"65536","allow":"0"}]),
            false,
        ),
        (
            "1024",
            json!([{"id":"r","type":0,"deny":"0","allow":"65536"}]),
            true,
        ),
        (
            "66560",
            json!([{"id":"bot","type":1,"deny":"65536","allow":"0"}]),
            false,
        ),
        (
            "8",
            json!([{"id":"bot","type":1,"deny":"65536","allow":"0"}]),
            true,
        ),
    ] {
        let roles = json!([{"id":"guild","permissions":permissions},{"id":"r","permissions":"0"}]);
        let channel = json!({"type":0,"guild_id":"guild","permission_overwrites":overwrites});
        assert_eq!(
            can_read_history("guild", "bot", &member, &roles, &channel),
            expected,
            "permissions={permissions}, channel={channel}"
        );
    }
}
