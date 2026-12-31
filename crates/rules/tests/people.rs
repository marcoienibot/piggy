//! What the address book makes of a text.

use piggy_rules::{
    CATALOG, Code, Mention, Person, Post, Severity, check, example_tag, is_name, network, write_out,
};
use serde_json::json;

fn person(name: &str, texts: &[(&str, &str)]) -> Person {
    let texts = texts.iter();
    Person {
        name: name.into(),
        texts: texts
            .map(|(id, text)| ((*id).into(), (*text).into()))
            .collect(),
    }
}

fn alice() -> Person {
    let texts = [
        ("x", "@alice"),
        ("mastodon", "@alice@example.social"),
        ("linkedin", "Alice from Acme"),
    ];
    person("Alice Rossi", &texts)
}

#[test]
fn everybody_is_somebody_else_on_each_network() {
    let text = |platform| write_out("Thanks, @{Alice Rossi}!", platform, &[alice()]).text;
    assert_eq!(text("x"), "Thanks, @alice!");
    // This is what Buffer calls it.
    assert_eq!(text("twitter"), "Thanks, @alice!");
    assert_eq!(text("mastodon"), "Thanks, @alice@example.social!");
    assert_eq!(text("linkedin-page"), "Thanks, Alice from Acme!");
    assert_eq!(text("facebook"), "Thanks, Alice Rossi!");
    // One that Piggy does not know.
    assert_eq!(text("myspace"), "Thanks, Alice Rossi!");
}

#[test]
fn only_names_from_the_address_book_are_written_out() {
    let people = [alice(), person("Bob", &[("x", "@{Alice Rossi}")])];
    let text = |text| write_out(text, "x", &people).text;
    assert_eq!(text("@{alice ROSSI}, @{Alice Rossi}"), "@alice, @alice");
    // Also without a space before them.
    assert_eq!(text("@{Alice Rossi}@{Alice Rossi}"), "@alice@alice");
    assert_eq!(text("感谢@{Alice Rossi}"), "感谢@alice");
    assert_eq!(text("Thanks to@{Alice Rossi}"), "Thanks to@alice");
    // What was put in is not looked at again.
    assert_eq!(text("@{Bob}"), "@{Alice Rossi}");
    for same in [
        "",
        "@alice, @Alice Rossi and alice@example.com",
        "@{Carol}",
        "@{Alice}",
        "@{ Alice Rossi }",
        "@{Alice\nRossi}",
        "@{Alice Rossi",
        "@{",
        "{Alice Rossi}",
    ] {
        assert_eq!(text(same), same);
    }
    assert_eq!(text("@{@{Alice Rossi}}"), "@{@alice}");
}

#[test]
fn the_places_work_in_javascript() {
    let written = write_out(
        "🐷é @{alice rossi} 👨‍👩‍👧 @{Zoë 🐷}",
        "x",
        &[alice(), person("Zoë 🐷", &[])],
    );
    assert_eq!(written.text, "🐷é @alice 👨‍👩‍👧 Zoë 🐷");
    let mention = |at, length, name: &str, text: &str| Mention {
        at,
        length,
        name: name.into(),
        text: text.into(),
    };
    assert_eq!(
        written.people,
        [
            mention(4, 14, "Alice Rossi", "@alice"),
            mention(28, 9, "Zoë 🐷", "Zoë 🐷"),
        ]
    );
}

#[test]
fn code_is_no_name() {
    let long = "a".repeat(100);
    for name in [
        "Alice",
        "Alice Rossi",
        "李",
        "3M",
        "O'Neil, Jr. (Acme)",
        &long,
    ] {
        assert!(is_name(name), "{name}");
    }
    let too_long = "a".repeat(101);
    for text in [
        "", " ", " a = 1 ", "a=1", "$ref", "Alice ", " Alice", "{a", "a}", "a\nb", "_a", &too_long,
    ] {
        assert!(!is_name(text), "{text}");
    }
}

#[test]
fn the_user_hears_of_a_name_that_nobody_has() {
    let codes = |text: &str| {
        let post = json!({
            "service": "direct", "platform": "devto", "segments": [{ "text": text }],
            "settings": { "title": "Hi", "ai_disclosure": "NOT_AI_ASSISTED" },
        });
        let problems = check(&serde_json::from_value::<Post>(post).unwrap()).problems;
        let unknown = problems
            .into_iter()
            .filter(|problem| problem.code == Code::UnknownPerson);
        unknown
            .map(|problem| (problem.severity, problem.segment, problem.message))
            .collect::<Vec<_>>()
    };
    let message = |name| {
        let message = format!(
            "Nobody in your address book is called “{name}”, so @{{{name}}} goes out as it is."
        );
        (Severity::Warning, Some(0), message)
    };
    assert_eq!(
        codes("@{Bob}, @{Alice} and @{Bob}"),
        [message("Alice"), message("Bob")]
    );
    assert_eq!(codes("@{Alice}@{Bob}"), [message("Alice"), message("Bob")]);
    // PowerShell, Perl and Razor. In Git, it can look like a name.
    assert_eq!(
        codes("@{ a = 1 }, @{a=1}, @{$ref}, @{ var x; } and @alice"),
        []
    );
    assert_eq!(codes("HEAD@{1}"), [message("1")]);
}

#[test]
fn every_platform_belongs_to_a_network() {
    let services = [
        ("twitter", "x"),
        ("googlebusiness", "gmb"),
        ("linkedin-page", "linkedin"),
        ("instagram-standalone", "instagram"),
        ("tiktok-business", "tiktok"),
        ("warpcast", "farcaster"),
        ("wrapcast", "farcaster"),
        ("x", "x"),
        ("myspace", "myspace"),
    ];
    for (platform, id) in services {
        assert_eq!(network(platform), id);
    }
    // The address book of somebody has the texts by these, so they stay the same.
    assert!(
        CATALOG
            .iter()
            .all(|rules| network(network(rules.platform.id)) == network(rules.platform.id))
    );
}

#[test]
fn only_networks_where_a_text_can_tag_somebody_have_an_example() {
    assert_eq!(example_tag("mastodon"), Some("@alice@mastodon.social"));
    assert_eq!(example_tag("bluesky"), Some("@alice.bsky.social"));
    for id in [
        "linkedin",
        "facebook",
        "pinterest",
        "gmb",
        "wordpress",
        "myspace",
    ] {
        assert_eq!(example_tag(id), None);
    }
}
