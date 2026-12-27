//! Discord の上限と形の検査。
use crate::error::{Problem, UiResult};
use serde_json::Value;
use std::collections::BTreeSet;

pub fn wire_fields_valid(data: &Value) -> bool {
    let Some(fields) = data["components"].as_array() else {
        return false;
    };
    if fields.is_empty() || fields.len() > 5 {
        return false;
    }
    let mut ids = BTreeSet::new();
    fields.iter().all(|f| {
        let c = &f["component"];
        f["type"] == 18
            && c.is_object()
            && c["custom_id"].as_str().is_some_and(|id| {
                !id.is_empty() && id.is_ascii() && id.len() <= 100 && ids.insert(id)
            })
            && match c["type"].as_u64() {
                Some(4) => c["value"].is_string(),
                Some(3 | 22) => c["values"]
                    .as_array()
                    .is_some_and(|values| values.iter().all(Value::is_string)),
                _ => false,
            }
    })
}

pub fn validate_message(v: &Value) -> UiResult<()> {
    let content = v["content"]
        .as_str()
        .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
    if content.encode_utf16().count() > 2000 {
        return Err(Problem::Ui(ja!("message.too_long")));
    }
    let mut embed_units = 0;
    let mut visible_embed = false;
    if let Some(embeds) = v.get("embeds") {
        let embeds = embeds
            .as_array()
            .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
        if embeds.len() > 10 {
            return Err(Problem::Ui(ja!("message.too_long")));
        }
        for embed in embeds {
            if !embed.is_object() {
                return Err(Problem::Ui(ja!("message.invalid_structure")));
            }
            let mut visible = false;
            for (field, limit) in [("title", 256), ("description", 4096)] {
                if let Some(value) = embed.get(field) {
                    let value = value
                        .as_str()
                        .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
                    let units = value.encode_utf16().count();
                    if units > limit {
                        return Err(Problem::Ui(ja!("message.too_long")));
                    }
                    embed_units += units;
                    visible |= !value.is_empty();
                }
            }
            for value in [
                embed["footer"]["text"].as_str(),
                embed["author"]["name"].as_str(),
            ]
            .into_iter()
            .flatten()
            {
                embed_units += value.encode_utf16().count();
            }
            if let Some(fields) = embed["fields"].as_array() {
                for field in fields {
                    for key in ["name", "value"] {
                        embed_units += field[key].as_str().unwrap_or("").encode_utf16().count();
                    }
                }
            }
            if !visible {
                return Err(Problem::Ui(ja!("message.invalid_structure")));
            }
            visible_embed = true;
        }
    }
    if content.is_empty() && !visible_embed {
        return Err(Problem::Ui(ja!("message.invalid_structure")));
    }
    if embed_units > 6000 {
        return Err(Problem::Ui(ja!("message.too_long")));
    }
    let rows = v["components"]
        .as_array()
        .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
    let mut ids = BTreeSet::new();
    if rows.len() > 5 {
        return Err(Problem::Ui(ja!("message.invalid_structure")));
    }
    for row in rows {
        let cs = row["components"]
            .as_array()
            .ok_or(Problem::Ui(ja!("message.invalid_structure")))?;
        if row["type"] != 1 || cs.is_empty() || cs.len() > 5 {
            return Err(Problem::Ui(ja!("message.invalid_structure")));
        }
        for c in cs {
            if !len(&c["custom_id"], 100)
                || !c["custom_id"].as_str().is_some_and(str::is_ascii)
                || !ids.insert(c["custom_id"].as_str())
            {
                return Err(Problem::Ui(ja!("message.invalid_button")));
            }
            match c["type"].as_u64() {
                Some(2) if len(&c["label"], 80) => {}
                Some(3) if cs.len() == 1 => {
                    let options = c["options"]
                        .as_array()
                        .ok_or(Problem::Ui(ja!("message.invalid_button")))?;
                    let optional = |v: Option<&Value>, max| {
                        v.is_none_or(|v| {
                            v.as_str().is_some_and(|s| s.encode_utf16().count() <= max)
                        })
                    };
                    let mut values = BTreeSet::new();
                    if options.is_empty()
                        || options.len() > 25
                        || !optional(c.get("placeholder"), 150)
                        || !options.iter().all(|o| {
                            len(&o["label"], 100)
                                && len(&o["value"], 100)
                                && values.insert(o["value"].as_str())
                                && optional(o.get("description"), 100)
                        })
                    {
                        return Err(Problem::Ui(ja!("message.invalid_button")));
                    }
                }
                _ => return Err(Problem::Ui(ja!("message.invalid_button"))),
            }
        }
    }
    Ok(())
}

pub fn validate_modal(v: &Value) -> UiResult<()> {
    if !len(&v["title"], 45) || !len(&v["custom_id"], 100) {
        return Err(Problem::Ui(ja!("form.invalid_definition")));
    }
    let fields = v["components"]
        .as_array()
        .ok_or(Problem::Ui(ja!("form.invalid_definition")))?;
    if fields.is_empty() || fields.len() > 5 {
        return Err(Problem::Ui(ja!("form.invalid_field_count")));
    }
    let mut ids = BTreeSet::new();
    for f in fields {
        let c = &f["component"];
        if f["type"] != 18
            || !len(&f["label"], 45)
            || !len(&c["custom_id"], 100)
            || !ids.insert(c["custom_id"].as_str())
        {
            return Err(Problem::Ui(ja!("form.invalid_definition")));
        }
        if c["type"] == 4 {
            if c.get("placeholder").is_some_and(|p| !len(p, 100)) {
                return Err(Problem::Ui(ja!("form.invalid_definition")));
            }
            if c.get("value").is_some_and(|x| {
                x.as_str().is_none_or(|s| {
                    s.encode_utf16().count()
                        > c["max_length"]
                            .as_u64()
                            .and_then(|m| usize::try_from(m).ok())
                            .unwrap_or(4000)
                })
            }) {
                return Err(Problem::Ui(ja!("form.input_too_long")));
            }
        } else if c["type"] == 3 || c["type"] == 22 {
            let options = c["options"]
                .as_array()
                .ok_or(Problem::Ui(ja!("form.invalid_options")))?;
            let max = if c["type"] == 22 { 10 } else { 25 };
            let mut option_ids = BTreeSet::new();
            if options.is_empty() || options.len() > max {
                return Err(Problem::Ui(ja!("form.invalid_option_count")));
            }
            for o in options {
                if !len(&o["label"], 100)
                    || !len(&o["value"], 100)
                    || !option_ids.insert(o["value"].as_str())
                {
                    return Err(Problem::Ui(ja!("form.invalid_options")));
                }
            }
        } else {
            return Err(Problem::Ui(ja!("form.invalid_component")));
        }
    }
    Ok(())
}

fn len(s: &Value, max: usize) -> bool {
    s.as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= max)
}
