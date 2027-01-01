//! The vocabulary that the catalog is written in.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(target_arch = "wasm32")]
use tsify::Tsify;

use crate::count::Counting;

/// Who publishes the post.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Buffer,
    Postiz,
    /// Piggy itself, with an account of the network. Or the user by hand, see [`Rules::is_manual`].
    Direct,
}

/// The name that the user knows. If Piggy publishes by itself, most messages name the network instead.
impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Buffer => "Buffer",
            Self::Postiz => "Postiz",
            Self::Direct => "Piggy",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Platform {
    pub id: &'static str,
    pub name: &'static str,
    /// Other names the services use for it.
    pub aliases: &'static [&'static str],
}

/// What one service accepts for one platform.
#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Rules {
    pub service: Service,
    pub platform: Platform,
    pub counting: Counting,
    /// How to count the text of a post with media, if it differs from an ordinary post.
    pub caption_counting: Option<Counting>,
    /// The limit of an ordinary post. A limit reported by the service replaces it.
    pub text_limit: Option<u32>,
    /// The limit of a paid account, for services that report the plan and not the number.
    pub paid_text_limit: Option<u32>,
    /// The service never accepts more than this, whatever limit it reports.
    pub max_text_limit: Option<u32>,
    /// Limits of special kinds of post. A reported limit is about ordinary posts, so it never
    /// raises them. It lowers them only if they are lower than `text_limit` themselves.
    pub special_text_limits: Cases<u32>,
    /// How many bytes the text of a post can have in UTF-8, as it is sent.
    pub max_text_bytes: Option<u32>,
    /// A setting with text that counts in every post of a thread, one for each character.
    pub counted_setting: Option<&'static str>,
    /// Media alone is not enough.
    pub text_required: When,
    /// The service drops the text without an error.
    pub text_ignored: When,
    /// Characters that the text cannot contain.
    pub forbidden_text: Cases<&'static str>,
    /// What the text cannot start with, because it means something else there.
    pub forbidden_start: Option<&'static str>,
    /// What can follow the first post. Anything, if no case applies.
    pub replies: Cases<Replies>,
    /// Anything, if no case applies.
    pub media: Cases<MediaRule>,
    pub files: &'static [FileType],
    /// For images only. 0 if nobody there gets to see alt texts.
    pub alt_text_limit: Option<u32>,
    pub settings: &'static [Setting],
    /// The service can remind a person to publish the post.
    pub reminders: bool,
    /// When a person has to publish the post, and how to tell them.
    pub manual_notes: Cases<&'static str>,
    /// Piggy can look there for a post that got no clear answer. Otherwise only the user can.
    pub shows_posts: bool,
}

impl Rules {
    /// The user publishes every post there by hand, and nothing else can. Piggy only tells them when.
    pub fn is_manual(&self) -> bool {
        self.service == Service::Direct && self.reminders
    }
}

/// The first case that applies wins.
#[cfg_attr(target_arch = "wasm32", tsify::declare)]
pub type Cases<T> = &'static [(When, T)];

/// A condition on the post.
#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
#[serde(rename_all = "snake_case")]
pub enum When {
    Never,
    Always,
    /// The setting is filled in, and is not `false`. See [`Setting::path`] for paths. A path
    /// that starts with a dot is relative to the object that holds the setting being checked.
    Set(&'static str),
    /// The setting is `true`.
    True(&'static str),
    /// The setting has one of these values.
    Is(&'static str, &'static [&'static str]),
    HasMedia,
    HasVideo,
    HasDocument,
    /// The text of the first post has more characters than this.
    TextOver(u32),
    /// The service publishes the post by itself, instead of reminding a person to do it.
    Automatic,
    /// The rule is for the first post, and not for its replies.
    FirstPost,
    Not(&'static When),
    All(&'static [When]),
    Any(&'static [When]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
#[serde(rename_all = "snake_case")]
pub enum Replies {
    Unsupported,
    TextOnly,
}

/// What can be attached to one post of a thread. `None` means that no limit is documented.
#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct MediaRule {
    /// Images and videos needed. For the first post only.
    pub min: u32,
    pub max: Option<u32>,
    pub max_images: Option<u32>,
    pub max_videos: Option<u32>,
    pub max_documents: Option<u32>,
    /// Images and videos can be together.
    pub mixed: bool,
    /// The only accepted sizes in pixels (width, height). Empty means any.
    pub dimensions: &'static [(u32, u32)],
    /// The width and the height of an image together, in pixels.
    pub max_sides: Option<u32>,
    /// How many times longer than the other one a side of an image can be.
    pub max_ratio: Option<u32>,
    /// The width of an image times its height.
    pub max_pixels: Option<u64>,
    /// All files of the post together, if the network gets them in one request.
    pub max_bytes: Option<u64>,
    /// Explains the rule to the user, if it needs explaining.
    pub hint: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct FileType {
    pub mimes: &'static [&'static str],
    pub max_bytes: u64,
}

/// A field of the settings. The others are passed on without checks.
#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Setting {
    /// Such as `detailsEvent.title`. `subreddit[].value.title` is the title in every item.
    pub path: &'static str,
    /// Completes the sentence "Set the ...".
    pub label: &'static str,
    pub check: Check,
    /// Whitespace does not count towards the length of this text.
    pub ignore_spaces: bool,
    /// When the setting means something. The rest of the time it is not checked, because a form can
    /// keep what the user wrote before they changed the type of post.
    pub used: When,
    pub required: When,
    /// The service refuses the post if this is filled in.
    pub rejected: When,
    /// The network drops this without an error.
    pub ignored: When,
}

/// What a setting has to look like, if it is filled in.
#[derive(Clone, Copy, Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
#[serde(rename_all = "snake_case")]
pub enum Check {
    Any,
    Boolean,
    Number,
    /// Only blank if `min` is 0.
    Text {
        min: u32,
        max: Option<u32>,
        forbidden: &'static str,
    },
    /// Only letters and digits, and at most this many.
    Word {
        max: u32,
    },
    OneOf(&'static [&'static str]),
    /// A full web address.
    Url,
    /// This address, followed by a number.
    UrlWithNumber(&'static str),
    List {
        max: Option<u32>,
    },
    /// The combined length of this field in every item of a list.
    MaxTotal(&'static str, u32),
    /// Something that the user picks, such as a tag or a song, with the fields that it must have.
    /// The service checks what is in them.
    Object(&'static [&'static str]),
    /// A day, such as `2026-03-10`.
    Date,
    /// With a time zone, such as `2026-03-10T15:00:00Z`.
    DateTime,
    /// A `DateTime` that is later than another one.
    After(&'static str),
}

impl Check {
    /// What the value has to be, if it is something else.
    pub fn wrong_type(&self, value: &Value) -> Option<&'static str> {
        let (is_right, expected) = match self {
            Self::Any => (true, ""),
            Self::Boolean => (value.is_boolean(), "true or false"),
            Self::Number => (value.is_number(), "a number"),
            Self::List { .. } | Self::MaxTotal(..) => (value.is_array(), "a list"),
            Self::Object(_) => (value.is_object(), "an object"),
            _ => (value.is_string(), "text"),
        };
        (!is_right).then_some(expected)
    }
}

impl Setting {
    pub(crate) const fn required(path: &'static str, label: &'static str, check: Check) -> Self {
        Self::required_if(When::Always, path, label, check)
    }

    pub(crate) const fn optional(path: &'static str, label: &'static str, check: Check) -> Self {
        Self::required_if(When::Never, path, label, check)
    }

    pub(crate) const fn required_if(
        required: When,
        path: &'static str,
        label: &'static str,
        check: Check,
    ) -> Self {
        Self {
            path,
            label,
            check,
            ignore_spaces: false,
            used: When::Always,
            required,
            rejected: When::Never,
            ignored: When::Never,
        }
    }

    /// The setting belongs to one kind of post, which cannot be without it.
    pub(crate) const fn only_if(
        used: When,
        path: &'static str,
        label: &'static str,
        check: Check,
    ) -> Self {
        Self {
            used,
            ..Self::required(path, label, check)
        }
    }

    /// The setting belongs to one kind of post, which can be without it.
    pub(crate) const fn optional_if(
        used: When,
        path: &'static str,
        label: &'static str,
        check: Check,
    ) -> Self {
        Self {
            used,
            ..Self::optional(path, label, check)
        }
    }

    pub(crate) const fn rejected_if(self, rejected: When) -> Self {
        Self { rejected, ..self }
    }

    pub(crate) const fn ignored_if(self, ignored: When) -> Self {
        Self { ignored, ..self }
    }

    pub(crate) fn can_be_blank(&self) -> bool {
        matches!(self.check, Check::Text { min: 0, .. })
    }
}
