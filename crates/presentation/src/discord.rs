//! Discord のメッセージの部品（ボタン、本文）。どの画面でも使う。
use roomshare_domain::time::Timestamp;
use serde_json::{json, Value};

pub mod route;
pub mod validation;

pub const COLOR_ACCOUNTING: u32 = 0x3B82F6;
pub const COLOR_TASK: u32 = 0x0EA5E9;
pub const COLOR_CONFIRM: u32 = 0xF59E0B;
pub const COLOR_SUCCESS: u32 = 0x22C55E;
pub const COLOR_DANGER: u32 = 0xEF4444;
pub const COLOR_MUTED: u32 = 0x94A3B8;

fn styled_button(label: &str, id: &str, style: u8) -> Value {
    json!({"type":2,"style":style,"label":label,"custom_id":id})
}
pub fn primary_button(label: &str, id: &str) -> Value {
    styled_button(label, id, 1)
}
pub fn secondary_button(label: &str, id: &str) -> Value {
    styled_button(label, id, 2)
}
pub fn success_button(label: &str, id: &str) -> Value {
    styled_button(label, id, 3)
}
pub fn danger_button(label: &str, id: &str) -> Value {
    styled_button(label, id, 4)
}
pub fn button(label: &str, id: &str) -> Value {
    secondary_button(label, id)
}

pub fn shortened(text: &str, max: usize) -> String {
    if text.encode_utf16().count() <= max {
        return text.into();
    }
    let mut units = 0;
    let mut result = String::new();
    for c in text.chars() {
        if units + c.len_utf16() >= max {
            break;
        }
        result.push(c);
        units += c.len_utf16();
    }
    result.push('…');
    result
}

pub fn select_option(label: &str, value: &str, description: &str) -> Value {
    json!({"label":shortened(label, 100),"value":value,"description":shortened(description, 100)})
}

pub fn select_menu(custom_id: &str, placeholder: &str, options: Vec<Value>) -> Value {
    json!({"type":3,"custom_id":custom_id,"placeholder":placeholder,"options":options,"min_values":1,"max_values":1})
}

/// 押せないボタン。ID はラベルから作る（同じ画面で重ならないように）。
pub fn disabled(label: &str) -> Value {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    label.hash(&mut hash);
    json!({"type":2,"style":2,"label":label,"custom_id":format!("v1:n:unused{:x}", hash.finish()),"disabled":true})
}

pub fn action_rows(rows: Vec<Vec<Value>>) -> Value {
    json!(rows
        .into_iter()
        .filter(|r| !r.is_empty())
        .map(|r| json!({"type":1,"components":r}))
        .collect::<Vec<_>>())
}

/// 行の切れ目で分ける。1行が上限を超える場合も、UTF-16の文字の途中では切らない。
pub fn text_parts(content: &str, max: usize) -> Vec<String> {
    let mut parts = vec![];
    let mut part = String::new();
    let mut units = 0;
    for line in content.split_inclusive('\n') {
        let length = line.encode_utf16().count();
        if !part.is_empty() && units + length > max {
            parts.push(std::mem::take(&mut part));
            units = 0;
        }
        for c in line.chars() {
            if units + c.len_utf16() > max {
                parts.push(std::mem::take(&mut part));
                units = 0;
            }
            part.push(c);
            units += c.len_utf16();
        }
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}

/// Discordの更新では、省略した本文やEmbedは前画面の値が残るので両方を送る。
pub fn message_rows(content: &str, rows: Vec<Vec<Value>>) -> Value {
    let mut result = json!({"content":content,"embeds":[],"components":action_rows(rows),"allowed_mentions":{"parse":[]}});
    if content.encode_utf16().count() > 2000 {
        result["content"] = json!(content
            .lines()
            .next()
            .filter(|l| l.encode_utf16().count() <= 2000)
            .unwrap_or(""));
        result["embeds"] = json!(text_parts(content, 4096)
            .into_iter()
            .map(|part| json!({"description":part}))
            .collect::<Vec<_>>());
    }
    result
}

pub fn message(content: &str, buttons: Vec<Value>) -> Value {
    message_rows(content, buttons.chunks(5).map(|b| b.to_vec()).collect())
}

pub fn embed_message(title: &str, description: &str, color: u32, rows: Vec<Vec<Value>>) -> Value {
    // Discordの見出し上限は256 UTF-16単位。収まらない見出しの全文は本文に残す。
    let (title, description) = if title.encode_utf16().count() > 256 {
        let shortened: String = title
            .chars()
            .scan(0, |units, c| {
                *units += c.len_utf16();
                (*units <= 255).then_some(c)
            })
            .collect();
        (
            format!("{shortened}…"),
            format!("### {title}\n\n{description}"),
        )
    } else {
        (title.to_string(), description.to_string())
    };
    let mut embeds = text_parts(&description, 4096)
        .into_iter()
        .map(|part| json!({"description":part,"color":color}))
        .collect::<Vec<_>>();
    if embeds.is_empty() {
        embeds.push(json!({"color":color}));
    }
    embeds[0]["title"] = json!(title);
    json!({"content":"","embeds":embeds,"components":action_rows(rows),"allowed_mentions":{"parse":[]}})
}

/// 失敗の理由と、ホームへ戻るボタン。
pub fn problem(reason: &str) -> Value {
    embed_message(
        ja!("message.error_title"),
        reason,
        COLOR_DANGER,
        vec![vec![button(
            ja!("menu.back_to_home"),
            &route::MenuRoute::Home.custom_id(),
        )]],
    )
}

/// 長い本文をページに分けた画面。`confirm` は、全文を読んでから押せるように最終ページだけに出す確定ボタン。
/// `page_id` は、そのページを開くボタンの識別子を作る。
pub fn paged_embed_message(
    title: &str,
    text: &str,
    color: u32,
    confirm: Option<Value>,
    mut rows: Vec<Vec<Value>>,
    page_id: impl Fn(usize) -> String,
    page: usize,
) -> Value {
    let title_units = title.encode_utf16().count();
    let heading_units = if title_units > 256 {
        title_units + 262
    } else {
        title_units
    };
    let pages = text_parts(
        text,
        5500.min(5900_usize.saturating_sub(heading_units).max(1)),
    );
    let page = page.min(pages.len().saturating_sub(1));
    if let Some(confirm) = confirm.filter(|_| page + 1 >= pages.len()) {
        rows.insert(0, vec![confirm]);
    }
    if pages.len() <= 1 {
        return embed_message(title, text, color, rows);
    }
    let mut navigation = vec![];
    if page + 1 < pages.len() {
        navigation.push(button(ja!("change.next"), &page_id(page + 1)));
    }
    if page > 0 {
        navigation.push(button(ja!("change.previous"), &page_id(page - 1)));
    }
    rows.push(navigation);
    embed_message(
        title,
        &format!(
            "{}\n{}",
            ja!("message.page", count = pages.len(), page = page + 1),
            pages[page]
        ),
        color,
        rows,
    )
}

/// 秒（Discord の時刻の表示 `<t:秒>` に使う）。
pub fn seconds(t: Timestamp) -> u64 {
    t.as_unix_millis().unwrap_or(0) / 1000
}

/// 操作した人。人はメンション、定期登録は「自動登録」。
pub fn actor(actor: roomshare_domain::Actor) -> String {
    match actor {
        roomshare_domain::Actor::Member(id) => format!("<@{id}>"),
        roomshare_domain::Actor::Recurring => ja!("billing.automatic").into(),
    }
}
