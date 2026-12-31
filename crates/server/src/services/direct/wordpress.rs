//! WordPress: <https://developer.wordpress.org/rest-api/>. Everybody can run a site, so each one has its own address,
//! version, plugins and limits.
//!
//! A post is a draft first, which nobody else can see. Its slug says which delivery it belongs to, and WordPress makes
//! the real one from the title when it is published. It is never created as a published one: WordPress does that first,
//! and an error in the rest would hide that the post is online.

use std::collections::HashMap;

use base64::{Engine, prelude::BASE64_STANDARD};
use piggy_rules::Service;
use reqwest::{
    Method, RequestBuilder, StatusCode,
    header::{CONTENT_TYPE, HeaderName},
    multipart,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use url::Url;

use super::{DAY, EARLY, LATE, Part, Posted, Posts, files, version};
use crate::{
    channel::{Channel, Reminders, State, Stored, Tool},
    config,
    delivery::{Attempt, Content, Draft},
    id::Id,
    services::{
        ApiKey, Cause, Failure, File, Look, MayGo, Media, RemoteFile, Segment, Services,
        Submission, Written, html, http, photo::Limits,
    },
    time::{from_iso, unix_now},
};

/// In the catalog.
pub const PLATFORM: &str = "wordpress";
const NAME: &str = "WordPress";
const SECRET: &str = "application password";
/// How many posts a site lists at most.
const PAGE: usize = 100;
/// Those of a site are up to its server.
const NO_LIMITS: Limits = Limits {
    bytes: usize::MAX,
    side: u32::MAX,
};
/// Comes with an error if the site has a file, but could not make smaller images of it.
const ATTACHMENT: HeaderName = HeaderName::from_static("x-wp-upload-attachment-id");
/// Where the pages of WordPress itself start, in an address that a person copied.
const OWN_PAGES: [&str; 5] = [
    "wp-admin",
    "wp-login.php",
    "wp-json",
    "wp-content",
    "index.php",
];

const NO_ADDRESS: &str =
    "Enter the address of your site. It starts with https://, such as https://blog.example.com.";
const NOT_THERE: &str =
    "There is no WordPress at this address. Enter the address of the front page of your site.";
const NOT_PUBLIC: &str =
    "has this post, but somebody made it private or gave it another time there.";

#[derive(Deserialize)]
pub struct Form {
    server: String,
    username: String,
    password: ApiKey,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Login {
    /// The site can be in a directory.
    pub server: Url,
    /// The API is behind `index.php`, because the site has plain permalinks.
    is_plain: bool,
    /// What the site calls its own address. It tells sites apart, however the user wrote the address.
    site: String,
    /// Where WordPress itself is, which can be in a directory of its own.
    pages: Url,
    /// The id of the user there.
    user: u64,
    pub username: String,
    /// Without the spaces that WordPress shows in it.
    #[serde(serialize_with = "ApiKey::store")]
    password: ApiKey,
}

pub struct WordPress<'a> {
    pub services: &'a Services,
    pub login: Login,
}

/// What a site says about itself.
#[derive(Deserialize)]
struct Index {
    #[serde(default)]
    name: String,
    #[serde(default)]
    home: String,
    /// The address of WordPress itself.
    #[serde(default)]
    url: String,
    namespaces: Vec<String>,
    /// An empty list if there is no way to log in.
    #[serde(default)]
    authentication: Value,
}

#[derive(Deserialize)]
struct Me {
    id: u64,
    username: String,
    /// An empty list if there are none.
    capabilities: Value,
}

#[derive(Deserialize)]
struct Uploaded {
    id: u64,
    source_url: String,
}

#[derive(Deserialize)]
struct Term {
    id: u64,
    name: String,
}

#[derive(Deserialize)]
struct Post {
    id: u64,
    #[serde(default)]
    author: u64,
    status: String,
    #[serde(default)]
    slug: String,
    link: String,
    /// In UTC, although it does not say so.
    date_gmt: Option<String>,
    featured_media: Option<u64>,
    #[serde(default)]
    categories: Vec<u64>,
    title: Option<Raw>,
    content: Option<Raw>,
}

/// What was written, without what plugins make of it.
#[derive(Deserialize)]
struct Raw {
    raw: String,
}

/// The login that the user entered, if it works, and the channel of the account.
pub async fn connect(services: &Services, form: Form) -> Result<(Login, Stored), Failure> {
    let server = http::parse_address(&form.server).filter(config::is_secure);
    let server = server.ok_or_else(|| Failure::refused(NO_ADDRESS))?;
    let username = form.username.trim().to_owned();
    if username.is_empty() {
        return Err(Failure::refused("Enter your username."));
    }
    let password = form.password.trimmed();
    let password = password.ok_or_else(|| Failure::refused("Enter the application password."))?;
    let server = front_page(server);
    let login = Login {
        pages: server.clone(),
        server,
        is_plain: false,
        site: String::new(),
        user: 0,
        username,
        password: ApiKey(password.0.split_whitespace().collect()),
    };
    let mut wordpress = WordPress { services, login };
    let index = wordpress.find().await?;
    let me = wordpress.me().await.map_err(|failure| match failure.cause {
        Cause::Unauthorized => Failure::new(
            failure.cause,
            "WordPress does not accept this username with this application password. The password that you log in with does not work here.",
        ),
        _ => failure,
    })?;
    let home = Url::parse(&index.home).unwrap_or_else(|_| wordpress.login.server.clone());
    wordpress.login.site = without_scheme(&home);
    let pages = Url::parse(&index.url).ok();
    if let Some(pages) = pages.filter(|url| ["https", "http"].contains(&url.scheme())) {
        wordpress.login.pages = pages;
    }
    wordpress.login.user = me.id;
    let stored = wordpress.stored(&index, me);
    Ok((wordpress.login, stored))
}

/// The address of the site, from one of a page of WordPress in it.
fn front_page(mut url: Url) -> Url {
    let segments = url.path_segments().into_iter().flatten();
    let own = segments.take_while(|segment| !OWN_PAGES.contains(segment) && !segment.is_empty());
    let path: Vec<String> = own.map(str::to_owned).collect();
    url.set_path(&path.join("/"));
    url
}

/// The same for a site that moved to https.
fn without_scheme(url: &Url) -> String {
    let address = url.as_str().trim_end_matches('/');
    let address = address.split_once("://").map_or(address, |(_, rest)| rest);
    address.to_owned()
}

impl WordPress<'_> {
    pub async fn channel(&self) -> Result<Stored, Failure> {
        let index = self.index().await?;
        let index = index.ok_or_else(|| Failure::refused(NOT_THERE))?;
        let me = self.me().await?;
        Ok(self.stored(&index, me))
    }

    fn stored(&self, index: &Index, me: Me) -> Stored {
        let Login { site, user, .. } = &self.login;
        let name = html::to_text(&index.name);
        let name = name.trim();
        Stored {
            remote_id: format!("{PLATFORM} {site} {user}"),
            organization: None,
            channel: Channel {
                service: Service::Direct,
                platform: PLATFORM.into(),
                name: if name.is_empty() { site } else { name }.to_owned(),
                // Many sites have the same names.
                handle: Some(format!("{}@{site}", me.username)),
                kind: None,
                state: State::Ready,
                note: None,
                text_limit: None,
                reminders: Reminders::Never,
                default_reminder: false,
                slots: None,
                boards: None,
                schema: None,
                tools: vec![Tool {
                    name: "categories".into(),
                    description: "Lists the categories of the site".into(),
                    params: Vec::new(),
                }],
                defaults: Map::new(),
            },
        }
    }

    /// Finds the API, and notes where it is.
    async fn find(&mut self) -> Result<Index, Failure> {
        let mut problem = None;
        for is_plain in [false, true] {
            self.login.is_plain = is_plain;
            match self.index().await {
                Ok(Some(index)) => return Ok(index),
                Ok(None) => {}
                Err(failure) if failure.cause == Cause::Unreachable => return Err(failure),
                Err(failure) => {
                    problem.get_or_insert(failure);
                }
            }
        }
        Err(problem.unwrap_or_else(|| Failure::refused(NOT_THERE)))
    }

    /// What the site says about itself. `None` if there is no WordPress.
    async fn index(&self) -> Result<Option<Index>, Failure> {
        let mut url = self.api(&[]);
        url.query_pairs_mut()
            .append_pair("_fields", "name,home,url,namespaces,authentication");
        // The address can be wrong, so nobody gets the password yet.
        let request = self
            .services
            .http
            .without_key(Method::GET, url.clone())
            .await?;
        let request = request.timeout(self.services.options.answer_timeout);
        let mut answer = http::exchange(NAME, &[], request).await?;
        let is_closed = [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN].contains(&answer.status);
        if is_closed && problem(&answer).is_some() {
            // A plugin shows it only to users.
            answer = self.fetch(self.request(Method::GET, url).await?).await?;
        } else if answer.status == StatusCode::UNAUTHORIZED {
            return Err(Failure::refused(
                "This site wants a login even before the one of WordPress, and Piggy cannot use both.",
            ));
        }
        let answer = http::judge(NAME, SECRET, answer)?;
        if !answer.status.is_success() {
            return Ok(None);
        }
        let index: Option<Index> = serde_json::from_str(&answer.body).ok();
        let index = index.filter(|index| index.namespaces.iter().any(|name| name == "wp/v2"));
        let Some(index) = index else {
            return Ok(None);
        };
        if !index.authentication["application-passwords"].is_object() {
            return Err(Failure::refused(
                "This site has no application passwords. It needs WordPress 5.6 and https for them, and a plugin can turn them off.",
            ));
        }
        Ok(Some(index))
    }

    /// The user, who can publish.
    async fn me(&self) -> Result<Me, Failure> {
        let mut url = self.address(&["users", "me"]);
        url.query_pairs_mut()
            .append_pair("context", "edit")
            .append_pair("_fields", "id,username,capabilities");
        let answer = self.fetch(self.request(Method::GET, url).await?).await?;
        if is_problem(&answer, "rest_not_logged_in") {
            return Err(Failure::refused(
                "The web server of this site does not hand the login over to WordPress. Whoever runs it has to let the Authorization header through.",
            ));
        }
        let me: Me = self.read(http::judge(NAME, SECRET, answer)?)?;
        let can = |name: &str| me.capabilities[name] == true;
        if !["edit_posts", "publish_posts", "upload_files"]
            .into_iter()
            .all(can)
        {
            return Err(Failure::refused(
                "This user cannot publish posts on the site. That takes the role of an author, an editor or an administrator.",
            ));
        }
        Ok(me)
    }

    /// Adds a file to the media of the site.
    pub async fn upload(&self, file: &File, may_go: &MayGo<'_>) -> Result<RemoteFile, Failure> {
        let (part, size) = files::part(self.services, file, NAME, NO_LIMITS).await?;
        let mut form = multipart::Form::new().part("file", part);
        if !file.alt_text.is_empty() {
            form = form.text("alt_text", file.alt_text.clone());
        }
        let timeout = self.services.options.answer_timeout + http::upload_time(size);
        let url = self.address(&["media"]);
        let request = self.request(Method::POST, url).await?;
        may_go().await?;
        let mut answer = self.fetch(request.timeout(timeout).multipart(form)).await?;
        // PHP leaves out a body that is too long for it.
        if answer.status == StatusCode::PAYLOAD_TOO_LARGE
            || is_problem(&answer, "rest_upload_no_data")
        {
            return Err(Failure::refused(
                "An image or video of this post is larger than this site takes. The web server of the site has a limit for uploads.",
            ));
        }
        if is_problem(&answer, "rest_upload_unknown_error") {
            return Err(self.refused(&answer));
        }
        let id = answer.headers.get(ATTACHMENT).filter(|_| {
            // It is there, only without smaller images.
            answer.status.is_server_error()
        });
        if let Some(id) = id.and_then(|id| id.to_str().ok()) {
            let url = self.address(&["media", id]);
            answer = self.fetch(self.request(Method::GET, url).await?).await?;
        }
        let Uploaded { id, source_url } = self.read(http::judge(NAME, SECRET, answer)?)?;
        Ok(RemoteFile {
            id: id.to_string(),
            path: Some(source_url),
            ..RemoteFile::default()
        })
    }

    /// Leaves out the files that somebody deleted from the media of the site.
    pub async fn keep_present(&self, files: &mut HashMap<Id, RemoteFile>) -> Result<(), Failure> {
        #[derive(Deserialize)]
        struct Present {
            id: u64,
        }
        if files.is_empty() {
            return Ok(());
        }
        let ids: Vec<&str> = files.values().map(|file| &*file.id).collect();
        let mut url = self.address(&["media"]);
        url.query_pairs_mut()
            .append_pair("include", &ids.join(","))
            .append_pair("per_page", &PAGE.to_string())
            .append_pair("_fields", "id");
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        let present: Vec<Present> = self.read(answer)?;
        files.retain(|_, file| present.iter().any(|one| one.id.to_string() == file.id));
        Ok(())
    }

    /// The draft for this post, which is there afterwards with everything that is in the submission.
    pub async fn draft(
        &self,
        submission: &Submission,
        may_go: &MayGo<'_>,
    ) -> Result<Written, Failure> {
        let segment = submission.segments.first().ok_or_else(nonsense)?;
        let settings = &submission.settings;
        let mut post = self.post(segment, settings, may_go).await?;
        if let Some(id) = submission.draft.as_deref() {
            // The user can publish the draft while Piggy uploads the files or makes the tags.
            let draft = self.find_post(id).await?;
            if !draft.as_ref().is_some_and(Post::is_draft) {
                return Err(Failure::unwanted("WordPress no longer has this draft."));
            }
            may_go().await?;
            let answer = self.change(&["posts", id], &post).await?;
            // The user can have deleted it.
            if !is_problem(&answer, "rest_post_invalid_id") {
                let changed: Post = self.read(answer)?;
                if changed.id.to_string() != id {
                    return Err(nonsense());
                }
                return Ok(self.written(&changed, Some(&post)));
            }
        } else if let Some(found) = self.marked(submission.key).await?
            && (found.is_draft() || found.status == "publish")
        {
            // Remember the id before another request can lose the slug that we found it by.
            return Ok(self.written(&found, None));
        }
        post["status"] = "draft".into();
        post["slug"] = self.mark(submission.key).into();
        may_go().await?;
        let created: Post = self.read(self.change(&["posts"], &post).await?)?;
        Ok(self.written(&created, Some(&post)))
    }

    /// What WordPress has now. When Piggy finds a post again or it is no longer a draft, Piggy
    /// checks it by id even if it is too late for another try.
    fn written(&self, post: &Post, sent: Option<&Value>) -> Written {
        Written {
            draft: Draft {
                id: post.id.to_string(),
                url: self.edit_page(post),
                content: None,
            },
            problem: match sent {
                Some(sent) if post.status == "draft" => post.lacks(sent).map(Failure::refused),
                // An auto-draft is still editable. Another look would try to change it again at once.
                Some(_) if post.is_draft() => Some(nonsense()),
                _ => Some(Failure::unwanted("WordPress already has this post.")),
            },
        }
    }

    /// Where the user can change the post, whatever its status is. Its own address shows a draft only to those who are
    /// logged in, and says "not found" to everybody else.
    fn edit_page(&self, post: &Post) -> Option<String> {
        let mut url = self.login.pages.clone();
        let mut path = url.path_segments_mut().ok()?;
        path.pop_if_empty().extend(["wp-admin", "post.php"]);
        drop(path);
        url.set_query(Some(&format!("post={}&action=edit", post.id)));
        Some(url.into())
    }

    /// Everything of a post but its status and its slug. What is empty is there too, because a draft can have something
    /// else from an earlier try.
    async fn post(
        &self,
        segment: &Segment,
        settings: &Map<String, Value>,
        may_go: &MayGo<'_>,
    ) -> Result<Value, Failure> {
        let text = |name| {
            let text = settings.get(name).and_then(Value::as_str);
            html::escape(text.unwrap_or_default())
        };
        let names = settings.get("tags").and_then(Value::as_array);
        let mut tags = Vec::new();
        for name in names.into_iter().flatten().filter_map(Value::as_str) {
            may_go().await?;
            tags.push(self.tag(name).await?);
        }
        let cover = cover(segment).and_then(|(_, cover)| cover.file.id.parse::<u64>().ok());
        Ok(json!({
            "title": text("title"),
            "content": content(segment),
            "excerpt": text("excerpt"),
            "categories": settings.get("categories").unwrap_or(&json!([])),
            "tags": tags,
            "featured_media": cover.unwrap_or(0),
        }))
    }

    /// The id of a tag, which is there afterwards.
    async fn tag(&self, name: &str) -> Result<u64, Failure> {
        let name = json!({ "name": html::escape(name) });
        let answer = self.change(&["tags"], &name).await?;
        if let Some(problem) = problem(&answer).filter(|problem| problem["code"] == "term_exists") {
            return problem["data"]["term_id"].as_u64().ok_or_else(nonsense);
        }
        #[derive(Deserialize)]
        struct Created {
            id: u64,
        }
        let Created { id } = self.read(answer)?;
        Ok(id)
    }

    /// Publishes the draft. Doing that twice changes nothing.
    pub async fn create(&self, submission: &Submission) -> Result<Part, Failure> {
        let id = submission.draft.as_deref().ok_or_else(nonsense)?;
        let url = self.address(&["posts", id]);
        let request = self.request(Method::POST, url).await?;
        // Without a slug, WordPress makes one from the title.
        let request = with(request, &json!({ "status": "publish", "slug": "" }));
        let answer = self.fetch(request).await?;
        // One from a server in between says nothing about the post.
        let is_clear = problem(&answer).is_some() || answer.status == StatusCode::TOO_MANY_REQUESTS;
        let answer = http::judge(NAME, SECRET, answer).and_then(|answer| self.read(answer));
        let post: Post = match answer {
            Ok(post) => post,
            // A plugin can fail after the post is public.
            Err(failure) if is_clear && failure.cause == Cause::Refused => {
                let post = self.find_post(id).await;
                let Ok(Some(Look::Keyed(parts))) = post.map(|post| Some(post?.state())) else {
                    return Err(Failure::unclear(failure.message));
                };
                return parts.into_iter().next().ok_or(failure);
            }
            Err(failure) if is_clear => return Err(failure),
            Err(failure) => return Err(Failure::unclear(failure.message)),
        };
        if post.id.to_string() != id || post.status != "publish" {
            return Err(nonsense());
        }
        Ok(post.part())
    }

    /// The post with this id, if it is there.
    async fn find_post(&self, id: &str) -> Result<Option<Post>, Failure> {
        let mut url = self.address(&["posts", id]);
        url.query_pairs_mut().append_pair("context", "edit");
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        if is_problem(&answer, "rest_post_invalid_id") {
            return Ok(None);
        }
        let post: Post = self.read(answer)?;
        if post.id.to_string() != id {
            return Err(nonsense());
        }
        Ok(Some(post))
    }

    /// Costs one request if Piggy knows the draft.
    pub async fn look(&self, attempt: &Attempt, rival: Option<&Content>) -> Result<Look, Failure> {
        let time = attempt.submitted_at.max(attempt.due_at.unwrap_or(0));
        let state = |post: Post| match post.state() {
            Look::Keyed(parts) if !parts.is_empty() => version(
                |content| post.posted(content, time),
                &attempt.content,
                rival,
            ),
            look => look,
        };
        if let Some(draft) = &attempt.draft {
            let post = self.find_post(&draft.id).await?;
            return Ok(post.map_or(Look::Gone, state));
        }
        if let Some(key) = attempt.key
            && let Some(post) = self.marked(key).await?
        {
            return Ok(state(post));
        }
        // Piggy does not know the id, for example because a backup was restored.
        let mut url = self.address(&["posts"]);
        url.query_pairs_mut()
            .append_pair("context", "edit")
            .append_pair("status", "publish")
            .append_pair("author", &self.login.user.to_string())
            .append_pair("per_page", &PAGE.to_string());
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        let posts: Vec<Post> = self.read(answer)?;
        // The newest one comes first.
        let is_all = posts.len() < PAGE
            || posts
                .last()
                .is_some_and(|oldest| oldest.part().at < time - DAY);
        let is_new = |post: &&Post| post.part().at >= time - DAY;
        let posts = posts.iter().filter(is_new);
        Ok(Look::Out(Posts {
            posts: posts
                .map(|post| post.posted(&attempt.content, time))
                .collect(),
            is_all,
        }))
    }

    /// The slug of the draft for a delivery. Several users of a site can get the same post, and see the drafts of each
    /// other.
    fn mark(&self, key: Id) -> String {
        format!("piggy-{key}-{}", self.login.user)
    }

    /// The post of this user with the mark of a delivery. A public one counts first.
    async fn marked(&self, key: Id) -> Result<Option<Post>, Failure> {
        let (slug, user) = (self.mark(key), self.login.user);
        let mut url = self.address(&["posts"]);
        url.query_pairs_mut()
            .append_pair("context", "edit")
            .append_pair("status", "any")
            .append_pair("author", &user.to_string())
            .append_pair("slug", &slug);
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        let mut posts: Vec<Post> = self.read(answer)?;
        posts.retain(|post| post.author == user && post.slug == slug);
        Ok(posts.into_iter().min_by_key(|post| match &*post.status {
            "publish" => 0,
            _ if post.is_draft() => 1,
            // The user may have said that this one does not count.
            _ => 2,
        }))
    }

    /// The categories of the site, for the settings of a post.
    pub async fn categories(&self) -> Result<Value, Failure> {
        let mut url = self.address(&["categories"]);
        url.query_pairs_mut()
            .append_pair("per_page", &PAGE.to_string())
            .append_pair("orderby", "count")
            .append_pair("order", "desc")
            .append_pair("_fields", "id,name");
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        let terms: Vec<Term> = self.read(answer)?;
        let terms = terms.into_iter();
        Ok(terms
            .map(|term| json!({ "id": term.id, "name": html::to_text(&term.name) }))
            .collect())
    }

    /// An address of the API: <https://developer.wordpress.org/rest-api/using-the-rest-api/routes-and-endpoints/>.
    fn api(&self, path: &[&str]) -> Url {
        let mut url = self.login.server.clone();
        let start = if self.login.is_plain {
            &["index.php"][..]
        } else {
            &["wp-json"]
        };
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(start);
            if !self.login.is_plain {
                // With a slash at the end if there is nothing else.
                segments.extend(if path.is_empty() { &[""] } else { path });
            }
        }
        if self.login.is_plain {
            let route = format!("/{}", path.join("/"));
            url.query_pairs_mut().append_pair("rest_route", &route);
        }
        url
    }

    fn address(&self, path: &[&str]) -> Url {
        self.api(&[&["wp", "v2"], path].concat())
    }

    async fn request(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        let (http, key) = (&self.services.http, self.credentials());
        let request = http.request(method, url, "Basic ", &key);
        Ok(request.await?.timeout(self.services.options.answer_timeout))
    }

    fn credentials(&self) -> ApiKey {
        let Login {
            username, password, ..
        } = &self.login;
        ApiKey(BASE64_STANDARD.encode(format!("{username}:{}", password.0)))
    }

    /// The password in every way in which somebody could write it.
    fn keys(&self) -> [ApiKey; 3] {
        let password = &self.login.password;
        let characters: Vec<char> = password.0.chars().collect();
        let groups: Vec<String> = characters
            .chunks(4)
            .map(|group| group.iter().collect())
            .collect();
        [
            password.clone(),
            ApiKey(groups.join(" ")),
            self.credentials(),
        ]
    }

    async fn fetch(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        http::exchange(NAME, &self.keys().each_ref(), request).await
    }

    async fn send(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        http::judge(NAME, SECRET, self.fetch(request).await?)
    }

    async fn change(&self, path: &[&str], body: &Value) -> Result<http::Answer, Failure> {
        let request = self.request(Method::POST, self.address(path)).await?;
        self.send(with(request, body)).await
    }

    fn read<T: DeserializeOwned>(&self, answer: http::Answer) -> Result<T, Failure> {
        if !answer.status.is_success() {
            return Err(self.refused(&answer));
        }
        serde_json::from_value(answer.json(NAME)?).map_err(|_| nonsense())
    }

    fn refused(&self, answer: &http::Answer) -> Failure {
        let reason = answer.reason().map(|reason| {
            // The errors can have tags, and what is left without them could be a password again.
            let reason = html::to_text(&reason);
            let words: Vec<&str> = reason.split_whitespace().collect();
            http::without(&self.keys().each_ref(), &words.join(" "))
        });
        Failure::refused(match reason {
            Some(reason) => format!("WordPress refused this: {reason}"),
            None => format!("WordPress refused this ({}).", answer.status),
        })
    }
}

impl Post {
    fn is_draft(&self) -> bool {
        matches!(&*self.status, "draft" | "auto-draft")
    }

    fn url(&self) -> Option<String> {
        let is_web = |link: &&String| link.starts_with("https://") || link.starts_with("http://");
        Some(&self.link).filter(is_web).cloned()
    }

    /// What became of it, whatever is in it.
    fn state(&self) -> Look {
        match &*self.status {
            "publish" => Look::Keyed(vec![self.part()]),
            _ if self.is_draft() => Look::Keyed(Vec::new()),
            // Nobody wants that one any more.
            "trash" => Look::Gone,
            _ => Look::Unsure(NOT_PUBLIC),
        }
    }

    fn part(&self) -> Part {
        Part {
            id: self.id.to_string(),
            url: self.url(),
            at: self
                .date_gmt
                .as_deref()
                .and_then(from_iso)
                .unwrap_or_else(unix_now),
        }
    }

    /// What WordPress left out without a word, because it is not on the site.
    fn lacks(&self, sent: &Value) -> Option<&'static str> {
        if sent["featured_media"] != self.featured_media.unwrap_or(0) {
            return Some(
                "The site did not take the first image as the cover of the post. Publish it again, or remove the image.",
            );
        }
        let mut categories = sent["categories"].as_array().into_iter().flatten();
        let has = |id: &Value| self.categories.iter().any(|known| id == known);
        (!categories.all(has)).then_some(
            "A category of this post is not on the site any more. Choose the categories again.",
        )
    }

    /// The post for comparing it with this one, which went out at this time.
    fn posted(&self, content: &Content, time: i64) -> Posted {
        let part = self.part();
        let raw = |raw: &Option<Raw>| raw.as_ref().map_or("", |raw| &raw.raw).to_owned();
        let files = |html: &str| html.matches("<img").count() + html.matches("<video").count();
        let sent = content.segments.first();
        let content = raw(&self.content);
        let text = html::to_text(&content);
        // The Markdown is gone, so what it became is compared.
        let sent = sent.map(|sent| (&sent.text, html::from_markdown(&sent.text)));
        let same = sent.filter(|(_, html)| {
            super::words(&html::to_text(html)).eq(super::words(&text))
                && links(html).eq(links(&content))
        });
        let of_text = same.as_ref().map_or(0, |(_, html)| files(html));
        let covers = usize::from(self.featured_media.is_some_and(|cover| cover != 0));
        Posted {
            title: html::to_text(&raw(&self.title)),
            files: (files(&content) + covers).saturating_sub(of_text),
            // The visible text can still point to a similar post when the links differ.
            same_markup: same.is_some(),
            text: same.map_or(text, |(text, _)| text.clone()),
            reply_to: None,
            same_time: (time - EARLY..=time + LATE).contains(&part.at),
            is_own: true,
            warning: String::new(),
            part,
        }
    }
}

/// Destinations of the links that `html::from_markdown` wrote, in order.
fn links(html: &str) -> impl Iterator<Item = String> {
    html.split("<a ").skip(1).filter_map(|anchor| {
        let (attributes, _) = anchor.split_once('>')?;
        let (_, href) = attributes.split_once("href=\"")?;
        Some(html::to_text(href.split_once('"')?.0))
    })
}

/// The first image, and where it is in the files.
fn cover(segment: &Segment) -> Option<(usize, &Media)> {
    let mut files = segment.media.iter().enumerate();
    files.find(|(_, file)| !file.is_video)
}

/// The text, and what is not the cover.
fn content(segment: &Segment) -> String {
    let cover = cover(segment).map(|(index, _)| index);
    let mut content = html::from_markdown(&segment.text);
    let files = segment.media.iter().enumerate();
    for (_, file) in files.filter(|(index, _)| Some(*index) != cover) {
        let RemoteFile { id, path, .. } = &file.file;
        let url = html::attribute(path.as_deref().unwrap_or_default());
        content += &if file.is_video {
            format!(
                "<figure class=\"wp-block-video\"><video controls src=\"{url}\"></video></figure>\n"
            )
        } else {
            let alt_text = html::attribute(&file.alt_text);
            format!(
                "<figure class=\"wp-block-image\"><img src=\"{url}\" alt=\"{alt_text}\" class=\"wp-image-{id}\"/></figure>\n"
            )
        };
    }
    // Otherwise WordPress takes `[video]` for a shortcode, and runs it: <https://codex.wordpress.org/Shortcode>.
    content.replace('[', "&#91;")
}

fn with(request: RequestBuilder, body: &Value) -> RequestBuilder {
    request
        .header(CONTENT_TYPE, "application/json")
        .body(body.to_string())
}

/// The error of the API in an answer. A server or a plugin in between can answer with anything else.
fn problem(answer: &http::Answer) -> Option<Value> {
    let body = answer.json(NAME).ok()?;
    let is_problem = !answer.status.is_success()
        && body["code"].is_string()
        && body["message"].is_string()
        && body["data"]["status"] == answer.status.as_u16();
    is_problem.then_some(body)
}

fn is_problem(answer: &http::Answer, code: &str) -> bool {
    problem(answer).is_some_and(|problem| problem["code"] == code)
}

fn nonsense() -> Failure {
    Failure::unclear("WordPress gave an answer that makes no sense.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_of_a_page_of_wordpress_leads_to_the_site() {
        for (address, page) in [
            ("https://a.example", "https://a.example/"),
            ("https://a.example/wp-admin/index.php", "https://a.example/"),
            ("https://a.example/wp-login.php", "https://a.example/"),
            ("https://a.example/blog/", "https://a.example/blog"),
            (
                "https://a.example/caf%C3%A9/en/wp-json/wp/v2",
                "https://a.example/caf%C3%A9/en",
            ),
        ] {
            let url = front_page(address.parse().unwrap());
            assert_eq!(url.as_str(), page);
        }
    }
}
