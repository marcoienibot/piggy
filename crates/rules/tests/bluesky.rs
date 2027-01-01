use std::time::{Duration, Instant};

use piggy_rules::{
    Code, Counting,
    bluesky::{Target, rich_text},
    check, count,
};
use serde_json::json;

/// What the post shows for each link, mention and hashtag, and where it leads to.
fn found(text: &str) -> Vec<(String, String)> {
    let rich = rich_text(text);
    let facets = rich.facets.into_iter();
    let found = facets.map(|facet| {
        let target = match facet.target {
            Target::Link(address) => address,
            Target::Mention(handle) => format!("@{handle}"),
            Target::Tag(tag) => format!("#{tag}"),
        };
        (rich.text[facet.range].to_owned(), target)
    });
    found.collect()
}

fn targets(text: &str) -> Vec<String> {
    found(text).into_iter().map(|(_, target)| target).collect()
}

/// The cases come from the tests of Bluesky:
/// <https://github.com/bluesky-social/bsky/blob/0903fac8cd88ed0cac4670015b4f1f76ce12034d/packages/sdk/tests/rich-text-detection.test.ts>
#[test]
fn piggy_finds_what_the_app_of_bluesky_finds() {
    let many = "🦋".repeat(33);
    for (text, expected) in [
        ("no mention", &[][..]),
        ("@handle.com middle end", &["@handle.com"]),
        ("start @handle.com end", &["@handle.com"]),
        ("@full123-chars.com", &["@full123-chars.com"]),
        ("not@right", &[]),
        ("not@right.com", &[]),
        ("@handle.com!@#$chars", &["@handle.com"]),
        ("@Handle.com\n@handle.com", &["@handle.com", "@handle.com"]),
        ("parenthetical (@handle.com)", &["@handle.com"]),
        ("the end @handle.com.", &["@handle.com"]),
        ("👨‍👩‍👧‍👧 https://middle.com 👨‍👩‍👧‍👧", &["https://middle.com"]),
        (
            "start https://middle.com/foo/bar?baz=bux#hash end",
            &["https://middle.com/foo/bar?baz=bux#hash"],
        ),
        (
            "https://newline1.com\nhttps://newline2.com",
            &["https://newline1.com", "https://newline2.com"],
        ),
        (
            "start middle.com/foo/bar?baz=bux#hash end",
            &["https://middle.com/foo/bar?baz=bux#hash"],
        ),
        (
            "a example.com/index.php php link",
            &["https://example.com/index.php"],
        ),
        ("a trailing bsky.app: colon", &["https://bsky.app"]),
        ("not.. a..url ..here", &[]),
        ("e.g. something-cool.jpg website.com.jpg", &[]),
        ("e.g./foo website.com.jpg/foo", &[]),
        (
            "punctuation https://foo.com, https://bar.com/whatever; https://baz.com.",
            &[
                "https://foo.com",
                "https://bar.com/whatever",
                "https://baz.com",
            ],
        ),
        ("parenthentical (https://foo.com)", &["https://foo.com"]),
        (
            "except for https://foo.com/thing_(cool)",
            &["https://foo.com/thing_(cool)"],
        ),
        ("#a #b", &["#a", "#b"]),
        ("#1 # #? ## text", &[]),
        ("body #1a", &["#1a"]),
        ("its a #double#rainbow", &["#double#rainbow"]),
        ("##hashash", &["##hashash"]),
        ("some #n0n3s@n5e!", &["#n0n3s@n5e"]),
        ("works #with,punctuation", &["#with,punctuation"]),
        (
            "strips trailing #punctuation, #like. #this!",
            &["#punctuation", "#like", "#this"],
        ),
        ("strips #multi_trailing___...", &["#multi_trailing"]),
        (
            "works with #🦋 emoji, and #butter🦋fly",
            &["#🦋", "#butter🦋fly"],
        ),
        ("this #️⃣tag should not be a tag", &[]),
        (&format!("#{many}"), &[&format!("#{many}")]),
        (
            &format!("#{}", "a".repeat(64)),
            &[&format!("#{}", "a".repeat(64))],
        ),
        (&format!("#{}", "a".repeat(65)), &[]),
    ] {
        assert_eq!(targets(text), expected, "{text}");
    }
}

#[test]
fn piggy_finds_some_more_links() {
    for (text, expected) in [
        ("See \"https://foo.com/a\".", &["https://foo.com/a"][..]),
        ("詳細はhttps://foo.com/日本。次", &["https://foo.com/日本"]),
        ("(https://foo.com/a_(b))", &["https://foo.com/a_(b)"]),
        ("What? https://foo.com/a?!", &["https://foo.com/a"]),
        ("[https://foo.com/a]", &["https://foo.com/a"]),
        ("[https://foo.com/a[1]].", &["https://foo.com/a[1]"]),
        ("{https://foo.com/a}", &["https://foo.com/a"]),
        ("{https://foo.com/{a}}", &["https://foo.com/{a}"]),
        ("([{https://foo.com/a_(b)}])", &["https://foo.com/a_(b)"]),
        ("**https://foo.com/a*b**", &["https://foo.com/a*b"]),
        ("_https://foo.com/a_b_", &["https://foo.com/a_b"]),
        ("`https://foo.com/a`b`", &["https://foo.com/a`b"]),
        // An address can end with an underscore, as many codes do, if that is no sign for slanted text.
        ("https://foo.com/a_", &["https://foo.com/a_"]),
        ("(https://foo.com/a__).", &["https://foo.com/a__"]),
        ("**https://foo.com/?a=_**", &["https://foo.com/?a=_"]),
        (
            "foo.com/a_, foo.com/_",
            &["https://foo.com/a_", "https://foo.com/_"],
        ),
        ("_(https://foo.com/a)_", &["https://foo.com/a"]),
        ("https://foo.com_ https://foo.com*", &["https://foo.com"; 2]),
        (
            "https://foo.com/a… https://foo.com…",
            &["https://foo.com/a", "https://foo.com"],
        ),
        ("‹https://foo.com/a›", &["https://foo.com/a"]),
        ("‚https://foo.com/a‘", &["https://foo.com/a"]),
        ("[foo.com] foo.com* foo.com_", &["https://foo.com"; 3]),
        (
            "my-site.com, foo.comはこちら",
            &["https://my-site.com", "https://foo.com"],
        ),
        ("HTTPS://Foo.com/A", &["HTTPS://Foo.com/A"]),
        ("foo.com:8080/a foo.com:a", &["https://foo.com:8080/a"]),
        // These are none.
        ("me@example.com john.me@example.com xhttps://foo.com", &[]),
        ("https:// https://. http://) -foo.com .com 1.com", &[]),
        ("C# is #nice", &["#nice"]),
        ("＃全角", &["#全角"]),
    ] {
        assert_eq!(targets(text), expected, "{text}");
    }
}

/// Like `toShortUrl` of the app:
/// <https://github.com/bluesky-social/social-app/blob/main/src/lib/strings/url-helpers.ts>
#[test]
fn links_get_shorter() {
    for (link, shown) in [
        ("https://example.com", "example.com"),
        ("https://example.com/", "example.com"),
        ("http://example.com/a?b=c#d", "example.com/a?b=c#d"),
        (
            "https://example.com/45678901234567",
            "example.com/45678901234567",
        ),
        (
            "https://example.com/456789012345678",
            "example.com/456789012345...",
        ),
        ("https://example.com?a=b", "example.com?a=b"),
        (
            "https://example.com/日本語のとても長いページの名前",
            "example.com/日本語のとても長いページ...",
        ),
        // The app leaves these alone, too.
        ("example.com/456789012345678", "example.com/456789012345678"),
    ] {
        let text = format!("🐷 {link}, @a.com");
        let rich = rich_text(&text);
        assert_eq!(rich.text, format!("🐷 {shown}, @a.com"));
        let address = match link.starts_with("http") {
            true => link.to_owned(),
            false => format!("https://{link}"),
        };
        assert_eq!(rich.facets[0].target, Target::Link(address));
        assert_eq!(&rich.text[rich.facets[0].range.clone()], shown);
        // It has another place now.
        assert_eq!(&rich.text[rich.facets[1].range.clone()], "@a.com");
    }
}

#[test]
fn the_count_is_the_length_of_what_is_sent() {
    for text in [
        "",
        "  \t\n",
        "Hello 👨‍👩‍👧 cafe\u{301}\r\n",
        "  https://example.com/   ",
        "https://example.com/a/very/long/link\u{301} and (https://example.com/),",
        "#tag @a.com example.com/a/very/long/link/without/https",
        "https://example.com/👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧",
    ] {
        let sent = count(&rich_text(text.trim()).text, Counting::Bluesky, None);
        let counted = count(text, Counting::BlueskyShortened, None);
        assert_eq!(counted.used, sent.used, "{text}");
    }
}

#[test]
fn spaces_around_a_post_do_not_count_towards_either_limit() {
    let text = "👩‍💻".repeat(200) + &"👍🏽".repeat(100);
    assert_eq!(text.len(), 3_000);
    // One more accent adds bytes, but no graphemes.
    let post = json!({
        "service": "direct", "platform": "bluesky",
        "segments": [{ "text": format!("  {text}\n") }, { "text": format!("{text}\u{301}") }],
    });
    let report = check(&serde_json::from_value(post).unwrap());
    assert!(report.counts.iter().all(|count| count.used == 300));
    assert_eq!(report.problems.len(), 1);
    assert_eq!(report.problems[0].code, Code::TextTooLong);
    assert_eq!(report.problems[0].segment, Some(1));
}

/// The web app counts at every key.
#[test]
fn strange_texts_take_no_time() {
    for piece in [
        "(",
        "((@a",
        "https://",
        "https://a",
        "#1",
        "@a.",
        "a.",
        ")",
        "]}",
        "*_`",
        "…›‘",
        "#a",
        "\"a.com",
    ] {
        let text = piece.repeat(200_000 / piece.len());
        let start = Instant::now();
        rich_text(&text);
        let link = format!("https://a.com/{text}");
        rich_text(&link);
        assert!(start.elapsed() < Duration::from_secs(2), "{piece}");
    }
}
