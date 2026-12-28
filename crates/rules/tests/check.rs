//! Posts are written as JSON, because that is how the browser and the server make them.

use piggy_rules::{CATALOG, Code, Post, Problem, Report, Service, Severity, check};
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
    // Buffer stops at 20,000, whatever the server allows.
    assert_eq!(
        limit("buffer", "mastodon", &[], json!({}), Some(50_000)),
        Some(20_000)
    );
    assert_eq!(
        limit("buffer", "twitter", &[], json!({}), Some(25_000)),
        Some(25_000)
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

    // YouTube does not accept these, unless a person uploads the video.
    let mut youtube = post(
        "buffer",
        "youtube",
        "1 < 2",
        &[video()],
        json!({ "title": "Maths", "categoryId": "27" }),
    );
    assert_eq!(codes(youtube.clone()), [Code::TextForbiddenCharacters]);
    youtube["reminder"] = json!(true);
    youtube["settings"] = json!({});
    assert_eq!(codes(youtube), [Code::ManualPublish]);
}

#[test]
fn threads_and_comments() {
    assert_eq!(codes(thread("buffer", "twitter", json!({}))), []);
    assert_eq!(codes(thread("postiz", "threads", json!({}))), []);
    // Only text in the comments.
    let report = report(thread("postiz", "linkedin", json!({})));
    assert_eq!(report.problems.len(), 1);
    assert_eq!(report.problems[0].code, Code::MediaUnsupported);
    assert_eq!(report.problems[0].segment, Some(1));
    // Not at all.
    assert_eq!(
        codes(thread("buffer", "linkedin", json!({}))),
        [Code::RepliesUnsupported]
    );

    let article = |status: &str| json!({ "post_type": "article", "article_title": "Title", "article_status": status });
    assert_eq!(codes(thread("postiz", "x", article("published"))), []);
    assert_eq!(
        codes(thread("postiz", "x", article("draft"))),
        [Code::RepliesUnsupported]
    );
    // What is left of an article does not matter once it is a post again.
    let post =
        json!({ "post_type": "post", "article_status": "draft", "who_can_reply_post": "everyone" });
    assert_eq!(codes(thread("postiz", "x", post)), []);
}

#[test]
fn amount_and_kind_of_media() {
    use Code::*;
    let images = |amount| vec![image(); amount];
    let mixed = [image(), video()];
    let document = json!({ "mime": "application/pdf", "bytes": 1000 });
    let story = json!({ "type": "story", "shouldShareToFeed": false });
    let reel = json!({ "type": "reel", "shouldShareToFeed": true });
    let board = json!({ "board": "1" });
    let carousel = json!({ "post_as_images_carousel": true });
    for (service, platform, media, settings, expected) in [
        ("buffer", "mastodon", images(4), json!({}), vec![]),
        (
            "buffer",
            "mastodon",
            images(5),
            json!({}),
            vec![MediaTooMany],
        ),
        (
            "buffer",
            "mastodon",
            mixed.to_vec(),
            json!({}),
            vec![MediaMixed],
        ),
        (
            "buffer",
            "instagram",
            vec![],
            story.clone(),
            vec![MediaMissing],
        ),
        ("buffer", "instagram", images(1), story, vec![]),
        (
            "buffer",
            "instagram",
            images(1),
            reel.clone(),
            vec![MediaUnsupported],
        ),
        ("buffer", "instagram", vec![video()], reel, vec![]),
        (
            "buffer",
            "linkedin",
            vec![document.clone()],
            json!({}),
            vec![],
        ),
        (
            "buffer",
            "linkedin",
            vec![document.clone(), image()],
            json!({}),
            vec![MediaTooMany],
        ),
        (
            "buffer",
            "twitter",
            vec![document],
            json!({}),
            vec![MediaUnsupported],
        ),
        (
            "buffer",
            "threads",
            images(1),
            json!({ "type": "ghost_post" }),
            vec![MediaUnsupported],
        ),
        (
            "postiz",
            "bluesky",
            images(5),
            json!({}),
            vec![MediaTooMany],
        ),
        (
            "postiz",
            "wrapcast",
            vec![video()],
            json!({}),
            vec![MediaUnsupported],
        ),
        (
            "postiz",
            "linkedin",
            images(1),
            carousel.clone(),
            vec![MediaMissing],
        ),
        ("postiz", "linkedin", images(2), carousel, vec![]),
        ("postiz", "pinterest", images(5), board.clone(), vec![]),
        (
            "postiz",
            "pinterest",
            images(6),
            board.clone(),
            vec![MediaTooMany],
        ),
        (
            "postiz",
            "pinterest",
            vec![video()],
            board.clone(),
            vec![MediaMissing],
        ),
        ("postiz", "pinterest", mixed.to_vec(), board, vec![]),
        (
            "postiz",
            "instagram",
            images(1),
            json!({ "post_type": "post", "is_trial_reel": true }),
            vec![MediaUnsupported],
        ),
    ] {
        let post = post(service, platform, "Hi", &media, settings);
        assert_eq!(codes(post.clone()), expected, "{post}");
    }
}

#[test]
fn media_files() {
    let shot = |mime: &str, bytes: u64, width: u32| {
        let media = json!({ "mime": mime, "bytes": bytes, "width": width, "height": 300 });
        post(
            "postiz",
            "dribbble",
            "Hi",
            &[media],
            json!({ "title": "Shot" }),
        )
    };
    assert_eq!(codes(shot("image/png", 1000, 400)), []);
    assert_eq!(codes(shot("image/png", 1000, 401)), [Code::MediaDimensions]);
    assert_eq!(
        codes(shot("image/png", 9 * 1024 * 1024, 400)),
        [Code::MediaTooLarge]
    );
    assert_eq!(codes(shot("image/webp", 1000, 400)), [Code::MediaFormat]);

    // The two services accept different files, for any platform.
    let photo = json!({ "mime": "image/heic", "bytes": 1000 });
    assert_eq!(
        codes(post(
            "buffer",
            "twitter",
            "Hi",
            std::slice::from_ref(&photo),
            json!({})
        )),
        []
    );
    let report = report(post("postiz", "nostr", "Hi", &[image(), photo], json!({})));
    assert_eq!(report.problems.len(), 1);
    assert_eq!(report.problems[0].code, Code::MediaFormat);
    assert_eq!(report.problems[0].media, Some(1));

    let described = json!({ "mime": "image/png", "bytes": 1000, "alt_text": "a".repeat(1_001) });
    let settings = json!({ "post_type": "post" });
    assert_eq!(
        codes(post("postiz", "instagram", "", &[described], settings)),
        [Code::AltTextTooLong]
    );
}

#[test]
fn settings() {
    use Code::*;
    let long = "a".repeat(101);
    let event = |end: &str| {
        json!({ "type": "event", "detailsEvent": {
            "title": "Party",
            "startDate": "2026-03-10T15:00:00.000Z",
            "endDate": end,
            "isFullDayEvent": false,
        } })
    };
    for (service, platform, settings, expected) in [
        (
            "postiz",
            "discord",
            json!({}),
            vec![(SettingMissing, "channel")],
        ),
        (
            "postiz",
            "discord",
            json!({ "channel": " " }),
            vec![(SettingMissing, "channel")],
        ),
        ("postiz", "discord", json!({ "channel": "1" }), vec![]),
        (
            "postiz",
            "discord",
            json!({ "channel": 1 }),
            vec![(SettingInvalid, "channel")],
        ),
        (
            "postiz",
            "x",
            json!({}),
            vec![(SettingMissing, "who_can_reply_post")],
        ),
        (
            "postiz",
            "x",
            json!({ "who_can_reply_post": "nobody", "community": "https://x.com/rust" }),
            vec![
                (SettingInvalid, "who_can_reply_post"),
                (SettingInvalid, "community"),
            ],
        ),
        (
            "postiz",
            "x",
            json!({ "post_type": "article" }),
            vec![
                (SettingMissing, "article_title"),
                (SettingMissing, "article_status"),
            ],
        ),
        (
            "postiz",
            "hashnode",
            json!({ "title": "Short", "publication": "1", "tags": [] }),
            vec![(SettingTooShort, "title"), (SettingMissing, "tags")],
        ),
        (
            "postiz",
            "tumblr",
            json!({ "link": "example.com" }),
            vec![(SettingInvalid, "link")],
        ),
        (
            "postiz",
            "gmb",
            json!({ "callToActionType": "BOOK" }),
            vec![(SettingMissing, "callToActionUrl")],
        ),
        (
            "postiz",
            "gmb",
            json!({ "callToActionType": "NONE" }),
            vec![],
        ),
        (
            "postiz",
            "reddit",
            json!({}),
            vec![(SettingMissing, "subreddit")],
        ),
        (
            "postiz",
            "reddit",
            json!({ "subreddit": [
                { "value": { "subreddit": "rust", "title": "Hi", "type": "self", "is_flair_required": false } },
                { "value": { "subreddit": "rust", "title": "", "type": "link", "is_flair_required": true } },
            ] }),
            vec![
                (SettingMissing, "subreddit.1.value.title"),
                (SettingMissing, "subreddit.1.value.url"),
                (SettingMissing, "subreddit.1.value.flair"),
            ],
        ),
        (
            "buffer",
            "googlebusiness",
            event("2026-03-10T16:00:00.000Z"),
            vec![],
        ),
        (
            "buffer",
            "googlebusiness",
            event("2026-03-10T14:00:00.000Z"),
            vec![(SettingInvalid, "detailsEvent.endDate")],
        ),
        (
            "buffer",
            "threads",
            json!({ "topic": "R&D" }),
            vec![(SettingInvalid, "topic")],
        ),
        (
            "buffer",
            "facebook",
            json!({ "type": "reel", "firstComment": "Hi" }),
            vec![(SettingRejected, "firstComment")],
        ),
    ] {
        // Stories and reels need a video. The others work without media.
        let media = if settings["type"] == "reel" {
            vec![video()]
        } else {
            vec![]
        };
        let report = report(post(service, platform, "Hi", &media, settings.clone()));
        let problems: Vec<_> = report
            .problems
            .iter()
            .map(|problem| (problem.code, problem.setting.as_deref().unwrap()))
            .collect();
        assert_eq!(problems, expected, "{platform} {settings}");
    }

    let video_with = |settings| codes(post("postiz", "youtube", "", &[video()], settings));
    assert_eq!(
        video_with(json!({ "title": "Title", "type": "public" })),
        []
    );
    assert_eq!(
        video_with(json!({ "title": long, "type": "public" })),
        [SettingTooLong]
    );
    // 500 characters in all the tags together.
    let tags = |amount| vec![json!({ "value": "x", "label": "a".repeat(50) }); amount];
    assert_eq!(
        video_with(json!({ "title": "Title", "type": "public", "tags": tags(10) })),
        []
    );
    assert_eq!(
        video_with(json!({ "title": "Title", "type": "public", "tags": tags(11) })),
        [SettingTooLong]
    );
}

#[test]
fn warnings_do_not_block_the_post() {
    let link = json!({ "url": "https://example.com" });
    assert_eq!(
        codes(post("postiz", "linkedin", "Hi", &[], link.clone())),
        []
    );
    let upload = json!({
        "privacy_level": "SELF_ONLY", "duet": false, "stitch": false, "comment": true, "autoAddMusic": "no",
        "brand_content_toggle": false, "brand_organic_toggle": false, "content_posting_method": "UPLOAD",
    });
    for (post, code) in [
        (
            post("postiz", "linkedin", "Hi", &[image()], link),
            Code::SettingIgnored,
        ),
        (
            post("postiz", "tiktok", "Hi", &[image()], upload),
            Code::ManualPublish,
        ),
    ] {
        let problems = report(post).problems;
        assert_eq!(problems.len(), 1);
        assert_eq!(
            (problems[0].severity, problems[0].code),
            (Severity::Warning, code)
        );
    }
}

/// An empty post breaks most rules at once, so this reads every message that can be missing.
#[test]
fn messages_are_sentences() {
    for rules in CATALOG {
        let service = if rules.service == Service::Buffer {
            "buffer"
        } else {
            "postiz"
        };
        for media in [vec![], vec![image(); 50], vec![video(); 3]] {
            for problem in report(post(service, rules.platform.id, "", &media, json!({}))).problems
            {
                let message = &problem.message;
                assert!(message.starts_with(char::is_uppercase), "{message}");
                assert!(
                    message.ends_with('.') && !message.contains("  "),
                    "{message}"
                );
            }
        }
    }
}
