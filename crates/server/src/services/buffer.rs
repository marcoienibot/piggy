//! Buffer: <https://developers.buffer.com>. Its API is GraphQL, and uploads go to a server of their own.
//!
//! The free plan allows 600 requests a day, so everything here is one request where that is possible.

mod upload;

use std::collections::{HashMap, HashSet};

use piggy_rules::Service;
use reqwest::{Method, header::CONTENT_TYPE};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::{
    Account, ApiKey, Candidate, Cause, Failure, Found, Known, Media, Segment, Services, Status,
    Submission, http,
};
use crate::{
    channel::{Board, Channel, Reminders, Slots, State, Stored},
    delivery::Attempt,
    time::{from_iso, to_iso, unix_now},
};

pub struct Buffer<'a> {
    pub services: &'a Services,
    pub key: ApiKey,
}

pub const ACCOUNT: &str = "query Account {
  account {
    organizations {
      id
      name
      limits {
        scheduledPosts
      }
    }
  }
}";

/// Also asks which posts are scheduled, to count the free slots.
pub const CHANNELS: &str = "query Channels($organization: OrganizationId!) {
  channels(input: { organizationId: $organization }) {
    id
    name
    displayName
    service
    type
    isDisconnected
    isLocked
    isQueuePaused
    hasActiveMemberDevice
    metadata {
      ... on InstagramMetadata {
        defaultToReminders
      }
      ... on TiktokMetadata {
        defaultToReminders
      }
      ... on YoutubeMetadata {
        defaultToReminders
      }
      ... on PinterestMetadata {
        boards {
          serviceId
          name
        }
      }
      ... on MastodonMetadata {
        maxCharacters
      }
      ... on TwitterMetadata {
        subscriptionType
      }
    }
  }
  scheduled: posts(first: 100, input: { organizationId: $organization, filter: { status: [scheduled] } }) {
    edges {
      node {
        channelId
      }
    }
    pageInfo {
      hasNextPage
    }
  }
}";

pub const CREATE_POST: &str = "mutation CreatePost($input: CreatePostInput!) {
  createPost(input: $input) {
    __typename
    ... on PostActionSuccess {
      post {
        id
      }
    }
    ... on MutationError {
      message
    }
  }
}";

pub const DELETE_POST: &str = "mutation DeletePost($id: PostId!) {
  deletePost(input: { id: $id }) {
    __typename
    ... on DeletePostSuccess {
      id
    }
    ... on MutationError {
      message
    }
  }
}";

/// What was created on a channel since a time, the oldest first. So a post that Piggy sent is on this page,
/// no matter how many there are by now.
pub const CREATED_POSTS: &str =
    "query CreatedPosts($organization: OrganizationId!, $channel: ChannelId!, $since: DateTime!) {
  posts(
    first: 100
    input: {
      organizationId: $organization
      filter: { channelIds: [$channel], createdAt: { start: $since } }
      sort: [{ field: createdAt, direction: asc }]
    }
  ) {
    edges {
      node {
        id
        text
        dueAt
        createdAt
        sharedNow
        via
      }
    }
    pageInfo {
      hasNextPage
    }
  }
}";

/// Buffer allows 30 aliases in a query.
const POSTS_PER_QUERY: usize = 30;
/// How far back to look for a post, in seconds. The clocks of Piggy and Buffer can be different.
const LOOK_BACK: i64 = 24 * 60 * 60;
/// In seconds.
const SAME_MOMENT: i64 = 15 * 60;
const PERMISSIONS: &str = "account:read, posts:read, posts:write and assets:write";

/// One query for all posts, because each request counts.
pub fn statuses_query(posts: usize) -> String {
    let variables: Vec<String> = (0..posts).map(|n| format!("$p{n}: PostId!")).collect();
    let posts: String = (0..posts)
        .map(|n| format!("  p{n}: post(input: {{ id: $p{n} }}) {{\n    ...Status\n  }}\n"))
        .collect();
    format!(
        "query Statuses({}) {{\n{posts}}}\nfragment Status on Post {{
  status
  dueAt
  sentAt
  externalLink
  error {{
    message
  }}
}}",
        variables.join(", ")
    )
}

#[derive(Deserialize)]
struct Answer<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    path: Vec<Value>,
    #[serde(default)]
    extensions: Extensions,
}

#[derive(Default, Deserialize)]
struct Extensions {
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountData {
    account: RemoteAccount,
}

#[derive(Deserialize)]
struct RemoteAccount {
    organizations: Vec<Organization>,
}

#[derive(Deserialize)]
struct Organization {
    id: String,
    name: String,
    limits: OrganizationLimits,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrganizationLimits {
    scheduled_posts: u32,
}

#[derive(Deserialize)]
struct ChannelsData {
    channels: Vec<RemoteChannel>,
    scheduled: Page<ScheduledPost>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteChannel {
    id: String,
    name: String,
    display_name: Option<String>,
    service: String,
    r#type: String,
    is_disconnected: bool,
    is_locked: bool,
    is_queue_paused: bool,
    has_active_member_device: bool,
    metadata: Option<Metadata>,
}

/// The fields of all platforms together.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    default_to_reminders: Option<bool>,
    boards: Option<Vec<RemoteBoard>>,
    max_characters: Option<u32>,
    subscription_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteBoard {
    service_id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    edges: Option<Vec<Edge<T>>>,
    page_info: PageInfo,
}

#[derive(Deserialize)]
struct Edge<T> {
    node: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScheduledPost {
    channel_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreatedPost {
    id: String,
    #[serde(default)]
    text: String,
    due_at: Option<String>,
    created_at: Option<String>,
    shared_now: bool,
    via: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemotePost {
    status: String,
    due_at: Option<String>,
    sent_at: Option<String>,
    external_link: Option<String>,
    error: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    message: String,
}

/// What a mutation answers: the thing it changed, or an error of one of many types.
#[derive(Deserialize)]
struct Outcome {
    #[serde(rename = "__typename")]
    r#type: String,
    post: Option<Created>,
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

impl<T> Page<T> {
    fn nodes(self) -> impl Iterator<Item = T> {
        self.edges.into_iter().flatten().map(|edge| edge.node)
    }
}

impl Buffer<'_> {
    /// Costs one request, and one more for each organization.
    pub async fn account(&self) -> Result<Account, Failure> {
        let data: AccountData = self.query(ACCOUNT, json!({})).await?;
        let mut channels = Vec::new();
        let mut names = Vec::new();
        for organization in data.account.organizations {
            let variables = json!({ "organization": organization.id });
            let data: ChannelsData = self.query(CHANNELS, variables).await?;
            let is_all = !data.scheduled.page_info.has_next_page;
            let mut used: HashMap<String, u32> = HashMap::new();
            for post in data.scheduled.nodes() {
                *used.entry(post.channel_id).or_default() += 1;
            }
            for channel in data.channels {
                // Nobody needs to see how much is left of thousands.
                let slots = is_all.then(|| Slots {
                    limit: organization.limits.scheduled_posts,
                    used: used.get(&channel.id).copied().unwrap_or_default(),
                });
                channels.extend(channel.store(&organization.id, slots));
            }
            names.push(organization.name);
        }
        Ok(Account {
            name: (!names.is_empty()).then(|| names.join(", ")),
            channels,
        })
    }

    pub async fn create(&self, submission: &Submission) -> Result<String, Failure> {
        let variables = json!({ "input": input(submission) });
        let data: HashMap<String, Outcome> = self.query(CREATE_POST, variables).await?;
        let outcome = data.into_values().next();
        match outcome {
            Some(Outcome {
                post: Some(post), ..
            }) => Ok(post.id),
            outcome => Err(refused(outcome)),
        }
    }

    pub async fn delete(&self, id: &str) -> Result<(), Failure> {
        let data: HashMap<String, Outcome> = self.query(DELETE_POST, json!({ "id": id })).await?;
        let outcome = data.into_values().next();
        match outcome {
            Some(outcome) if outcome.r#type == "DeletePostSuccess" => Ok(()),
            outcome => Err(refused(outcome)),
        }
    }

    /// Costs one request for 30 posts, and one more if some of them are missing.
    pub async fn statuses(&self, posts: &[Known]) -> Result<Vec<Status>, Failure> {
        let mut statuses = HashMap::new();
        for posts in posts.chunks(POSTS_PER_QUERY) {
            let mut ids: Vec<&str> = posts.iter().map(|post| &*post.id).collect();
            while !ids.is_empty() {
                let found = self.found(&ids).await?;
                match found {
                    Ok(found) => {
                        statuses.extend(ids.into_iter().zip(found));
                        break;
                    }
                    // One missing post hides the others, so ask again without it.
                    Err(missing) => ids.retain(|id| !missing.contains(id)),
                }
            }
        }
        let status = |post: &Known| statuses.remove(&*post.id).unwrap_or(Status::Missing);
        Ok(posts.iter().map(status).collect())
    }

    /// The inner error has the ids that do not exist.
    async fn found<'a>(
        &self,
        ids: &[&'a str],
    ) -> Result<Result<Vec<Status>, HashSet<&'a str>>, Failure> {
        let variables = ids.iter().enumerate();
        let variables: Map<String, Value> = variables
            .map(|(n, id)| (format!("p{n}"), (*id).into()))
            .collect();
        let answer: Answer<HashMap<String, RemotePost>> = self
            .send(&statuses_query(ids.len()), variables.into())
            .await?;
        if let Some(mut found) = answer.data {
            let statuses = (0..ids.len()).filter_map(|n| found.remove(&format!("p{n}")));
            let statuses: Vec<Status> = statuses.map(RemotePost::status).collect();
            if statuses.len() == ids.len() {
                return Ok(Ok(statuses));
            }
        }
        let missing = answer
            .errors
            .iter()
            .filter(|e| e.extensions.code == "NOT_FOUND");
        let missing: HashSet<&str> = missing
            .filter_map(|error| {
                let name = error.path.first()?.as_str()?;
                ids.get(name.strip_prefix('p')?.parse::<usize>().ok()?)
                    .copied()
            })
            .collect();
        if missing.is_empty() {
            return Err(failure(&answer.errors));
        }
        Ok(Err(missing))
    }

    pub async fn candidates(&self, channel: &Stored, attempt: &Attempt) -> Result<Found, Failure> {
        #[derive(Deserialize)]
        struct Data {
            posts: Page<CreatedPost>,
        }
        let variables = json!({
            "organization": channel.organization,
            "channel": channel.remote_id,
            "since": to_iso(attempt.submitted_at - LOOK_BACK),
        });
        let data: Data = self.query(CREATED_POSTS, variables).await?;
        let near = |date: &Option<String>, time: i64, distance| {
            let date = date.as_deref().and_then(from_iso);
            date.is_some_and(|date| (date - time).abs() <= distance)
        };
        let is_all = !data.posts.page_info.has_next_page;
        let posts = data.posts.nodes().filter(|post| post.via == "api");
        let candidates = posts.map(|post| Candidate {
            same_time: match attempt.due_at {
                Some(due_at) => !post.shared_now && near(&post.due_at, due_at, 60),
                None => {
                    post.shared_now && near(&post.created_at, attempt.submitted_at, SAME_MOMENT)
                }
            },
            id: post.id,
            text: post.text,
            fits: true,
        });
        Ok(Found {
            posts: candidates.collect(),
            is_all,
        })
    }

    /// Asks for something that is all there or not at all.
    async fn query<T: DeserializeOwned>(
        &self,
        document: &str,
        variables: Value,
    ) -> Result<T, Failure> {
        let answer: Answer<T> = self.send(document, variables).await?;
        // There can be warnings next to the data.
        answer.data.ok_or_else(|| failure(&answer.errors))
    }

    async fn send<T: DeserializeOwned>(
        &self,
        document: &str,
        variables: Value,
    ) -> Result<Answer<T>, Failure> {
        self.services.check_limit(Service::Buffer)?;
        let options = &self.services.options;
        let body = json!({ "query": document, "variables": variables }).to_string();
        let request = self
            .request(Method::POST, options.buffer_api.clone())
            .await?;
        let request = request
            .timeout(options.answer_timeout)
            .header(CONTENT_TYPE, "application/json")
            .body(body);
        let answer = http::send(Service::Buffer, "API key", &[&self.key], request).await;
        self.services.note_limit(Service::Buffer, &answer);
        let answer = answer?;
        // An answer that lacks a field is no answer. If it was an error, that is what is in `errors`.
        let json: Answer<Value> =
            serde_json::from_value(answer.json(Service::Buffer)?).map_err(|_| nonsense())?;
        let data = json.data.filter(|data| !data.is_null());
        let data = data.map(serde_json::from_value).transpose();
        // Such a status says that nothing was done, whatever the code means.
        if answer.status.is_client_error() && failure(&json.errors).cause == Cause::Unclear {
            let reason = json
                .errors
                .first()
                .map(|error| http::shorten(&error.message));
            let reason = reason.or_else(|| answer.reason());
            let reason = reason.unwrap_or_else(|| answer.status.to_string());
            return Err(Failure::refused(format!("Buffer refused this: {reason}")));
        }
        match data {
            Ok(data) => Ok(Answer {
                data,
                errors: json.errors,
            }),
            Err(_) if !json.errors.is_empty() => Ok(Answer {
                data: None,
                errors: json.errors,
            }),
            Err(_) => Err(nonsense()),
        }
    }

    async fn request(
        &self,
        method: Method,
        url: url::Url,
    ) -> Result<reqwest::RequestBuilder, Failure> {
        let http = &self.services.http;
        http.request(method, url, "Bearer ", &self.key).await
    }
}

fn nonsense() -> Failure {
    Failure::unclear("Buffer gave an answer that makes no sense.")
}

/// <https://developers.buffer.com/guides/error-handling.md#error-codes>
fn failure(errors: &[GraphqlError]) -> Failure {
    let Some(error) = errors.first() else {
        return nonsense();
    };
    let reason = http::shorten(&error.message);
    match &*error.extensions.code {
        "UNAUTHORIZED" => Failure::unauthorized(Service::Buffer, "API key"),
        "FORBIDDEN" | "INSUFFICIENT_SCOPE" => missing_permission(),
        "RATE_LIMIT_EXCEEDED" => Failure::limited(Service::Buffer, unix_now() + 60),
        "BAD_USER_INPUT" | "NOT_FOUND" => {
            Failure::refused(format!("Buffer refused this: {reason}"))
        }
        // Also a timeout behind its API, after which the post can still be there.
        _ => Failure::unclear(format!("Buffer had a problem: {reason}")),
    }
}

fn missing_permission() -> Failure {
    Failure::refused(format!(
        "The API key lacks a permission. Create a new key in Buffer with {PERMISSIONS}, and enter it in the settings of Piggy."
    ))
}

/// The errors of a mutation that say for sure that nothing happened.
fn refused(outcome: Option<Outcome>) -> Failure {
    let Some(Outcome {
        r#type, message, ..
    }) = outcome
    else {
        return nonsense();
    };
    let reason = http::shorten(&message);
    match &*r#type {
        "InvalidInputError" | "LimitReachedError" | "NotFoundError" | "UnauthorizedError"
        | "VoidMutationError" => Failure::refused(format!("Buffer refused this: {reason}")),
        _ => Failure::unclear(format!("Buffer had a problem: {reason}")),
    }
}

impl RemoteChannel {
    /// `None` if the API cannot publish to it.
    fn store(self, organization: &str, slots: Option<Slots>) -> Option<Stored> {
        let rules = piggy_rules::find(Service::Buffer, &self.service);
        if rules.is_none() && ["startPage", "whatsapp"].contains(&&*self.service) {
            return None;
        }
        let metadata = self.metadata.unwrap_or_default();
        let reminders = match (&*self.service, &*self.r#type) {
            // The API of the network does not let anybody publish there.
            ("instagram", "profile") | ("facebook", "group") => Reminders::Always,
            ("instagram" | "tiktok" | "youtube", _) => Reminders::Choice,
            _ => Reminders::Never,
        };
        let has_paid_plan = metadata
            .subscription_type
            .is_some_and(|plan| !plan.is_empty() && !plan.eq_ignore_ascii_case("none"));
        let paid_limit = rules
            .filter(|_| has_paid_plan)
            .and_then(|rules| rules.paid_text_limit);
        let (state, note) = if self.is_locked {
            let note = "Buffer has locked this channel, because your plan is for fewer channels.";
            (State::Reconnect, Some(note))
        } else if self.is_disconnected {
            let note = "Buffer has lost access to this channel. Connect it again in Buffer.";
            (State::Reconnect, Some(note))
        } else if self.is_queue_paused {
            let note = "This channel is paused in Buffer, so nothing is published until you resume it there.";
            (State::Ready, Some(note))
        } else if reminders != Reminders::Never && !self.has_active_member_device {
            let note =
                "Buffer cannot send you reminders, because nobody is signed in to its phone app.";
            (State::Ready, Some(note))
        } else {
            (State::Ready, None)
        };
        let name = self.display_name.filter(|name| !name.trim().is_empty());
        let handle = self.name.trim_start_matches('@').to_owned();
        Some(Stored {
            remote_id: self.id,
            organization: Some(organization.to_owned()),
            channel: Channel {
                service: Service::Buffer,
                platform: self.service,
                handle: (name.is_some() && name.as_ref() != Some(&handle)).then(|| handle.clone()),
                name: name.unwrap_or(handle),
                kind: Some(self.r#type),
                state,
                note: note.map(Into::into),
                text_limit: metadata.max_characters.or(paid_limit),
                reminders,
                default_reminder: metadata
                    .default_to_reminders
                    .unwrap_or(reminders == Reminders::Always),
                slots,
                boards: metadata.boards.map(|boards| {
                    let boards = boards.into_iter();
                    boards
                        .map(|board| Board {
                            id: board.service_id,
                            name: board.name,
                        })
                        .collect()
                }),
                schema: None,
                tools: Vec::new(),
                defaults: Map::new(),
            },
        })
    }
}

impl RemotePost {
    fn status(self) -> Status {
        let time = |date: Option<String>| date.as_deref().and_then(from_iso);
        match &*self.status {
            "scheduled" => Status::Waiting {
                due_at: time(self.due_at),
            },
            "sent" => Status::Published {
                at: time(self.sent_at),
                url: self.external_link.filter(|url| !url.is_empty()),
                problem: None,
            },
            "error" => {
                let reason = self.error.map(|error| http::shorten(&error.message));
                Status::Failed(match reason.filter(|reason| !reason.is_empty()) {
                    Some(reason) => format!("Buffer could not publish it: {reason}"),
                    None => "Buffer could not publish it.".into(),
                })
            }
            "draft" | "needs_approval" => Status::Failed(
                "It is only a draft in Buffer now, so it will not be published.".into(),
            ),
            // `sending`, or something new.
            _ => Status::Publishing,
        }
    }
}

/// <https://developers.buffer.com/types/CreatePostInput.md>
fn input(submission: &Submission) -> Value {
    let Submission {
        channel,
        segments,
        settings,
        ..
    } = submission;
    let (first, is_thread) = match &segments[..] {
        [first, rest @ ..] => (segment(first), !rest.is_empty()),
        [] => (json!({}), false),
    };
    let mut metadata = settings.clone();
    // Only the segments say what is in a thread.
    metadata.remove("thread");
    if is_thread {
        // The first post has to be here again.
        let thread: Vec<Value> = segments.iter().map(segment).collect();
        metadata.insert("thread".into(), thread.into());
    }
    let mut input = json!({
        "channelId": channel.remote_id,
        "schedulingType": if submission.reminder { "notification" } else { "automatic" },
        "text": first["text"],
        "assets": first["assets"],
    });
    match submission.due_at {
        Some(due_at) => {
            input["mode"] = "customScheduled".into();
            input["dueAt"] = to_iso(due_at).into();
        }
        None => input["mode"] = "shareNow".into(),
    }
    if !metadata.is_empty() {
        let network = match &*channel.channel.platform {
            "googlebusiness" => "google",
            platform => platform,
        };
        input["metadata"] = json!({ network: metadata });
    }
    input
}

fn segment(segment: &Segment) -> Value {
    let assets: Vec<Value> = segment.media.iter().map(asset).collect();
    json!({ "text": segment.text, "assets": assets })
}

fn asset(media: &Media) -> Value {
    let id = &media.file.id;
    if media.is_video {
        json!({ "video": { "id": id } })
    } else if media.alt_text.trim().is_empty() {
        json!({ "image": { "id": id } })
    } else {
        json!({ "image": { "id": id, "metadata": { "altText": media.alt_text } } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::File;
    use crate::{id::Id, services::RemoteFile};

    #[test]
    fn a_thread_has_its_first_post_twice() {
        let remote = json!({
            "id": "t1", "name": "bakery", "displayName": null, "service": "twitter", "type": "profile",
            "isDisconnected": false, "isLocked": false, "isQueuePaused": false,
            "hasActiveMemberDevice": true, "metadata": null,
        });
        let remote: RemoteChannel = serde_json::from_value(remote).unwrap();
        let media = |id: &str, is_video, alt_text: &str| Media {
            file: RemoteFile {
                id: id.into(),
                ..RemoteFile::default()
            },
            local: File::default(),
            is_video,
            alt_text: alt_text.into(),
        };
        let segment = |text: &str, media| Segment {
            text: text.into(),
            media,
        };
        let settings = json!({ "retweet": { "id": "20" } });
        let mut submission = Submission {
            post: Id::new(),
            key: Id::new(),
            version: 0,
            channel: remote.store("org", None).unwrap(),
            segments: vec![
                segment(
                    "One",
                    vec![media("1", false, "A loaf"), media("2", false, " ")],
                ),
                segment("Two", vec![media("3", true, "")]),
            ],
            settings: settings.as_object().unwrap().clone(),
            reminder: true,
            due_at: Some(1_900_000_000),
            until: 1_900_003_600,
            parts: Vec::new(),
            draft: None,
        };
        let first = json!([
            { "image": { "id": "1", "metadata": { "altText": "A loaf" } } },
            { "image": { "id": "2" } },
        ]);
        let thread = json!([
            { "text": "One", "assets": first },
            { "text": "Two", "assets": [{ "video": { "id": "3" } }] },
        ]);
        assert_eq!(
            input(&submission),
            json!({
                "channelId": "t1", "schedulingType": "notification", "mode": "customScheduled",
                "dueAt": "2030-03-17T17:46:40.000Z", "text": "One", "assets": first,
                "metadata": { "twitter": { "retweet": { "id": "20" }, "thread": thread } },
            })
        );

        // The settings cannot say that there is more.
        submission.segments.pop();
        let more = json!([{ "text": "One" }, { "text": "Hidden" }]);
        submission.settings.insert("thread".into(), more);
        assert_eq!(
            input(&submission)["metadata"],
            json!({ "twitter": settings })
        );
        submission.settings.clear();
        submission.channel.channel.platform = "googlebusiness".into();
        assert_eq!(input(&submission).get("metadata"), None);
        submission.settings.insert("type".into(), "offer".into());
        assert_eq!(
            input(&submission)["metadata"],
            json!({ "google": { "type": "offer" } })
        );
    }
}
