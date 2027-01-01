//! A Mastodon server with a few accounts, as its docs and its code describe it.

use std::collections::{HashMap, HashSet};

use axum::{
    body::Body,
    http::{HeaderMap, Method, Response},
};
use serde_json::{Value, json};

use super::fake::{KEY, NEW_KEY, json_answer};
use crate::time::{to_iso, unix_now};

/// The access token of another account.
pub const OTHER_KEY: &str = "key-of-another-account";
/// Posts with this word are gone, although the answer says something else.
pub const SPAM: &str = "casino";

/// A post.
#[derive(Clone, Debug)]
pub struct Toot {
    pub id: String,
    pub account: &'static str,
    pub text: String,
    pub reply_to: Option<String>,
    pub created_at: i64,
    pub files: usize,
    pub warning: String,
    /// The name of the application that it was written with. Empty if the server does not say it.
    pub application: &'static str,
}

pub struct Mastodon {
    /// What the access tokens allow. `None` for a server that does not say it.
    pub scopes: Option<Vec<&'static str>>,
    pub limit: u32,
    pub toots: Vec<Toot>,
    /// How often a file is still not ready.
    pub processing: usize,
    /// The name of the application that the access tokens belong to.
    pub application: &'static str,
    /// The posts by the account and the key that they came with.
    keys: HashMap<(&'static str, String), String>,
    files: HashSet<String>,
    /// How many files there were.
    uploads: usize,
}

impl Default for Mastodon {
    fn default() -> Self {
        Self {
            scopes: Some(vec![
                "profile",
                "read:statuses",
                "write:statuses",
                "write:media",
            ]),
            limit: 500,
            toots: Vec::new(),
            processing: 0,
            application: "Piggy",
            keys: HashMap::new(),
            files: HashSet::new(),
            uploads: 0,
        }
    }
}

impl Toot {
    /// Published just now with the access token of Piggy.
    pub fn new(id: &str, text: &str) -> Self {
        Self {
            id: id.into(),
            account: "1",
            text: text.into(),
            reply_to: None,
            created_at: unix_now(),
            files: 0,
            warning: String::new(),
            application: "Piggy",
        }
    }

    fn json(&self) -> Value {
        let application = json!({ "name": self.application, "website": null });
        json!({
            "id": self.id, "url": format!("https://example.social/@bakery/{}", self.id),
            "created_at": to_iso(self.created_at), "in_reply_to_id": self.reply_to,
            "content": format!("<p>{}</p>", self.text), "spoiler_text": self.warning,
            "media_attachments": vec![json!({}); self.files],
            "application": (!self.application.is_empty()).then_some(application),
        })
    }
}

fn missing() -> Response<Body> {
    json_answer(404, &json!({ "error": "Record not found" }))
}

impl Mastodon {
    pub fn texts(&self) -> Vec<&str> {
        self.toots.iter().map(|toot| &*toot.text).collect()
    }

    pub fn answer(
        &mut self,
        token: Option<&str>,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        let account = match token {
            Some(KEY | NEW_KEY) => "1",
            Some(OTHER_KEY) => "2",
            _ => {
                return json_answer(401, &json!({ "error": "The access token is invalid" }));
            }
        };
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let answer = match (method.as_str(), &parts[1..]) {
            ("GET", ["v2", "instance"]) => json!({
                "domain": "example.social", "version": "5.0.4",
                "configuration": { "statuses": { "max_characters": self.limit } },
            }),
            ("GET", ["v1", "apps", "verify_credentials"]) => match &self.scopes {
                Some(scopes) => json!({ "name": self.application, "scopes": scopes }),
                None => json!({ "name": self.application }),
            },
            ("GET", ["v1", "accounts", "verify_credentials"]) => match account {
                "1" => json!({ "id": "1", "username": "bakery", "display_name": "The Bakery" }),
                _ => json!({ "id": "2", "username": "cafe", "display_name": "" }),
            },
            ("POST", ["v2", "media"]) => {
                self.uploads += 1;
                let id = format!("file-{}", self.uploads);
                self.files.insert(id.clone());
                let status = if self.processing > 0 { 202 } else { 200 };
                return json_answer(status, &json!({ "id": id }));
            }
            ("GET", ["v1", "media", id]) => {
                if self.processing > 0 {
                    self.processing -= 1;
                    return json_answer(206, &json!({ "id": id }));
                }
                json!({ "id": id })
            }
            ("POST", ["v1", "statuses"]) => return self.post(account, headers, body),
            ("GET", ["v1", "statuses", id, rest @ ..]) => {
                let Some(toot) = self.toots.iter().find(|toot| toot.id == *id) else {
                    return missing();
                };
                match rest {
                    [] => toot.json(),
                    _ => json!({ "id": id, "text": toot.text, "spoiler_text": toot.warning }),
                }
            }
            ("GET", ["v1", "accounts", account, "statuses"]) => {
                let mut toots: Vec<&Toot> = self.toots.iter().collect();
                toots.retain(|toot| toot.account == *account);
                toots.sort_by_key(|toot| toot.created_at);
                let end = query
                    .get("max_id")
                    .and_then(|id| toots.iter().position(|toot| toot.id == *id));
                toots.truncate(end.unwrap_or(toots.len()));
                let toots = toots.into_iter().rev().take(40);
                toots.map(Toot::json).collect()
            }
            _ => return missing(),
        };
        json_answer(200, &answer)
    }

    fn post(&mut self, account: &'static str, headers: &HeaderMap, body: &[u8]) -> Response<Body> {
        let key = headers["idempotency-key"].to_str().unwrap();
        let key = (account, key.to_owned());
        if let Some(id) = self.keys.get(&key) {
            let toot = self.toots.iter().find(|toot| toot.id == *id);
            return toot.map_or_else(missing, |toot| json_answer(200, &toot.json()));
        }
        let body: Value = serde_json::from_slice(body).unwrap();
        // A file works once.
        let files = body["media_ids"].as_array().unwrap();
        for file in files {
            if self.processing > 0 || !self.files.remove(file.as_str().unwrap()) {
                return json_answer(422, &json!({ "error": "The media could not be found" }));
            }
        }
        let reply_to = body["in_reply_to_id"].as_str().map(str::to_owned);
        if reply_to.is_some()
            && !self
                .toots
                .iter()
                .any(|toot| Some(&toot.id) == reply_to.as_ref())
        {
            return missing();
        }
        let text = body["status"].as_str().unwrap().trim();
        let toot = Toot {
            account,
            reply_to,
            files: files.len(),
            warning: body["spoiler_text"].as_str().unwrap_or_default().into(),
            application: self.application,
            ..Toot::new(&format!("toot-{}", self.toots.len() + 1), text)
        };
        let answer = toot.json();
        if !text.contains(SPAM) {
            self.keys.insert(key, toot.id.clone());
            self.toots.push(toot);
        }
        json_answer(200, &answer)
    }
}
