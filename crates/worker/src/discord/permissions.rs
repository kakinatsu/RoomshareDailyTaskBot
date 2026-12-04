use num_bigint::BigUint;
use num_traits::Zero;
use serde_json::Value;

// 扱うのは、サーバーの通常のテキストチャンネル（type 0）だけ。
pub fn can_post(guild: &str, bot: &str, member: &Value, roles: &Value, channel: &Value) -> bool {
    has_permissions(guild, bot, member, roles, channel, &[10, 11, 16])
}

pub fn can_read_history(
    guild: &str,
    bot: &str,
    member: &Value,
    roles: &Value,
    channel: &Value,
) -> bool {
    has_permissions(guild, bot, member, roles, channel, &[10, 16])
}

fn has_permissions(
    guild: &str,
    bot: &str,
    member: &Value,
    roles: &Value,
    channel: &Value,
    required: &[u64],
) -> bool {
    let Some(roles) = roles.as_array() else {
        return false;
    };
    let Some(member_roles) = member["roles"].as_array() else {
        return false;
    };
    if channel["guild_id"] != guild || channel["type"] != 0 || member["user"]["id"] != bot {
        return false;
    }
    let bits = |v: &Value| v.as_str().and_then(|s| s.parse::<BigUint>().ok());
    let has_role = |id: &Value| id == guild || member_roles.contains(id);
    let mut permission = BigUint::zero();
    let mut everyone = false;
    for role in roles.iter().filter(|r| has_role(&r["id"])) {
        let Some(p) = bits(&role["permissions"]) else {
            return false;
        };
        permission |= p;
        everyone |= role["id"] == guild;
    }
    if !everyone {
        return false;
    }
    if permission.bit(3) {
        return true;
    }
    let Some(overwrites) = channel["permission_overwrites"].as_array() else {
        return false;
    };
    for category in 0..3 {
        let mut allow = BigUint::zero();
        let mut deny = BigUint::zero();
        for o in overwrites.iter().filter(|o| match category {
            0 => o["type"] == 0 && o["id"] == guild,
            1 => o["type"] == 0 && o["id"] != guild && member_roles.contains(&o["id"]),
            _ => o["type"] == 1 && o["id"] == bot,
        }) {
            let (Some(a), Some(d)) = (bits(&o["allow"]), bits(&o["deny"])) else {
                return false;
            };
            allow |= a;
            deny |= d;
        }
        // BigUint has no unbounded NOT; xor removes precisely the denied set bits.
        permission = (&permission ^ (&permission & deny)) | allow;
    }
    required.iter().all(|b| permission.bit(*b))
}
