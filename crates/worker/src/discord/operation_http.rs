use crate::{
    clock::now,
    configuration::{var, web_ui},
    discord::client::{self, snowflake},
    discord::interaction::{callback, patch},
};
use roomshare_presentation::{
    discord::message,
    record::{menu, WebUi},
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use worker::*;

#[derive(Clone, Copy)]
enum RepairTarget {
    Menu,
}

impl RepairTarget {
    const ALL: &[Self] = &[Self::Menu];

    fn selection(options: &Value) -> std::result::Result<Vec<Self>, &'static str> {
        let options = match options {
            Value::Null => return Ok(Self::ALL.to_vec()),
            Value::Array(options) => options,
            Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
                return Err(ja!("repair.invalid_target"));
            }
        };
        match options.as_slice() {
            [] => Ok(Self::ALL.to_vec()),
            [option]
                if option["name"] == "target"
                    && option["type"] == 3
                    && option["value"] == "menu" =>
            {
                Ok(vec![Self::Menu])
            }
            _ => Err(ja!("repair.invalid_target")),
        }
    }
}

#[derive(Clone, Copy)]
enum Step {
    Permissions,
    List,
    Post,
    Pin,
    Edit,
    Delete,
}

impl Step {
    fn text(self) -> &'static str {
        match self {
            Self::Permissions => ja!("repair.step.permissions"),
            Self::List => ja!("repair.step.list"),
            Self::Post => ja!("repair.step.post"),
            Self::Pin => ja!("repair.step.pin"),
            Self::Edit => ja!("repair.step.edit"),
            Self::Delete => ja!("repair.step.delete"),
        }
    }

    fn failure(self, status: Option<u16>) -> String {
        if status == Some(403) {
            ja!("repair.forbidden", step = self.text())
        } else {
            ja!("repair.failed", step = self.text())
        }
    }
}

struct Repair<'a> {
    channel: &'a str,
    app: &'a str,
    token: &'a str,
    web: WebUi,
}

impl Repair<'_> {
    async fn check_history(&self, guild: &str) -> std::result::Result<(), String> {
        let read = async |path: &str| match client::json_request(
            Method::Get,
            path,
            self.token,
            None,
        )
        .await
        {
            Ok((200, value)) => Ok(value),
            Ok((status, _)) => Err(Step::Permissions.failure(Some(status))),
            Err(_) => Err(Step::Permissions.failure(None)),
        };
        let data = client::permission_data(guild, self.app, self.channel, read).await?;
        if !crate::discord::permissions::can_read_history(
            guild,
            self.app,
            &data.member,
            &data.roles,
            &data.channel,
        ) {
            return Err(Step::Permissions.failure(Some(403)));
        }
        Ok(())
    }

    async fn request(
        &self,
        step: Step,
        method: Method,
        suffix: &str,
        body: Option<&Value>,
        missing_is_done: bool,
    ) -> std::result::Result<Value, String> {
        match client::json_request(
            method,
            &format!("channels/{}/messages{suffix}", self.channel),
            self.token,
            body,
        )
        .await
        {
            Ok((status, value)) if (200..300).contains(&status) => Ok(value),
            Ok((404, _)) if missing_is_done => Ok(Value::Null),
            Ok((status, _)) => Err(step.failure(Some(status))),
            Err(_) => Err(step.failure(None)),
        }
    }

    async fn pinned_messages(&self, menu: &Value) -> std::result::Result<BTreeSet<u64>, String> {
        let menu_buttons: BTreeSet<_> = menu["components"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|row| row["components"].as_array().into_iter().flatten())
            .filter_map(|button| button["custom_id"].as_str())
            .collect();
        let mut ids = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        let mut suffix = "/pins".to_string();
        loop {
            let page = self
                .request(Step::List, Method::Get, &suffix, None, false)
                .await?;
            let Some(items) = page["items"].as_array() else {
                return Err(Step::List.failure(None));
            };
            for item in items {
                let m = &item["message"];
                if m["author"]["bot"] == true
                    && (m["application_id"] == self.app || m["author"]["id"] == self.app)
                    && m["components"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|row| row["type"] == 1)
                        .flat_map(|row| row["components"].as_array().into_iter().flatten())
                        .any(|button| {
                            button["type"] == 2
                                && button["custom_id"]
                                    .as_str()
                                    .is_some_and(|id| menu_buttons.contains(id))
                        })
                {
                    let id = m["id"]
                        .as_str()
                        .filter(|s| snowflake(s))
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| Step::List.failure(None))?;
                    ids.insert(id);
                }
            }
            match page["has_more"].as_bool() {
                Some(false) => return Ok(ids),
                Some(true) => {
                    let cursor = items
                        .last()
                        .and_then(|item| item["pinned_at"].as_str())
                        .filter(|s| !s.is_empty() && s.len() <= 64)
                        .ok_or_else(|| Step::List.failure(None))?;
                    if !cursors.insert(cursor.to_string()) {
                        return Err(Step::List.failure(None));
                    }
                    let mut url =
                        Url::parse("https://discord.com").map_err(|_| Step::List.failure(None))?;
                    url.query_pairs_mut().append_pair("before", cursor);
                    suffix = format!("/pins?{}", url.query().unwrap_or_default());
                }
                None => return Err(Step::List.failure(None)),
            }
        }
    }

    async fn menu(&self, guild: &str) -> std::result::Result<String, String> {
        self.check_history(guild).await?;
        let mut payload = menu(self.web);
        let mut ids = self.pinned_messages(&payload).await?;
        let Some(newest) = ids.pop_last() else {
            let posted = self
                .request(Step::Post, Method::Post, "", Some(&payload), false)
                .await?;
            let id = posted["id"]
                .as_str()
                .filter(|s| snowflake(s))
                .ok_or_else(|| Step::Post.failure(None))?;
            if let Err(error) = self
                .request(Step::Pin, Method::Put, &format!("/pins/{id}"), None, false)
                .await
            {
                if self
                    .request(Step::Delete, Method::Delete, &format!("/{id}"), None, true)
                    .await
                    .is_err()
                {
                    let url = format!("https://discord.com/channels/{guild}/{}/{id}", self.channel);
                    return Err(ja!("repair.manual_delete", error = error, url = url));
                }
                return Err(error);
            }
            return Ok(ja!("repair.created", count = 0));
        };
        payload["attachments"] = json!([]);
        self.request(
            Step::Edit,
            Method::Patch,
            &format!("/{newest}"),
            Some(&payload),
            false,
        )
        .await?;
        let count = ids.len();
        for id in ids {
            self.request(Step::Delete, Method::Delete, &format!("/{id}"), None, true)
                .await?;
        }
        Ok(ja!("repair.updated", count = count))
    }
}

pub(crate) async fn respond(v: Value, env: Env, ctx: Context) -> Result<Response> {
    let targets = match RepairTarget::selection(&v["data"]["options"]) {
        Ok(targets) => targets,
        Err(text) => return Response::from_json(&callback(4, message(text, vec![]))),
    };
    let channel = var(&env, "OPERATION_CHANNEL_ID");
    if !snowflake(&channel) {
        return Response::from_json(&callback(4, message(ja!("repair.invalid_channel"), vec![])));
    }
    let Ok(bot_token) = env.secret("DISCORD_BOT_TOKEN") else {
        return Response::from_json(&callback(4, message(ja!("bot.invalid_settings"), vec![])));
    };
    let bot_token = bot_token.to_string();
    let app = var(&env, "DISCORD_APPLICATION_ID");
    let token = v["token"].as_str().unwrap_or_default().to_string();
    let guild = v["guild_id"].as_str().unwrap_or_default().to_string();
    ctx.wait_until(async move {
        let repair = Repair {
            channel: &channel,
            app: &app,
            token: &bot_token,
            web: web_ui(&env),
        };
        let mut results = vec![];
        for target in targets {
            let result = match target {
                RepairTarget::Menu => repair.menu(&guild).await,
            };
            results.push(result.unwrap_or_else(|error| error));
        }
        patch(
            &app,
            &token,
            &message(&results.join("\n"), vec![]),
            now().saturating_add(10000),
        )
        .await;
    });
    Response::from_json(&callback(5, json!({})))
}
