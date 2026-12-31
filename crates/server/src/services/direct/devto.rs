//! Dev.to: <https://developers.forem.com/api/v1>. What the docs leave out is in the code that runs it,
//! <https://github.com/forem/forem>.
//!
//! An article is a draft first, which nobody else can see. Its title says which delivery it belongs to, and it gets
//! the real one when it is published.

use piggy_rules::Service;
use reqwest::{
    Method, RequestBuilder, StatusCode,
    header::{ACCEPT, CONTENT_TYPE, HeaderValue},
    multipart,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use url::Url;

use super::{DAY, EARLY, LATE, Part, Posted, Posts, files, version};
use crate::{
    channel::{Channel, Reminders, State, Stored},
    delivery::{Attempt, Content, Draft},
    id::Id,
    services::{
        ApiKey, Cause, Failure, File, Look, MayGo, RemoteFile, Segment, Services, Submission,
        Written, http, photo::Limits,
    },
    time::{from_iso, unix_now},
};

/// In the catalog.
pub const PLATFORM: &str = "devto";
const NAME: &str = "Dev.to";
const SECRET: &str = "API key";
/// How many articles Piggy looks through. Dev.to gives up to 1000 at once, but all of them with their texts.
const PAGE: usize = 300;

/// <https://github.com/carrierwaveuploader/carrierwave-bombshelter> refuses images with a longer side. The other limit is
/// that of the catalog, because an image can need more bytes after Piggy made it smaller.
const IMAGE_LIMITS: Limits = Limits {
    bytes: 25 * 1024 * 1024,
    side: 4_096,
};

/// Only the slug of a draft has it.
const DRAFT_SLUG: &str = "-temp-slug-";

const TOO_MANY: &str = "has so many articles that Piggy cannot tell whether this one is there.";
const NOT_YET: &str = "has this article, but somebody gave it another time there.";

#[derive(Deserialize)]
pub struct Form {
    key: ApiKey,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Login {
    #[serde(serialize_with = "ApiKey::store")]
    key: ApiKey,
}

pub struct Devto<'a> {
    pub services: &'a Services,
    pub login: Login,
}

#[derive(Deserialize)]
struct Me {
    id: u64,
    username: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct Uploaded {
    url: Url,
}

/// The answer to a change.
#[derive(Deserialize)]
struct Changed {
    id: u64,
    slug: String,
    url: Option<String>,
    published_at: Option<String>,
}

/// One of a list.
#[derive(Deserialize)]
struct Article {
    id: u64,
    title: String,
    url: Option<String>,
    /// Also if the time for that is still to come.
    published: bool,
    published_at: Option<String>,
    #[serde(default)]
    body_markdown: String,
    cover_image: Option<String>,
}

/// The login that the user entered, if it works, and the channel of the account.
pub async fn connect(services: &Services, form: Form) -> Result<(Login, Stored), Failure> {
    let key = form.key.trimmed();
    let key = key.ok_or_else(|| Failure::refused("Enter the API key."))?;
    let login = Login { key };
    let devto = Devto { services, login };
    let stored = devto
        .channel()
        .await
        .map_err(|failure| match failure.cause {
            Cause::Unauthorized => Failure::new(
                failure.cause,
                "Dev.to does not accept this API key. Copy it again from the settings of Dev.to.",
            ),
            _ => failure,
        })?;
    Ok((devto.login, stored))
}

/// The title of the draft for a delivery.
fn mark(key: Id) -> String {
    format!("piggy-{key}")
}

impl Devto<'_> {
    pub async fn channel(&self) -> Result<Stored, Failure> {
        let request = self
            .request(Method::GET, self.address(&["users", "me"]))
            .await?;
        let me: Me = read(check(&self.send(request).await?)?)?;
        let name = me.name.trim();
        Ok(Stored {
            remote_id: format!("{PLATFORM} {}", me.id),
            organization: None,
            channel: Channel {
                service: Service::Direct,
                platform: PLATFORM.into(),
                name: if name.is_empty() { &me.username } else { name }.to_owned(),
                handle: Some(me.username),
                kind: None,
                state: State::Ready,
                note: None,
                text_limit: None,
                reminders: Reminders::Never,
                default_reminder: false,
                slots: None,
                boards: None,
                schema: None,
                tools: Vec::new(),
                defaults: Map::new(),
            },
        })
    }

    /// Dev.to only takes 10 images in an hour, and every article can have them.
    pub async fn upload(&self, file: &File, may_go: &MayGo<'_>) -> Result<RemoteFile, Failure> {
        let (part, size) = files::part(self.services, file, NAME, IMAGE_LIMITS).await?;
        let form = multipart::Form::new().part("image", part);
        let timeout = self.services.options.answer_timeout + http::upload_time(size);
        let request = self
            .request(Method::POST, self.address(&["images"]))
            .await?;
        let request = request.timeout(timeout).multipart(form);
        self.pause().await;
        may_go().await?;
        let Uploaded { url } = read(check(&self.send(request).await?)?)?;
        Ok(RemoteFile {
            id: url.into(),
            ..RemoteFile::default()
        })
    }

    /// The draft for this article, which is there afterwards with everything but the title. It can be published right
    /// away then.
    pub async fn draft(
        &self,
        submission: &Submission,
        may_go: &MayGo<'_>,
    ) -> Result<Written, Failure> {
        // The user can publish the draft while Piggy uploads the images or waits its turn.
        self.pause().await;
        let title = mark(submission.key);
        if let Some(id) = &submission.draft {
            self.check_draft(id).await?;
        } else {
            // The user may have said that a scheduled article does not count.
            let mut articles = self.list().await?.into_iter();
            if let Some(found) = articles.find(|one| one.title == title && !one.is_scheduled()) {
                // Remember the id before another request can lose the title that we found it by.
                let look = Failure::unwanted("Dev.to already has this article.");
                return Ok(written(found.id, found.url, Some(look)));
            }
        }
        let changed = self.save(submission, may_go, title).await?;
        self.pause().await;
        // Unlike the list, this answer does not say "published". A draft that used to be public still
        // has its old time and slug, so look again if this could be one.
        let problem = if changed.published_at.is_some() || !changed.slug.contains(DRAFT_SLUG) {
            self.check_draft(&changed.id.to_string()).await.err()
        } else {
            None
        };
        Ok(written(changed.id, changed.url, problem))
    }

    async fn save(
        &self,
        submission: &Submission,
        may_go: &MayGo<'_>,
        title: String,
    ) -> Result<Changed, Failure> {
        let mut article = article(submission).ok_or_else(nonsense)?;
        if let Some(id) = submission.draft.as_deref() {
            let request = self
                .request(Method::PUT, self.address(&["articles", id]))
                .await?;
            may_go().await?;
            let answer = self.send(with(request, &article)).await?;
            // The user can have deleted it.
            if answer.status != StatusCode::NOT_FOUND {
                let changed: Changed = read(check(&answer)?)?;
                let is_it = changed.id.to_string() == id;
                return is_it.then_some(changed).ok_or_else(nonsense);
            }
            self.pause().await;
        }
        article["title"] = title.into();
        article["published"] = false.into();
        let request = self
            .request(Method::POST, self.address(&["articles"]))
            .await?;
        may_go().await?;
        let answer = self.send(with(request, &article)).await?;
        read(check(&answer)?)
    }

    /// Publishes the draft. Doing that twice changes nothing.
    pub async fn create(&self, submission: &Submission) -> Result<Part, Failure> {
        let id = submission.draft.as_deref().ok_or_else(nonsense)?;
        let title = submission.settings.get("title");
        let article = json!({ "title": title, "published": true });
        let request = self
            .request(Method::PUT, self.address(&["articles", id]))
            .await?;
        let keys = [&self.login.key];
        let answer = http::exchange(NAME, &keys, with(request, &article)).await?;
        // One from a server in between says nothing about the article. The limits are checked before anything else. If
        // the draft is gone, a look for it finds that out.
        let is_clear = (is_error(&answer) && answer.status != StatusCode::NOT_FOUND)
            || answer.status == StatusCode::TOO_MANY_REQUESTS;
        let answer = http::judge(NAME, SECRET, answer).and_then(|answer| check(&answer));
        let changed: Changed = match answer {
            Ok(answer) => read(answer)?,
            Err(failure) if is_clear => return Err(failure),
            Err(failure) => return Err(Failure::unclear(failure.message)),
        };
        // An article that is not public has no time, or one that is still to come. It also has a slug of its own.
        let is_it = changed.id.to_string() == id && !changed.slug.contains(DRAFT_SLUG);
        let at = changed.published_at.as_deref().and_then(from_iso);
        let at = at.filter(|at| is_it && *at <= unix_now() + EARLY);
        Ok(Part {
            id: id.to_owned(),
            url: changed.url,
            at: at.ok_or_else(nonsense)?,
        })
    }

    pub async fn look(&self, attempt: &Attempt, rival: Option<&Content>) -> Result<Look, Failure> {
        let title = attempt.key.map(mark);
        let is_it = |article: &Article| match &attempt.draft {
            Some(draft) => article.id.to_string() == draft.id,
            None => Some(&article.title) == title.as_ref(),
        };
        // Nothing is sent before it is due.
        let time = attempt.submitted_at.max(attempt.due_at.unwrap_or(0));
        let articles = self.list().await?;
        if let Some(article) = articles.iter().find(|article| is_it(article)) {
            return Ok(if !article.published {
                Look::Keyed(Vec::new())
            } else if article.is_scheduled() {
                Look::Unsure(NOT_YET)
            } else {
                let posted = |content: &Content| article.posted(content, time);
                version(posted, &attempt.content, rival)
            });
        }
        let is_full = articles.len() >= PAGE;
        if attempt.draft.is_some() {
            // The user can have published the draft long before this attempt.
            return Ok(if is_full {
                Look::Unsure(TOO_MANY)
            } else {
                Look::Gone
            });
        }
        let oldest = articles.last().and_then(Article::at);
        let is_all = !is_full || oldest.is_some_and(|oldest| oldest < time - DAY);
        // Piggy does not know the id, for example because a backup was restored.
        let published = articles.iter().filter(|article| article.published);
        let posts = published.map(|article| article.posted(&attempt.content, time));
        Ok(Look::Out(Posts {
            posts: posts.collect(),
            is_all,
        }))
    }

    /// Only a draft may be changed. If it is missing, Piggy looks again in case the list was full.
    async fn check_draft(&self, id: &str) -> Result<(), Failure> {
        let articles = self.list().await?;
        if articles
            .iter()
            .any(|a| !a.published && a.id.to_string() == id)
        {
            return Ok(());
        }
        Err(Failure::unwanted("Dev.to no longer lists this draft."))
    }

    /// The articles of the account. The drafts come first, and then the newest ones.
    async fn list(&self) -> Result<Vec<Article>, Failure> {
        let mut url = self.address(&["articles", "me", "all"]);
        url.query_pairs_mut()
            .append_pair("per_page", &PAGE.to_string());
        let request = self.request(Method::GET, url).await?;
        read(check(&self.send(request).await?)?)
    }

    fn address(&self, path: &[&str]) -> Url {
        let mut url = self.services.options.devto_api.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().push("api").extend(path);
        }
        url
    }

    async fn request(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        let mut key = HeaderValue::try_from(&self.login.key.0)
            .map_err(|_| Failure::refused("This is not an API key."))?;
        key.set_sensitive(true);
        let request = self.services.http.without_key(method, url).await?;
        Ok(request
            .header("api-key", key)
            .header(ACCEPT, "application/vnd.forem.api-v1+json")
            .timeout(self.services.options.answer_timeout))
    }

    async fn send(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        http::send(NAME, SECRET, &[&self.login.key], request).await
    }

    /// Call this before a request that changes something. Dev.to takes one in a second, and the last one can be from the
    /// article before this one.
    async fn pause(&self) {
        tokio::time::sleep(self.services.options.devto_pause).await;
    }
}

fn written(id: u64, url: Option<String>, problem: Option<Failure>) -> Written {
    // Dev.to only shows the author the page on which they can change it.
    let url = url.map(|url| format!("{url}/edit"));
    Written {
        draft: Draft {
            id: id.to_string(),
            url: url.filter(|url| url.starts_with("https://")),
            content: None,
        },
        problem,
    }
}

impl Article {
    fn is_scheduled(&self) -> bool {
        self.published && self.at() > Some(unix_now() + EARLY)
    }

    fn at(&self) -> Option<i64> {
        self.published_at.as_deref().and_then(from_iso)
    }

    /// The answers leave out nothing of this for an article that is published.
    fn part(&self, time: i64) -> Part {
        Part {
            id: self.id.to_string(),
            url: self.url.clone(),
            at: self.at().unwrap_or(time),
        }
    }

    /// The article for comparing it with this one, which went out at this time.
    fn posted(&self, content: &Content, time: i64) -> Posted {
        let part = self.part(time);
        let sent = content.segments.first();
        let title = content.settings.get("title").and_then(Value::as_str);
        // Dev.to leaves out the symbols that it does not know.
        let letters = |text: &str| text.replace(|character: char| !character.is_alphanumeric(), "");
        let title = title.filter(|title| letters(title) == letters(&self.title));
        // The first image is the cover, and the others are below the text.
        let below = sent.map_or(0, |sent| sent.media.len().saturating_sub(1));
        let mut text = self.body_markdown.trim_end();
        let mut files = usize::from(self.cover_image.is_some());
        for _ in 0..below {
            let Some((rest, _)) = text
                .rsplit_once("\n\n![")
                .filter(|(_, image)| !image.contains('\n') && image.ends_with(')'))
            else {
                break;
            };
            text = rest;
            files += 1;
        }
        Posted {
            title: title.unwrap_or(&self.title).to_owned(),
            text: text.to_owned(),
            same_markup: true,
            files,
            reply_to: None,
            same_time: (time - EARLY..=time + LATE).contains(&part.at),
            is_own: true,
            warning: String::new(),
            part,
        }
    }
}

/// Everything but the title. What is empty is there too, because a draft can have something else from an earlier try.
fn article(submission: &Submission) -> Option<Value> {
    let segment = submission.segments.first()?;
    let setting = |name| submission.settings.get(name);
    let cover = segment.media.first().map(|cover| &cover.file.id);
    Some(json!({
        "body_markdown": body(segment),
        "tags": setting("tags").unwrap_or(&json!([])),
        "main_image": cover,
        "canonical_url": setting("canonical"),
        "description": setting("description"),
        "series": setting("series"),
        "ai_disclosure_level": setting("ai_disclosure_level"),
    }))
}

/// The text, and the images that are not the cover.
fn body(segment: &Segment) -> String {
    let mut body = segment.text.clone();
    for image in segment.media.iter().skip(1) {
        let mut alt_text = image
            .alt_text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for character in ["\\", "[", "]"] {
            alt_text = alt_text.replace(character, &format!("\\{character}"));
        }
        body += &format!("\n\n![{alt_text}]({})", image.file.id);
    }
    body
}

fn with(request: RequestBuilder, article: &Value) -> RequestBuilder {
    request
        .header(CONTENT_TYPE, "application/json")
        .body(json!({ "article": article }).to_string())
}

/// Whether this is an error as the API writes it: <https://developers.forem.com/api/v1>.
fn is_error(answer: &http::Answer) -> bool {
    let Ok(body) = answer.json(NAME) else {
        return false;
    };
    !answer.status.is_success()
        && body["error"].is_string()
        && body["status"] == answer.status.as_u16()
}

fn check(answer: &http::Answer) -> Result<Value, Failure> {
    if answer.status.is_success() {
        return answer.json(NAME);
    }
    Err(Failure::refused(match answer.reason() {
        Some(reason) => format!("Dev.to refused this: {reason}"),
        None => format!("Dev.to refused this ({}).", answer.status),
    }))
}

fn read<T: DeserializeOwned>(answer: Value) -> Result<T, Failure> {
    serde_json::from_value(answer).map_err(|_| nonsense())
}

fn nonsense() -> Failure {
    Failure::unclear("Dev.to gave an answer that makes no sense.")
}
