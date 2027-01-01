use piggy_rules::{CATALOG, Code, Counting, Service, check, find};
use serde_json::{Value, json};

#[test]
fn every_platform_of_every_service() {
    let limits = |service| -> Vec<_> {
        CATALOG
            .iter()
            .filter(|rules| rules.service == service)
            .map(|rules| (rules.platform.id, rules.text_limit.unwrap()))
            .collect()
    };
    // https://developers.buffer.com/guides/character-limits.md#limit-per-network
    let mut buffer = limits(Service::Buffer);
    buffer.sort();
    assert_eq!(
        buffer,
        [
            ("bluesky", 300),
            ("facebook", 5_000),
            ("gmb", 1_500),
            ("instagram", 2_200),
            ("linkedin", 3_000),
            ("mastodon", 500),
            ("pinterest", 500),
            ("substack", 10_000),
            ("threads", 500),
            ("tiktok", 4_000),
            ("x", 280),
            ("youtube", 5_000),
        ]
    );
    // https://docs.postiz.com/general/platforms/overview#every-platform
    let mut postiz = limits(Service::Postiz);
    postiz.sort();
    assert_eq!(
        postiz,
        [
            ("bluesky", 300),
            ("devto", 100_000),
            ("discord", 1_980),
            ("dribbble", 40_000),
            ("facebook", 63_206),
            ("farcaster", 800),
            ("gmb", 1_500),
            ("hashnode", 10_000),
            ("instagram", 2_200),
            ("instagram-standalone", 2_200),
            ("kick", 500),
            ("lemmy", 10_000),
            ("linkedin", 3_000),
            ("linkedin-page", 3_000),
            ("listmonk", 300_000),
            ("mastodon", 500),
            ("medium", 100_000),
            ("mewe", 63_206),
            ("moltbook", 300),
            ("nostr", 100_000),
            ("pinterest", 500),
            ("reddit", 10_000),
            ("skool", 50_000),
            ("slack", 400_000),
            ("telegram", 4_096),
            ("threads", 500),
            ("tiktok", 2_000),
            ("tiktok-business", 2_000),
            ("tumblr", 32_768),
            ("twitch", 500),
            ("vk", 2_048),
            ("whop", 50_000),
            ("wordpress", 100_000),
            ("x", 280),
            ("youtube", 5_000),
        ]
    );
    // Articles have no limit in characters.
    let direct = CATALOG.iter().filter(|one| one.service == Service::Direct);
    let direct = direct.map(|rules| (rules.platform.id, rules.text_limit));
    assert_eq!(
        direct.collect::<Vec<_>>(),
        [
            ("mastodon", Some(500)),
            ("bluesky", Some(300)),
            ("telegram", Some(4_096)),
            ("discord", Some(2_000)),
            ("devto", None),
            ("wordpress", None),
            ("x", Some(280)),
            ("linkedin", Some(3_000)),
            ("instagram", Some(2_200)),
        ]
    );
}

#[test]
fn services_have_their_own_names_for_platforms() {
    for (service, identifier, name) in [
        (Service::Buffer, "twitter", "X"),
        (Service::Buffer, "googlebusiness", "Google Business Profile"),
        (Service::Postiz, "x", "X"),
        (Service::Postiz, "gmb", "Google Business Profile"),
        (Service::Postiz, "wrapcast", "Farcaster"),
        (Service::Postiz, "warpcast", "Farcaster"),
    ] {
        assert_eq!(find(service, identifier).unwrap().platform.name, name);
    }
    assert!(find(Service::Buffer, "reddit").is_none());
    assert!(find(Service::Postiz, "substack").is_none());
    assert!(find(Service::Direct, "threads").is_none());
}

#[test]
fn limits_of_paid_accounts() {
    for rules in CATALOG {
        let expected = match (rules.service, rules.platform.id) {
            (Service::Buffer, "x") => Some(25_000),
            (Service::Postiz, "x") => Some(4_000),
            _ => None,
        };
        assert_eq!(rules.paid_text_limit, expected);
    }
}

#[test]
fn postiz_counts_like_its_code() {
    let counting = |platform| find(Service::Postiz, platform).unwrap().counting;
    assert_eq!(counting("x"), Counting::X);
    assert_eq!(counting("threads"), Counting::CodePoints);
    assert_eq!(counting("bluesky"), Counting::Utf16);
}

/// The smallest post that each channel accepts: its media and its settings.
/// In every table, `i` is an image, `v` is a video and `d` is a document.
#[rustfmt::skip]
fn smallest_posts() -> Vec<(&'static str, &'static str, Value)> {
    let target = |value: Value| json!({ "subreddit": [{ "value": value }] });
    vec![
        ("buffer bluesky", "", json!({})),
        ("buffer facebook", "", json!({ "type": "post" })),
        ("buffer gmb", "", json!({ "type": "whats_new" })),
        ("buffer instagram", "i", json!({ "type": "post", "shouldShareToFeed": false })),
        ("buffer linkedin", "", json!({})),
        ("buffer mastodon", "", json!({})),
        ("buffer pinterest", "i", json!({ "boardServiceId": "1" })),
        ("buffer substack", "", json!({})),
        ("buffer threads", "", json!({})),
        ("buffer tiktok", "i", json!({})),
        ("buffer x", "", json!({})),
        ("buffer youtube", "v", json!({ "title": "T", "categoryId": "27" })),
        ("postiz bluesky", "", json!({})),
        ("postiz devto", "", json!({ "title": "Ti" })),
        ("postiz discord", "", json!({ "channel": "1" })),
        ("postiz dribbble", "i", json!({ "title": "T" })),
        ("postiz facebook", "", json!({})),
        ("postiz farcaster", "", json!({})),
        ("postiz gmb", "", json!({})),
        ("postiz hashnode", "", json!({
            "title": "Title!", "publication": "1", "tags": [{ "value": "1", "label": "rust" }],
        })),
        ("postiz instagram", "i", json!({ "post_type": "post" })),
        ("postiz instagram-standalone", "i", json!({ "post_type": "post" })),
        ("postiz kick", "", json!({})),
        ("postiz lemmy", "", target(json!({ "subreddit": "rs", "id": "1", "title": "Ti" }))),
        ("postiz linkedin", "", json!({})),
        ("postiz linkedin-page", "", json!({})),
        ("postiz listmonk", "", json!({ "subject": "S", "preview": "", "list": "1" })),
        ("postiz mastodon", "", json!({})),
        ("postiz medium", "", json!({ "title": "Ti", "subtitle": "Su" })),
        ("postiz mewe", "", json!({ "postType": "timeline" })),
        ("postiz moltbook", "", json!({ "submolt": "1" })),
        ("postiz nostr", "", json!({})),
        ("postiz pinterest", "i", json!({ "board": "1" })),
        ("postiz reddit", "", target(json!({
            "subreddit": "rust", "title": "Ti", "type": "self", "is_flair_required": false,
        }))),
        ("postiz skool", "", json!({ "group": "1", "label": "1", "title": "T" })),
        ("postiz slack", "", json!({ "channel": "1" })),
        ("postiz telegram", "", json!({})),
        ("postiz threads", "", json!({})),
        ("postiz tiktok", "i", json!({
            "privacy_level": "SELF_ONLY", "duet": false, "stitch": false, "comment": false,
            "autoAddMusic": "no", "brand_content_toggle": false, "brand_organic_toggle": false,
            "content_posting_method": "DIRECT_POST",
        })),
        ("postiz tiktok-business", "", json!({})),
        ("postiz tumblr", "", json!({})),
        ("postiz twitch", "", json!({})),
        ("postiz vk", "", json!({})),
        ("postiz whop", "", json!({ "company": "1", "experience": "1" })),
        ("postiz wordpress", "", json!({ "title": "Ti", "type": "post" })),
        ("postiz x", "", json!({ "who_can_reply_post": "everyone" })),
        ("postiz youtube", "v", json!({ "title": "Ti", "type": "public" })),
        ("direct mastodon", "", json!({})),
        ("direct bluesky", "", json!({})),
        ("direct telegram", "", json!({})),
        ("direct discord", "", json!({})),
        ("direct devto", "", json!({ "title": "T", "ai_disclosure_level": "no_ai" })),
        ("direct wordpress", "", json!({ "title": "T" })),
        ("direct x", "", json!({})),
        ("direct linkedin", "", json!({})),
        ("direct instagram", "i", json!({})),
    ]
}

/// The smallest post for this channel.
fn post(channel: &str) -> Value {
    let posts = smallest_posts();
    let (_, media, settings) = posts.iter().find(|(name, ..)| *name == channel).unwrap();
    let (service, platform) = channel.split_once(' ').unwrap();
    json!({
        "service": service,
        "platform": platform,
        "segments": [{ "text": "Hi", "media": files(media) }],
        "settings": settings,
    })
}

fn files(kinds: &str) -> Value {
    let file = |kind| {
        let mime = match kind {
            'i' => "image/png",
            'v' => "video/mp4",
            _ => "application/pdf",
        };
        json!({ "mime": mime, "bytes": 1000 })
    };
    kinds.chars().map(file).collect()
}

/// Adds settings such as `{ "subreddit.0.value.title": "Title" }`.
fn set(post: &mut Value, settings: &Value) {
    for (path, value) in settings.as_object().unwrap() {
        let mut target = &mut post["settings"];
        for key in path.split('.') {
            target = match key.parse::<usize>() {
                Ok(index) => &mut target[index],
                Err(_) => &mut target[key],
            };
        }
        *target = value.clone();
    }
}

fn add_reply(post: &mut Value) {
    let segments = post["segments"].as_array_mut().unwrap();
    segments.push(json!({ "text": "Two" }));
}

/// The code of each problem, and the setting it is about.
fn problems(post: &Value) -> Vec<(Code, String)> {
    let post = serde_json::from_value(post.clone()).unwrap();
    let problems = check(&post).problems.into_iter();
    problems
        .map(|problem| (problem.code, problem.setting.unwrap_or_default()))
        .collect()
}

fn codes(post: &Value) -> Vec<Code> {
    problems(post).into_iter().map(|(code, _)| code).collect()
}

fn letters(amount: usize) -> Value {
    "a".repeat(amount).into()
}

/// Posts that need more settings than the smallest one, because of the others that they have.
#[rustfmt::skip]
fn posts_with_more_settings() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("buffer gmb", "", json!({ "type": "event", "detailsEvent": {
            "title": "T", "isFullDayEvent": true,
            "startDate": "2026-03-10T15:00:00Z", "endDate": "2026-03-10T16:00:00Z",
        } })),
        ("buffer gmb", "", json!({ "type": "offer", "detailsOffer": {
            "title": "T", "startDate": "2026-03-10T15:00:00Z", "endDate": "2026-03-10T16:00:00Z",
        } })),
        ("postiz x", "", json!({ "post_type": "article", "article_title": "T", "article_status": "draft" })),
        ("postiz reddit", "", json!({ "subreddit": [{ "value": {
            "subreddit": "rust", "title": "Ti", "type": "link", "url": "https://a.com",
            "is_flair_required": true, "flair": { "id": "1", "name": "News" },
        } }] })),
        ("postiz gmb", "", json!({ "topicType": "EVENT", "eventTitle": "T", "eventStartDate": "2026-03-10", "eventEndDate": "2026-03-11" })),
        ("postiz gmb", "", json!({ "callToActionType": "BOOK", "callToActionUrl": "https://a.com" })),
        ("postiz mewe", "", json!({ "postType": "group", "group": "1" })),
        ("postiz farcaster", "", json!({ "subreddit": [{ "value": { "id": "1" } }] })),
        ("postiz medium", "", json!({ "title": "Ti", "subtitle": "Su", "tags": [{ "value": "1", "label": "rust" }] })),
        ("postiz devto", "", json!({ "title": "Ti", "tags": [{ "value": "1", "label": "rust" }] })),
        ("postiz instagram", "v", json!({ "post_type": "post", "audio": { "id": "1" } })),
        ("postiz tiktok", "v", json!({
            "privacy_level": "SELF_ONLY", "duet": true, "stitch": true, "comment": true,
            "autoAddMusic": "no", "brand_content_toggle": true, "brand_organic_toggle": true,
            "content_posting_method": "DIRECT_POST", "video_made_with_ai": true,
        })),
        ("buffer facebook", "", json!({ "type": "post", "linkAttachment": { "url": "https://a.com" } })),
    ]
}

/// The path of every setting, except for the objects that only hold others.
fn paths(value: &Value, path: &str) -> Vec<String> {
    // What the user picks is one setting.
    if ["audio", "tags.0"].contains(&path) || path.ends_with("flair") {
        return vec![path.to_owned()];
    }
    let inside = |(key, value): (String, &Value)| match path {
        "" => paths(value, &key),
        _ => paths(value, &format!("{path}.{key}")),
    };
    match value {
        Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| (key.clone(), value))
            .flat_map(inside)
            .collect(),
        Value::Array(items) => std::iter::once(path.to_owned())
            .chain(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, value)| (index.to_string(), value))
                    .flat_map(inside),
            )
            .collect(),
        _ => vec![path.to_owned()],
    }
}

#[test]
fn every_setting_that_a_post_needs() {
    assert_eq!(smallest_posts().len(), CATALOG.len());
    // These choose the kind of post, and the platforms have a default for them.
    let optional = [
        "postiz x post_type",
        "postiz gmb topicType",
        "postiz gmb callToActionType",
        "postiz farcaster subreddit",
        "postiz tiktok video_made_with_ai",
        "postiz medium tags",
        "postiz devto tags",
        "postiz instagram audio",
    ];
    for (channel, media, settings) in [smallest_posts(), posts_with_more_settings()].concat() {
        let mut valid = post(channel);
        valid["segments"][0]["media"] = files(media);
        valid["settings"] = settings.clone();
        assert_eq!(problems(&valid), [], "{channel}");
        for path in paths(&settings, "") {
            let problem = |value: Value| {
                let mut post = valid.clone();
                set(&mut post, &json!({ (path.as_str()): value }));
                let problems = problems(&post).into_iter();
                problems
                    .filter(|(_, setting)| *setting == path)
                    .map(|(code, _)| code)
                    .collect::<Vec<_>>()
            };
            let name = format!("{channel} {path}");
            let is_item = path.ends_with(".0");
            if !optional.contains(&&*name) {
                let missing = if is_item {
                    Code::SettingInvalid
                } else {
                    Code::SettingMissing
                };
                assert_eq!(problem(json!(null)), [missing], "{name}");
            }
            // Always the wrong type, or an object without its fields.
            assert_eq!(problem(json!({ "a": 1 })), [Code::SettingInvalid], "{name}");
        }
        if !media.is_empty() {
            valid["segments"][0]["media"] = json!([]);
            assert!(codes(&valid).contains(&Code::MediaMissing), "{channel}");
        }
    }
}

#[test]
#[rustfmt::skip]
fn every_value_that_a_setting_accepts() {
    let rows = [
        ("buffer facebook", "type", "post"), // The others need media.
        ("buffer gmb", "type", "whats_new"), // The others need more settings.
        ("buffer instagram", "type", "post story"),
        ("buffer youtube", "categoryId", "1 2 10 15 17 19 20 22 23 24 25 26 27 28 29"),
        ("buffer youtube", "privacy", "public unlisted private"),
        ("postiz x", "post_type", "post"),
        ("postiz x", "who_can_reply_post", "everyone following mentionedUsers subscribers verified"),
        ("postiz facebook", "post_type", "post"),
        ("postiz reddit", "subreddit.0.value.type", "self"),
        ("postiz instagram", "post_type", "post story"),
        ("postiz instagram", "graduation_strategy", "MANUAL SS_PERFORMANCE"),
        ("postiz youtube", "type", "public unlisted private"),
        ("postiz youtube", "selfDeclaredMadeForKids", "yes no"),
        ("postiz gmb", "topicType", "STANDARD OFFER"),
        ("postiz gmb", "callToActionType", "NONE"),
        ("postiz tiktok", "privacy_level", "PUBLIC_TO_EVERYONE MUTUAL_FOLLOW_FRIENDS FOLLOWER_OF_CREATOR SELF_ONLY"),
        ("postiz tiktok", "autoAddMusic", "yes no"),
        ("postiz twitch", "messageType", "message announcement"),
        ("postiz wordpress", "status", "publish draft pending private"),
        ("postiz mewe", "postType", "timeline"),
        ("direct mastodon", "visibility", "public unlisted followers_only"),
        ("direct bluesky", "replies", "everyone mentioned following followers nobody"),
        ("direct bluesky", "content_warning", "suggestive nudity adult graphic_media"),
        ("direct devto", "ai_disclosure_level", "no_ai some_ai fully_autonomous not_disclosed"),
        ("direct instagram", "type", "post story"), // A reel needs a video.
    ];
    for (channel, path, values) in rows {
        for value in values.split(' ') {
            let mut post = post(channel);
            set(&mut post, &json!({ path: value }));
            assert_eq!(problems(&post), [], "{channel} {path} {value}");
        }
    }
    for button in ["BOOK", "ORDER", "SHOP", "LEARN_MORE", "SIGN_UP", "GET_OFFER", "CALL"] {
        let mut post = post("postiz gmb");
        set(&mut post, &json!({ "callToActionType": button, "callToActionUrl": "https://a.com" }));
        assert_eq!(problems(&post), [], "{button}");
    }
    for color in ["primary", "blue", "green", "orange", "purple"] {
        let mut post = post("postiz twitch");
        set(&mut post, &json!({ "messageType": "announcement", "announcementColor": color }));
        assert_eq!(problems(&post), [], "{color}");
    }
    for kind in ["image", "video", "media"] {
        let mut post = post("postiz reddit");
        set(&mut post, &json!({ "subreddit.0.value.type": kind }));
        // It is a media post, so the only problem is that there is no media.
        assert_eq!(codes(&post), [Code::MediaMissing], "{kind}");
    }
}

/// Each row has one setting with a value that is accepted and one that is not. Some rows need
/// other settings first.
#[test]
#[rustfmt::skip]
fn settings() {
    use Code::*;
    let none = || json!({});
    let tags = |amount: usize, label: &str| json!(vec![json!({ "value": "1", "label": label }); amount]);
    let event = || json!({
        "type": "event", "detailsEvent.title": "T", "detailsEvent.isFullDayEvent": true,
        "detailsEvent.startDate": "2026-03-10T15:00:00Z", "detailsEvent.endDate": "2026-03-10T16:00:00Z",
    });
    let offer = || json!({
        "type": "offer", "detailsOffer.title": "T",
        "detailsOffer.startDate": "2026-03-10T15:00:00Z", "detailsOffer.endDate": "2026-03-10T16:00:00Z",
    });
    let article = || json!({ "post_type": "article", "article_title": "T", "article_status": "draft" });

    let google_event = || json!({
        "topicType": "EVENT", "eventTitle": "T", "eventStartDate": "2026-03-10", "eventEndDate": "2026-03-11",
    });

    // Without one of the fields it needs.
    let object = |keys: &str, but: &str| -> Value {
        keys.split(' ').filter(|key| *key != but).map(|key| (key.to_owned(), json!(1))).collect()
    };
    let song = "audioId title duration type";

    let rows = vec![
        ("buffer facebook", none(), "type", json!("post"), json!("video"), SettingInvalid),
        ("buffer facebook", none(), "firstComment", letters(5_000), letters(5_001), SettingTooLong),
        ("buffer facebook", none(), "linkAttachment.url", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("buffer gmb", none(), "type", json!("whats_new"), json!("news"), SettingInvalid),
        ("buffer gmb", event(), "detailsEvent.title", letters(58), letters(59), SettingTooLong),
        ("buffer gmb", event(), "detailsEvent.title", letters(1), json!(""), SettingMissing),
        ("buffer gmb", event(), "detailsEvent.endDate", json!("2026-03-10T15:00:00.001Z"), json!("2026-03-10T15:00:00.000Z"), SettingInvalid),
        ("buffer gmb", event(), "detailsEvent.startDate", json!("2026-03-10T15:00Z"), json!("Saturday, 6 pm"), SettingInvalid),
        ("buffer gmb", event(), "detailsEvent.startDate", json!("2026-03-10T15:00:00.5Z"), json!("2026-03-10T15:00:00"), SettingInvalid),
        ("buffer gmb", event(), "detailsEvent.endDate", json!("2026-03-10T17:00:00-05:00"), json!("2026-03-11"), SettingInvalid),
        ("buffer gmb", offer(), "detailsOffer.startDate", json!("2026-03-10T15:00:00Z"), json!("2026-03-10T15:00:00+1"), SettingInvalid),
        ("buffer gmb", offer(), "detailsOffer.title", letters(58), letters(59), SettingTooLong),
        ("buffer gmb", offer(), "detailsOffer.endDate", json!("2026-03-10T14:00:00-05:00"), json!("2026-03-09T15:00:00Z"), SettingInvalid),
        ("buffer gmb", json!({
            "type": "offer", "detailsOffer.title": "T", "detailsOffer.startDate": "2026-03-10T15:00:00.000+01:00",
        }), "detailsOffer.endDate", json!("2026-03-10T15:01+01:00"), json!("2026-03-10T15:00+01:00"), SettingInvalid),
        ("buffer instagram", none(), "type", json!("story"), json!("video"), SettingInvalid),
        ("buffer instagram", none(), "shouldShareToFeed", json!(true), json!("yes"), SettingInvalid),
        ("buffer instagram", none(), "firstComment", letters(2_200), letters(2_201), SettingTooLong),
        ("buffer instagram", none(), "collaborators", json!(["a", "b", "c", "d", "e"]), json!(["a", "b", "c", "d", "e", "f"]), SettingTooLong),
        ("buffer instagram", none(), "collaborators", json!(["a"]), json!("a"), SettingInvalid),
        ("buffer instagram", json!({ "collaborators": ["a"] }), "collaborators.0", json!("b"), json!(false), SettingInvalid),
        ("buffer instagram", json!({ "collaborators": ["a"] }), "collaborators.0", json!("b"), json!("  "), SettingTooShort),
        ("buffer instagram", none(), "audio", object(song, ""), object(song, "audioId"), SettingInvalid),
        ("buffer instagram", none(), "audio", object(song, ""), object(song, "title"), SettingInvalid),
        ("buffer instagram", none(), "audio", object(song, ""), object(song, "duration"), SettingInvalid),
        ("buffer instagram", none(), "audio", object(song, ""), object(song, "type"), SettingInvalid),
        ("buffer linkedin", none(), "linkAttachment", json!({ "url": "https://a.com" }), json!(false), SettingInvalid),
        ("buffer linkedin", none(), "firstComment", letters(1_250), letters(1_251), SettingTooLong),
        ("buffer linkedin", none(), "linkAttachment.url", json!("http://a.com"), json!("https://"), SettingInvalid),
        ("buffer pinterest", none(), "title", letters(100), letters(101), SettingTooLong),
        ("buffer substack", none(), "linkAttachment.url", json!("https://a.com"), json!("https://a b"), SettingInvalid),
        ("buffer threads", none(), "topic", letters(50), letters(51), SettingTooLong),
        ("buffer threads", none(), "topic", json!("R and D"), json!("R&D"), SettingInvalid),
        ("buffer threads", none(), "topic", json!("Node js"), json!("Node.js"), SettingInvalid),
        ("buffer tiktok", none(), "title", letters(90), letters(91), SettingTooLong),
        ("buffer tiktok", none(), "isBrandedContent", json!(true), json!("yes"), SettingInvalid),
        ("buffer tiktok", none(), "isBrandOrganic", json!(true), json!("yes"), SettingInvalid),
        ("buffer youtube", none(), "title", letters(100), letters(101), SettingTooLong),
        ("buffer youtube", none(), "title", json!("1 and 2"), json!("1 < 2"), SettingInvalid),
        ("buffer youtube", none(), "categoryId", json!("1"), json!("3"), SettingInvalid),
        ("buffer youtube", none(), "privacy", json!("unlisted"), json!("friends"), SettingInvalid),

        ("postiz x", none(), "who_can_reply_post", json!("verified"), json!("nobody"), SettingInvalid),
        ("postiz x", none(), "post_type", json!("post"), json!("thread"), SettingInvalid),
        ("postiz x", none(), "community", json!("https://x.com/i/communities/1493446837214187523"), json!("https://x.com/i/communities/rust"), SettingInvalid),
        ("postiz x", none(), "community", json!("https://x.com/i/communities/1"), json!("https://x.com/i/communities/"), SettingInvalid),
        ("postiz x", article(), "article_status", json!("draft"), json!("ready"), SettingInvalid),
        ("postiz gmb", google_event(), "eventStartDate", json!("2026-03-10"), json!("2026-03-10T15:00:00Z"), SettingInvalid),
        ("postiz gmb", google_event(), "eventEndDate", json!("2026-03-12"), json!("3 March 2026"), SettingInvalid),
        ("postiz gmb", google_event(), "eventEndDate", json!("2028-02-29"), json!("2026-02-29"), SettingInvalid),
        ("postiz gmb", google_event(), "eventEndDate", json!("2026-12-31"), json!("2026-13-01"), SettingInvalid),
        ("postiz gmb", google_event(), "eventEndDate", json!("2026-04-30"), json!("2026-04-31"), SettingInvalid),
        ("postiz gmb", google_event(), "eventEndDate", json!("2026-04-30"), json!("0026-04-30"), SettingInvalid),
        ("buffer gmb", event(), "detailsEvent.startDate", json!("2026-03-10T00:59:59Z"), json!("2026-03-09T24:00:00Z"), SettingInvalid),
        ("buffer gmb", event(), "detailsEvent.startDate", json!("2026-03-10T15:59+02:00"), json!("2026-03-10T15:60+02:00"), SettingInvalid),
        ("buffer gmb", event(), "detailsEvent.startDate", json!("2026-03-10T15:00-05:30"), json!("2026-03-10T15:00Z05:30"), SettingInvalid),
        // These mean nothing for the other type of post.
        ("postiz x", article(), "who_can_reply_post", json!("nobody"), json!(null), Empty),
        ("postiz x", none(), "article_status", json!("ready"), json!(null), Empty),
        ("postiz linkedin", none(), "url", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz linkedin-page", none(), "url", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz linkedin", none(), "post_as_images_carousel", json!(false), json!(0), SettingInvalid),
        ("postiz facebook", none(), "url", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz facebook", none(), "post_type", json!("post"), json!("reel"), SettingInvalid),
        ("postiz facebook", none(), "text_format_preset_id", json!("1"), json!(1), SettingInvalid),
        ("postiz facebook", none(), "made_with_ai", json!(true), json!("yes"), SettingInvalid),
        ("postiz reddit", none(), "subreddit.0.value.subreddit", letters(2), letters(1), SettingTooShort),
        ("postiz reddit", json!({ "subreddit.0.value.is_flair_required": true }), "subreddit.0.value.flair", object("id name", ""), object("id name", "id"), SettingInvalid),
        ("postiz reddit", json!({ "subreddit.0.value.is_flair_required": true }), "subreddit.0.value.flair", object("id name", ""), object("id name", "name"), SettingInvalid),
        ("postiz reddit", json!({ "subreddit.0.value.is_flair_required": true }), "subreddit.0.value.flair", object("id name", ""), json!(false), SettingInvalid),
                ("postiz reddit", none(), "subreddit.0.value.title", letters(2), letters(1), SettingTooShort),
        ("postiz reddit", none(), "subreddit.0.value.type", json!("self"), json!("poll"), SettingInvalid),
        ("postiz reddit", json!({ "subreddit.0.value.type": "link" }), "subreddit.0.value.url", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz instagram", none(), "post_type", json!("story"), json!("reel"), SettingInvalid),
        ("postiz instagram", none(), "is_trial_reel", json!(false), json!("false"), SettingInvalid),
        ("postiz instagram", none(), "graduation_strategy", json!("SS_PERFORMANCE"), json!("AUTO"), SettingInvalid),
        ("postiz instagram-standalone", none(), "post_type", json!("story"), json!("reel"), SettingInvalid),
        ("postiz instagram-standalone", none(), "graduation_strategy", json!("MANUAL"), json!("AUTO"), SettingInvalid),
        ("postiz youtube", none(), "title", letters(2), letters(1), SettingTooShort),
        ("postiz youtube", none(), "title", letters(100), letters(101), SettingTooLong),
        ("postiz youtube", none(), "type", json!("private"), json!("friends"), SettingInvalid),
        ("postiz youtube", none(), "selfDeclaredMadeForKids", json!("yes"), json!(true), SettingInvalid),
        ("postiz youtube", none(), "thumbnail", object("id path", ""), object("id path", "id"), SettingInvalid),
        ("postiz youtube", none(), "thumbnail", object("id path", ""), object("id path", "path"), SettingInvalid),
        ("postiz youtube", json!({ "tags": tags(1, "a") }), "tags.0", json!({ "value": "1", "label": "a" }), json!({}), SettingInvalid),
        ("postiz youtube", none(), "tags", tags(10, &"a".repeat(50)), tags(501, "a"), SettingTooLong),
        ("postiz gmb", none(), "topicType", json!("OFFER"), json!("NEWS"), SettingInvalid),
        ("postiz gmb", json!({ "callToActionUrl": "https://a.com" }), "callToActionType", json!("CALL"), json!("PAY"), SettingInvalid),
        ("postiz gmb", json!({ "callToActionType": "BOOK" }), "callToActionUrl", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz gmb", none(), "offerRedeemUrl", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz tiktok", none(), "title", letters(90), letters(91), SettingTooLong),
        ("postiz tiktok", none(), "privacy_level", json!("PUBLIC_TO_EVERYONE"), json!("public"), SettingInvalid),
        ("postiz tiktok", none(), "autoAddMusic", json!("yes"), json!("maybe"), SettingInvalid),
        ("postiz tiktok", none(), "content_posting_method", json!("DIRECT_POST"), json!("DRAFT"), SettingInvalid),
        ("postiz pinterest", none(), "title", letters(100), letters(101), SettingTooLong),
        ("postiz pinterest", none(), "title", json!(" ".repeat(100)), json!(" ".repeat(101)), SettingTooLong),
        ("postiz pinterest", none(), "link", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz dribbble", none(), "team", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz slack", none(), "channel", json!("1"), json!(" "), SettingMissing),
        ("postiz twitch", none(), "messageType", json!("announcement"), json!("shout"), SettingInvalid),
        ("postiz twitch", json!({ "messageType": "announcement" }), "announcementColor", json!("purple"), json!("red"), SettingInvalid),
        ("postiz lemmy", none(), "subreddit.0.value.subreddit", letters(2), letters(1), SettingTooShort),
        ("postiz lemmy", none(), "subreddit.0.value.title", letters(2), letters(1), SettingTooShort),
        ("postiz lemmy", none(), "subreddit.0.value.url", json!(""), json!("a.com"), SettingInvalid),
        ("postiz farcaster", none(), "subreddit", json!([]), json!("rust"), SettingInvalid),
        ("postiz medium", none(), "title", letters(2), letters(1), SettingTooShort),
        ("postiz medium", none(), "subtitle", letters(2), letters(1), SettingTooShort),
        ("postiz medium", none(), "canonical", json!("https://a.com"), json!("a.com"), SettingInvalid),
        // Postiz only sends the label.
        ("postiz youtube", json!({ "tags": tags(1, "a") }), "tags.0.value", json!(""), json!("1"), Empty),
        ("postiz medium", json!({ "tags": tags(1, "a") }), "tags.0", object("value label", ""), object("value label", "label"), SettingInvalid),
        ("postiz medium", none(), "tags", tags(4, "rust"), tags(5, "rust"), SettingTooLong),
        ("postiz devto", none(), "title", letters(2), letters(1), SettingTooShort),
        ("postiz devto", none(), "canonical", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz devto", none(), "main_image", object("id path", ""), json!({}), SettingInvalid),
        // The documented type, and the one that the code of Postiz needs.
        ("postiz devto", json!({ "tags": tags(1, "a") }), "tags.0.value", json!("42"), json!(42), Empty),
        ("postiz devto", none(), "tags", tags(4, "rust"), tags(5, "rust"), SettingTooLong),
        ("postiz hashnode", none(), "title", letters(6), letters(5), SettingTooShort),
        ("postiz hashnode", none(), "main_image", object("id path", ""), json!({}), SettingInvalid),
        ("postiz hashnode", none(), "subtitle", letters(2), letters(1), SettingTooShort),
        ("postiz hashnode", none(), "canonical", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz hashnode", none(), "tags", tags(1, "rust"), json!([]), SettingMissing),
        ("postiz wordpress", none(), "title", letters(2), letters(1), SettingTooShort),
        ("postiz wordpress", none(), "main_image", object("id path", ""), json!({}), SettingInvalid),
        ("postiz wordpress", json!({ "tags": [1] }), "tags.0", json!(2), json!(null), SettingInvalid),
        ("postiz wordpress", none(), "status", json!("pending"), json!("live"), SettingInvalid),
        ("postiz wordpress", json!({ "tags": [1] }), "tags.0", json!(12), json!("music"), SettingInvalid),
        ("postiz wordpress", json!({ "categories": [1] }), "categories.0", json!(12), json!("music"), SettingInvalid),
        ("postiz wordpress", none(), "tags", json!([]), json!("music"), SettingInvalid),
        ("postiz wordpress", none(), "categories", json!([]), json!("music"), SettingInvalid),
        ("postiz listmonk", none(), "preview", json!("Text"), json!(false), SettingInvalid),
        ("postiz mewe", none(), "postType", json!("timeline"), json!("page"), SettingInvalid),
        ("postiz tumblr", none(), "title", letters(4_096), letters(4_097), SettingTooLong),
        ("postiz tumblr", none(), "link", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz tumblr", none(), "sourceUrl", json!("https://a.com"), json!("a.com"), SettingInvalid),
        ("postiz tumblr", none(), "tags", letters(4_096), letters(4_097), SettingTooLong),
        ("postiz tumblr", none(), "tags", json!("a, b"), json!(["a", "b"]), SettingInvalid),
        ("direct mastodon", none(), "visibility", json!("public"), json!("direct"), SettingInvalid),
        ("direct mastodon", none(), "spoiler_text", json!("Food"), json!(true), SettingInvalid),
        ("direct mastodon", none(), "sensitive", json!(true), json!("yes"), SettingInvalid),
        ("direct bluesky", none(), "replies", json!("nobody"), json!("friends"), SettingInvalid),
        ("direct bluesky", none(), "content_warning", json!("nudity"), json!("porn"), SettingInvalid),
        ("direct telegram", none(), "disable_notification", json!(true), json!("yes"), SettingInvalid),
        ("direct telegram", none(), "disable_link_preview", json!(true), json!("yes"), SettingInvalid),
        ("direct telegram", none(), "has_spoiler", json!(true), json!("yes"), SettingInvalid),
        ("direct discord", none(), "disable_notification", json!(true), json!("yes"), SettingInvalid),
        ("direct discord", none(), "disable_link_preview", json!(true), json!("yes"), SettingInvalid),
        ("direct discord", none(), "has_spoiler", json!(true), json!("yes"), SettingInvalid),
        ("direct devto", none(), "title", letters(128), letters(129), SettingTooLong),
        ("direct devto", none(), "title", json!("a b\u{2002}".repeat(64)), json!("a b\u{2002}".repeat(64) + "!"), SettingTooLong),
        ("direct devto", none(), "tags", json!(["a", "b", "c", "d"]), json!(["a", "b", "c", "d", "e"]), SettingTooLong),
        ("direct devto", json!({ "tags": ["a"] }), "tags.0", json!("Käse2"), json!("web-dev"), SettingInvalid),
        ("direct devto", json!({ "tags": ["a"] }), "tags.0", letters(30), letters(31), SettingTooLong),
        ("direct devto", none(), "ai_disclosure_level", json!("some_ai"), json!("a bit"), SettingInvalid),
        ("direct devto", none(), "canonical", json!("https://a.com/b"), json!("a.com/b"), SettingInvalid),
        ("direct wordpress", none(), "categories", json!([3, 4]), json!("Bread"), SettingInvalid),
        ("direct wordpress", json!({ "categories": [1] }), "categories.0", json!(3), json!("Bread"), SettingInvalid),
        ("direct wordpress", json!({ "tags": ["a"] }), "tags.0", json!("Fresh bread"), letters(201), SettingTooLong),
        ("direct linkedin", none(), "firstComment", letters(1_250), letters(1_251), SettingTooLong),
        ("direct instagram", none(), "type", json!("post"), json!("tweet"), SettingInvalid),
        ("direct instagram", none(), "firstComment", letters(2_200), letters(2_201), SettingTooLong),
        // A story has no comments.
        ("direct instagram", json!({ "type": "story" }), "firstComment", letters(1), letters(2_201), Empty),
    ];
    for (channel, others, path, good, bad, code) in rows {
        let mut post = post(channel);
        set(&mut post, &others);
        set(&mut post, &json!({ path: good }));
        assert_eq!(problems(&post), [], "{channel} {path}");
        set(&mut post, &json!({ path: bad }));
        // `Empty` stands for a setting that does not matter.
        let expected = if code == Empty { vec![] } else { vec![(code, path.to_owned())] };
        assert_eq!(problems(&post), expected, "{channel} {path}");
    }
}

/// Media that is accepted, and media that is not.
#[test]
#[rustfmt::skip]
fn media() {
    use Code::*;
    let none = || json!({});
    let story = || json!({ "type": "story" });
    let reel = || json!({ "type": "reel" });
    let postiz_story = || json!({ "post_type": "story" });
    let trial = || json!({ "is_trial_reel": true });
    let trial_story = || json!({ "is_trial_reel": true, "post_type": "story" });
    let audio = || json!({ "audio.id": "1" });
    let carousel = || json!({ "post_as_images_carousel": true });
    let article = || json!({ "post_type": "article", "article_title": "T", "article_status": "draft" });
    let reddit = || json!({ "subreddit.0.value.type": "image" });
    let privacy = |level: &str| json!({ "privacy_level": level });
    let images = "i".repeat(36);
    let images = |amount: usize| &images[..amount];
    let rows = vec![
        ("buffer facebook", none(), "iv", "", vec![]),
        ("buffer facebook", story(), "i", "", vec![MediaMissing]),
        ("buffer facebook", story(), "v", "ii", vec![MediaTooMany]),
        ("buffer facebook", reel(), "v", "", vec![MediaMissing]),
        ("buffer facebook", reel(), "v", "vv", vec![MediaTooMany]),
        ("buffer facebook", reel(), "v", "iv", vec![MediaUnsupported]),
        ("buffer instagram", none(), "iv", "", vec![MediaMissing]),
        ("buffer instagram", story(), "i", "", vec![MediaMissing]),
        ("buffer instagram", reel(), "v", "", vec![MediaMissing]),
        ("buffer instagram", reel(), "v", "vv", vec![MediaTooMany]),
        ("buffer x", none(), "iv", "d", vec![MediaUnsupported]),
        ("buffer linkedin", none(), "d", "dd", vec![MediaTooMany]),
        ("buffer linkedin", none(), "iv", "di", vec![MediaTooMany]),
        ("buffer pinterest", none(), "v", "", vec![MediaMissing]),
        ("buffer pinterest", none(), "i", "ii", vec![MediaTooMany]),
        ("buffer pinterest", none(), "i", "id", vec![MediaUnsupported]),
        ("buffer tiktok", none(), images(35), images(36), vec![MediaTooMany]),
        ("buffer tiktok", none(), "v", "vv", vec![MediaTooMany]),
        ("buffer tiktok", none(), "v", "iv", vec![MediaMixed]),
        ("buffer tiktok", none(), "i", "id", vec![MediaUnsupported]),
        ("buffer threads", json!({ "type": "ghost_post" }), "", "i", vec![MediaUnsupported]),
        ("buffer threads", none(), "iv", "", vec![]),
        ("buffer bluesky", none(), "ii", "iv", vec![MediaMixed]),
        ("buffer youtube", none(), "v", "vv", vec![MediaTooMany]),
        ("buffer youtube", none(), "v", "vi", vec![MediaUnsupported]),
        ("buffer gmb", none(), "i", "ii", vec![MediaTooMany]),
        ("buffer gmb", none(), "", "v", vec![MediaUnsupported]),
        ("buffer gmb", none(), "", "d", vec![MediaUnsupported]),
        ("buffer mastodon", none(), "iiii", "iiiii", vec![MediaTooMany]),
        ("buffer mastodon", none(), "v", "vv", vec![MediaTooMany]),
        ("buffer mastodon", none(), "v", "iv", vec![MediaMixed]),
        ("buffer mastodon", none(), "", "d", vec![MediaUnsupported]),
        ("buffer substack", none(), images(6), images(7), vec![MediaTooMany]),
        ("buffer substack", none(), "v", "vv", vec![MediaTooMany]),
        ("buffer substack", none(), "v", "iv", vec![MediaMixed]),
        ("buffer substack", none(), "", "d", vec![MediaUnsupported]),

        ("postiz x", none(), "iiii", "iiiii", vec![MediaTooMany]),
        ("postiz x", none(), "v", "vv", vec![MediaTooMany]),
        ("postiz x", none(), "v", "iv", vec![MediaMixed]),
        ("postiz x", article(), "iiiii", "v", vec![MediaUnsupported]),
        ("postiz linkedin", none(), "v", "vv", vec![MediaTooMany]),
        ("postiz linkedin", none(), "ii", "iv", vec![MediaMixed]),
        ("postiz linkedin", carousel(), "ii", "i", vec![MediaMissing]),
        ("postiz linkedin", carousel(), "iii", "iiv", vec![MediaUnsupported]),
        ("postiz linkedin-page", none(), "v", "vv", vec![MediaTooMany]),
        ("postiz linkedin-page", carousel(), "ii", "i", vec![MediaMissing]),
        ("postiz reddit", reddit(), "i", "", vec![MediaMissing]),
        ("postiz reddit", reddit(), "i", "ii", vec![MediaTooMany]),
        ("postiz instagram", none(), "iv", "", vec![MediaMissing]),
        ("postiz instagram", postiz_story(), "i", "ii", vec![MediaTooMany]),
        ("postiz instagram", postiz_story(), "v", "", vec![MediaMissing]),
        ("postiz instagram", trial(), "v", "i", vec![MediaUnsupported]),
        ("postiz instagram", trial(), "v", "vv", vec![MediaTooMany]),
        ("postiz instagram", trial_story(), "v", "i", vec![MediaUnsupported]),
        ("postiz instagram", audio(), "v", "vv", vec![MediaTooMany]),
        ("postiz instagram", audio(), "v", "i", vec![MediaUnsupported]),
        ("postiz instagram-standalone", none(), "iv", "", vec![MediaMissing]),
        ("postiz instagram-standalone", postiz_story(), "i", "ii", vec![MediaTooMany]),
        ("postiz instagram-standalone", trial(), "v", "vv", vec![MediaTooMany]),
        ("postiz facebook", none(), "v", "vv", vec![MediaTooMany]),
        ("postiz facebook", none(), "ii", "iv", vec![MediaMixed]),
        ("postiz youtube", none(), "v", "vv", vec![MediaTooMany]),
        ("postiz gmb", none(), "i", "ii", vec![MediaTooMany]),
        ("postiz gmb", none(), "", "v", vec![MediaUnsupported]),
        ("postiz tiktok", none(), "ii", "", vec![MediaMissing]),
        ("postiz tiktok", none(), "v", "vv", vec![MediaTooMany]),
        ("postiz tiktok", none(), "v", "iv", vec![MediaMixed]),
        ("postiz pinterest", none(), "iiiii", "iiiiii", vec![MediaTooMany]),
        ("postiz pinterest", none(), "iv", "v", vec![MediaMissing]),
        ("postiz pinterest", none(), "iv", "vv", vec![MediaTooMany]),
        ("postiz pinterest", none(), "iv", "iiv", vec![MediaTooMany]),
        ("postiz dribbble", none(), "i", "ii", vec![MediaTooMany]),
        ("postiz dribbble", none(), "i", "v", vec![MediaUnsupported]),
        ("postiz mastodon", none(), "iiii", "iiiii", vec![MediaTooMany]),
        ("postiz mastodon", none(), "v", "iv", vec![MediaMixed]),
        ("postiz discord", none(), images(10), images(11), vec![MediaTooMany]),
        ("postiz bluesky", none(), "iiii", "iiiii", vec![MediaTooMany]),
        ("postiz bluesky", none(), "v", "vv", vec![MediaTooMany]),
        ("postiz bluesky", none(), "v", "iv", vec![MediaMixed]),
        ("postiz farcaster", none(), "iiiiii", "v", vec![MediaUnsupported]),
        ("postiz lemmy", none(), "i", "ii", vec![MediaTooMany]),
        ("postiz lemmy", none(), "", "v", vec![MediaUnsupported]),
        ("postiz mewe", none(), "ii", "v", vec![MediaUnsupported]),
        ("postiz tiktok-business", privacy("SELF_ONLY"), "i", "v", vec![MediaUnsupported]),
        ("postiz tiktok-business", privacy("PUBLIC_TO_EVERYONE"), "v", "", vec![]),
        ("postiz tumblr", none(), "iv", "vv", vec![MediaTooMany]),
        ("postiz tumblr", none(), images(30), images(31), vec![MediaTooMany]),
        ("direct mastodon", none(), "iiii", "iiiii", vec![MediaTooMany]),
        ("direct mastodon", none(), "v", "iv", vec![MediaMixed]),
        ("direct mastodon", none(), "", "d", vec![MediaUnsupported]),
        ("direct bluesky", none(), images(10), images(11), vec![MediaTooMany]),
        ("direct bluesky", none(), "v", "vv", vec![MediaTooMany]),
        ("direct bluesky", none(), "v", "iv", vec![MediaMixed]),
        ("direct bluesky", none(), "", "d", vec![MediaUnsupported]),
        ("direct telegram", none(), "iiiiivvvvv", "iiiiiivvvvv", vec![MediaTooMany]),
        ("direct telegram", none(), "", "d", vec![MediaUnsupported]),
        ("direct discord", none(), "iiiiivvvvv", "iiiiiivvvvv", vec![MediaTooMany]),
        ("direct discord", none(), "", "d", vec![MediaUnsupported]),
        ("direct devto", none(), images(10), images(11), vec![MediaTooMany]),
        ("direct devto", none(), "", "vd", vec![MediaUnsupported, MediaUnsupported]),
        ("direct wordpress", none(), "iivv", "d", vec![MediaUnsupported]),
        ("direct x", none(), "iivv", "iivvv", vec![MediaTooMany]),
        ("direct x", none(), "", "d", vec![MediaUnsupported]),
        ("direct linkedin", none(), images(20), images(21), vec![MediaTooMany]),
        ("direct linkedin", none(), "v", "vv", vec![MediaTooMany]),
        ("direct linkedin", none(), "v", "iv", vec![MediaMixed]),
        ("direct instagram", none(), images(20), images(21), vec![MediaTooMany]),
        ("direct instagram", none(), "iv", "", vec![MediaMissing]),
        ("direct instagram", story(), "i", "ii", vec![MediaTooMany]),
        ("direct instagram", reel(), "v", "i", vec![MediaUnsupported]),
    ];
    for (channel, settings, good, bad, expected) in rows {
        let mut post = post(channel);
        set(&mut post, &settings);
        post["segments"][0]["media"] = files(good);
        assert_eq!(codes(&post), [], "{channel} {good}");
        post["segments"][0]["media"] = files(bad);
        assert_eq!(codes(&post), expected, "{channel} {bad}");
    }

    let mut story = post("postiz facebook");
    set(&mut story, &postiz_story());
    assert_eq!(codes(&story), [TextIgnored, MediaMissing]);
    story["segments"][0]["media"] = files("iv");
    assert_eq!(codes(&story), [TextIgnored]);
    story["segments"][0]["text"] = "".into();
    assert_eq!(codes(&story), []);
}

/// Settings that are fine by themselves, but not with the rest of the post.
#[test]
#[rustfmt::skip]
fn settings_that_do_not_fit_the_post() {
    use Code::*;
    let link = json!({ "linkAttachment.url": "https://a.com" });
    let url = json!({ "url": "https://a.com" });
    let rows = vec![
        ("buffer facebook", "", "i", link.clone(), json!({}), vec![SettingRejected]),
        ("buffer linkedin", "", "i", link.clone(), json!({}), vec![SettingRejected]),
        ("buffer threads", "", "i", link.clone(), json!({}), vec![SettingRejected]),
        ("buffer bluesky", "", "i", link.clone(), json!({}), vec![SettingRejected]),
        ("buffer substack", "", "i", link, json!({}), vec![SettingRejected]),
        ("buffer facebook", "v", "v", json!({ "firstComment": "Hi" }), json!({ "type": "reel" }), vec![SettingRejected]),
        ("buffer facebook", "v", "v", json!({ "firstComment": "Hi" }), json!({ "type": "story" }), vec![SettingRejected]),
        ("buffer instagram", "v", "v", json!({ "collaborators": ["rust"] }), json!({ "type": "story" }), vec![SettingRejected]),
        ("buffer instagram", "v", "v", json!({ "audio": { "audioId": "1", "title": "Song", "duration": 1, "type": "music" } }), json!({ "stickerFields.music": "Song" }), vec![SettingRejected]),
        ("buffer tiktok", "i", "v", json!({ "title": "T" }), json!({}), vec![SettingIgnored]),
        ("postiz instagram", "v", "v", json!({ "audio.id": "1" }), json!({ "post_type": "story" }), vec![SettingRejected]),
        ("postiz twitch", "", "", json!({ "messageType": "announcement", "announcementColor": "blue" }), json!({ "messageType": null }), vec![SettingIgnored]),
        ("buffer tiktok", "i", "i", json!({ "isBrandOrganic": true }), json!({ "isBrandedContent": true }), vec![SettingIgnored]),
        ("postiz linkedin", "", "i", url.clone(), json!({}), vec![SettingIgnored]),
        ("postiz linkedin-page", "", "i", url.clone(), json!({}), vec![SettingIgnored]),
        ("postiz facebook", "", "i", url, json!({}), vec![SettingIgnored]),
        ("postiz facebook", "", "i", json!({ "text_format_preset_id": "1" }), json!({}), vec![SettingIgnored]),
        ("postiz facebook", "", "", json!({ "text_format_preset_id": "1" }), json!({ "url": "https://a.com" }), vec![SettingIgnored]),
        ("postiz linkedin", "", "i", json!({ "url": "https://a.com" }), json!({ "url": "a.com" }), vec![SettingInvalid]),
        ("postiz facebook", "v", "i", json!({ "title": "T" }), json!({}), vec![SettingIgnored]),
        ("postiz facebook", "v", "v", json!({ "title": "T" }), json!({ "post_type": "story" }), vec![TextIgnored, SettingIgnored]),
        ("postiz tiktok", "v", "i", json!({ "video_made_with_ai": true }), json!({}), vec![SettingIgnored]),
        ("postiz tiktok", "v", "v", json!({}), json!({ "content_posting_method": "UPLOAD" }), vec![ManualPublish]),
    ];
    for (channel, good_media, bad_media, settings, others, expected) in rows {
        let mut post = post(channel);
        set(&mut post, &settings);
        post["segments"][0]["media"] = files(good_media);
        assert_eq!(codes(&post), [], "{channel} {settings}");
        set(&mut post, &others);
        post["segments"][0]["media"] = files(bad_media);
        assert_eq!(codes(&post), expected, "{channel} {settings}");
    }

    let mut background = post("postiz facebook");
    set(&mut background, &json!({ "text_format_preset_id": "1" }));
    background["segments"][0]["text"] = letters(130);
    assert_eq!(codes(&background), []);
    background["segments"][0]["text"] = letters(131);
    assert_eq!(codes(&background), [SettingIgnored]);

    // The page for standalone accounts says that these do nothing there.
    for settings in [json!({ "audio.id": "1" }), json!({ "paid_partnership": true })] {
        let mut post = post("postiz instagram-standalone");
        set(&mut post, &settings);
        assert_eq!(codes(&post), [SettingIgnored]);
    }
}

/// The networks with a `thread` field in <https://developers.buffer.com/reference.md>, and the
/// providers with a `comment` method in the code of Postiz, by what they send of a comment.
/// <https://github.com/gitroomhq/postiz-app/tree/main/libraries/nestjs-libraries/src/integrations/social>
#[test]
fn threads_and_comments() {
    const NONE: [&str; 25] = [
        "buffer facebook",
        "buffer gmb",
        "buffer instagram",
        "buffer linkedin",
        "buffer pinterest",
        "buffer substack",
        "buffer tiktok",
        "buffer youtube",
        "postiz devto",
        "postiz dribbble",
        "postiz gmb",
        "postiz hashnode",
        "postiz listmonk",
        "postiz medium",
        "postiz mewe",
        "postiz pinterest",
        "postiz tiktok",
        "postiz tiktok-business",
        "postiz tumblr",
        "postiz wordpress",
        "postiz youtube",
        "direct devto",
        "direct wordpress",
        "direct linkedin",
        "direct instagram",
    ];
    const TEXT_ONLY: [&str; 9] = [
        "postiz instagram",
        "postiz instagram-standalone",
        "postiz kick",
        "postiz lemmy",
        "postiz linkedin",
        "postiz linkedin-page",
        "postiz moltbook",
        "postiz reddit",
        "postiz twitch",
    ];
    for (channel, ..) in smallest_posts() {
        let mut post = post(channel);
        add_reply(&mut post);
        let expected = if NONE.contains(&channel) {
            vec![Code::RepliesUnsupported]
        } else {
            vec![]
        };
        assert_eq!(codes(&post), expected, "{channel}");
        post["segments"][1]["media"] = files("i");
        let expected = if TEXT_ONLY.contains(&channel) {
            vec![Code::MediaUnsupported]
        } else {
            expected
        };
        assert_eq!(codes(&post), expected, "{channel}");
    }

    // Postiz takes one image for a comment on Facebook, and drops the rest.
    for (media, expected) in [("ii", Code::MediaTooMany), ("v", Code::MediaUnsupported)] {
        let mut post = post("postiz facebook");
        add_reply(&mut post);
        post["segments"][0]["media"] = files("ii");
        assert_eq!(codes(&post), []);
        post["segments"][1]["media"] = files(media);
        assert_eq!(codes(&post), [expected]);
    }

    let mut article = post("postiz x");
    add_reply(&mut article);
    set(
        &mut article,
        &json!({ "post_type": "article", "article_title": "T", "article_status": "published" }),
    );
    assert_eq!(codes(&article), []);
    set(&mut article, &json!({ "article_status": "draft" }));
    assert_eq!(codes(&article), [Code::RepliesUnsupported]);
    // What is left of an article does not matter once it is a post again.
    set(&mut article, &json!({ "post_type": "post" }));
    assert_eq!(codes(&article), []);
}

/// The providers of Postiz whose `post` method does not send the media, in the same code as above.
#[test]
fn platforms_that_only_take_text() {
    const TEXT_ONLY: [&str; 8] = [
        "postiz devto",
        "postiz hashnode",
        "postiz kick",
        "postiz listmonk",
        "postiz medium",
        "postiz moltbook",
        "postiz twitch",
        "postiz wordpress",
    ];
    for (channel, ..) in smallest_posts() {
        let mut post = post(channel);
        let refuses_all = ["i", "v"].iter().all(|media| {
            post["segments"][0]["media"] = files(media);
            codes(&post).contains(&Code::MediaUnsupported)
        });
        assert_eq!(refuses_all, TEXT_ONLY.contains(&channel), "{channel}");
    }
    // These send images in other ways.
    let mut images = vec![post("postiz devto"), post("postiz hashnode")];
    for post in &mut images {
        let cover = json!({ "id": "1", "path": "https://example.com/cover.png" });
        set(post, &json!({ "main_image": cover }));
    }
    let mut link = post("postiz medium");
    link["segments"][0]["text"] = "![Bread](https://example.com/bread.png)".into();
    images.push(link);
    for post in images {
        assert_eq!(codes(&post), []);
    }
}

/// The formats and sizes that each service takes, in MB.
#[test]
fn files_of_each_service() {
    let buffer = [
        (
            "image/jpeg image/png image/webp image/heic image/heif image/avif",
            40,
        ),
        ("image/gif", 15),
        (
            "video/mp4 video/quicktime video/x-m4v video/x-msvideo video/webm",
            1024,
        ),
        ("application/pdf", 100),
    ];
    let postiz = [
        (
            "image/jpeg image/png image/gif image/webp image/avif image/bmp image/tiff",
            10,
        ),
        ("video/mp4", 1024),
    ];
    let dribbble = [("image/jpeg image/png image/gif", 8)];
    let mastodon = [
        ("image/jpeg image/png image/gif image/webp", 16),
        ("video/mp4 video/quicktime video/webm", 99),
    ];
    let telegram = [("image/jpeg image/png", 10), ("video/mp4", 49)];
    let discord = [(
        "image/jpeg image/png image/gif image/webp image/avif video/mp4 video/quicktime video/webm",
        20,
    )];
    let devto = [("image/jpeg image/png image/gif image/webp", 25)];
    let wordpress = [
        ("image/jpeg image/png image/gif image/webp", 50),
        ("video/mp4 video/webm", 1024),
    ];
    let x = [
        ("image/jpeg image/png", 5),
        ("image/gif", 15),
        ("video/mp4 video/quicktime", 512),
    ];
    let linkedin = [
        ("image/jpeg image/png image/gif image/webp", 5),
        ("video/mp4 video/quicktime video/webm", 5 * 1024),
    ];
    let instagram = [("image/jpeg image/png video/mp4 video/quicktime", 1024)];
    let channels = [
        ("buffer linkedin", &buffer[..], "image/bmp"),
        ("postiz slack", &postiz[..], "video/quicktime"),
        ("postiz dribbble", &dribbble[..], "image/webp"),
        ("direct mastodon", &mastodon[..], "image/heic"),
        ("direct telegram", &telegram[..], "image/gif"),
        ("direct discord", &discord[..], "image/heic"),
        ("direct devto", &devto[..], "image/svg+xml"),
        ("direct wordpress", &wordpress[..], "video/quicktime"),
        ("direct x", &x[..], "video/webm"),
        ("direct linkedin", &linkedin[..], "image/bmp"),
        ("direct instagram", &instagram[..], "image/gif"),
    ];
    for (channel, types, refused) in channels {
        let types = types
            .iter()
            .map(|(mimes, megabytes)| (*mimes, megabytes * 1024 * 1024));
        files_of(channel, types.collect(), refused);
    }
    let bluesky = vec![
        ("image/jpeg image/png image/webp", 50_000_000),
        ("video/mp4", 300_000_000),
    ];
    files_of("direct bluesky", bluesky, "image/gif");

    let mut shot = post("postiz dribbble");
    for (width, height, expected) in [
        (400, 300, vec![]),
        (800, 600, vec![]),
        (300, 400, vec![Code::MediaDimensions]),
        (401, 300, vec![Code::MediaDimensions]),
    ] {
        shot["segments"][0]["media"][0]["width"] = json!(width);
        shot["segments"][0]["media"][0]["height"] = json!(height);
        assert_eq!(codes(&shot), expected, "{width}×{height}");
    }
    for channel in ["direct bluesky", "direct devto", "direct wordpress"] {
        let mut photo = post(channel);
        photo["segments"][0]["media"] = files("i");
        for (width, height, expected) in [
            (8_000_u32, 8_000_u32, vec![]),
            (8_001, 8_000, vec![Code::MediaDimensions]),
            (u32::MAX, u32::MAX, vec![Code::MediaDimensions]),
        ] {
            photo["segments"][0]["media"][0]["width"] = json!(width);
            photo["segments"][0]["media"][0]["height"] = json!(height);
            assert_eq!(codes(&photo), expected, "{channel} {width}×{height}");
        }
    }

    let mut message = post("direct telegram");
    message["segments"][0]["media"] = files("i");
    for (width, height, expected) in [
        (5_000, 5_000, vec![]),
        (5_000, 5_001, vec![Code::MediaDimensions]),
        (2_000, 100, vec![]),
        (100, 2_001, vec![Code::MediaDimensions]),
    ] {
        message["segments"][0]["media"][0]["width"] = json!(width);
        message["segments"][0]["media"][0]["height"] = json!(height);
        assert_eq!(codes(&message), expected, "{width}×{height}");
    }
    // The limits are for images only.
    message["segments"][0]["media"][0]["mime"] = json!("video/mp4");
    assert_eq!(codes(&message), []);
    // Telegram gets all files of a post in one request, and those of the next one in another.
    add_reply(&mut message);
    let video = |bytes: u64| json!({ "mime": "video/mp4", "bytes": bytes });
    let megabyte = 1024 * 1024;
    for (rest, expected) in [
        (24 * megabyte, vec![]),
        (24 * megabyte + 1, vec![Code::MediaTooLarge]),
        // Once is enough.
        (50 * megabyte, vec![Code::MediaTooLarge]),
    ] {
        message["segments"][0]["media"] = json!([video(25 * megabyte), video(24 * megabyte)]);
        message["segments"][1]["media"] = json!([video(25 * megabyte), video(rest)]);
        assert_eq!(codes(&message), expected, "{rest}");
    }

    for channel in [
        "postiz instagram",
        "postiz instagram-standalone",
        "direct instagram",
        "direct x",
    ] {
        let mut post = post(channel);
        post["segments"][0]["media"] = files("i");
        post["segments"][0]["media"][0]["alt_text"] = letters(1_000);
        assert_eq!(codes(&post), []);
        post["segments"][0]["media"][0]["alt_text"] = letters(1_001);
        assert_eq!(codes(&post), [Code::AltTextTooLong]);
    }
    let mut toot = post("direct mastodon");
    toot["segments"][0]["media"] = files("i");
    toot["segments"][0]["media"][0]["alt_text"] = letters(1_500);
    assert_eq!(codes(&toot), []);
    toot["segments"][0]["media"][0]["alt_text"] = letters(1_501);
    assert_eq!(codes(&toot), [Code::AltTextTooLong]);
    let mut message = post("direct discord");
    message["segments"][0]["media"] = files("i");
    message["segments"][0]["media"][0]["alt_text"] = letters(1_024);
    assert_eq!(codes(&message), []);
    message["segments"][0]["media"][0]["alt_text"] = letters(1_025);
    assert_eq!(codes(&message), [Code::AltTextTooLong]);
    let mut message = post("postiz discord");
    message["segments"][0]["media"] = json!([video(20 * megabyte), video(4 * megabyte)]);
    assert_eq!(codes(&message), []);
    message["segments"][0]["media"][1]["bytes"] = json!(4 * megabyte + 1);
    assert_eq!(codes(&message), [Code::MediaTooLarge]);
    message["segments"][0]["media"] = json!([video(30 * megabyte)]);
    assert_eq!(codes(&message), [Code::MediaTooLarge]);
    for channel in ["postiz discord", "postiz telegram"] {
        let mut message = post(channel);
        message["segments"][0]["media"] = files("i");
        message["segments"][0]["media"][0]["alt_text"] = letters(12);
        assert_eq!(codes(&message), [Code::AltTextIgnored]);
    }
    // Telegram has none at all. That is not worth more than one warning.
    let mut message = post("direct telegram");
    add_reply(&mut message);
    for index in 0..2 {
        message["segments"][index]["media"] = files("ii");
    }
    assert_eq!(codes(&message), []);
    for index in 0..2 {
        message["segments"][index]["media"][1]["alt_text"] = letters(1_501);
    }
    assert_eq!(codes(&message), [Code::AltTextIgnored]);
    toot["platform"] = "bluesky".into();
    toot["segments"][0]["media"][0]["alt_text"] = letters(2_000);
    assert_eq!(codes(&toot), []);
    toot["segments"][0]["media"][0]["alt_text"] = letters(2_001);
    assert_eq!(codes(&toot), [Code::AltTextTooLong]);
}

/// The channel takes files up to these sizes, in bytes, and refuses the last type.
fn files_of(channel: &str, types: Vec<(&str, u64)>, refused: &str) {
    let mut post = post(channel);
    for (mimes, bytes) in types {
        for mime in mimes.split(' ') {
            post["segments"][0]["media"] = json!([{ "mime": mime, "bytes": bytes }]);
            assert_eq!(codes(&post), [], "{channel} {mime}");
            post["segments"][0]["media"][0]["bytes"] = json!(bytes + 1);
            assert_eq!(codes(&post), [Code::MediaTooLarge], "{channel} {mime}");
        }
    }
    post["segments"][0]["media"] = json!([{ "mime": refused, "bytes": 1 }]);
    assert_eq!(codes(&post), [Code::MediaFormat], "{channel} {refused}");
}

/// <https://developers.buffer.com/guides/posts-and-scheduling.md#automatic-and-notification-publishing>
#[test]
fn reminders() {
    const SUPPORTED: [&str; 4] = [
        "buffer facebook",
        "buffer instagram",
        "buffer tiktok",
        "buffer youtube",
    ];
    // Nobody has to be warned there, because the user does nothing else with these channels.
    const MANUAL: [&str; 3] = ["direct x", "direct linkedin", "direct instagram"];
    for (channel, ..) in smallest_posts() {
        let mut post = post(channel);
        post["reminder"] = json!(true);
        let expected = match channel {
            _ if SUPPORTED.contains(&channel) => vec![Code::ManualPublish],
            _ if MANUAL.contains(&channel) => vec![],
            _ => vec![Code::ReminderUnsupported],
        };
        assert_eq!(codes(&post), expected, "{channel}");
        let (_, platform) = channel.split_once(' ').unwrap();
        let service = serde_json::from_value(post["service"].clone()).unwrap();
        let is_manual = find(service, platform).unwrap().is_manual();
        assert_eq!(is_manual, MANUAL.contains(&channel), "{channel}");
    }

    // YouTube refuses `<` in a description, unless a person uploads the video.
    let mut video = post("buffer youtube");
    for character in ["<", ">"] {
        video["segments"][0]["text"] = json!(character);
        assert_eq!(codes(&video), [Code::TextForbiddenCharacters]);
    }
    video["reminder"] = json!(true);
    video["settings"] = json!({});
    assert_eq!(codes(&video), [Code::ManualPublish]);
    // The title and the category are optional then, but they still have to be right.
    video["settings"] = json!({ "title": letters(101), "categoryId": "3" });
    assert_eq!(
        codes(&video),
        [
            Code::SettingTooLong,
            Code::SettingInvalid,
            Code::ManualPublish
        ]
    );

    // Buffer does not apply these to a reminder.
    let song = json!({ "audioId": "1", "title": "Song", "duration": 1, "type": "music" });
    for (channel, setting) in [
        ("buffer instagram", json!({ "audio": song })),
        ("buffer tiktok", json!({ "isBrandedContent": true })),
        ("buffer tiktok", json!({ "isBrandOrganic": true })),
    ] {
        let mut post = post(channel);
        set(&mut post, &setting);
        assert_eq!(codes(&post), [], "{setting}");
        post["reminder"] = json!(true);
        let expected = [Code::SettingIgnored, Code::ManualPublish];
        assert_eq!(codes(&post), expected, "{setting}");
    }
}
