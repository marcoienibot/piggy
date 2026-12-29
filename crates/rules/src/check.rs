//! Checks a post against the rules of its channel.

use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(target_arch = "wasm32")]
use tsify::Tsify;

use crate::catalog::{ANY_MEDIA, find, unknown};
use crate::count::{Counting, TextCount, count};
use crate::links::scheme_length;
use crate::rules::{Check, MediaRule, Replies, Rules, Service, Setting, When};

/// A post as one channel will get it.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Post {
    pub service: Service,
    /// The name that the service uses for the platform, such as `twitter` or `wrapcast`.
    pub platform: String,
    /// The post, followed by the rest of the thread.
    pub segments: Vec<Segment>,
    /// The platform settings, as the service expects them. See [`crate::catalog`].
    #[serde(default)]
    #[cfg_attr(target_arch = "wasm32", tsify(type = "Record<string, unknown>"))]
    pub settings: Value,
    /// The text limit that the service reported for this channel. It replaces the built-in one,
    /// unless it is 0. Buffer reports a subscription instead of a number for X: send
    /// [`Rules::paid_text_limit`] if there is one.
    #[serde(default)]
    pub reported_limit: Option<u32>,
    /// The service reminds a person to publish the post, instead of publishing it.
    #[serde(default)]
    pub reminder: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Segment {
    /// Plain text. If the service wants HTML, as Postiz does, whoever sends the post escapes it.
    pub text: String,
    #[serde(default)]
    pub media: Vec<Media>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Media {
    pub mime: String,
    pub bytes: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub alt_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Report {
    /// One for each segment.
    pub counts: Vec<TextCount>,
    pub problems: Vec<Problem>,
}

/// If it does not say where it is, it is about the whole post.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Problem {
    pub severity: Severity,
    pub code: Code,
    /// For the user.
    pub message: String,
    /// The index of the segment with the problem.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segment: Option<usize>,
    /// The index of the media in the segment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<usize>,
    /// The setting with the problem, such as `subreddit.0.value.title`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setting: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The post cannot be published.
    Error,
    Warning,
}

/// What is wrong. These names are stable, unlike the messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// No text and no media.
    Empty,
    TextMissing,
    TextTooLong,
    TextForbiddenCharacters,
    RepliesUnsupported,
    MediaMissing,
    MediaTooMany,
    /// This kind of media, or any media, cannot be used here.
    MediaUnsupported,
    MediaMixed,
    MediaFormat,
    MediaTooLarge,
    MediaDimensions,
    AltTextTooLong,
    SettingMissing,
    SettingInvalid,
    SettingTooShort,
    SettingTooLong,
    /// The setting cannot be used with this post.
    SettingRejected,
    /// Warning: the network will drop the setting.
    SettingIgnored,
    /// The service cannot remind a person to publish on this platform.
    ReminderUnsupported,
    /// Warning: a person has to publish the post.
    ManualPublish,
    /// Warning: the platform is not in the catalog.
    UnknownPlatform,
}

/// Counts the text of a post and finds everything that is wrong with it.
pub fn check(post: &Post) -> Report {
    let known = find(post.service, &post.platform);
    let fallback = unknown(post.service);
    let mut checker = Checker {
        post,
        rules: known.unwrap_or(&fallback),
        name: known.map_or(&post.platform, |rules| rules.platform.name),
        problems: Vec::new(),
    };
    if known.is_none() {
        checker.warn(
            Code::UnknownPlatform,
            format!(
                "Piggy does not know the rules of {} yet, so it cannot check everything.",
                post.platform
            ),
        );
    }
    let counts = checker.segments();
    checker.settings();
    checker.manual();
    Report {
        counts,
        problems: checker.problems,
    }
}

struct Checker<'a> {
    post: &'a Post,
    rules: &'a Rules,
    /// The platform, as the user knows it.
    name: &'a str,
    problems: Vec<Problem>,
}

impl Checker<'_> {
    fn segments(&mut self) -> Vec<TextCount> {
        let segments = &self.post.segments;
        if segments.is_empty() {
            self.segment_error(0, Code::Empty, "Write something or add media.".into());
        }
        let replies = self.pick(self.rules.replies, &[]);
        if segments.len() > 1 && replies == Some(Replies::Unsupported) {
            let message = format!(
                "{} does not accept a thread here. Move the text into the first post, or remove the other posts.",
                self.name
            );
            self.segment_error(1, Code::RepliesUnsupported, message);
        }
        let mut counts = Vec::new();
        for (index, segment) in segments.iter().enumerate() {
            let limit = self.text_limit(&segment.media);
            let count = count(&segment.text, self.rules.counting, limit);
            counts.push(count);
            match replies {
                // The user has to remove it anyway.
                Some(Replies::Unsupported) if index > 0 => {}
                Some(Replies::TextOnly) if index > 0 => {
                    self.text(index, segment, count);
                    if !segment.media.is_empty() {
                        let message = format!(
                            "On {}, only the first post can have media. Remove it from this one.",
                            self.name
                        );
                        self.segment_error(index, Code::MediaUnsupported, message);
                    }
                }
                _ => {
                    self.text(index, segment, count);
                    self.media(index, segment);
                }
            }
        }
        counts
    }

    fn text_limit(&self, media: &[Media]) -> Option<u32> {
        let rules = self.rules;
        let reported = self.post.reported_limit.filter(|limit| *limit > 0);
        let limit = match self.pick(rules.special_text_limits, media) {
            Some(special) if Some(special) < rules.text_limit => {
                special.min(reported.unwrap_or(special))
            }
            Some(special) => special,
            None => reported.or(rules.text_limit)?,
        };
        Some(limit.min(rules.max_text_limit.unwrap_or(limit)))
    }

    fn text(&mut self, index: usize, segment: &Segment, count: TextCount) {
        let name = self.name;
        if let Some(limit) = count.limit
            && count.used > limit
        {
            let excess = plural(count.used - limit, "character");
            let message = format!("This text is {excess} over the limit of {limit} on {name}.");
            self.segment_error(index, Code::TextTooLong, message);
        }
        if segment.text.trim().is_empty() {
            if self.rules.text_required {
                let message = format!("{name} needs text. Write a description.");
                self.segment_error(index, Code::TextMissing, message);
            } else if segment.media.is_empty() && self.media_rule(index, &[]).min == 0 {
                self.segment_error(index, Code::Empty, "Write something or add media.".into());
            }
        }
        if let Some(forbidden) = self.pick(self.rules.forbidden_text, &segment.media)
            && segment.text.contains(|c| forbidden.contains(c))
        {
            let message = format!("On {name}, the text cannot contain {}.", either(forbidden));
            self.segment_error(index, Code::TextForbiddenCharacters, message);
        }
    }

    fn media_rule(&self, index: usize, media: &[Media]) -> MediaRule {
        let rule = self.pick(self.rules.media, media).unwrap_or(ANY_MEDIA);
        MediaRule {
            min: if index == 0 { rule.min } else { 0 },
            ..rule
        }
    }

    fn media(&mut self, index: usize, segment: &Segment) {
        let name = self.name;
        let rule = self.media_rule(index, &segment.media);
        let amount = |kind| {
            let media = segment.media.iter();
            media.filter(|media| media.kind() == kind).count() as u32
        };
        let images = amount(Kind::Image);
        let videos = amount(Kind::Video);
        let mut error = |code, message: String| {
            let message = if rule.hint.is_empty() {
                message
            } else {
                format!("{message} {}", rule.hint)
            };
            self.segment_error(index, code, message);
        };

        if images + videos < rule.min {
            let kind = match (rule.max_images, rule.max_videos) {
                (Some(0), _) => "video",
                (_, Some(0)) => "image",
                _ => "image or video",
            };
            let needed = plural(rule.min, kind);
            error(
                Code::MediaMissing,
                format!("{name} needs at least {needed} here."),
            );
        }
        let mut kinds = [
            (images, rule.max_images, "image"),
            (videos, rule.max_videos, "video"),
            (amount(Kind::Document), rule.max_documents, "document"),
            (0, rule.max, "attachment"),
        ];
        // The user has to remove the rest anyway.
        kinds[3].0 = kinds[..3]
            .iter()
            .map(|(used, max, _)| (*used).min(max.unwrap_or(*used)))
            .sum();
        for (used, max, kind) in kinds {
            match max {
                Some(0) if used > 0 => error(
                    Code::MediaUnsupported,
                    format!("{name} does not accept {kind}s here. Remove {used}."),
                ),
                Some(max) if used > max => error(
                    Code::MediaTooMany,
                    format!(
                        "{name} accepts at most {} here. Remove {}.",
                        plural(max, kind),
                        used - max
                    ),
                ),
                _ => {}
            }
        }
        if !rule.mixed && images > 0 && videos > 0 {
            error(
                Code::MediaMixed,
                format!("{name} does not accept images and videos together. Keep only one kind."),
            );
        }
        for (media_index, media) in segment.media.iter().enumerate() {
            if media.kind() == Kind::Document && rule.max_documents == Some(0) {
                // The user has to remove it anyway.
                continue;
            }
            for (code, message) in self.file(media, &rule) {
                self.segment_error(index, code, message).media = Some(media_index);
            }
        }
    }

    fn file(&self, media: &Media, rule: &MediaRule) -> Vec<(Code, String)> {
        let name = self.name;
        let mut problems = Vec::new();
        match self
            .rules
            .files
            .iter()
            .find(|files| files.mimes.contains(&&*media.mime))
        {
            None => {
                let accepted = self
                    .rules
                    .files
                    .iter()
                    .flat_map(|files| files.mimes)
                    .find(|mime| kind(mime) == media.kind());
                let mut message = format!(
                    "{} files cannot be posted to {name}.",
                    format_name(&media.mime)
                );
                if let Some(accepted) = accepted {
                    message += &format!(" Convert this one to {}.", format_name(accepted));
                }
                problems.push((Code::MediaFormat, message));
            }
            Some(files) if media.bytes > files.max_bytes => problems.push((
                Code::MediaTooLarge,
                format!(
                    "This file is too large for {name}. The limit is {} MB.",
                    files.max_bytes / 1024 / 1024
                ),
            )),
            Some(_) => {}
        }
        if let (Some(width), Some(height)) = (media.width, media.height)
            && !rule.dimensions.is_empty()
            && !rule.dimensions.contains(&(width, height))
        {
            let sizes: Vec<_> = rule
                .dimensions
                .iter()
                .map(|(width, height)| format!("{width}×{height}"))
                .collect();
            problems.push((
                Code::MediaDimensions,
                format!(
                    "This image is {width}×{height} pixels. {name} only accepts {}.",
                    sizes.join(" or ")
                ),
            ));
        }
        if let Some(limit) = self.rules.alt_text_limit
            && media.kind() == Kind::Image
        {
            let used = count(&media.alt_text, Counting::Utf16, None).used;
            if used > limit {
                problems.push((
                    Code::AltTextTooLong,
                    format!(
                        "This alt text is {} over the limit of {limit} on {name}.",
                        plural(used - limit, "character")
                    ),
                ));
            }
        }
        problems
    }

    fn settings(&mut self) {
        let media = self
            .post
            .segments
            .first()
            .map_or(&[][..], |segment| &segment.media);
        for setting in self.rules.settings {
            for field in fields(&self.post.settings, setting.path) {
                let applies = |when| self.applies(when, media, field.parent);
                let can_be_blank = matches!(setting.check, Check::Text { min: 0, .. });
                let filled =
                    |value: &&Value| !is_empty(value) || (can_be_blank && value.is_string());
                let problem = match field.value.filter(filled) {
                    None => applies(&setting.required).then(|| {
                        (
                            Code::SettingMissing,
                            format!(
                                "Set the {}. This is required on {}.",
                                setting.label, self.name
                            ),
                        )
                    }),
                    Some(value) if applies(&setting.rejected) && is_set(value) => Some((
                        Code::SettingRejected,
                        format!(
                            "Remove the {}. {} does not support that on this kind of post.",
                            setting.label, self.name
                        ),
                    )),
                    Some(value) if applies(&setting.ignored) && is_set(value) => Some((
                        Code::SettingIgnored,
                        format!(
                            "{} will ignore the {} of this post.",
                            self.name, setting.label
                        ),
                    )),
                    Some(_)
                        if !matches!(setting.required, When::Never)
                            && !applies(&setting.required) =>
                    {
                        None
                    }
                    Some(value) => self.setting(setting, value, field.parent),
                };
                if let Some((code, message)) = problem {
                    let problem = if code == Code::SettingIgnored {
                        self.warn(code, message)
                    } else {
                        self.error(code, message)
                    };
                    problem.setting = Some(field.path);
                }
            }
        }
    }

    fn setting(
        &self,
        setting: &Setting,
        value: &Value,
        parent: Option<&Value>,
    ) -> Option<(Code, String)> {
        let label = setting.label;
        let length = |value: &Value| {
            // Postiz checks settings with class-validator, which counts code points.
            let counting = match self.rules.service {
                Service::Buffer => self.rules.counting,
                Service::Postiz => Counting::CodePoints,
            };
            count(value.as_str().unwrap_or_default(), counting, None).used
        };
        let invalid = |message: String| Some((Code::SettingInvalid, message));
        let (is_right_type, expected) = match setting.check {
            Check::Any => (true, ""),
            Check::Boolean => (value.is_boolean(), "true or false"),
            Check::Number => (value.is_number(), "a number"),
            Check::List { .. } | Check::MaxTotal(..) => (value.is_array(), "a list"),
            _ => (value.is_string(), "text"),
        };
        if !is_right_type {
            return invalid(format!("The {label} must be {expected}."));
        }
        let text = value.as_str().unwrap_or_default();
        let items = value.as_array().map_or(&[][..], Vec::as_slice);
        match setting.check {
            Check::Any | Check::Boolean | Check::Number => None,
            Check::Text {
                min,
                max,
                forbidden,
            } => {
                let used = length(value);
                if used < min {
                    return Some((
                        Code::SettingTooShort,
                        format!(
                            "The {label} needs at least {} on {}.",
                            plural(min, "character"),
                            self.name
                        ),
                    ));
                }
                if text.contains(|c| forbidden.contains(c)) {
                    return invalid(format!(
                        "The {label} cannot contain {} on {}.",
                        either(forbidden),
                        self.name
                    ));
                }
                let max = max.filter(|max| used > *max)?;
                Some((
                    Code::SettingTooLong,
                    format!(
                        "The {label} is {} over the limit of {max} on {}.",
                        plural(used - max, "character"),
                        self.name
                    ),
                ))
            }
            Check::OneOf(values) if !values.contains(&text) => invalid(format!(
                "The {label} must be one of these: {}.",
                values.join(", ")
            )),
            Check::Url if !is_url(text) => invalid(format!(
                "The {label} must be a full address, such as https://example.com."
            )),
            Check::UrlWithNumber(start)
                if !text.strip_prefix(start).is_some_and(|number| {
                    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
                }) =>
            {
                invalid(format!("The {label} must look like {start}123."))
            }
            Check::List { max } => {
                let max = max.filter(|max| items.len() > *max as usize)?;
                Some((
                    Code::SettingTooLong,
                    format!(
                        "{} accepts at most {max} {label}. Remove {}.",
                        self.name,
                        items.len() - max as usize
                    ),
                ))
            }
            Check::MaxTotal(key, max) => {
                let used: u32 = items
                    .iter()
                    .filter_map(|item| item.get(key))
                    .map(length)
                    .sum();
                (used > max).then(|| {
                    (
                        Code::SettingTooLong,
                        format!(
                            "{} accepts at most {max} characters in all the {label} together. Remove {}.",
                            self.name,
                            used - max
                        ),
                    )
                })
            }
            Check::After(path) => {
                let is_after = lookup(&self.post.settings, parent, path)
                    .iter()
                    .all(|start| is_after(value, start));
                if is_after {
                    None
                } else {
                    invalid(format!("The {label} must be later than the start."))
                }
            }
            Check::OneOf(_) | Check::Url | Check::UrlWithNumber(_) => None,
        }
    }

    fn manual(&mut self) {
        if self.post.reminder && !self.rules.reminders {
            let message = format!(
                "{:?} cannot remind you to publish on {}. Let it publish the post by itself.",
                self.rules.service, self.name
            );
            self.error(Code::ReminderUnsupported, message);
            return;
        }
        let mut cases = self.rules.manual.iter();
        if let Some((when, message)) = cases.find(|(when, _)| self.applies(when, &[], None)) {
            let problem = self.warn(Code::ManualPublish, (*message).into());
            if let When::Is(setting, _) = when {
                problem.setting = Some((*setting).into());
            }
        }
    }

    /// The first case that applies.
    fn pick<T: Copy>(&self, cases: &[(When, T)], media: &[Media]) -> Option<T> {
        cases
            .iter()
            .find(|(when, _)| self.applies(when, media, None))
            .map(|(_, value)| *value)
    }

    /// `parent` is the object that holds the setting being checked.
    fn applies(&self, when: &When, media: &[Media], parent: Option<&Value>) -> bool {
        let has = |kind| media.iter().any(|media| media.kind() == kind);
        let values = |path| lookup(&self.post.settings, parent, path);
        match when {
            When::Never => false,
            When::Always => true,
            When::Set(path) => values(path).into_iter().any(is_set),
            When::Is(path, expected) => values(path)
                .into_iter()
                .filter_map(Value::as_str)
                .any(|value| expected.contains(&value)),
            When::HasMedia => !media.is_empty(),
            When::HasVideo => has(Kind::Video),
            When::HasDocument => has(Kind::Document),
            When::Automatic => !self.post.reminder,
            When::Not(when) => !self.applies(when, media, parent),
            When::All(all) => all.iter().all(|when| self.applies(when, media, parent)),
        }
    }

    fn segment_error(&mut self, segment: usize, code: Code, message: String) -> &mut Problem {
        let problem = self.error(code, message);
        problem.segment = Some(segment);
        problem
    }

    fn error(&mut self, code: Code, message: String) -> &mut Problem {
        self.push(Severity::Error, code, message)
    }

    fn warn(&mut self, code: Code, message: String) -> &mut Problem {
        self.push(Severity::Warning, code, message)
    }

    fn push(&mut self, severity: Severity, code: Code, message: String) -> &mut Problem {
        self.problems.push_mut(Problem {
            severity,
            code,
            message,
            segment: None,
            media: None,
            setting: None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Image,
    Video,
    Document,
}

impl Media {
    fn kind(&self) -> Kind {
        kind(&self.mime)
    }
}

fn kind(mime: &str) -> Kind {
    match mime.split('/').next() {
        Some("image") => Kind::Image,
        Some("video") => Kind::Video,
        _ => Kind::Document,
    }
}

/// `PNG` for `image/png`.
fn format_name(mime: &str) -> String {
    let name = mime.rsplit('/').next().unwrap_or(mime);
    if name.is_empty() {
        return "Unknown".into();
    }
    name.trim_start_matches("x-").to_uppercase()
}

struct Field<'a> {
    path: String,
    value: Option<&'a Value>,
    /// The object that holds the field.
    parent: Option<&'a Value>,
}

/// The fields that a path such as `subreddit[].value.title` stands for, even if they are missing.
fn fields<'a>(settings: &'a Value, path: &str) -> Vec<Field<'a>> {
    let mut found = vec![Field {
        path: String::new(),
        value: Some(settings),
        parent: None,
    }];
    for key in path.split('.') {
        let name = key.trim_end_matches("[]");
        found = found
            .into_iter()
            .flat_map(|Field { path, value, .. }| {
                let path = if path.is_empty() {
                    name.to_owned()
                } else {
                    format!("{path}.{name}")
                };
                let child = value.and_then(|value| value.get(name));
                if name == key {
                    return vec![Field {
                        path,
                        value: child,
                        parent: value,
                    }];
                }
                let items = child
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate();
                items
                    .map(|(index, item)| Field {
                        path: format!("{path}.{index}"),
                        value: Some(item),
                        parent: child,
                    })
                    .collect()
            })
            .collect();
    }
    found
}

/// The values at a path of the settings, or at a path of `parent` if it starts with a dot.
fn lookup<'a>(settings: &'a Value, parent: Option<&'a Value>, path: &str) -> Vec<&'a Value> {
    match path.strip_prefix('.') {
        Some("") => parent.into_iter().collect(),
        Some(key) => parent
            .and_then(|parent| parent.get(key))
            .into_iter()
            .collect(),
        None => fields(settings, path)
            .into_iter()
            .filter_map(|field| field.value)
            .collect(),
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

fn is_set(value: &Value) -> bool {
    !is_empty(value) && *value != Value::Bool(false)
}

/// Compares two dates as text, which works for UTC dates such as `2026-03-10T15:00:00Z`, with or
/// without milliseconds. Any other format is left to the service.
fn is_after(end: &Value, start: &Value) -> bool {
    let utc = |date: &Value| {
        let date = date.as_str()?.strip_suffix('Z')?;
        let (seconds, fraction) = date.split_once('.').unwrap_or((date, ""));
        Some((
            seconds.to_owned(),
            fraction.trim_end_matches('0').to_owned(),
        ))
    };
    match (utc(end), utc(start)) {
        (Some(end), Some(start)) => end > start,
        _ => true,
    }
}

fn is_url(text: &str) -> bool {
    let address = &text[scheme_length(text)..];
    address.len() < text.len()
        && address.starts_with(char::is_alphanumeric)
        && !address.contains(char::is_whitespace)
}

/// `1 image or video`, `2 images or videos`.
fn plural(amount: u32, thing: &str) -> String {
    if amount == 1 {
        format!("1 {thing}")
    } else {
        format!("{amount} {}s", thing.replace(" or ", "s or "))
    }
}

/// `< or >`.
fn either(characters: &str) -> String {
    let characters: Vec<_> = characters.chars().map(String::from).collect();
    characters.join(" or ")
}
