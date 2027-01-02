//! What Buffer, Postiz and the networks that Piggy publishes to by itself accept for each platform.
//! This is the only place in Piggy that knows it.
//!
//! Only rules that the services document are here. A rule that is missing from their docs is
//! missing here too, and the service has the last word.
//!
//! - Buffer: <https://developers.buffer.com/guides/character-limits.md>, and the `metadata` types
//!   in <https://developers.buffer.com/reference.md>. Settings are the fields of
//!   `metadata.<network>`, without `thread`.
//! - Postiz: <https://docs.postiz.com/general/platforms/overview>, and one page per platform in
//!   `https://docs.postiz.com/public-api/providers/<identifier>`. Settings are the `settings`
//!   object, without `__type`.
//! - Direct accounts: the docs of the network itself. Piggy chose the names of the settings.
//! - Manual channels: what a person can do in the app of the network, by its help pages. They are
//!   direct ones with `reminders`.

use crate::count::Counting::{self, *};
use crate::rules::Service::{Buffer, Direct, Postiz};
use crate::rules::When::*;
use crate::rules::{
    Cases, Check, FileType, MediaRule, Platform, Replies, Rules, Service, Setting, When,
};

/// The rules of a platform, by any name that a service uses for it, such as `twitter` or
/// `wrapcast`. `None` if the service cannot publish to it, or if Piggy does not know it yet.
pub fn find(service: Service, identifier: &str) -> Option<&'static Rules> {
    CATALOG.iter().find(|rules| {
        let Platform { id, aliases, .. } = rules.platform;
        rules.service == service && (id == identifier || aliases.contains(&identifier))
    })
}

const fn platform(id: &'static str, name: &'static str) -> Platform {
    Platform {
        id,
        name,
        aliases: &[],
    }
}

const BLUESKY: Platform = platform("bluesky", "Bluesky");
const DEVTO: Platform = platform("devto", "Dev.to");
const FACEBOOK: Platform = platform("facebook", "Facebook");
const GOOGLE: Platform = Platform {
    id: "gmb",
    name: "Google Business Profile",
    aliases: &["googlebusiness"],
};
const INSTAGRAM: Platform = platform("instagram", "Instagram");
const LINKEDIN: Platform = platform("linkedin", "LinkedIn");
const MASTODON: Platform = platform("mastodon", "Mastodon");
const PINTEREST: Platform = platform("pinterest", "Pinterest");
const TELEGRAM: Platform = platform("telegram", "Telegram");
const DISCORD: Platform = platform("discord", "Discord");
const THREADS: Platform = platform("threads", "Threads");
const TIKTOK: Platform = platform("tiktok", "TikTok");
const WORDPRESS: Platform = platform("wordpress", "WordPress");
const X: Platform = Platform {
    id: "x",
    name: "X",
    aliases: &["twitter"],
};
const YOUTUBE: Platform = platform("youtube", "YouTube");

const MB: u64 = 1024 * 1024;

/// <https://developers.buffer.com/guides/hosting-media.md#supported-files>
const BUFFER_FILES: &[FileType] = &[
    FileType {
        mimes: &[
            "image/jpeg",
            "image/png",
            "image/webp",
            "image/heic",
            "image/heif",
            "image/avif",
        ],
        max_bytes: 40 * MB,
    },
    FileType {
        mimes: &["image/gif"],
        max_bytes: 15 * MB,
    },
    FileType {
        mimes: &[
            "video/mp4",
            "video/quicktime",
            "video/x-m4v",
            "video/x-msvideo",
            "video/webm",
        ],
        max_bytes: 1024 * MB,
    },
    FileType {
        mimes: &["application/pdf"],
        max_bytes: 100 * MB,
    },
];

/// <https://docs.postiz.com/general/media-library#limits>
const POSTIZ_IMAGES: FileType = FileType {
    mimes: &[
        "image/jpeg",
        "image/png",
        "image/gif",
        "image/webp",
        "image/avif",
        "image/bmp",
        "image/tiff",
    ],
    max_bytes: 10 * MB,
};
const POSTIZ_FILES: &[FileType] = &[
    POSTIZ_IMAGES,
    FileType {
        mimes: &["video/mp4"],
        max_bytes: 1024 * MB,
    },
];

pub(crate) const ANY_MEDIA: MediaRule = MediaRule {
    min: 0,
    max: None,
    max_images: None,
    max_videos: None,
    max_documents: None,
    mixed: true,
    dimensions: &[],
    max_sides: None,
    max_ratio: None,
    max_pixels: None,
    max_bytes: None,
    hint: "",
};
const ONE_IMAGE_OR_VIDEO: MediaRule = MediaRule {
    min: 1,
    max: Some(1),
    max_documents: Some(0),
    ..ANY_MEDIA
};
const ONE_VIDEO: MediaRule = MediaRule {
    max_images: Some(0),
    ..ONE_IMAGE_OR_VIDEO
};
const UP_TO_ONE_IMAGE: MediaRule = MediaRule {
    max_images: Some(1),
    max_videos: Some(0),
    max_documents: Some(0),
    ..ANY_MEDIA
};
const IMAGES_OR_ONE_VIDEO: MediaRule = MediaRule {
    max_videos: Some(1),
    max_documents: Some(0),
    mixed: false,
    ..ANY_MEDIA
};
const UP_TO_4_IMAGES_OR_ONE_VIDEO: MediaRule = MediaRule {
    max_images: Some(4),
    ..IMAGES_OR_ONE_VIDEO
};
const UP_TO_10_IMAGES_OR_ONE_VIDEO: MediaRule = MediaRule {
    max_images: Some(10),
    ..IMAGES_OR_ONE_VIDEO
};
/// For Postiz, this follows its code: it drops the media and still says that the post is published.
/// Images can still be a cover image or a link in the text.
const TEXT_ONLY: Cases<MediaRule> = &[(
    Always,
    MediaRule {
        max: Some(0),
        hint: "Postiz would only publish the text.",
        ..ANY_MEDIA
    },
)];
const AT_LEAST_ONE: MediaRule = MediaRule {
    min: 1,
    ..ANY_MEDIA
};

// For Postiz, these follow its code: it drops what does not work in a reply, or all replies, and
// still says that the post is published.
const NO_REPLIES: Cases<Replies> = &[(Always, Replies::Unsupported)];
const TEXT_REPLIES: Cases<Replies> = &[(Always, Replies::TextOnly)];

const NOT_EMPTY: Check = text(1);
const URL: Check = Check::Url;
const LIST: Check = Check::List { max: None };

const fn text(min: u32) -> Check {
    Check::Text {
        min,
        max: None,
        forbidden: "",
    }
}

const fn up_to(max: u32) -> Check {
    between(0, max)
}

const fn between(min: u32, max: u32) -> Check {
    Check::Text {
        min,
        max: Some(max),
        forbidden: "",
    }
}

/// `linkAttachment` and media exclude each other.
/// <https://developers.buffer.com/types/CreatePostInput.md>
const LINK_ATTACHMENT: Setting =
    Setting::optional("linkAttachment", "link preview", Check::Object(&[])).rejected_if(HasMedia);
const LINK_ATTACHMENT_URL: Setting = Setting::only_if(
    All(&[Set("linkAttachment"), Not(&HasMedia)]),
    "linkAttachment.url",
    "address of the link preview",
    URL,
);

/// What Piggy assumes about a platform that is not in the catalog.
pub(crate) const fn unknown(service: Service) -> Rules {
    match service {
        Buffer => Rules {
            reminders: true,
            ..buffer(platform("", ""), None, Utf16)
        },
        Postiz => postiz(platform("", ""), None),
        Direct => direct(platform("", ""), None, MastodonGraphemes, &[]),
    }
}

const fn buffer(platform: Platform, text_limit: Option<u32>, counting: Counting) -> Rules {
    Rules {
        service: Buffer,
        platform,
        counting,
        caption_counting: None,
        text_limit,
        paid_text_limit: None,
        max_text_limit: None,
        special_text_limits: &[],
        max_text_bytes: None,
        counted_setting: None,
        text_required: Never,
        text_ignored: Never,
        forbidden_text: &[],
        forbidden_start: None,
        replies: &[],
        media: &[],
        files: BUFFER_FILES,
        alt_text_limit: None,
        settings: &[],
        reminders: false,
        manual_notes: &[(
            Not(&Automatic),
            "Buffer will only remind you. Nobody sees this until you publish it yourself.",
        )],
        shows_posts: true,
    }
}

/// The docs do not say how Postiz counts, so this follows its code: X's weighted count, code
/// points on Threads, and UTF-16 for the rest.
/// <https://github.com/gitroomhq/postiz-app/blob/main/libraries/helpers/src/utils/count.length.ts>
const fn postiz(platform: Platform, text_limit: Option<u32>) -> Rules {
    Rules {
        service: Postiz,
        files: POSTIZ_FILES,
        manual_notes: &[],
        ..buffer(platform, text_limit, Utf16)
    }
}

/// <https://github.com/mastodon/mastodon/blob/v5.0.4/app/models/media_attachment.rb>
const MASTODON_FILES: &[FileType] = &[
    FileType {
        mimes: &["image/jpeg", "image/png", "image/gif", "image/webp"],
        max_bytes: 16 * MB,
    },
    FileType {
        mimes: &["video/mp4", "video/quicktime", "video/webm"],
        max_bytes: 99 * MB,
    },
];

/// <https://github.com/bluesky-social/bsky/tree/0903fac8cd88ed0cac4670015b4f1f76ce12034d/lexicons/app/bsky/embed>
///
/// Bluesky takes a GIF too, but only shows its first picture. An image can only have 2 MB, but Piggy makes larger ones
/// smaller. More than this needs too much memory.
const BLUESKY_FILES: &[FileType] = &[
    FileType {
        mimes: &["image/jpeg", "image/png", "image/webp"],
        max_bytes: 50_000_000,
    },
    FileType {
        mimes: &["video/mp4"],
        max_bytes: 300_000_000,
    },
];

/// Telegram checks messages and captions with `utf8_length`, which counts code points.
/// <https://github.com/tdlib/td/blob/61f2c63ee8aa0020f00d1d937b3eefb47a466767/td/telegram/MessageContent.cpp#L5820>
/// <https://core.telegram.org/bots/api#sendphoto>
const TELEGRAM_CAPTION: Cases<u32> = &[(HasMedia, 1_024)];

/// The docs allow 50 MB for a file, but Telegram takes no more than that for the whole request, with all files of a post
/// and everything else in it. Somebody has measured that:
/// <https://github.com/yuldashevsardor/telegram-bot/blob/HEAD/docs/architecture/real-bot-load-test.md>
const TELEGRAM_BYTES: u64 = 49 * MB;

/// <https://core.telegram.org/bots/api#sending-files>. The docs do not say which images Telegram takes, so these are
/// the ones that are certain. They only name MP4 for videos.
const TELEGRAM_FILES: &[FileType] = &[
    FileType {
        mimes: &["image/jpeg", "image/png"],
        max_bytes: 10 * MB,
    },
    FileType {
        mimes: &["video/mp4"],
        max_bytes: TELEGRAM_BYTES,
    },
];

/// Discord takes 25 MB for the whole request, and there is more in it than the files:
/// <https://docs.discord.com/developers/resources/message#create-message-limitations>
const DISCORD_MEDIA: Cases<MediaRule> = &[(
    Always,
    MediaRule {
        // The error 30015: https://docs.discord.com/developers/topics/opcodes-and-status-codes#json
        max: Some(10),
        max_documents: Some(0),
        max_bytes: Some(24 * MB),
        ..ANY_MEDIA
    },
)];

/// Discord takes every file, and shows these as images and videos. A server with boosts takes larger ones, but not in
/// one request: <https://docs.discord.com/developers/reference#uploading-files>
const DISCORD_FILE_BYTES: u64 = 20 * MB;
const DISCORD_FILES: &[FileType] = &[FileType {
    mimes: &[
        "image/jpeg",
        "image/png",
        "image/gif",
        "image/webp",
        "image/avif",
        "video/mp4",
        "video/quicktime",
        "video/webm",
    ],
    max_bytes: DISCORD_FILE_BYTES,
}];

/// How many pixels Piggy draws again, where it takes out of an image what that says about the user.
const MAX_PIXELS: Option<u64> = Some(64_000_000);

/// <https://github.com/forem/forem/blob/main/app/uploaders/base_uploader.rb>
const DEVTO_FILES: &[FileType] = &[FileType {
    mimes: &["image/jpeg", "image/png", "image/gif", "image/webp"],
    max_bytes: 25 * MB,
}];

/// What browsers can show, of <https://developer.wordpress.org/reference/functions/wp_get_mime_types/>. The limit
/// is up to the server of the site, and nothing tells it before the upload. So this one is that of Piggy.
const WORDPRESS_FILES: &[FileType] = &[
    FileType {
        mimes: &["image/jpeg", "image/png", "image/gif", "image/webp"],
        // Piggy has the whole image in memory to take out what it says about the user.
        max_bytes: 50 * MB,
    },
    FileType {
        mimes: &["video/mp4", "video/webm"],
        max_bytes: 1024 * MB,
    },
];

/// Piggy publishes to the network by itself.
const fn direct(
    platform: Platform,
    text_limit: Option<u32>,
    counting: Counting,
    files: &'static [FileType],
) -> Rules {
    Rules {
        service: Direct,
        files,
        manual_notes: &[],
        ..buffer(platform, text_limit, counting)
    }
}

/// A network where the user publishes the post by hand. Piggy only tells them when.
const fn manual(
    platform: Platform,
    text_limit: u32,
    counting: Counting,
    files: &'static [FileType],
) -> Rules {
    Rules {
        reminders: true,
        // Only the user can say what became of a post.
        shows_posts: false,
        ..direct(platform, Some(text_limit), counting, files)
    }
}

/// <https://help.x.com/en/using-x/posting-gifs-and-pictures> and
/// <https://help.x.com/en/using-x/x-videos>
const X_FILES: &[FileType] = &[
    FileType {
        mimes: &["image/jpeg", "image/png"],
        max_bytes: 5 * MB,
    },
    FileType {
        mimes: &["image/gif"],
        max_bytes: 15 * MB,
    },
    FileType {
        mimes: &["video/mp4", "video/quicktime"],
        max_bytes: 512 * MB,
    },
];

/// <https://www.linkedin.com/help/linkedin/answer/a564109>,
/// <https://www.linkedin.com/help/linkedin/answer/a527229> and, for videos,
/// <https://www.linkedin.com/help/linkedin/answer/a548372>
const LINKEDIN_FILES: &[FileType] = &[
    FileType {
        mimes: &["image/jpeg", "image/png", "image/gif", "image/webp"],
        max_bytes: 5 * MB,
    },
    FileType {
        mimes: &["video/mp4", "video/quicktime", "video/webm"],
        max_bytes: 5 * 1024 * MB,
    },
];

/// The help pages have no limit for the size. This is the one of Piggy.
const INSTAGRAM_FILES: &[FileType] = &[FileType {
    mimes: &["image/jpeg", "image/png", "video/mp4", "video/quicktime"],
    max_bytes: 1024 * MB,
}];

pub static CATALOG: &[Rules] = &[
    // Buffer. The table of limits still has Start Page, but the API cannot publish to it any more.
    // Reminders: https://developers.buffer.com/guides/posts-and-scheduling.md
    Rules {
        replies: NO_REPLIES,
        media: &[
            (Is("type", &["story"]), ONE_IMAGE_OR_VIDEO),
            (Is("type", &["reel"]), ONE_VIDEO),
        ],
        settings: &[
            Setting::required(
                "type",
                "post type",
                Check::OneOf(&["post", "story", "reel"]),
            ),
            Setting::optional("firstComment", "first comment", up_to(5_000))
                .rejected_if(Is("type", &["story", "reel"])),
            LINK_ATTACHMENT,
            LINK_ATTACHMENT_URL,
        ],
        // Only for groups. The crate does not know which kind of channel this is.
        reminders: true,
        ..buffer(FACEBOOK, Some(5_000), Utf16)
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(Is("type", &["reel"]), ONE_VIDEO), (Always, AT_LEAST_ONE)],
        settings: &[
            Setting::required(
                "type",
                "post type",
                Check::OneOf(&["post", "story", "reel"]),
            ),
            Setting::required(
                "shouldShareToFeed",
                "choice to share to the feed",
                Check::Boolean,
            ),
            Setting::optional("firstComment", "first comment", up_to(2_200)),
            Setting::optional(
                "collaborators",
                "collaborators",
                Check::List { max: Some(5) },
            )
            .rejected_if(Is("type", &["story"])),
            Setting::optional("collaborators[]", "collaborator", NOT_EMPTY),
            // https://developers.buffer.com/types/InstagramAudioSelectionInput.md
            Setting::optional(
                "audio",
                "audio",
                Check::Object(&["audioId", "title", "duration", "type"]),
            )
            .rejected_if(Set("stickerFields.music"))
            .ignored_if(Not(&Automatic)),
        ],
        reminders: true,
        ..buffer(INSTAGRAM, Some(2_200), Instagram)
    },
    Rules {
        // 25,000 for Basic, Premium and Premium+. Buffer reports the plan in
        // `TwitterMetadata.subscriptionType`.
        paid_text_limit: Some(25_000),
        media: &[(
            Always,
            MediaRule {
                max_documents: Some(0),
                ..ANY_MEDIA
            },
        )],
        ..buffer(X, Some(280), Counting::X)
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(
            HasDocument,
            MediaRule {
                max: Some(1),
                hint: "A document must be the only attachment.",
                ..ANY_MEDIA
            },
        )],
        settings: &[
            Setting::optional("firstComment", "first comment", up_to(1_250)),
            LINK_ATTACHMENT,
            LINK_ATTACHMENT_URL,
        ],
        ..buffer(LINKEDIN, Some(3_000), Linkedin)
    },
    Rules {
        text_required: Always,
        replies: NO_REPLIES,
        media: &[(Always, ONE_IMAGE_OR_VIDEO)],
        settings: &[
            Setting::required("boardServiceId", "board", NOT_EMPTY),
            Setting::optional("title", "title", up_to(100)),
            Setting::optional("url", "destination link", URL),
        ],
        ..buffer(PINTEREST, Some(500), Utf16)
    },
    Rules {
        special_text_limits: &[(HasVideo, 2_200)],
        replies: NO_REPLIES,
        media: &[(
            Always,
            MediaRule {
                min: 1,
                max_images: Some(35),
                ..IMAGES_OR_ONE_VIDEO
            },
        )],
        settings: &[
            Setting::optional("title", "title", up_to(90)).ignored_if(HasVideo),
            // https://developers.buffer.com/types/TikTokPostMetadataInput.md
            Setting::optional("isBrandedContent", "paid partnership label", Check::Boolean)
                .ignored_if(Not(&Automatic)),
            Setting::optional(
                "isBrandOrganic",
                "promotional content label",
                Check::Boolean,
            )
            .ignored_if(Any(&[Not(&Automatic), True("isBrandedContent")])),
        ],
        reminders: true,
        ..buffer(TIKTOK, Some(4_000), Utf16)
    },
    Rules {
        media: &[(
            Is("type", &["ghost_post"]),
            MediaRule {
                max: Some(0),
                hint: "A ghost post can only have text.",
                ..ANY_MEDIA
            },
        )],
        settings: &[
            Setting::optional(
                "topic",
                "topic",
                Check::Text {
                    min: 0,
                    max: Some(50),
                    forbidden: "&.",
                },
            ),
            LINK_ATTACHMENT,
            LINK_ATTACHMENT_URL,
        ],
        ..buffer(THREADS, Some(500), CodePoints)
    },
    Rules {
        media: &[(
            Always,
            MediaRule {
                mixed: false,
                ..ANY_MEDIA
            },
        )],
        settings: &[LINK_ATTACHMENT, LINK_ATTACHMENT_URL],
        ..buffer(BLUESKY, Some(300), Bluesky)
    },
    Rules {
        // Buffer lets a longer description through, and then YouTube refuses it.
        forbidden_text: &[(Automatic, "<>")],
        replies: NO_REPLIES,
        media: &[(Always, ONE_VIDEO)],
        settings: &[
            Setting::required_if(
                Automatic,
                "title",
                "title",
                Check::Text {
                    min: 1,
                    max: Some(100),
                    forbidden: "<>",
                },
            ),
            // https://developers.buffer.com/types/YoutubePostMetadataInput.md
            Setting::required_if(
                Automatic,
                "categoryId",
                "category",
                Check::OneOf(&[
                    "1", "2", "10", "15", "17", "19", "20", "22", "23", "24", "25", "26", "27",
                    "28", "29",
                ]),
            ),
            Setting::optional(
                "privacy",
                "visibility",
                Check::OneOf(&["public", "unlisted", "private"]),
            ),
            Setting::optional(
                "type",
                "video type",
                Check::OneOf(&["short", "regularVideo"]),
            ),
            Setting::optional("madeForKids", "made for kids choice", Check::Boolean),
        ],
        reminders: true,
        ..buffer(YOUTUBE, Some(5_000), Utf16)
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(Always, UP_TO_ONE_IMAGE)],
        settings: &[
            Setting::required(
                "type",
                "post type",
                Check::OneOf(&["whats_new", "event", "offer"]),
            ),
            // Buffer wants the details of the post type, and no others.
            Setting::optional_if(
                Is("type", &["whats_new"]),
                "detailsWhatsNew",
                "button",
                Check::Object(&[]),
            ),
            Setting::optional_if(
                Is("type", &["event"]),
                "detailsEvent",
                "event",
                Check::Object(&[]),
            ),
            Setting::optional_if(
                Is("type", &["offer"]),
                "detailsOffer",
                "offer",
                Check::Object(&[]),
            ),
            Setting::only_if(
                Is("type", &["event"]),
                "detailsEvent.title",
                "event title",
                between(1, 58),
            ),
            Setting::only_if(
                Is("type", &["event"]),
                "detailsEvent.startDate",
                "start date",
                Check::DateTime,
            ),
            Setting::only_if(
                Is("type", &["event"]),
                "detailsEvent.endDate",
                "end date",
                Check::After(".startDate"),
            ),
            Setting::only_if(
                Is("type", &["event"]),
                "detailsEvent.isFullDayEvent",
                "choice of a full-day event",
                Check::Boolean,
            ),
            Setting::only_if(
                Is("type", &["offer"]),
                "detailsOffer.title",
                "offer title",
                between(1, 58),
            ),
            Setting::only_if(
                Is("type", &["offer"]),
                "detailsOffer.startDate",
                "start date",
                Check::DateTime,
            ),
            Setting::only_if(
                Is("type", &["offer"]),
                "detailsOffer.endDate",
                "end date",
                Check::After(".startDate"),
            ),
        ],
        ..buffer(GOOGLE, Some(1_500), CodePoints)
    },
    Rules {
        // Set by the server of the channel: `MastodonMetadata.maxCharacters`.
        max_text_limit: Some(20_000),
        media: &[(Always, UP_TO_4_IMAGES_OR_ONE_VIDEO)],
        ..buffer(MASTODON, Some(500), Mastodon)
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(
            Always,
            MediaRule {
                max_images: Some(6),
                ..IMAGES_OR_ONE_VIDEO
            },
        )],
        settings: &[LINK_ATTACHMENT, LINK_ATTACHMENT_URL],
        ..buffer(platform("substack", "Substack"), Some(10_000), Utf16)
    },
    // Postiz
    Rules {
        // 4,000 for verified accounts. Postiz reports the right number of the two.
        paid_text_limit: Some(4_000),
        special_text_limits: &[(X_ARTICLE_TEXT, 100_000)],
        counting: Counting::X,
        replies: &[(
            All(&[X_ARTICLE, Is("article_status", &["draft"])]),
            Replies::Unsupported,
        )],
        media: &[
            (
                X_ARTICLE_TEXT,
                MediaRule {
                    max_videos: Some(0),
                    hint: "Articles only take images.",
                    ..ANY_MEDIA
                },
            ),
            (
                X_ARTICLE,
                MediaRule {
                    max_images: Some(4),
                    max_videos: Some(0),
                    hint: "Replies to an article only take images.",
                    ..ANY_MEDIA
                },
            ),
            (Always, UP_TO_4_IMAGES_OR_ONE_VIDEO),
        ],
        settings: &[
            Setting::optional("post_type", "post type", Check::OneOf(&["post", "article"])),
            Setting::only_if(
                Not(&X_ARTICLE),
                "who_can_reply_post",
                "choice of who can reply",
                Check::OneOf(&[
                    "everyone",
                    "following",
                    "mentionedUsers",
                    "subscribers",
                    "verified",
                ]),
            ),
            Setting::optional(
                "community",
                "community link",
                Check::UrlWithNumber("https://x.com/i/communities/"),
            ),
            Setting::only_if(X_ARTICLE, "article_title", "article title", NOT_EMPTY),
            Setting::only_if(
                X_ARTICLE,
                "article_status",
                "article status",
                Check::OneOf(&["draft", "published"]),
            ),
        ],
        ..postiz(X, Some(280))
    },
    Rules {
        replies: TEXT_REPLIES,
        media: LINKEDIN_MEDIA,
        settings: &[LINK_CARD, CAROUSEL],
        ..postiz(LINKEDIN, Some(3_000))
    },
    Rules {
        replies: TEXT_REPLIES,
        media: LINKEDIN_MEDIA,
        settings: &[LINK_CARD, CAROUSEL],
        ..postiz(platform("linkedin-page", "LinkedIn Page"), Some(3_000))
    },
    Rules {
        replies: TEXT_REPLIES,
        // The docs name the types `image` and `video`, but the code of Postiz only accepts
        // `media`. The schema from the server knows which ones it takes.
        media: &[(
            Is("subreddit[].value.type", &["image", "video", "media"]),
            MediaRule {
                hint: "A Reddit media post has exactly one attachment.",
                ..ONE_IMAGE_OR_VIDEO
            },
        )],
        settings: &[
            Setting::required("subreddit", "subreddits", LIST),
            Setting::required("subreddit[].value.subreddit", "subreddit name", text(2)),
            Setting::required(
                "subreddit[].value.title",
                "title for this subreddit",
                text(2),
            ),
            Setting::required(
                "subreddit[].value.type",
                "post type for this subreddit",
                Check::OneOf(&["self", "link", "image", "video", "media"]),
            ),
            Setting::only_if(
                Is(".type", &["link"]),
                "subreddit[].value.url",
                "link for this subreddit",
                URL,
            ),
            Setting::required(
                "subreddit[].value.is_flair_required",
                "flair requirement for this subreddit",
                Check::Boolean,
            ),
            Setting::required_if(
                True(".is_flair_required"),
                "subreddit[].value.flair",
                "flair for this subreddit",
                Check::Object(&["id", "name"]),
            ),
        ],
        ..postiz(platform("reddit", "Reddit"), Some(10_000))
    },
    Rules {
        media: &[
            INSTAGRAM_TRIAL_REEL,
            INSTAGRAM_STORY,
            (
                Set("audio"),
                MediaRule {
                    hint: "Audio can only be added to a reel, which is a single video.",
                    ..ONE_VIDEO
                },
            ),
            (Always, AT_LEAST_ONE),
        ],
        settings: &[
            POST_OR_STORY,
            TRIAL_REEL,
            GRADUATION_STRATEGY,
            Setting::optional("audio", "audio", Check::Object(&["id"]))
                .rejected_if(Is("post_type", &["story"])),
        ],
        ..postiz_instagram(INSTAGRAM)
    },
    Rules {
        media: &[
            INSTAGRAM_TRIAL_REEL,
            INSTAGRAM_STORY,
            (Always, AT_LEAST_ONE),
        ],
        // The page for standalone accounts says that the last two do nothing there.
        settings: &[
            POST_OR_STORY,
            TRIAL_REEL,
            GRADUATION_STRATEGY,
            Setting::optional("audio", "audio", Check::Any).ignored_if(Always),
            Setting::optional("paid_partnership", "paid partnership label", Check::Any)
                .ignored_if(Always),
        ],
        ..postiz_instagram(platform("instagram-standalone", "Instagram (standalone)"))
    },
    Rules {
        media: &[
            // Postiz would send the first one as an image, and drop the rest.
            (
                Not(&FirstPost),
                MediaRule {
                    hint: "A comment takes a single image.",
                    ..UP_TO_ONE_IMAGE
                },
            ),
            (Is("post_type", &["story"]), AT_LEAST_ONE),
            (Always, IMAGES_OR_ONE_VIDEO),
        ],
        settings: &[
            Setting::optional("post_type", "post type", Check::OneOf(&["post", "story"])),
            LINK_CARD,
            Setting::optional("text_format_preset_id", "background", NOT_EMPTY).ignored_if(Any(&[
                HasMedia,
                Set("url"),
                TextOver(130),
            ])),
            Setting::optional("title", "video title", text(0))
                .ignored_if(Any(&[Not(&HasVideo), Is("post_type", &["story"])])),
            // The docs say that videos and stories ignore it, but the code of Postiz labels them.
            Setting::optional("made_with_ai", "AI label", Check::Boolean),
        ],
        text_ignored: Is("post_type", &["story"]),
        ..postiz(FACEBOOK, Some(63_206))
    },
    Rules {
        counting: CodePoints,
        ..postiz(THREADS, Some(500))
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(Always, ONE_VIDEO)],
        settings: &[
            // At least 1 in the code of Postiz.
            Setting::required("title", "title", between(2, 100)),
            Setting::required(
                "type",
                "visibility",
                Check::OneOf(&["public", "unlisted", "private"]),
            ),
            Setting::optional(
                "selfDeclaredMadeForKids",
                "made for kids choice",
                Check::OneOf(&["yes", "no"]),
            ),
            // Only in the overview, under "YouTube: exactly one video".
            Setting::optional("tags", "tags", Check::MaxTotal("label", 500)),
            TAG,
            Setting::optional("thumbnail", "thumbnail", IMAGE),
        ],
        ..postiz(YOUTUBE, Some(5_000))
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(Always, UP_TO_ONE_IMAGE)],
        settings: &[
            Setting::optional(
                "topicType",
                "post type",
                Check::OneOf(&["STANDARD", "EVENT", "OFFER"]),
            ),
            Setting::optional(
                "callToActionType",
                "button",
                Check::OneOf(&[
                    "NONE",
                    "BOOK",
                    "ORDER",
                    "SHOP",
                    "LEARN_MORE",
                    "SIGN_UP",
                    "GET_OFFER",
                    "CALL",
                ]),
            ),
            Setting::only_if(
                All(&[
                    Set("callToActionType"),
                    Not(&Is("callToActionType", &["NONE"])),
                ]),
                "callToActionUrl",
                "link of the button",
                URL,
            ),
            // The table on the page of the provider marks the dates as optional, but its notes
            // and the overview say that events need them.
            Setting::only_if(GOOGLE_EVENT, "eventTitle", "event title", NOT_EMPTY),
            Setting::only_if(GOOGLE_EVENT, "eventStartDate", "start date", Check::Date),
            Setting::only_if(GOOGLE_EVENT, "eventEndDate", "end date", Check::Date),
            Setting::optional("offerRedeemUrl", "link to redeem the offer", URL),
        ],
        ..postiz(GOOGLE, Some(1_500))
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(
            Always,
            MediaRule {
                min: 1,
                ..IMAGES_OR_ONE_VIDEO
            },
        )],
        // Required even with `UPLOAD`, which ignores most of them.
        settings: &[
            Setting::optional("title", "title", up_to(90)),
            Setting::required(
                "privacy_level",
                "privacy level",
                Check::OneOf(&[
                    "PUBLIC_TO_EVERYONE",
                    "MUTUAL_FOLLOW_FRIENDS",
                    "FOLLOWER_OF_CREATOR",
                    "SELF_ONLY",
                ]),
            ),
            Setting::required("duet", "choice to allow duets", Check::Boolean),
            Setting::required("stitch", "choice to allow stitches", Check::Boolean),
            Setting::required("comment", "choice to allow comments", Check::Boolean),
            Setting::required(
                "autoAddMusic",
                "choice to add music",
                Check::OneOf(&["yes", "no"]),
            ),
            Setting::required(
                "brand_content_toggle",
                "branded content choice",
                Check::Boolean,
            ),
            Setting::required("brand_organic_toggle", "own brand choice", Check::Boolean),
            Setting::required(
                "content_posting_method",
                "posting method",
                Check::OneOf(&["DIRECT_POST", "UPLOAD"]),
            ),
            // TikTok also drops duets and stitches of photos, and music of videos. Those settings
            // are required, so the user did not necessarily ask for them.
            Setting::optional("video_made_with_ai", "AI label", Check::Boolean)
                .ignored_if(Not(&HasVideo)),
        ],
        manual_notes: &[(
            Is("content_posting_method", &["UPLOAD"]),
            "This will wait in your TikTok inbox. Publish it there within 24 hours, or TikTok deletes it. TikTok ignores every setting except the title.",
        )],
        ..postiz(TIKTOK, Some(2_000))
    },
    // No page documents its media rules or settings. The code of Postiz allows 2,200 characters,
    // not 2,000, and the server reports that number.
    Rules {
        replies: NO_REPLIES,
        // Postiz drops the privacy level of a video, so a private one could be public.
        media: &[(
            All(&[
                HasVideo,
                Set("privacy_level"),
                Not(&Is("privacy_level", &["PUBLIC_TO_EVERYONE"])),
                Not(&Is("content_posting_method", &["UPLOAD"])),
            ]),
            MediaRule {
                max_videos: Some(0),
                hint: "Or choose the public privacy level: a video always gets the default one of the account.",
                ..ANY_MEDIA
            },
        )],
        ..postiz(platform("tiktok-business", "TikTok Business"), Some(2_000))
    },
    Rules {
        replies: NO_REPLIES,
        media: &[
            (
                HasVideo,
                MediaRule {
                    min: 2,
                    max_images: Some(1),
                    max_videos: Some(1),
                    hint: "A video pin needs the video and a cover image.",
                    ..ANY_MEDIA
                },
            ),
            (
                Always,
                MediaRule {
                    max_images: Some(5),
                    ..AT_LEAST_ONE
                },
            ),
        ],
        settings: &[
            Setting::required("board", "board", NOT_EMPTY),
            Setting::optional("title", "title", up_to(100)),
            Setting::optional("link", "link", URL),
        ],
        ..postiz(PINTEREST, Some(500))
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(
            Always,
            MediaRule {
                min: 1,
                dimensions: &[(400, 300), (800, 600)],
                ..UP_TO_ONE_IMAGE
            },
        )],
        files: &[FileType {
            mimes: &["image/jpeg", "image/png", "image/gif"],
            max_bytes: 8 * MB,
        }],
        settings: &[
            Setting::required("title", "title", NOT_EMPTY),
            Setting::optional("team", "team link", URL),
        ],
        ..postiz(platform("dribbble", "Dribbble"), Some(40_000))
    },
    Rules {
        settings: &[CHANNEL],
        // Postiz sends one multipart message and supplies its own descriptions ("Picture 0", etc.).
        media: DISCORD_MEDIA,
        files: &[
            POSTIZ_IMAGES,
            FileType {
                mimes: &["video/mp4"],
                max_bytes: DISCORD_FILE_BYTES,
            },
        ],
        alt_text_limit: Some(0),
        ..postiz(DISCORD, Some(1_980))
    },
    Rules {
        settings: &[CHANNEL],
        ..postiz(platform("slack", "Slack"), Some(400_000))
    },
    Rules {
        replies: TEXT_REPLIES,
        media: TEXT_ONLY,
        ..postiz(platform("kick", "Kick"), Some(500))
    },
    Rules {
        replies: TEXT_REPLIES,
        media: TEXT_ONLY,
        settings: &[
            Setting::optional(
                "messageType",
                "message type",
                Check::OneOf(&["message", "announcement"]),
            ),
            Setting::optional(
                "announcementColor",
                "announcement color",
                Check::OneOf(&["primary", "blue", "green", "orange", "purple"]),
            )
            .ignored_if(Not(&Is("messageType", &["announcement"]))),
        ],
        ..postiz(platform("twitch", "Twitch"), Some(500))
    },
    Rules {
        media: &[(Always, UP_TO_4_IMAGES_OR_ONE_VIDEO)],
        ..postiz(MASTODON, Some(500))
    },
    Rules {
        media: &[(Always, UP_TO_4_IMAGES_OR_ONE_VIDEO)],
        ..postiz(BLUESKY, Some(300))
    },
    Rules {
        replies: TEXT_REPLIES,
        // Postiz drops the others.
        media: &[(Always, UP_TO_ONE_IMAGE)],
        // Communities are called `subreddit` here. The overview says that Lemmy has no settings, but
        // the page of the provider requires them.
        settings: &[
            Setting::required("subreddit", "communities", LIST),
            Setting::required("subreddit[].value.subreddit", "community name", text(2)),
            Setting::required("subreddit[].value.id", "community ID", NOT_EMPTY),
            Setting::required(
                "subreddit[].value.title",
                "title for this community",
                text(2),
            ),
            Setting::optional("subreddit[].value.url", "link for this community", URL),
        ],
        ..postiz(platform("lemmy", "Lemmy"), Some(10_000))
    },
    Rules {
        // The overview says that the API calls it `wrapcast`, and the page of the provider says
        // `warpcast`. The code says `wrapcast`.
        media: &[(
            Always,
            MediaRule {
                max_videos: Some(0),
                ..ANY_MEDIA
            },
        )],
        settings: &[
            Setting::optional("subreddit", "Farcaster channels", LIST),
            Setting::required("subreddit[].value.id", "Farcaster channel ID", NOT_EMPTY),
        ],
        ..postiz(
            Platform {
                id: "farcaster",
                name: "Farcaster",
                aliases: &["wrapcast", "warpcast"],
            },
            Some(800),
        )
    },
    Rules {
        // Postiz checks 4,096 UTF-16 units even with media. It sends the text as a caption,
        // so Telegram's lower limit applies.
        caption_counting: Some(CodePoints),
        special_text_limits: TELEGRAM_CAPTION,
        alt_text_limit: Some(0),
        ..postiz(TELEGRAM, Some(4_096))
    },
    postiz(platform("nostr", "Nostr"), Some(100_000)),
    postiz(platform("vk", "VK"), Some(2_048)),
    Rules {
        replies: NO_REPLIES,
        media: TEXT_ONLY,
        settings: &[
            Setting::required("title", "title", text(2)),
            Setting::required("subtitle", "subtitle", text(2)),
            Setting::optional("canonical", "original link", URL),
            Setting::optional("tags", "tags", Check::List { max: Some(4) }),
            TAG,
        ],
        ..postiz(platform("medium", "Medium"), Some(100_000))
    },
    Rules {
        replies: NO_REPLIES,
        media: TEXT_ONLY,
        settings: &[
            COVER_IMAGE,
            Setting::required("title", "title", text(2)),
            Setting::optional("canonical", "original link", URL),
            Setting::optional("tags", "tags", Check::List { max: Some(4) }),
            TAG,
        ],
        ..postiz(DEVTO, Some(100_000))
    },
    Rules {
        replies: NO_REPLIES,
        media: TEXT_ONLY,
        settings: &[
            COVER_IMAGE,
            Setting::required("title", "title", text(6)),
            Setting::optional("subtitle", "subtitle", text(2)),
            Setting::optional("canonical", "original link", URL),
            // The table in "Create Post" leaves it out, but the page of the provider and the
            // OpenAPI description say that it is required.
            Setting::required("publication", "publication", NOT_EMPTY),
            Setting::required("tags", "tags", LIST),
            TAG,
        ],
        ..postiz(platform("hashnode", "Hashnode"), Some(10_000))
    },
    Rules {
        replies: NO_REPLIES,
        media: TEXT_ONLY,
        settings: &[
            COVER_IMAGE,
            Setting::required("title", "title", text(2)),
            Setting::required("type", "post type", NOT_EMPTY),
            Setting::optional(
                "status",
                "status",
                Check::OneOf(&["publish", "draft", "pending", "private"]),
            ),
            // Not names.
            Setting::optional("categories", "categories", LIST),
            Setting::optional("categories[]", "category ID", Check::Number),
            Setting::optional("tags", "tags", LIST),
            Setting::optional("tags[]", "tag ID", Check::Number),
        ],
        ..postiz(WORDPRESS, Some(100_000))
    },
    Rules {
        replies: NO_REPLIES,
        media: TEXT_ONLY,
        settings: &[
            Setting::required("subject", "subject", NOT_EMPTY),
            Setting::required("preview", "preview text", text(0)),
            Setting::required("list", "mailing list", NOT_EMPTY),
        ],
        ..postiz(platform("listmonk", "Listmonk"), Some(300_000))
    },
    Rules {
        replies: TEXT_REPLIES,
        media: TEXT_ONLY,
        // Optional in the code of Postiz.
        settings: &[Setting::required("submolt", "submolt", NOT_EMPTY)],
        ..postiz(platform("moltbook", "Moltbook"), Some(300))
    },
    Rules {
        settings: &[
            Setting::required("company", "company", NOT_EMPTY),
            Setting::required("experience", "forum", NOT_EMPTY),
        ],
        ..postiz(platform("whop", "Whop"), Some(50_000))
    },
    Rules {
        settings: &[
            Setting::required("group", "group", NOT_EMPTY),
            Setting::required("label", "label", NOT_EMPTY),
            Setting::required("title", "title", NOT_EMPTY),
        ],
        // The code of Postiz allows 5,000 characters, and the server reports that number.
        ..postiz(platform("skool", "Skool"), Some(50_000))
    },
    Rules {
        replies: NO_REPLIES,
        // Postiz drops videos.
        media: &[(
            Always,
            MediaRule {
                max_videos: Some(0),
                max_documents: Some(0),
                ..ANY_MEDIA
            },
        )],
        settings: &[
            Setting::required(
                "postType",
                "destination",
                Check::OneOf(&["timeline", "group"]),
            ),
            Setting::only_if(Is("postType", &["group"]), "group", "group", NOT_EMPTY),
        ],
        ..postiz(platform("mewe", "MeWe"), Some(63_206))
    },
    Rules {
        replies: NO_REPLIES,
        // The overview allows 30 images and a video, the page of the provider 30 images or a
        // video. The code allows both together.
        media: &[(
            Always,
            MediaRule {
                max_images: Some(30),
                max_videos: Some(1),
                ..ANY_MEDIA
            },
        )],
        settings: &[
            Setting::optional("title", "title", up_to(4_096)),
            Setting::optional("link", "link", URL),
            Setting::optional("sourceUrl", "source link", URL),
            Setting::optional("tags", "list of tags", up_to(4_096)),
        ],
        ..postiz(platform("tumblr", "Tumblr"), Some(32_768))
    },
    // Direct accounts.
    Rules {
        // https://github.com/mastodon/mastodon/blob/v5.0.4/app/validators/status_length_validator.rb
        counted_setting: Some("spoiler_text"),
        // Without one, Mastodon shows the content warning as the text, and warns of nothing.
        text_required: Set("spoiler_text"),
        media: &[(Always, UP_TO_4_IMAGES_OR_ONE_VIDEO)],
        // Servers before version 4.4 do not take more.
        alt_text_limit: Some(1_500),
        // https://docs.joinmastodon.org/methods/statuses/
        settings: &[
            // Without one, the post gets what the user chose on Mastodon. Mastodon says "private"
            // for posts that only followers can see.
            Setting::optional(
                "visibility",
                "visibility",
                Check::OneOf(&["public", "unlisted", "followers_only"]),
            ),
            Setting::optional("spoiler_text", "content warning", text(0)),
            Setting::optional("sensitive", "sensitive media choice", Check::Boolean),
        ],
        ..direct(MASTODON, Some(500), MastodonGraphemes, MASTODON_FILES)
    },
    Rules {
        // https://github.com/bluesky-social/bsky/blob/0903fac8cd88ed0cac4670015b4f1f76ce12034d/lexicons/app/bsky/feed/post.json
        max_text_bytes: Some(3_000),
        // The schema allows 20, and says that nobody should offer more than 10.
        media: &[(
            Always,
            MediaRule {
                max_pixels: MAX_PIXELS,
                ..UP_TO_10_IMAGES_OR_ONE_VIDEO
            },
        )],
        // The network has no limit. This is the one of its app.
        alt_text_limit: Some(2_000),
        settings: &[
            // Without one, everyone can reply.
            Setting::optional(
                "replies",
                "reply choice",
                Check::OneOf(&["everyone", "mentioned", "following", "followers", "nobody"]),
            ),
            Setting::optional(
                "content_warning",
                "content warning",
                Check::OneOf(&["suggestive", "nudity", "adult", "graphic_media"]),
            ),
        ],
        ..direct(BLUESKY, Some(300), BlueskyShortened, BLUESKY_FILES)
    },
    Rules {
        special_text_limits: TELEGRAM_CAPTION,
        media: &[(
            Always,
            MediaRule {
                // https://core.telegram.org/bots/api#sendmediagroup
                max: Some(10),
                max_documents: Some(0),
                max_sides: Some(10_000),
                max_ratio: Some(20),
                max_bytes: Some(TELEGRAM_BYTES),
                ..ANY_MEDIA
            },
        )],
        alt_text_limit: Some(0),
        // The names of the API, except that it has the link preview as an object.
        settings: &[
            Setting::optional("disable_notification", "silent choice", Check::Boolean),
            Setting::optional(
                "disable_link_preview",
                "link preview choice",
                Check::Boolean,
            ),
            Setting::optional("has_spoiler", "hidden media choice", Check::Boolean),
        ],
        // A bot does not even see what it has written itself.
        shows_posts: false,
        ..direct(TELEGRAM, Some(4_096), CodePoints, TELEGRAM_FILES)
    },
    Rules {
        media: DISCORD_MEDIA,
        alt_text_limit: Some(1_024),
        // The same names as on Telegram. Discord has flags for the first two.
        settings: &[
            Setting::optional("disable_notification", "silent choice", Check::Boolean),
            Setting::optional(
                "disable_link_preview",
                "link preview choice",
                Check::Boolean,
            ),
            Setting::optional("has_spoiler", "hidden media choice", Check::Boolean),
        ],
        // It counts code points: https://github.com/discord/discord-api-docs/issues/1315
        ..direct(DISCORD, Some(2_000), CodePoints, DISCORD_FILES)
    },
    // https://github.com/forem/forem/blob/main/app/models/article.rb
    Rules {
        // 800 KB, with some room for the images, which come below the text.
        max_text_bytes: Some(800_000),
        text_required: Always,
        // Settings of the article in the text, which would count instead of these here.
        forbidden_start: Some("---"),
        replies: NO_REPLIES,
        // Dev.to takes 10 images in an hour.
        media: &[(
            Always,
            MediaRule {
                max_images: Some(10),
                max_videos: Some(0),
                max_documents: Some(0),
                max_pixels: MAX_PIXELS,
                ..ANY_MEDIA
            },
        )],
        settings: &[
            // Forem's title_length_based_on_type_of excludes Unicode whitespace.
            Setting {
                ignore_spaces: true,
                ..Setting::required("title", "title", between(1, 128))
            },
            Setting::optional("tags", "tags", Check::List { max: Some(4) }),
            Setting::optional("tags[]", "tag", Check::Word { max: 30 }),
            // Dev.to wants to know this, and that it is true: https://dev.to/llms.txt
            Setting::required(
                "ai_disclosure_level",
                "part that AI wrote",
                Check::OneOf(&["no_ai", "some_ai", "fully_autonomous", "not_disclosed"]),
            ),
            Setting::optional("description", "description", text(0)),
            Setting::optional("series", "series", text(0)),
            Setting::optional("canonical", "original link", URL),
        ],
        ..direct(DEVTO, None, CodePoints, DEVTO_FILES)
    },
    // https://developer.wordpress.org/rest-api/reference/posts/
    Rules {
        text_required: Always,
        replies: NO_REPLIES,
        media: &[(
            Always,
            MediaRule {
                max_documents: Some(0),
                max_pixels: MAX_PIXELS,
                ..ANY_MEDIA
            },
        )],
        settings: &[
            Setting::required("title", "title", NOT_EMPTY),
            Setting::optional("excerpt", "excerpt", text(0)),
            Setting::optional("categories", "categories", LIST),
            Setting::optional("categories[]", "category ID", Check::Number),
            // Names. Piggy creates the ones that the site does not have.
            Setting::optional("tags", "tags", LIST),
            Setting::optional("tags[]", "tag", between(1, 200)),
        ],
        ..direct(WORDPRESS, None, CodePoints, WORDPRESS_FILES)
    },
    // Manual channels.
    Rules {
        // https://help.x.com/en/using-x/how-to-post
        media: &[(
            Always,
            MediaRule {
                max: Some(4),
                max_documents: Some(0),
                ..ANY_MEDIA
            },
        )],
        // https://help.x.com/en/using-x/picture-descriptions
        alt_text_limit: Some(1_000),
        // X Premium allows more, but Piggy does not know who has it.
        ..manual(X, 280, Counting::X, X_FILES)
    },
    Rules {
        replies: NO_REPLIES,
        media: &[(
            Always,
            MediaRule {
                max_images: Some(20),
                // https://www.linkedin.com/help/linkedin/answer/a564109
                max_pixels: Some(36_000_000),
                ..IMAGES_OR_ONE_VIDEO
            },
        )],
        // The same limit as at Buffer.
        settings: &[Setting::optional(
            "firstComment",
            "first comment",
            up_to(1_250),
        )],
        // https://www.linkedin.com/help/linkedin/answer/a528176
        ..manual(LINKEDIN, 3_000, Linkedin, LINKEDIN_FILES)
    },
    Rules {
        replies: NO_REPLIES,
        media: &[
            (Is("type", &["story"]), ONE_IMAGE_OR_VIDEO),
            (Is("type", &["reel"]), ONE_VIDEO),
            (
                Always,
                MediaRule {
                    // https://help.instagram.com/269314186824048
                    max: Some(20),
                    max_documents: Some(0),
                    ..AT_LEAST_ONE
                },
            ),
        ],
        // The limits of its API: https://developers.facebook.com/docs/instagram-platform/instagram-graph-api/reference/ig-user/media
        alt_text_limit: Some(1_000),
        settings: &[
            // The same names as at Buffer. Without a type, it is an ordinary post.
            Setting::optional(
                "type",
                "post type",
                Check::OneOf(&["post", "story", "reel"]),
            ),
            Setting::optional_if(
                Not(&Is("type", &["story"])),
                "firstComment",
                "first comment",
                up_to(2_200),
            ),
        ],
        ..manual(INSTAGRAM, 2_200, Instagram, INSTAGRAM_FILES)
    },
];

const X_ARTICLE: When = Is("post_type", &["article"]);
/// The replies to an article are normal posts, but Postiz does not accept a video in them.
const X_ARTICLE_TEXT: When = All(&[X_ARTICLE, FirstPost]);
const GOOGLE_EVENT: When = Is("topicType", &["EVENT"]);

const POST_OR_STORY: Setting =
    Setting::required("post_type", "post type", Check::OneOf(&["post", "story"]));
const TRIAL_REEL: Setting = Setting::optional("is_trial_reel", "trial reel choice", Check::Boolean);
const GRADUATION_STRATEGY: Setting = Setting::optional(
    "graduation_strategy",
    "graduation strategy",
    Check::OneOf(&["MANUAL", "SS_PERFORMANCE"]),
);
/// The docs say that the value is text. The code of Postiz needs a number for Dev.to, so this does
/// not check the type.
const TAG: Setting = Setting::optional("tags[]", "tag", Check::Object(&["value", "label"]));
const COVER_IMAGE: Setting = Setting::optional("main_image", "cover image", IMAGE);
const IMAGE: Check = Check::Object(&["id", "path"]);
const CHANNEL: Setting = Setting::required("channel", "channel", NOT_EMPTY);
const CAROUSEL: Setting =
    Setting::optional("post_as_images_carousel", "carousel choice", Check::Boolean);
/// Facebook and LinkedIn publish the media and drop the link.
const LINK_CARD: Setting = Setting::optional("url", "link preview", URL).ignored_if(HasMedia);

const LINKEDIN_MEDIA: Cases<MediaRule> = &[
    (
        True("post_as_images_carousel"),
        MediaRule {
            min: 2,
            max_videos: Some(0),
            hint: "A carousel needs at least 2 images and no video.",
            ..ANY_MEDIA
        },
    ),
    (Always, IMAGES_OR_ONE_VIDEO),
];

/// The docs say that a story takes "a single picture". The code of Postiz also publishes a video,
/// as Instagram does, so this allows one.
const INSTAGRAM_STORY: (When, MediaRule) = (
    Is("post_type", &["story"]),
    MediaRule {
        hint: "A story takes a single image or video.",
        ..ONE_IMAGE_OR_VIDEO
    },
);
const INSTAGRAM_TRIAL_REEL: (When, MediaRule) = (
    True("is_trial_reel"),
    MediaRule {
        hint: "A trial reel is exactly one video.",
        ..ONE_VIDEO
    },
);

const fn postiz_instagram(platform: Platform) -> Rules {
    Rules {
        replies: TEXT_REPLIES,
        // https://docs.postiz.com/public-api/posts/create#image-alt-text-alt
        alt_text_limit: Some(1_000),
        ..postiz(platform, Some(2_200))
    }
}
