//! Checks a post against the rules of its channel.

use std::collections::BTreeSet;
use std::ops::Range;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
#[cfg(target_arch = "wasm32")]
use tsify::Tsify;

use crate::catalog::{ANY_MEDIA, find, unknown};
use crate::count::{Counting, TextCount, byte_length, count, grapheme_length};
use crate::links::scheme_length;
use crate::people::names;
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
    #[serde(default, deserialize_with = "or_default")]
    pub reminder: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Segment {
    /// Plain text. If the service wants HTML, as Postiz does, whoever sends the post escapes it.
    pub text: String,
    #[serde(default, deserialize_with = "or_default")]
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
    #[serde(default, deserialize_with = "or_default")]
    pub alt_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Report {
    /// One for each segment.
    pub counts: Vec<TextCount>,
    pub problems: Vec<Problem>,
}

/// `undefined` in JavaScript, and `null` in JSON, are the same as leaving the field out.
fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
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
    /// Warning: the text names somebody who is not in the address book, or it is code that looks like that.
    UnknownPerson,
    /// Warning: the service will drop the text.
    TextIgnored,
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
    /// Warning: the network has no alt texts.
    AltTextIgnored,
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
    let mut checker = Checker::new(post);
    if find(post.service, &post.platform).is_none() {
        checker.warn(
            Code::UnknownPlatform,
            format!(
                "Piggy does not know the rules of {} yet, so it cannot check everything.",
                post.platform
            ),
        );
    }
    let counts = checker.segments();
    checker.alt_texts();
    checker.settings();
    checker.manual_notes();
    Report {
        counts,
        problems: checker.problems,
    }
}

pub(crate) struct Checker<'a> {
    post: &'a Post,
    rules: Rules,
    /// The platform, as the user knows it.
    name: &'a str,
    problems: Vec<Problem>,
}

/// What a rule can depend on, besides the settings of the post.
#[derive(Clone, Copy, Default)]
pub(crate) struct Context<'a> {
    segment: usize,
    media: &'a [Media],
    /// The object that holds the setting being checked.
    parent: Option<&'a Value>,
}

impl<'a> Checker<'a> {
    pub fn new(post: &'a Post) -> Self {
        let known = find(post.service, &post.platform);
        Self {
            post,
            rules: known.copied().unwrap_or_else(|| unknown(post.service)),
            name: known.map_or(&post.platform, |rules| rules.platform.name),
            problems: Vec::new(),
        }
    }

    fn segments(&mut self) -> Vec<TextCount> {
        let segments = &self.post.segments;
        if segments.is_empty() {
            self.segment_error(0, Code::Empty, "Write something or add media.".into());
        }
        let replies = self.pick(self.rules.replies, Context::default());
        if segments.len() > 1 && replies == Some(Replies::Unsupported) {
            let message = format!(
                "{} does not accept a thread here. Move the text into the first post, or remove the other posts.",
                self.name
            );
            self.segment_error(1, Code::RepliesUnsupported, message);
        }
        let mut counts = Vec::new();
        for (index, segment) in segments.iter().enumerate() {
            let limit = self.text_limit(index, &segment.media);
            let count = self.count(segment, limit);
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

    /// Counts the text of a post, together with the setting that counts as text.
    fn count(&self, segment: &Segment, limit: Option<u32>) -> TextCount {
        let setting = self.rules.counted_setting;
        let setting = setting.and_then(|name| self.post.settings.get(name)?.as_str());
        let more = setting.map_or(0, |setting| match setting.trim() {
            "" => 0,
            _ => grapheme_length(setting),
        });
        let left = limit.map(|limit| limit.saturating_sub(more));
        let counting = self
            .rules
            .caption_counting
            .filter(|_| !segment.media.is_empty())
            .unwrap_or(self.rules.counting);
        let count = count(&segment.text, counting, left);
        TextCount {
            used: count.used + more,
            limit,
            ..count
        }
    }

    fn text_limit(&self, segment: usize, media: &[Media]) -> Option<u32> {
        let context = Context {
            segment,
            media,
            ..Context::default()
        };
        let rules = self.rules;
        let reported = self.post.reported_limit.filter(|limit| *limit > 0);
        let limit = match self.pick(rules.special_text_limits, context) {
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
            let message = format!(
                "This text is {excess} over the limit of {} on {name}.",
                grouped(limit)
            );
            self.segment_error(index, Code::TextTooLong, message);
        } else if let Some(limit) = self.rules.max_text_bytes {
            let used = byte_length(&segment.text, self.rules.counting);
            if used > limit {
                let message = format!(
                    "This text needs {} bytes, and {name} takes at most {}. Emoji and accents need more than other letters.",
                    grouped(used),
                    grouped(limit)
                );
                self.segment_error(index, Code::TextTooLong, message);
            }
        }
        if segment.text.trim().is_empty() {
            let required = self.rules.text_required;
            if self.applies(&required, Context::default()) {
                let mut settings = self.rules.settings.iter();
                let reason = settings
                    .find(|setting| matches!(required, When::Set(path) if path == setting.path));
                let message = match reason {
                    Some(setting) => format!(
                        "With a {}, {name} needs text. Write a description.",
                        setting.label
                    ),
                    None => format!("{name} needs text. Write a description."),
                };
                self.segment_error(index, Code::TextMissing, message);
            } else if segment.media.is_empty() && self.media_rule(index, &[]).min == 0 {
                self.segment_error(index, Code::Empty, "Write something or add media.".into());
            }
        }
        if let Some(forbidden) = self.pick(self.rules.forbidden_text, Context::default())
            && segment.text.contains(|c| forbidden.contains(c))
        {
            let message = format!("On {name}, the text cannot contain {}.", either(forbidden));
            self.segment_error(index, Code::TextForbiddenCharacters, message);
        }
        if let Some(start) = self.rules.forbidden_start
            && segment.text.trim_start().starts_with(start)
        {
            let message = format!(
                "On {name}, the text cannot start with {start}, because that means something else there."
            );
            self.segment_error(index, Code::TextForbiddenCharacters, message);
        }
        let unknown: BTreeSet<&str> = names(&segment.text).map(|(_, name)| name).collect();
        for name in unknown {
            let message = format!(
                "Nobody in your address book is called “{name}”, so @{{{name}}} goes out as it is."
            );
            self.warn(Code::UnknownPerson, message).segment = Some(index);
        }
        if index == 0
            && !segment.text.trim().is_empty()
            && self.applies(&self.rules.text_ignored, Context::default())
        {
            let message = format!("{name} will not show the text of this post.");
            self.warn(Code::TextIgnored, message).segment = Some(index);
        }
    }

    fn media_rule(&self, segment: usize, media: &[Media]) -> MediaRule {
        let context = Context {
            segment,
            media,
            ..Context::default()
        };
        let rule = self.pick(self.rules.media, context).unwrap_or(ANY_MEDIA);
        MediaRule {
            min: if segment == 0 { rule.min } else { 0 },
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
        let sizes = segment.media.iter().map(|media| media.bytes);
        if let Some(max) = rule.max_bytes
            // What is wrong with a single file comes below.
            && sizes.clone().all(|bytes| bytes <= max)
            && sizes.sum::<u64>() > max
        {
            error(
                Code::MediaTooLarge,
                format!(
                    "These files are too large together for {name}. The limit for one post is {} MB.",
                    max / 1024 / 1024
                ),
            );
        }
        for (media_index, media) in segment.media.iter().enumerate() {
            let max = match media.kind() {
                Kind::Image => rule.max_images,
                Kind::Video => rule.max_videos,
                Kind::Document => rule.max_documents,
            };
            if max == Some(0) || rule.max == Some(0) {
                // The user has to remove it anyway.
                continue;
            }
            for (code, message) in self.file(media, &rule) {
                self.segment_error(index, code, message).media = Some(media_index);
            }
        }
    }

    /// Says it once, because nothing is wrong with the images.
    fn alt_texts(&mut self) {
        let mut files = self.post.segments.iter().flat_map(|post| &post.media);
        let has_some = files.any(|file| !file.alt_text.trim().is_empty());
        if self.rules.alt_text_limit == Some(0) && has_some {
            let message = if self.rules.service == Service::Postiz {
                format!(
                    "Postiz leaves out the alt texts of this post on {}.",
                    self.name
                )
            } else {
                format!(
                    "{} has no alt texts, so nobody there gets to see the ones of this post.",
                    self.name
                )
            };
            self.warn(Code::AltTextIgnored, message);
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
                let files = match format_name(&media.mime) {
                    Some(format) => format!("{format} files"),
                    None => "Files of this type".into(),
                };
                let mut message = format!("{files} cannot be posted to {name}.");
                if let Some(accepted) = accepted.and_then(|mime| format_name(mime)) {
                    message += &format!(" Convert this one to {accepted}.");
                }
                problems.push((Code::MediaFormat, message));
            }
            Some(files) if media.bytes > files.max_bytes => problems.push((
                Code::MediaTooLarge,
                format!(
                    "This file is too large for {name}. The limit is {} MB.",
                    megabytes(files.max_bytes)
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
        if let (Some(width), Some(height)) = (media.width, media.height)
            && media.kind() == Kind::Image
        {
            let (short, long) = (width.min(height), width.max(height));
            let sides = rule
                .max_sides
                .filter(|max| short.saturating_add(long) > *max);
            let ratio = rule
                .max_ratio
                .filter(|max| long > short.saturating_mul(*max));
            let pixels = rule
                .max_pixels
                .filter(|max| u64::from(width) * u64::from(height) > *max);
            let limit = match (sides, ratio, pixels) {
                (Some(max), ..) => {
                    format!("whose width and height are at most {max} pixels together")
                }
                (_, Some(max), _) => {
                    format!("whose longer side is at most {max} times as long as the other one")
                }
                (.., Some(max)) => format!("with at most {} megapixels", max / 1_000_000),
                _ => String::new(),
            };
            if !limit.is_empty() {
                problems.push((
                    Code::MediaDimensions,
                    format!(
                        "This image is {width}×{height} pixels. {name} only accepts images {limit}."
                    ),
                ));
            }
        }
        if let Some(limit) = self.rules.alt_text_limit.filter(|limit| *limit > 0)
            && media.kind() == Kind::Image
        {
            let used = count(&media.alt_text, Counting::Utf16, None).used;
            if used > limit {
                problems.push((
                    Code::AltTextTooLong,
                    format!(
                        "This alt text is {} over the limit of {} on {name}.",
                        plural(used - limit, "character"),
                        grouped(limit)
                    ),
                ));
            }
        }
        problems
    }

    /// The fields that the catalog has for the settings of this post, and what their conditions
    /// depend on.
    pub fn fields(&self) -> Vec<(&'static Setting, Field<'a>, Context<'a>)> {
        let post = self.post;
        let media = post.segments.first().map_or(&[][..], |first| &first.media);
        let mut found = Vec::new();
        for setting in self.rules.settings {
            for field in fields(&post.settings, setting.path) {
                let context = Context {
                    media,
                    parent: field.parent,
                    ..Context::default()
                };
                found.push((setting, field, context));
            }
        }
        found
    }

    fn settings(&mut self) {
        for (setting, field, context) in self.fields() {
            let applies = |when| self.applies(when, context);
            if !applies(&setting.used) {
                continue;
            }
            let filled = |value: &&Value| {
                // A list has no optional items.
                !is_empty(value)
                    || (setting.can_be_blank() && value.is_string())
                    || setting.path.ends_with("[]")
            };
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
                Some(value) => self.setting(setting, value, field.parent).or_else(|| {
                    (applies(&setting.ignored) && is_set(value)).then(|| {
                        (
                            Code::SettingIgnored,
                            format!(
                                "{} will ignore the {} of this post.",
                                self.name, setting.label
                            ),
                        )
                    })
                }),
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
                Service::Buffer | Service::Direct => self.rules.counting,
                Service::Postiz => Counting::CodePoints,
            };
            count(value.as_str().unwrap_or_default(), counting, None).used
        };
        let invalid = |message: String| Some((Code::SettingInvalid, message));
        if let Some(expected) = setting.check.wrong_type(value) {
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
                let used = if setting.ignore_spaces {
                    text.chars().filter(|c| !c.is_whitespace()).count() as u32
                } else {
                    length(value)
                };
                if used < min || (min > 0 && is_empty(value)) {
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
                        "The {label} is {} over the limit of {} on {}.",
                        plural(used - max, "character"),
                        grouped(max),
                        self.name
                    ),
                ))
            }
            Check::Word { max } => {
                let used = length(value);
                if !text.chars().all(char::is_alphanumeric) {
                    return invalid(format!(
                        "The {label} \"{text}\" can only have letters and digits on {}.",
                        self.name
                    ));
                }
                (used > max).then(|| {
                    (
                        Code::SettingTooLong,
                        format!(
                            "The {label} \"{text}\" is {} over the limit of {max} on {}.",
                            plural(used - max, "character"),
                            self.name
                        ),
                    )
                })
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
                            "{} accepts at most {} characters in all the {label} together. Remove {}.",
                            self.name,
                            grouped(max),
                            grouped(used - max)
                        ),
                    )
                })
            }
            Check::Object(keys) => {
                let is_missing = |key: &&&str| value.get(**key).is_none_or(Value::is_null);
                let missing: Vec<_> = keys.iter().filter(is_missing).copied().collect();
                if missing.is_empty() {
                    return None;
                }
                invalid(format!(
                    "Choose the {label} again. It has no {}.",
                    missing.join(", ")
                ))
            }
            Check::Date if !is_date(text) => invalid(format!(
                "The {label} must be a real date that looks like 2026-03-10."
            )),
            Check::DateTime | Check::After(_) if !is_date_time(text) => invalid(format!(
                "The {label} must be a real date with a time and a time zone, such as 2026-03-10T15:00:00Z."
            )),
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
            Check::OneOf(_)
            | Check::Url
            | Check::UrlWithNumber(_)
            | Check::Date
            | Check::DateTime => None,
        }
    }

    fn manual_notes(&mut self) {
        if self.post.reminder && !self.rules.reminders {
            let message = format!(
                "{} cannot remind you to publish on {}. Let it publish the post by itself.",
                self.rules.service, self.name
            );
            self.error(Code::ReminderUnsupported, message);
            return;
        }
        let mut cases = self.rules.manual_notes.iter();
        if let Some((when, message)) =
            cases.find(|(when, _)| self.applies(when, Context::default()))
        {
            let problem = self.warn(Code::ManualPublish, (*message).into());
            if let When::Is(setting, _) = when {
                problem.setting = Some((*setting).into());
            }
        }
    }

    /// The first case that applies.
    fn pick<T: Copy>(&self, cases: &[(When, T)], context: Context) -> Option<T> {
        cases
            .iter()
            .find(|(when, _)| self.applies(when, context))
            .map(|(_, value)| *value)
    }

    pub fn applies(&self, when: &When, context: Context) -> bool {
        let Context {
            segment,
            media,
            parent,
        } = context;
        let has = |kind| media.iter().any(|media| media.kind() == kind);
        let values = |path| lookup(&self.post.settings, parent, path);
        match when {
            When::Never => false,
            When::Always => true,
            When::Set(path) => values(path).into_iter().any(is_set),
            When::True(path) => values(path).contains(&&Value::Bool(true)),
            When::Is(path, expected) => values(path)
                .into_iter()
                .filter_map(Value::as_str)
                .any(|value| expected.contains(&value)),
            When::HasMedia => !media.is_empty(),
            When::HasVideo => has(Kind::Video),
            When::HasDocument => has(Kind::Document),
            When::TextOver(limit) => {
                let text = self
                    .post
                    .segments
                    .first()
                    .map_or("", |segment| &segment.text);
                count(text, self.rules.counting, None).used > *limit
            }
            When::Automatic => !self.post.reminder,
            When::FirstPost => segment == 0,
            When::Not(when) => !self.applies(when, context),
            When::All(all) => all.iter().all(|when| self.applies(when, context)),
            When::Any(any) => any.iter().any(|when| self.applies(when, context)),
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

/// Some networks count a megabyte as 1,000,000 bytes, and others as 1024 × 1024.
fn megabytes(bytes: u64) -> u64 {
    if bytes.is_multiple_of(1_000_000) {
        bytes / 1_000_000
    } else {
        bytes / 1024 / 1024
    }
}

/// `PNG` for `image/png`. Some types have no name that people know.
fn format_name(mime: &str) -> Option<String> {
    let name = mime.rsplit('/').next()?.trim_start_matches("x-");
    let name = name.split('+').next()?;
    (!name.is_empty() && !name.contains('.')).then(|| name.to_uppercase())
}

pub(crate) struct Field<'a> {
    pub path: String,
    pub value: Option<&'a Value>,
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

pub(crate) fn is_empty(value: &Value) -> bool {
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

/// Every 0 in the shape stands for a digit.
fn has_shape(text: &str, shape: &str) -> bool {
    let is_right = |(char, shape): (u8, u8)| match shape {
        b'0' => char.is_ascii_digit(),
        _ => char == shape,
    };
    text.len() == shape.len() && text.bytes().zip(shape.bytes()).all(is_right)
}

fn is_date(text: &str) -> bool {
    if !has_shape(text, "0000-00-00") {
        return false;
    }
    let number = |range: Range<usize>| text[range].parse::<u32>().unwrap_or(0);
    let year = number(0..4);
    let is_leap_year =
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match number(5..7) {
        2 if is_leap_year => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    // Browsers do not show a year such as 0026.
    year >= 1000 && (1..=days).contains(&number(8..10))
}

fn is_time(text: &str) -> bool {
    (has_shape(text, "00:00") || has_shape(text, "00:00:00"))
        && &text[..2] < "24"
        && text.split(':').all(|part| part < "60")
}

fn is_date_time(text: &str) -> bool {
    let Some((date, time)) = text.split_once('T') else {
        return false;
    };
    let zone = time.find(['Z', '+', '-']).unwrap_or(time.len());
    let (time, zone) = time.split_at(zone);
    let (time, fraction) = time.split_once('.').unwrap_or((time, "0"));
    is_date(date)
        && is_time(time)
        && !fraction.is_empty()
        && fraction.bytes().all(|char| char.is_ascii_digit())
        && (zone == "Z"
            || zone
                .strip_prefix(['+', '-'])
                .is_some_and(|zone| has_shape(zone, "00:00") && is_time(zone)))
}

/// Compares two dates as text, which works for dates such as `2026-03-10T15:00:00Z`, with or
/// without milliseconds, if both are in the same time zone. The rest is left to the service.
fn is_after(end: &Value, start: &Value) -> bool {
    let parts = |date: &Value| {
        let date = date.as_str()?;
        let time = date.find('T')?;
        let (local, zone) = date.split_at(time + date[time..].find(['Z', '+', '-'])?);
        let (seconds, fraction) = local.split_once('.').unwrap_or((local, ""));
        // Zeros at the end can be left out.
        let time = [
            seconds.trim_end_matches(":00"),
            fraction.trim_end_matches('0'),
        ];
        Some((zone.to_owned(), time.map(String::from)))
    };
    match (parts(end), parts(start)) {
        (Some((end_zone, end)), Some((start_zone, start))) if end_zone == start_zone => end > start,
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
        format!("{} {}s", grouped(amount), thing.replace(" or ", "s or "))
    }
}

/// `1,736`, as the counter in the browser shows it.
fn grouped(number: u32) -> String {
    let digits = number.to_string();
    let groups: Vec<_> = digits.as_bytes().rchunks(3).rev().collect();
    String::from_utf8_lossy(&groups.join(&b',')).into_owned()
}

/// `< or >`.
fn either(characters: &str) -> String {
    let characters: Vec<_> = characters.chars().map(String::from).collect();
    characters.join(" or ")
}
