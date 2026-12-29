use piggy_rules::{Post, clean, form};
use serde_json::{Value, json};

fn post(service: &str, platform: &str, media: &[&str], settings: Value) -> Post {
    let media: Vec<_> = media
        .iter()
        .map(|mime| json!({ "mime": mime, "bytes": 1000 }))
        .collect();
    let post = json!({
        "service": service,
        "platform": platform,
        "segments": [{ "text": "Hi", "media": media }],
        "settings": settings,
    });
    serde_json::from_value(post).unwrap()
}

/// The path of each field that is used, with whether it is required.
fn used(post: &Post) -> Vec<(String, bool)> {
    let used = form(post).into_iter().filter(|field| field.used);
    used.map(|field| (field.path, field.required)).collect()
}

fn is_used(post: &Post, path: &str) -> bool {
    used(post).iter().any(|(used, _)| used == path)
}

#[test]
fn a_form_follows_the_post() {
    let event = post("buffer", "googlebusiness", &[], json!({ "type": "event" }));
    let offer = post("buffer", "googlebusiness", &[], json!({ "type": "offer" }));
    assert!(is_used(&event, "detailsEvent.title") && !is_used(&event, "detailsOffer.title"));
    assert!(is_used(&offer, "detailsOffer.title") && !is_used(&offer, "detailsEvent.title"));

    // YouTube only needs a title if nobody has to publish it by hand.
    let mut video = post("buffer", "youtube", &["video/mp4"], json!({}));
    assert!(used(&video).contains(&("title".into(), true)));
    video.reminder = true;
    assert!(used(&video).contains(&("title".into(), false)));

    // A link preview needs an address as soon as there is one.
    let mut substack = post("buffer", "substack", &[], json!({}));
    assert_eq!(used(&substack), [("linkAttachment".into(), false)]);
    substack.settings = json!({ "linkAttachment": { "title": "Pigs" } });
    assert!(used(&substack).contains(&("linkAttachment.url".into(), true)));
}

#[test]
fn a_form_has_the_items_of_a_list() {
    let item = |kind: &str| json!({ "value": { "type": kind } });
    let settings = json!({ "subreddit": [item("self"), item("link")] });
    let reddit = post("postiz", "reddit", &[], settings);
    assert!(!is_used(&reddit, "subreddit.0.value.url"));
    assert!(used(&reddit).contains(&("subreddit.1.value.url".into(), true)));
    // Unknown platforms have no form.
    assert!(form(&post("postiz", "new", &[], json!({}))).is_empty());
}

#[test]
fn clean_settings_have_only_what_counts() {
    let google = |settings| post("buffer", "googlebusiness", &[], settings);
    let details = json!({ "title": "Party", "link": " ", "startDate": "2026-03-10T15:00:00Z" });
    let clean_details = json!({ "title": "Party", "startDate": "2026-03-10T15:00:00Z" });
    let reddit = json!({ "subreddit": [{ "value": {
        "subreddit": "/r/rust", "title": "Pigs", "type": "self", "is_flair_required": false,
        "flair": { "id": "1", "name": "News" },
    } }] });
    for (post, cleaned) in [
        (post("buffer", "twitter", &[], Value::Null), json!({})),
        // The user went back from an offer to an event.
        (
            google(json!({ "type": "event", "detailsEvent": details, "detailsOffer": details })),
            json!({ "type": "event", "detailsEvent": clean_details }),
        ),
        (
            google(json!({ "type": "whats_new", "detailsEvent": details, "title": "" })),
            json!({ "type": "whats_new" }),
        ),
        // `false` is an answer. A setting that Piggy does not know is passed on.
        (
            post(
                "buffer",
                "instagram",
                &["image/png"],
                json!({
                    "type": "post", "shouldShareToFeed": false, "firstComment": "\n",
                    "collaborators": [], "link": "https://example.com", "geolocation": {},
                    "audio": null,
                }),
            ),
            json!({ "type": "post", "shouldShareToFeed": false, "link": "https://example.com" }),
        ),
        // Listmonk wants a preview text, even if it is empty.
        (
            post(
                "postiz",
                "listmonk",
                &[],
                json!({ "subject": "", "preview": "" }),
            ),
            json!({ "preview": "" }),
        ),
        // The user can choose a flair that nobody requires.
        (post("postiz", "reddit", &[], reddit.clone()), reddit),
        // What the user picked stays as the service gave it, and so do mistakes in lists.
        (
            post(
                "postiz",
                "devto",
                &[],
                json!({ "tags": [{ "value": "", "label": "rust" }], "canonical": "" }),
            ),
            json!({ "tags": [{ "value": "", "label": "rust" }] }),
        ),
        (
            post(
                "postiz",
                "reddit",
                &[],
                json!({ "subreddit": [{ "value": { "title": "", "type": "self", "url": "x" } }] }),
            ),
            json!({ "subreddit": [{ "value": { "type": "self" } }] }),
        ),
    ] {
        assert_eq!(clean(&post), cleaned, "{:?}", post.settings);
        let again = Post {
            settings: cleaned.clone(),
            ..post
        };
        assert_eq!(clean(&again), cleaned);
    }
}
