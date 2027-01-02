//! Posts are written as JSON, because that is how the browser and the server make them.

use piggy_rules::{Code, Post, Problem, Report, Severity, check};
use serde_json::{Value, json};

fn report(post: Value) -> Report {
    check(&serde_json::from_value::<Post>(post).unwrap())
}

/// A post with one text, some media and settings.
fn post(service: &str, platform: &str, text: &str, media: &[Value], settings: Value) -> Value {
    json!({
        "service": service,
        "platform": platform,
        "segments": [{ "text": text, "media": media }],
        "settings": settings,
    })
}

fn codes(post: Value) -> Vec<Code> {
    report(post)
        .problems
        .iter()
        .map(|problem| problem.code)
        .collect()
}

fn image() -> Value {
    json!({ "mime": "image/png", "bytes": 1000 })
}

fn video() -> Value {
    json!({ "mime": "video/mp4", "bytes": 1000 })
}

fn thread(service: &str, platform: &str, settings: Value) -> Value {
    json!({
        "service": service,
        "platform": platform,
        "segments": [{ "text": "One" }, { "text": "Two", "media": [image()] }],
        "settings": settings,
    })
}

#[test]
fn a_problem_says_where_it_is_and_what_to_do() {
    let mut post = thread("buffer", "twitter", json!({}));
    post["segments"][1]["text"] = "a".repeat(283).into();
    let report = report(post);
    assert_eq!(report.counts[1].used, 283);
    assert_eq!(report.counts[1].limit, Some(280));
    assert_eq!(report.counts[1].overflow_at, Some(280));
    assert_eq!(
        report.problems,
        [Problem {
            severity: Severity::Error,
            code: Code::TextTooLong,
            message: "This text is 3 characters over the limit of 280 on X.".into(),
            segment: Some(1),
            media: None,
            setting: None,
        }]
    );
    // What the browser and MCP agents get.
    assert_eq!(
        serde_json::to_value(&report.problems[0]).unwrap(),
        json!({
            "severity": "error",
            "code": "text_too_long",
            "message": "This text is 3 characters over the limit of 280 on X.",
            "segment": 1,
        })
    );
}

#[test]
fn text_limits() {
    let limit =
        |service: &str, platform: &str, media: &[Value], settings: Value, reported: Option<u32>| {
            let mut post = post(service, platform, "Hi", media, settings);
            post["reported_limit"] = json!(reported);
            report(post).counts[0].limit
        };
    assert_eq!(limit("buffer", "mastodon", &[], json!({}), None), Some(500));
    assert_eq!(
        limit("buffer", "mastodon", &[], json!({}), Some(5_000)),
        Some(5_000)
    );
    assert_eq!(
        limit("buffer", "mastodon", &[], json!({}), Some(100)),
        Some(100)
    );
    // This is how a service can say that it does not know.
    assert_eq!(
        limit("buffer", "mastodon", &[], json!({}), Some(0)),
        Some(500)
    );
    // Buffer stops at 20,000, whatever the server allows.
    assert_eq!(
        limit("buffer", "mastodon", &[], json!({}), Some(50_000)),
        Some(20_000)
    );
    assert_eq!(
        limit("buffer", "twitter", &[], json!({}), Some(25_000)),
        Some(25_000)
    );
    // Telegram has another limit below images and videos.
    assert_eq!(
        limit("direct", "telegram", &[], json!({}), None),
        Some(4_096)
    );
    assert_eq!(
        limit("direct", "telegram", &[image()], json!({}), None),
        Some(1_024)
    );
    // A video lowers the limit on TikTok.
    assert_eq!(
        limit("buffer", "tiktok", &[image()], json!({}), None),
        Some(4_000)
    );
    assert_eq!(
        limit("buffer", "tiktok", &[video()], json!({}), None),
        Some(2_200)
    );
    // A reported limit can lower it even more.
    assert_eq!(
        limit("buffer", "tiktok", &[video()], json!({}), Some(1_000)),
        Some(1_000)
    );
    assert_eq!(
        limit("buffer", "tiktok", &[video()], json!({}), Some(5_000)),
        Some(2_200)
    );
    // The limit of an account is about posts, not about articles.
    let article = json!({ "post_type": "article" });
    assert_eq!(
        limit("postiz", "x", &[], json!({}), Some(4_000)),
        Some(4_000)
    );
    assert_eq!(
        limit("postiz", "x", &[], article, Some(4_000)),
        Some(100_000)
    );
}

#[test]
fn a_text_at_the_limit_fits() {
    for (length, expected) in [(280, vec![]), (281, vec![Code::TextTooLong])] {
        let post = post("buffer", "x", &"a".repeat(length), &[], json!({}));
        assert_eq!(codes(post), expected);
    }
}

#[test]
fn telegram_counts_captions_even_in_replies() {
    // Postiz checks ordinary messages in UTF-16. Telegram counts each 🐷 once.
    for (service, pigs) in [("direct", 4_096), ("postiz", 2_048)] {
        let message = "🐷".repeat(pigs);
        // Each thumbs-up with a skin tone has two code points and four UTF-16 units.
        let caption = "👍🏽".repeat(512);
        let mut post = thread(service, "telegram", json!({}));
        post["reported_limit"] = json!(4_096);
        post["segments"][0]["text"] = json!(message);
        post["segments"][1]["text"] = json!(caption);
        assert_eq!(codes(post.clone()), []);

        post["segments"][0]["text"] = json!(message + "!");
        post["segments"][1]["text"] = json!(caption + "!");
        let report = report(post);
        assert_eq!(report.problems.len(), 2);
        for (index, limit, offset) in [(0, 4_096, 2 * pigs as u32), (1, 1_024, 2_048)] {
            let count = report.counts[index];
            assert_eq!(count.used, limit + 1);
            assert_eq!(count.limit, Some(limit));
            assert_eq!(count.overflow_at, Some(offset));
            assert_eq!(report.problems[index].code, Code::TextTooLong);
            assert_eq!(report.problems[index].segment, Some(index));
        }
    }
}

/// Postiz publishes them as normal posts.
#[test]
fn replies_to_an_article_have_their_own_limits() {
    let text = "a".repeat(5_000);
    let images = vec![image(); 5];
    let article =
        json!({ "post_type": "article", "article_title": "Title", "article_status": "published" });
    let mut post = post("postiz", "x", &text, &images, article);
    assert_eq!(codes(post.clone()), []);
    let reply = post["segments"][0].clone();
    post["segments"].as_array_mut().unwrap().push(reply);
    let report = report(post);
    let limits: Vec<_> = report.counts.iter().map(|count| count.limit).collect();
    assert_eq!(limits, [Some(100_000), Some(280)]);
    let problems: Vec<_> = report
        .problems
        .iter()
        .map(|problem| (problem.code, problem.segment))
        .collect();
    assert_eq!(
        problems,
        [(Code::TextTooLong, Some(1)), (Code::MediaTooMany, Some(1))]
    );
    // Postiz refuses the whole thread if there is a video.
    let mut post = thread(
        "postiz",
        "x",
        json!({ "post_type": "article", "article_title": "Title", "article_status": "published" }),
    );
    assert_eq!(codes(post.clone()), []);
    post["segments"][1]["media"] = json!([video()]);
    assert_eq!(codes(post), [Code::MediaUnsupported]);
}

#[test]
fn a_content_warning_counts_in_every_post_of_a_thread() {
    let count = |warning: Value| {
        let mut post = thread("direct", "mastodon", json!({ "spoiler_text": warning }));
        post["segments"][1]["text"] = "👨‍👩‍👧 https://example.com/ab".into();
        post["reported_limit"] = json!(30);
        let counts = report(post).counts.into_iter();
        let counts = counts.map(|count| (count.used, count.limit, count.overflow_at));
        counts.collect::<Vec<_>>()
    };
    assert_eq!(
        count(json!(null)),
        [(3, Some(30), None), (25, Some(30), None)]
    );
    assert_eq!(count(json!(" ")), count(json!(null)));
    assert_eq!(
        count(json!("🚀 News")),
        [(9, Some(30), None), (31, Some(30), Some(9))]
    );
    // There is no text that fits.
    let long = count(json!("a".repeat(31)));
    assert_eq!(long[0], (34, Some(30), Some(0)));
}

/// An unset field of a form is `undefined` in JavaScript, or `null` once it is JSON.
#[test]
fn optional_fields_can_be_null() {
    let post = json!({
        "service": "buffer",
        "platform": "x",
        "segments": [
            { "text": "Hi", "media": null },
            { "text": "Hi", "media": [
                { "mime": "image/png", "bytes": 1, "width": null, "height": null, "alt_text": null },
            ] },
        ],
        "settings": null,
        "reported_limit": null,
        "reminder": null,
    });
    assert_eq!(codes(post), []);
}

#[test]
fn an_unknown_platform_uses_the_reported_limit() {
    let mut post = thread("postiz", "some-new-network", json!({ "anything": 1 }));
    assert_eq!(report(post.clone()).counts[0].limit, None);
    post["reported_limit"] = json!(2);
    let report = report(post);
    let problems: Vec<_> = report
        .problems
        .iter()
        .map(|problem| (problem.severity, problem.code))
        .collect();
    assert_eq!(
        problems,
        [
            (Severity::Warning, Code::UnknownPlatform),
            (Severity::Error, Code::TextTooLong),
            (Severity::Error, Code::TextTooLong),
        ]
    );

    // Buffer may be able to remind the user, but Postiz has no reminders.
    for (service, expected) in [
        ("buffer", Code::ManualPublish),
        ("postiz", Code::ReminderUnsupported),
    ] {
        let mut post = self::post(service, "some-new-network", "Hi", &[], json!({}));
        post["reminder"] = json!(true);
        assert_eq!(codes(post), [Code::UnknownPlatform, expected]);
    }
}

#[test]
fn text() {
    assert_eq!(
        codes(post("postiz", "nostr", " \n", &[], json!({}))),
        [Code::Empty]
    );
    assert_eq!(
        codes(post("postiz", "nostr", "", &[image()], json!({}))),
        []
    );
    let nothing = json!({ "service": "postiz", "platform": "nostr", "segments": [] });
    assert_eq!(codes(nothing), [Code::Empty]);

    let board = json!({ "boardServiceId": "1" });
    assert_eq!(
        codes(post("buffer", "pinterest", "", &[image()], board)),
        [Code::TextMissing]
    );

    // Mastodon would show the content warning as the text.
    for (warning, expected) in [
        (json!("Food"), vec![Code::TextMissing; 2]),
        (json!(" "), vec![]),
        (json!(null), vec![]),
    ] {
        let mut toot = thread("direct", "mastodon", json!({ "spoiler_text": warning }));
        for segment in toot["segments"].as_array_mut().unwrap() {
            segment["text"] = "".into();
            segment["media"] = json!([image()]);
        }
        assert_eq!(codes(toot), expected, "{warning}");
    }
}

/// The settings of a post with several destinations, where one is right and one is wrong.
#[test]
fn a_problem_says_which_item_of_a_list_is_wrong() {
    let target = |title: &str, kind: &str, flair: bool| {
        json!({ "value": {
            "subreddit": "rust", "title": title, "type": kind, "is_flair_required": flair,
        } })
    };
    let settings =
        json!({ "subreddit": [target("Title", "self", false), target("", "link", true)] });
    let report = report(post("postiz", "reddit", "Hi", &[], settings));
    let problems: Vec<_> = report
        .problems
        .iter()
        .map(|problem| (problem.code, problem.setting.as_deref().unwrap()))
        .collect();
    assert_eq!(
        problems,
        [
            (Code::SettingMissing, "subreddit.1.value.title"),
            (Code::SettingMissing, "subreddit.1.value.url"),
            (Code::SettingMissing, "subreddit.1.value.flair"),
        ]
    );
}

#[test]
fn a_file_that_has_to_go_has_one_problem() {
    let drawing = json!({ "mime": "image/svg+xml", "bytes": 1000 });
    let ghost = json!({ "type": "ghost_post" });
    assert_eq!(
        codes(post("buffer", "threads", "Hi", &[drawing], ghost)),
        [Code::MediaUnsupported]
    );
}

#[test]
fn a_problem_says_which_file_is_wrong() {
    let photo = json!({ "mime": "image/heic", "bytes": 1000 });
    let report = report(post("postiz", "nostr", "Hi", &[image(), photo], json!({})));
    assert_eq!(report.problems.len(), 1);
    assert_eq!(report.problems[0].segment, Some(0));
    assert_eq!(report.problems[0].media, Some(1));
}

/// Bluesky counts what is left of a link.
#[test]
fn links_are_short_in_every_limit_of_bluesky() {
    let link = format!(" https://example.com/{}", "a".repeat(3_000));
    let text = |length: usize| "a".repeat(length) + &link;
    let mut fits = post("direct", "bluesky", &text(300 - 1 - 27), &[], json!({}));
    assert_eq!(codes(fits.clone()), []);
    fits["segments"][0]["text"] = text(300 - 27).into();
    assert_eq!(codes(fits), [Code::TextTooLong]);
    // Too long in both ways is one problem.
    let both = "👨‍👩‍👧".repeat(301);
    let both = post("direct", "bluesky", &both, &[], json!({}));
    assert_eq!(codes(both), [Code::TextTooLong]);
}

/// One example of every code, and of every shape of message.
#[test]
fn messages() {
    use Code::*;
    let nothing = json!({ "service": "postiz", "platform": "nostr", "segments": [] });
    let mut reminder = post("buffer", "linkedin", "Hi", &[], json!({}));
    reminder["reminder"] = json!(true);
    let mut youtube = post("buffer", "youtube", "Hi", &[video()], json!({}));
    youtube["reminder"] = json!(true);
    let mut toot = post("direct", "mastodon", "Hi", &[], json!({}));
    toot["reminder"] = json!(true);
    let file = |mime: &str, bytes: u64| json!({ "mime": mime, "bytes": bytes });
    let shot = json!({ "mime": "image/png", "bytes": 1, "width": 640, "height": 480 });
    let scan = json!({ "mime": "image/png", "bytes": 1, "width": 9_000, "height": 8_000 });
    let described = json!({ "mime": "image/png", "bytes": 1, "alt_text": "a".repeat(1_001) });
    let sized = |width, height| json!({ "mime": "image/png", "bytes": 1, "width": width, "height": height });
    let youtube_with = |settings: Value| {
        let mut all = json!({ "title": "Title", "type": "public" });
        all.as_object_mut()
            .unwrap()
            .extend(settings.as_object().unwrap().clone());
        post("postiz", "youtube", "Hi", &[video()], all)
    };
    let upload = json!({
        "privacy_level": "SELF_ONLY", "duet": false, "stitch": false, "comment": true,
        "autoAddMusic": "no", "brand_content_toggle": false, "brand_organic_toggle": false,
        "content_posting_method": "UPLOAD",
    });
    let event = json!({ "type": "event", "detailsEvent": {
        "title": "Party", "isFullDayEvent": false,
        "startDate": "2026-03-10T15:00:00Z", "endDate": "2026-03-10T14:00:00.000Z",
    } });
    let collaborators = json!({
        "type": "post", "shouldShareToFeed": true,
        "collaborators": ["a", "b", "c", "d", "e", "f"],
    });

    for (post, code, message) in [
        (nothing, Empty, "Write something or add media."),
        (
            post(
                "buffer",
                "pinterest",
                "",
                &[image()],
                json!({ "boardServiceId": "1" }),
            ),
            TextMissing,
            "Pinterest needs text. Write a description.",
        ),
        (
            post(
                "direct",
                "mastodon",
                "",
                &[image()],
                json!({ "spoiler_text": "Food" }),
            ),
            TextMissing,
            "With a content warning, Mastodon needs text. Write a description.",
        ),
        (
            post("buffer", "bluesky", &"a".repeat(301), &[], json!({})),
            TextTooLong,
            "This text is 1 character over the limit of 300 on Bluesky.",
        ),
        (
            post("direct", "bluesky", &"👨‍👩‍👧".repeat(200), &[], json!({})),
            TextTooLong,
            "This text needs 3,600 bytes, and Bluesky takes at most 3,000. Emoji and accents need more than other letters.",
        ),
        (
            post(
                "buffer",
                "youtube",
                "<3",
                &[video()],
                json!({ "title": "T", "categoryId": "1" }),
            ),
            TextForbiddenCharacters,
            "On YouTube, the text cannot contain < or >.",
        ),
        (
            post(
                "postiz",
                "facebook",
                "Hi",
                &[image()],
                json!({ "post_type": "story" }),
            ),
            TextIgnored,
            "Facebook will not show the text of this post.",
        ),
        (
            post(
                "postiz",
                "tiktok-business",
                "Hi",
                &[video()],
                json!({ "privacy_level": "SELF_ONLY" }),
            ),
            MediaUnsupported,
            "TikTok Business does not accept videos here. Remove 1. Or choose the public privacy level: a video always gets the default one of the account.",
        ),
        (
            thread("buffer", "linkedin", json!({})),
            RepliesUnsupported,
            "LinkedIn does not accept a thread here. Move the text into the first post, or remove the other posts.",
        ),
        (
            thread("postiz", "linkedin", json!({})),
            MediaUnsupported,
            "On LinkedIn, only the first post can have media. Remove it from this one.",
        ),
        (
            post(
                "postiz",
                "linkedin",
                "Hi",
                &[image()],
                json!({ "post_as_images_carousel": true }),
            ),
            MediaMissing,
            "LinkedIn needs at least 2 images here. A carousel needs at least 2 images and no video.",
        ),
        (
            post(
                "postiz",
                "x",
                "Hi",
                &vec![image(); 6],
                json!({ "who_can_reply_post": "everyone" }),
            ),
            MediaTooMany,
            "X accepts at most 4 images here. Remove 2.",
        ),
        (
            post("postiz", "farcaster", "Hi", &[video()], json!({})),
            MediaUnsupported,
            "Farcaster does not accept videos here. Remove 1.",
        ),
        (
            post("postiz", "twitch", "Hi", &[image()], json!({})),
            MediaUnsupported,
            "Twitch does not accept attachments here. Remove 1. Postiz would only publish the text.",
        ),
        (
            post("buffer", "bluesky", "Hi", &[image(), video()], json!({})),
            MediaMixed,
            "Bluesky does not accept images and videos together. Keep only one kind.",
        ),
        (
            post("postiz", "nostr", "Hi", &[file("image/heic", 1)], json!({})),
            MediaFormat,
            "HEIC files cannot be posted to Nostr. Convert this one to JPEG.",
        ),
        (
            post("postiz", "nostr", "Hi", &[file("", 1)], json!({})),
            MediaFormat,
            "Files of this type cannot be posted to Nostr.",
        ),
        (
            post(
                "postiz",
                "nostr",
                "Hi",
                &[file("image/svg+xml", 1)],
                json!({}),
            ),
            MediaFormat,
            "SVG files cannot be posted to Nostr. Convert this one to JPEG.",
        ),
        (
            post(
                "postiz",
                "nostr",
                "Hi",
                &[file("application/vnd.ms-excel", 1)],
                json!({}),
            ),
            MediaFormat,
            "Files of this type cannot be posted to Nostr.",
        ),
        (
            post(
                "postiz",
                "nostr",
                "Hi",
                &[file("image/png", 11 << 20)],
                json!({}),
            ),
            MediaTooLarge,
            "This file is too large for Nostr. The limit is 10 MB.",
        ),
        (
            post(
                "direct",
                "telegram",
                "Hi",
                &vec![file("video/mp4", 30 << 20); 2],
                json!({}),
            ),
            MediaTooLarge,
            "These files are too large together for Telegram. The limit for one post is 49 MB.",
        ),
        (
            post(
                "direct",
                "discord",
                "Hi",
                &vec![file("image/png", 9 << 20); 3],
                json!({}),
            ),
            MediaTooLarge,
            "These files are too large together for Discord. The limit for one post is 24 MB.",
        ),
        (
            post("postiz", "dribbble", "Hi", &[shot], json!({ "title": "T" })),
            MediaDimensions,
            "This image is 640×480 pixels. Dribbble only accepts 400×300 or 800×600.",
        ),
        (
            post("direct", "bluesky", "Hi", &[scan], json!({})),
            MediaDimensions,
            "This image is 9000×8000 pixels. Bluesky only accepts images with at most 64 megapixels.",
        ),
        (
            post(
                "direct",
                "linkedin",
                "Hi",
                &[sized(9_000, 4_001)],
                json!({}),
            ),
            MediaDimensions,
            "This image is 9000×4001 pixels. LinkedIn only accepts images with at most 36 megapixels.",
        ),
        (
            post(
                "direct",
                "telegram",
                "Hi",
                &[sized(9_000, 3_000)],
                json!({}),
            ),
            MediaDimensions,
            "This image is 9000×3000 pixels. Telegram only accepts images whose width and height are at most 10000 pixels together.",
        ),
        (
            post("direct", "telegram", "Hi", &[sized(90, 3_000)], json!({})),
            MediaDimensions,
            "This image is 90×3000 pixels. Telegram only accepts images whose longer side is at most 20 times as long as the other one.",
        ),
        (
            post(
                "direct",
                "telegram",
                "Hi",
                std::slice::from_ref(&described),
                json!({}),
            ),
            AltTextIgnored,
            "Telegram has no alt texts, so nobody there gets to see the ones of this post.",
        ),
        (
            post(
                "postiz",
                "instagram",
                "Hi",
                &[described],
                json!({ "post_type": "post" }),
            ),
            AltTextTooLong,
            "This alt text is 1 character over the limit of 1,000 on Instagram.",
        ),
        (
            post("postiz", "discord", "Hi", &[], json!({})),
            SettingMissing,
            "Set the channel. This is required on Discord.",
        ),
        (
            post("postiz", "discord", "Hi", &[], json!({ "channel": 1 })),
            SettingInvalid,
            "The channel must be text.",
        ),
        (
            youtube_with(json!({ "selfDeclaredMadeForKids": "maybe" })),
            SettingInvalid,
            "The made for kids choice must be one of these: yes, no.",
        ),
        (
            post(
                "postiz",
                "tumblr",
                "Hi",
                &[],
                json!({ "link": "example.com" }),
            ),
            SettingInvalid,
            "The link must be a full address, such as https://example.com.",
        ),
        (
            post(
                "postiz",
                "x",
                "Hi",
                &[],
                json!({ "who_can_reply_post": "everyone", "community": "rust" }),
            ),
            SettingInvalid,
            "The community link must look like https://x.com/i/communities/123.",
        ),
        (
            post("buffer", "threads", "Hi", &[], json!({ "topic": "R&D" })),
            SettingInvalid,
            "The topic cannot contain & or . on Threads.",
        ),
        (
            youtube_with(json!({ "thumbnail": { "id": "1" } })),
            SettingInvalid,
            "Choose the thumbnail again. It has no path.",
        ),
        (
            post("buffer", "gmb", "Hi", &[], event),
            SettingInvalid,
            "The end date must be later than the start.",
        ),
        (
            youtube_with(json!({ "title": "T" })),
            SettingTooShort,
            "The title needs at least 2 characters on YouTube.",
        ),
        (
            youtube_with(json!({ "title": "a".repeat(102) })),
            SettingTooLong,
            "The title is 2 characters over the limit of 100 on YouTube.",
        ),
        (
            youtube_with(json!({ "tags": [{ "value": "1", "label": "a".repeat(501) }] })),
            SettingTooLong,
            "YouTube accepts at most 500 characters in all the tags together. Remove 1.",
        ),
        (
            post("buffer", "instagram", "Hi", &[image()], collaborators),
            SettingTooLong,
            "Instagram accepts at most 5 collaborators. Remove 1.",
        ),
        (
            post(
                "buffer",
                "facebook",
                "Hi",
                &[video()],
                json!({ "type": "reel", "firstComment": "Hi" }),
            ),
            SettingRejected,
            "Remove the first comment. Facebook does not support that on this kind of post.",
        ),
        (
            post(
                "postiz",
                "linkedin",
                "Hi",
                &[image()],
                json!({ "url": "https://example.com" }),
            ),
            SettingIgnored,
            "LinkedIn will ignore the link preview of this post.",
        ),
        (
            reminder,
            ReminderUnsupported,
            "Buffer cannot remind you to publish on LinkedIn. Let it publish the post by itself.",
        ),
        (
            toot,
            ReminderUnsupported,
            "Piggy cannot remind you to publish on Mastodon. Let it publish the post by itself.",
        ),
        (
            youtube,
            ManualPublish,
            "Buffer will only remind you. Nobody sees this until you publish it yourself.",
        ),
        (
            post("postiz", "tiktok", "Hi", &[image()], upload),
            ManualPublish,
            "This will wait in your TikTok inbox. Publish it there within 24 hours, or TikTok deletes it. TikTok ignores every setting except the title.",
        ),
        (
            post("postiz", "new-network", "Hi", &[], json!({})),
            UnknownPlatform,
            "Piggy does not know the rules of new-network yet, so it cannot check everything.",
        ),
    ] {
        let problems = report(post).problems;
        let found: Vec<_> = problems
            .iter()
            .map(|problem| (problem.code, &*problem.message))
            .collect();
        assert_eq!(found, [(code, message)]);
        let is_warning = matches!(
            code,
            SettingIgnored | TextIgnored | AltTextIgnored | ManualPublish | UnknownPlatform
        );
        assert_eq!(problems[0].severity == Severity::Warning, is_warning);
    }
}

#[test]
fn articles_have_their_own_rules_for_the_text() {
    let settings = json!({ "title": "Bread", "ai_disclosure_level": "no_ai" });
    let article = |text: &str| {
        let post = post("direct", "devto", text, &[image()], settings.clone());
        let problems = report(post).problems.into_iter();
        let problems = problems.map(|problem| (problem.code, problem.message));
        problems.collect::<Vec<_>>()
    };
    let start =
        "On Dev.to, the text cannot start with ---, because that means something else there.";
    for text in ["---", "---\ntitle: Other\n---\nHi", "\n --- Hi"] {
        let expected = [(Code::TextForbiddenCharacters, start.into())];
        assert_eq!(article(text), expected, "{text}");
    }
    for text in ["Hi\n---\nMore", "-- Hi", &"ä".repeat(400_000)] {
        assert_eq!(article(text), []);
    }
    let long = article(&"ä".repeat(400_001));
    assert_eq!(long[0].0, Code::TextTooLong);
    assert!(long[0].1.contains("at most 800,000"), "{long:?}");
    // A picture alone is no article.
    assert_eq!(article(" ")[0].0, Code::TextMissing);
}

#[test]
fn a_tag_says_what_is_wrong_with_it() {
    let tags = |tag: &str| {
        let settings = json!({ "title": "T", "ai_disclosure_level": "no_ai", "tags": ["ok", tag] });
        let mut report = report(post("direct", "devto", "Hi", &[], settings));
        assert_eq!(report.problems.len(), 1, "{tag}");
        let problem = report.problems.remove(0);
        assert_eq!(problem.setting.as_deref(), Some("tags.1"));
        problem.message
    };
    assert_eq!(
        tags("web dev"),
        "The tag \"web dev\" can only have letters and digits on Dev.to."
    );
    assert_eq!(
        tags(&"a".repeat(32)),
        format!(
            "The tag \"{}\" is 2 characters over the limit of 30 on Dev.to.",
            "a".repeat(32)
        )
    );
}
