//! Dev.to with two accounts, as its docs and its code describe it.

use std::{cmp::Reverse, collections::HashMap};

use axum::{
    body::Body,
    http::{HeaderMap, Method, Response},
};
use serde_json::{Value, json};

use super::{
    fake::{FormFile, KEY, NEW_KEY, json_answer},
    mastodon::OTHER_KEY,
};
use crate::time::{to_iso, unix_now};

#[derive(Clone, Debug, Default)]
pub struct Article {
    pub id: u64,
    pub user: u64,
    pub title: String,
    pub body: String,
    /// Also stays when the user takes the article back. It can be a time that is still to come.
    pub published_at: Option<i64>,
    pub unpublished: bool,
    /// Everything else that it was sent with, since it is there.
    pub fields: Value,
}

#[derive(Default)]
pub struct Devto {
    pub articles: Vec<Article>,
    pub images: Vec<FormFile>,
}

impl Article {
    /// Published just now by the user that has the key.
    pub fn new(id: u64, title: &str, body: &str) -> Self {
        Self {
            id,
            user: 7,
            title: title.into(),
            body: body.into(),
            published_at: Some(unix_now()),
            unpublished: false,
            fields: json!({}),
        }
    }

    fn published(&self) -> bool {
        self.published_at.is_some() && !self.unpublished
    }

    fn is_public(&self) -> bool {
        self.published() && self.published_at <= Some(unix_now())
    }

    fn json(&self) -> Value {
        let slug = match self.published_at {
            Some(_) => format!("article-{}", self.id),
            None => format!("article-{}-temp-slug-1234567", self.id),
        };
        json!({
            "type_of": "article", "id": self.id, "title": self.title, "slug": slug,
            "url": format!("https://dev.to/bakery/{slug}"), "published": self.published(),
            "published_at": self.published_at.map(to_iso), "body_markdown": self.body,
            "cover_image": self.fields["main_image"],
        })
    }

    /// Takes over what is in the request.
    fn change(&mut self, change: &Value) {
        for (name, value) in change.as_object().unwrap() {
            let text = value.as_str().unwrap_or_default().to_owned();
            match name.as_str() {
                // The arrow stands for all symbols that Dev.to does not know.
                "title" => {
                    let text = text.replace('→', " ");
                    self.title = text.split_whitespace().collect::<Vec<_>>().join(" ");
                }
                "body_markdown" => self.body = text,
                "published" if value == true => {
                    self.unpublished = false;
                    self.published_at.get_or_insert_with(unix_now);
                }
                "published" => self.unpublished = self.published_at.is_some(),
                name => self.fields[name] = value.clone(),
            }
        }
    }
}

pub fn problem(status: u16, error: &str) -> Response<Body> {
    json_answer(status, &json!({ "error": error, "status": status }))
}

impl Devto {
    pub fn published(&self) -> Vec<&str> {
        let articles = self.articles.iter();
        let published = articles.filter(|article| article.is_public());
        published.map(|article| &*article.title).collect()
    }

    pub fn answer(
        &mut self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        let json: Value = serde_json::from_slice(body).unwrap_or_default();
        assert_eq!(headers["accept"], "application/vnd.forem.api-v1+json");
        let user = match headers.get("api-key").and_then(|key| key.to_str().ok()) {
            Some(KEY | NEW_KEY) => 7,
            Some(OTHER_KEY) => 8,
            _ => return problem(401, "unauthorized"),
        };
        let parts: Vec<&str> = path.trim_start_matches("/api/").split('/').collect();
        let answer = match (method.as_str(), &parts[..]) {
            ("GET", ["users", "me"]) => match user {
                7 => json!({ "id": 7, "username": "bakery", "name": "The Bakery" }),
                _ => json!({ "id": 8, "username": "cafe", "name": "" }),
            },
            ("POST", ["images"]) => {
                let image = FormFile::read(body);
                let size = imagesize::blob_size(&image.bytes).unwrap();
                if size.width.max(size.height) > 4096 {
                    return problem(422, "The image is larger than 4096x4096.");
                }
                self.images.push(image);
                let url = format!("https://dev-to-uploads.example/{}.png", self.images.len());
                return json_answer(201, &json!({ "url": url }));
            }
            ("GET", ["articles", "me", kind]) => {
                let is_listed = |article: &&Article| {
                    article.user == user
                        && match *kind {
                            "all" => true,
                            "published" => article.is_public(),
                            "unpublished" => !article.published(),
                            _ => panic!("a list with this name"),
                        }
                };
                let mut articles: Vec<&Article> = self.articles.iter().filter(is_listed).collect();
                // The drafts come first, and then the ones with a time that is still to come.
                let time = |article: &Article| article.published_at.unwrap_or(i64::MAX);
                articles.sort_by_key(|article| Reverse((time(article), article.id)));
                let size = query["per_page"].parse::<usize>().unwrap().min(1000);
                articles.into_iter().take(size).map(Article::json).collect()
            }
            ("POST", ["articles"]) => {
                let id = 101 + self.articles.len() as u64;
                let mut article = Article {
                    id,
                    user,
                    fields: json!({}),
                    ..Article::default()
                };
                article.change(&json["article"]);
                let answer = article.json();
                self.articles.push(article);
                return json_answer(201, &answer);
            }
            ("PUT", ["articles", id]) => {
                let mut articles = self.articles.iter_mut();
                let article = articles.find(|a| a.user == user && a.id.to_string() == *id);
                let Some(article) = article else {
                    return problem(404, "not found");
                };
                article.change(&json["article"]);
                article.json()
            }
            _ => return problem(404, "not found"),
        };
        json_answer(200, &answer)
    }
}
