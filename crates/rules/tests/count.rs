use std::time::{Duration, Instant};

use piggy_rules::{Counting, Service, count, find};

/// `(text, UTF-16 networks, Threads and Google Business Profiles, Bluesky, X)`, from
/// <https://developers.buffer.com/guides/character-limits.md#unicode-bold-and-italic-formatting>.
#[test]
fn the_table_in_the_guide_of_buffer() {
    let table = [
        ("Hello", 5, 5, 5, 5),
        ("𝗛𝗲𝗹𝗹𝗼", 10, 5, 5, 10),
        ("𝘏𝘦𝘭𝘭𝘰", 10, 5, 5, 10),
        ("🚀", 2, 1, 1, 2),
        ("👨‍👩‍👧", 8, 5, 1, 2),
        ("caf\u{e9}", 4, 4, 4, 4),
        ("cafe\u{301}", 5, 5, 4, 4),
    ];
    for (text, utf16, code_points, bluesky, x) in table {
        for platform in [
            "facebook",
            "instagram",
            "linkedin",
            "pinterest",
            "tiktok",
            "mastodon",
            "substack",
            "youtube",
        ] {
            assert_eq!(on_buffer(platform, text), utf16, "{text} on {platform}");
        }
        for platform in ["threads", "googlebusiness"] {
            assert_eq!(
                on_buffer(platform, text),
                code_points,
                "{text} on {platform}"
            );
        }
        assert_eq!(on_buffer("bluesky", text), bluesky, "{text} on Bluesky");
        assert_eq!(on_buffer("twitter", text), x, "{text} on X");
    }
}

fn on_buffer(platform: &str, text: &str) -> u32 {
    let rules = find(Service::Buffer, platform).unwrap();
    count(text, rules.counting, None).used
}

/// The numbers come from X's own library: `parseTweet` in twitter-text 3.1.0 for JavaScript.
#[test]
fn x_counts_like_twitter_text() {
    let table = [
        ("see example.com.", 28),
        ("Hello.How are you", 31),
        ("Hello.cafe\u{301} is not a link", 24),
        ("node.js and file.txt and e.g. this", 34),
        ("www.example.co.uk/path?x=1&y=2.", 24),
        ("example.com:80 example.com?x=1 example.com_", 79),
        ("(https://example.com/a_(b))", 25),
        ("https://example.com/a_(b", 25),
        ("https://example.com/a(b(c))", 23),
        ("https://example.com/a(b(c(d)))", 32),
        ("https://example.com/a(b(c)(d))", 32),
        ("https://example.com/a(b)(c)", 23),
        ("https://example.com/a()", 25),
        ("https://example.com/a.(b)", 27),
        ("https://example.com/a.(b)c", 23),
        ("[https://example.com/a](https://example.com/b)", 50),
        ("https://a.co/1️⃣", 27),
        ("example.рф a.example.みんな", 47),
        ("user.中国@example.com https://example.中国。", 47),
        ("li_ming.中国区@example.com", 26),
        ("app.ευ\u{301}ρεση", 10),
        ("«https://example.рф» example.рф» example.рфです", 78),
        (
            "https://xn--e1afmkfd.xn--p1aiです https://example.vermögensberater",
            51,
        ),
        ("HTTPS://EXAMPLE.COM/A", 23),
        ("https://example.com:8080/x", 23),
        ("https://example.com?x=1", 23),
        ("https://example.com#part", 28),
        ("https://localhost:3000", 22),
        ("https://user:pw@example.com", 27),
        ("https://foo_bar.com", 19),
        ("https://foo_bar.example.com", 23),
        ("https://例え.jp", 23),
        ("https://президент.рф/x", 23),
        ("https://xn--r8jz45g.jp", 23),
        ("https://müller.de", 23),
        ("https://example.com.Привет", 30),
        // There are no spaces around links in Japanese.
        ("https://example.com/abcはこちら", 31),
        ("https://example.comはこちら", 31),
        ("見てexample.comです", 31),
        // Not links.
        ("user.name@example.com", 21),
        ("$example.com #example.com @example.com", 38),
        ("-example.com _example.com /example.com", 38),
        ("example.com-foo example.com+foo", 31),
        ("a.b", 3),
        ("file.music", 10),
        // Emoji, other scripts, and accents as separate characters.
        ("❤ ❤️ © ©️ 1️⃣", 13),
        ("👩🏽‍🚀🇮🇹🏴󠁧󠁢󠁥󠁮󠁧󠁿", 6),
        ("日本語", 6),
        ("한국어", 6),
        ("Привет", 6),
        ("क्‍ष", 4),
        ("ệ e\u{323}\u{302} x\u{301}", 8),
    ];
    for (text, used) in table {
        assert_eq!(count(text, Counting::X, None).used, used, "{text}");
    }
    // Every ending in the list, which only works if the list is in order.
    for ending in include_str!("../src/tlds.txt").lines().skip(1) {
        for link in [
            format!("https://example.{ending}"),
            format!("example.{}", ending.to_ascii_uppercase()),
        ] {
            assert_eq!(count(&link, Counting::X, None).used, 23, "{link}");
        }
    }
}

/// X documents 2 for every emoji. twitter-text 3.1.0 does not know these, and says 5.
#[test]
fn newer_emoji_count_as_2_on_x() {
    for emoji in ["🧑‍💻", "❤️‍🔥", "😮‍💨"] {
        assert_eq!(count(emoji, Counting::X, None).used, 2, "{emoji}");
    }
}

#[test]
fn links_have_a_cost_of_their_own() {
    let text = "See https://example.com/a/long/path/to/a/page, now";
    assert_eq!(count(text, Counting::X, None).used, 4 + 23 + 5);
    assert_eq!(count(text, Counting::Linkedin, None).used, 4 + 24 + 5);
    assert_eq!(count(text, Counting::Mastodon, None).used, 4 + 23 + 5);
    assert_eq!(count(text, Counting::Bluesky, None).used, 4 + 11 + 16 + 5);
    assert_eq!(count(text, Counting::Utf16, None).used, 50);

    // Short links are not made longer on Bluesky, and are on the others.
    assert_eq!(count("https://a.co/b", Counting::Bluesky, None).used, 6);
    assert_eq!(count("https://a.co/b", Counting::Mastodon, None).used, 23);
}

#[test]
fn instagram_line_breaks_count_twice() {
    assert_eq!(
        count("a\nb\r\nc\n\n", Counting::Instagram, None).used,
        3 + 2 + 2 + 4
    );
}

#[test]
fn mastodon_does_not_count_the_server_of_a_mention() {
    for (text, used) in [
        ("@user@server.com", 5),
        ("Hi @first.last@a-b.social, bye.", 3 + 11 + 6),
        ("Hi @user.", 9),
        ("me@user@server.com", 18),
        ("https://server.com/@user@other.com", 23),
    ] {
        for counting in [Counting::Mastodon, Counting::MastodonGraphemes] {
            assert_eq!(count(text, counting, None).used, used, "{text}");
        }
    }
}

#[test]
fn buffer_counts_an_emoji_in_another_way_than_mastodon() {
    assert_eq!(count("👨‍👩‍👧", Counting::Mastodon, None).used, 8);
    assert_eq!(count("👨‍👩‍👧", Counting::MastodonGraphemes, None).used, 1);
}

#[test]
fn discord_counts_code_points() {
    let rules = find(Service::Direct, "discord").unwrap();
    for (text, used) in [("cafe\u{301}", 5), ("👨‍👩‍👧", 5), ("a\r\nb", 4)] {
        assert_eq!(count(text, rules.counting, None).used, used, "{text}");
    }
}

#[test]
fn overflow_is_an_offset_into_a_javascript_string() {
    let overflow = |text, counting, limit| count(text, counting, Some(limit)).overflow_at;
    assert_eq!(overflow("Hello", Counting::Utf16, 5), None);
    assert_eq!(overflow("Hello", Counting::Utf16, 3), Some(3));
    assert_eq!(overflow("", Counting::Utf16, 0), None);
    // One grapheme each on Bluesky, but 2 and 8 units in JavaScript.
    assert_eq!(overflow("🚀👨‍👩‍👧ab", Counting::Bluesky, 2), Some(10));
    // Only direct Bluesky trims the text. The offset is still in the original.
    let text = "\u{3000}\t🚀👨‍👩‍👧ab  ";
    assert_eq!(overflow(text, Counting::BlueskyShortened, 2), Some(12));
    assert_eq!(overflow(text, Counting::Bluesky, 2), Some(2));
    // It does not split an emoji, an accented letter, a line break or a link.
    assert_eq!(overflow("a👨‍👩‍👧b", Counting::Utf16, 5), Some(1));
    assert_eq!(overflow("cafe\u{301}", Counting::Utf16, 4), Some(3));
    assert_eq!(overflow("a\r\nb", Counting::Instagram, 2), Some(1));
    assert_eq!(
        overflow("Go to https://example.com now", Counting::X, 28),
        Some(6)
    );
    assert_eq!(
        overflow("Go to https://example.com now", Counting::X, 29),
        Some(25)
    );
    // Not even if a link or a mention ends inside the character.
    assert_eq!(overflow("https://a.co/1️⃣", Counting::X, 23), Some(0));
    assert_eq!(overflow("https://a.co/1️⃣", Counting::Bluesky, 6), Some(0));
    assert_eq!(overflow("@me@a.io\u{FE0F}", Counting::Mastodon, 3), Some(3));
}

/// People type and paste into this, so the time must grow with the length and not with its square.
#[test]
fn long_text_is_fast() {
    for part in [
        "https://a.co/(",
        "https://a.co/((",
        "a.a.",
        "com.com.",
        "a.あ",
        "@a@b.c",
        "((",
        "👨‍👩‍👧",
    ] {
        let text = part.repeat(100_000 / part.len());
        for counting in [Counting::X, Counting::Bluesky, Counting::Mastodon] {
            let start = Instant::now();
            count(&text, counting, Some(280));
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "{part} {counting:?}"
            );
        }
    }
}
