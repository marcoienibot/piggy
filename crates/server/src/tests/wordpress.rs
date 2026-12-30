//! A site with WordPress, as its docs and its code describe it.

use std::collections::HashMap;

use axum::{
    body::Body,
    http::{HeaderMap, Method, Response},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};

use super::fake::{FormFile, json_answer};
use crate::time::{to_iso, unix_now};

/// As WordPress shows it.
pub const PASSWORD: &str = "abcd EFGH 1234 ijkl MNOP 5678";
/// Another one of the same user.
pub const NEW_PASSWORD: &str = "9876 ponm LKJI 5432 hgfe DCBA";
/// The one of `baker`, another user of the site.
pub const OTHER_PASSWORD: &str = "aaaa BBBB 1111 cccc DDDD 2222";

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub id: u64,
    /// The user who wrote it.
    pub author: u64,
    pub status: String,
    pub slug: String,
    pub title: String,
    pub content: String,
    pub cover: u64,
    pub categories: Vec<u64>,
    /// Once it is public.
    pub at: Option<i64>,
    /// Everything else that it was sent with, since it is there.
    pub fields: Value,
}

pub struct WordPress {
    pub home: String,
    pub posts: Vec<Page>,
    /// By their ids, from 1 on.
    pub tags: Vec<String>,
    /// The site takes no addresses like `/wp-json/`.
    pub is_plain: bool,
    /// Only users can see the API.
    pub is_closed: bool,
    pub has_passwords: bool,
    /// The web server keeps the login for itself.
    pub hides_login: bool,
    pub capabilities: Value,
    /// By their ids.
    pub categories: Vec<(u64, &'static str)>,
    /// The ids of those that are there.
    pub files: Vec<u64>,
    pub uploads: Vec<FormFile>,
}

impl Default for WordPress {
    fn default() -> Self {
        Self {
            home: "https://bakery.example/blog".into(),
            posts: Vec::new(),
            tags: vec!["Bread".into()],
            is_plain: false,
            is_closed: false,
            has_passwords: true,
            hides_login: false,
            capabilities: json!({ "edit_posts": true, "publish_posts": true, "upload_files": true }),
            categories: vec![(4, "Bread &amp; Rolls"), (1, "Uncategorized")],
            files: Vec::new(),
            uploads: Vec::new(),
        }
    }
}

pub fn problem(status: u16, code: &str, message: &str) -> Response<Body> {
    json_answer(status, &problem_json(status, code, message))
}

pub fn problem_json(status: u16, code: &str, message: &str) -> Value {
    json!({ "code": code, "message": message, "data": { "status": status } })
}

impl Page {
    /// Published just now.
    pub fn new(id: u64, title: &str, content: &str) -> Self {
        Self {
            id,
            author: 3,
            status: "publish".into(),
            slug: format!("page-{id}"),
            title: title.into(),
            content: content.into(),
            at: Some(unix_now()),
            fields: json!({}),
            ..Self::default()
        }
    }

    fn json(&self) -> Value {
        // In UTC, but it does not say so.
        let at = to_iso(self.at.unwrap_or_else(unix_now)).replace(".000Z", "");
        let page = match &*self.status {
            "publish" => format!("{}/", self.slug),
            _ => format!("?p={}", self.id),
        };
        json!({
            "id": self.id, "author": self.author, "status": self.status, "slug": self.slug,
            "date_gmt": at,
            "link": format!("https://bakery.example/blog/{page}"),
            "title": { "raw": self.title, "rendered": self.title },
            "content": { "raw": self.content, "rendered": self.content },
            "featured_media": self.cover, "categories": self.categories,
        })
    }

    /// Takes over what is in the request. A file or a category that is not there is left out without a word.
    fn change(&mut self, change: &Value, files: &[u64], categories: &[(u64, &str)]) {
        for (name, value) in change.as_object().unwrap() {
            let text = with_entities(value.as_str().unwrap_or_default());
            match name.as_str() {
                "title" => self.title = without_tags(&text),
                // Users who are no administrators get every number with three digits.
                "content" => self.content = text.replace("&#91;", "&#091;"),
                "excerpt" => self.fields[name] = without_tags(&text).into(),
                "slug" => self.slug = text,
                "status" => self.status = text,
                "featured_media" => {
                    let is_there = |id: &u64| files.contains(id);
                    self.cover = value.as_u64().filter(is_there).unwrap_or(0);
                }
                "categories" => {
                    let ids = value.as_array().unwrap().iter().filter_map(Value::as_u64);
                    let is_there = |id: &u64| categories.iter().any(|(known, _)| known == id);
                    self.categories = ids.filter(is_there).collect();
                }
                name => self.fields[name] = value.clone(),
            }
        }
        if self.status == "publish" {
            self.at.get_or_insert_with(unix_now);
            if self.categories.is_empty() {
                self.categories = vec![1];
            }
            if self.slug.is_empty() {
                self.slug = self.title.to_lowercase().replace(' ', "-");
            }
        }
    }
}

impl WordPress {
    pub fn published(&self) -> Vec<&str> {
        let posts = self.posts.iter().filter(|post| post.status == "publish");
        posts.map(|post| &*post.title).collect()
    }

    /// `path` starts after `/wp-json` or `rest_route=`.
    pub fn answer(
        &mut self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        let json: &Value = &serde_json::from_slice(body).unwrap_or_default();
        let login = headers
            .get("authorization")
            .and_then(|key| key.to_str().ok()?.strip_prefix("Basic "))
            .filter(|_| !self.hides_login)
            .map(|key| String::from_utf8(BASE64_STANDARD.decode(key).unwrap()).unwrap());
        let users = [
            ("bakery", PASSWORD, 3),
            ("bakery", NEW_PASSWORD, 3),
            ("baker", OTHER_PASSWORD, 5),
        ];
        let user = match login {
            Some(login) => {
                let is_it = |(name, password, _): &&(&str, &str, u64)| {
                    format!("{name}:{}", password.replace(' ', "")) == login
                };
                let Some(user) = users.iter().find(is_it) else {
                    let message = "<strong>Error:</strong> The provided password is an invalid application password.";
                    return problem(401, "incorrect_password", message);
                };
                Some(user)
            }
            None => None,
        };
        if path == "/" {
            if self.is_closed && user.is_none() {
                return problem(
                    401,
                    "rest_cannot_access",
                    "Only users can use the REST API.",
                );
            }
            let authorize = "https://bakery.example/blog/wp-admin/authorize-application.php";
            let passwords =
                json!({ "application-passwords": { "endpoints": { "authorization": authorize } } });
            // PHP writes an empty object like this.
            let authentication = if self.has_passwords {
                passwords
            } else {
                json!([])
            };
            return json_answer(
                200,
                &json!({
                    "name": "Tom&#039;s Bakery", "home": self.home,
                    // It is in a directory of its own.
                    "url": format!("{}/wp", self.home.trim_end_matches('/')),
                    "namespaces": ["oembed/1.0", "wp/v2"], "authentication": authentication,
                }),
            );
        }
        let Some((username, _, user)) = user else {
            return problem(
                401,
                "rest_not_logged_in",
                "You are not currently logged in.",
            );
        };
        let parts: Vec<&str> = path.trim_start_matches("/wp/v2/").split('/').collect();
        let answer = match (method.as_str(), &parts[..]) {
            ("GET", ["users", "me"]) => {
                json!({ "id": user, "username": username, "capabilities": self.capabilities })
            }
            ("GET", ["categories"]) => {
                let known = self.categories.iter();
                known
                    .map(|(id, name)| json!({ "id": id, "name": name }))
                    .collect()
            }
            ("POST", ["tags"]) => {
                let name = &*without_tags(json["name"].as_str().unwrap());
                let mut known = self.tags.iter();
                if let Some(index) = known.position(|tag| tag.eq_ignore_ascii_case(name)) {
                    let mut exists =
                        problem_json(400, "term_exists", "A term with the name exists.");
                    exists["data"]["term_id"] = (index + 1).into();
                    return json_answer(400, &exists);
                }
                self.tags.push(name.into());
                return json_answer(201, &json!({ "id": self.tags.len(), "name": name }));
            }
            ("POST", ["media"]) => {
                self.uploads.push(FormFile::read(body));
                let id = self.uploads.len() as u64;
                self.files.push(id);
                return json_answer(201, &file(id));
            }
            ("GET", ["media"]) => {
                let wanted = query["include"].split(',').map(|id| id.parse().unwrap());
                let there = wanted.filter(|id| self.files.contains(id));
                there.map(file).collect()
            }
            ("GET", ["media", id]) => file(id.parse().unwrap()),
            ("GET", ["posts"]) => {
                assert_eq!(query["context"], "edit");
                let mut posts: Vec<&Page> = self.posts.iter().collect();
                posts.retain(|post| {
                    let is_status = match &*query["status"] {
                        "any" => post.status != "trash",
                        status => post.status == status,
                    };
                    let is_by = |author: &String| *author == post.author.to_string();
                    is_status
                        && query.get("slug").is_none_or(|slug| *slug == post.slug)
                        && query.get("author").is_none_or(is_by)
                });
                posts.sort_by_key(|post| (post.at, post.id));
                posts.into_iter().rev().take(100).map(Page::json).collect()
            }
            ("POST", ["posts"]) => {
                let id = 501 + self.posts.len() as u64;
                let mut post = Page {
                    id,
                    author: *user,
                    fields: json!({}),
                    ..Page::default()
                };
                post.change(json, &self.files, &self.categories);
                let answer = post.json();
                self.posts.push(post);
                return json_answer(201, &answer);
            }
            (method, ["posts", id]) => {
                let mut posts = self.posts.iter_mut();
                let Some(post) = posts.find(|post| post.id.to_string() == *id) else {
                    return problem(404, "rest_post_invalid_id", "Invalid post ID.");
                };
                if method == "POST" {
                    post.change(json, &self.files, &self.categories);
                }
                post.json()
            }
            _ => return problem(404, "rest_no_route", "No route was found."),
        };
        json_answer(200, &answer)
    }
}

/// A database from before 2015 cannot store emoji.
fn with_entities(text: &str) -> String {
    let entity = |character: char| match u32::from(character) {
        number @ 0x1_0000.. => format!("&#x{number:x};"),
        _ => character.into(),
    };
    text.chars().map(entity).collect()
}

/// What WordPress leaves of a title, an excerpt or the name of a tag: it takes `<T>` for a tag of HTML.
fn without_tags(text: &str) -> String {
    let mut left = String::new();
    let mut rest = text;
    while let Some((before, tag)) = rest.split_once('<') {
        left += before;
        rest = tag.split_once('>').map_or("", |(_, after)| after);
    }
    left + rest
}

pub fn file(id: u64) -> Value {
    json!({ "id": id, "source_url": format!("https://bakery.example/blog/files/{id}.png?a=1&b=2") })
}
